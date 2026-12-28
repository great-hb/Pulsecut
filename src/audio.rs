use anyhow::{bail, ensure, Context, Result};
use std::{
    io::Cursor,
    mem::{size_of, zeroed},
    path::Path,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use symphonia::core::io::MediaSource;
use winapi::{
    shared::mmreg::{WAVEFORMATEX, WAVE_FORMAT_IEEE_FLOAT, WAVE_FORMAT_PCM},
    um::{
        mmeapi::*,
        mmsystem::*,
        processthreadsapi::{GetCurrentThread, SetThreadPriority},
        winbase::{THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL},
    },
};

mod beats;
mod decode;

pub use beats::Beat;
use beats::{Beats, Mixer, Sounds};

const RATE: u32 = 48_000;
const HEADER: u32 = size_of::<WAVEHDR>() as u32;
const WAVE_HEADER_DONE: u32 = 0x0000_0001;
const MIX_FRAMES: usize = 480;
const MIX_CHANNELS: usize = 2;
const HIT_QUEUE: usize = 128;
/// Beat Saber starts a hit sound this many milliseconds before its beat.
/// Files made for it stay silent for just as long.
pub const HIT_OFFSET: u32 = 185;
pub const HIT_OFFSET_MAX: u32 = 400;
/// Most milliseconds that a hit sound at the cut can leave out at its start.
pub const HIT_START_MAX: u32 = 50;
/// Frames of the fade that keeps such a sound from starting with a click.
const FADE_IN: usize = RATE as usize / 1000;
const SONG_CHUNK_FRAMES: usize = 480;
/// Chunks of 10 ms that wait for the device. With six of them the music has
/// short gaps now and then. A hit sound on the beat gets its volume this early.
const SONG_BUFFER_COUNT: usize = 10;
const WALL_CUTOFF_HZ: f32 = 150.0;
const NORMAL_CUTOFF_HZ: f32 = 22_000.0;
const WALL_CUTOFF_SMOOTHING: f32 = 8.0;

pub fn decode(path: &Path) -> Result<Vec<u8>> {
    decode_cancellable(path, None)
}

pub fn decode_cancellable(
    path: &Path,
    cancel: Option<&mut dyn FnMut() -> bool>,
) -> Result<Vec<u8>> {
    let (source, extension): (Box<dyn MediaSource>, _) = if crate::ost::is_song(path) {
        (Box::new(Cursor::new(crate::ost::audio(path)?)), Some("ogg"))
    } else {
        (decode::file(path)?, extension(path))
    };
    let output = decode::pcm(source, extension, None, cancel).context("Audio decode failed")?;
    ensure!(!output.is_empty(), "No audio decoded");
    Ok(output)
}
fn extension(path: &Path) -> Option<&str> {
    let name = path.extension()?.to_str()?;
    Some(if name.eq_ignore_ascii_case("egg") {
        "ogg"
    } else {
        name
    })
}

pub fn seconds(data: &[u8]) -> f32 {
    data.len() as f32 / (4 * RATE) as f32
}

// Seek before decoding, so a late preview on a long song is still inexpensive.
pub fn preview_clip(path: &Path, start: f32, length: f32) -> Option<Vec<u8>> {
    if crate::ost::is_song(path) {
        let (clip, from) = crate::ost::preview(path)?;
        return preview_clip(&clip, (start - from).max(0.), length);
    }
    // Previews load ahead of time and should not compete with the game.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL as i32) };
    let range = Some((start as f64, length as f64));
    let pcm = decode::file(path).and_then(|f| decode::pcm(f, extension(path), range, None));
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL as i32) };
    pcm.ok().filter(|pcm| !pcm.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: u32,
    pub name: String,
    endpoint: Option<Vec<u16>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputRoute {
    /// Follow the output selected as the Windows default device.
    Default,
    /// Prefer a device whose name contains Quest, Meta, or Oculus.
    Headset,
    /// Use a device ID from `Settings::devices`.
    Device(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitSound {
    Default,
    ChromapperTick,
    OsuHitsound,
    ThumpyHitsound,
    GalxHitsound,
    RabbitViewerTick,
}

impl HitSound {
    const ALL: [Self; 6] = [
        Self::Default,
        Self::ChromapperTick,
        Self::OsuHitsound,
        Self::ThumpyHitsound,
        Self::GalxHitsound,
        Self::RabbitViewerTick,
    ];

    pub fn all() -> &'static [Self] {
        &Self::ALL
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "ChroViewer default",
            Self::ChromapperTick => "Chromapper Tick",
            Self::OsuHitsound => "Osu Hitsound",
            Self::ThumpyHitsound => "Thumpy Hitsound",
            Self::GalxHitsound => "Galx Hitsound",
            Self::RabbitViewerTick => "RabbitViewer Tick",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Audio preferences and the current waveOut device list, suitable for a UI.
#[derive(Clone, Debug)]
pub struct Settings {
    pub devices: Vec<OutputDevice>,
    pub route: OutputRoute,
    /// Gain from 0.0 (silent) to 1.0 (original PCM level).
    pub volume: f32,
    /// Gain from 0.0 (silent) to 1.0 (original PCM level).
    pub hit_volume: f32,
    pub hit_sound: HitSound,
    /// Play good cuts on the beat of their note instead of at the cut.
    pub on_beat: bool,
    /// Milliseconds from the start of a hit sound file to its beat.
    pub hit_offset: u32,
    /// Milliseconds to leave out at the start of a sound that plays at the cut.
    pub hit_start: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            devices: enumerate_devices().unwrap_or_default(),
            route: OutputRoute::Default,
            volume: 1.0,
            hit_volume: 0.8,
            hit_sound: HitSound::Default,
            on_beat: false,
            hit_offset: HIT_OFFSET,
            hit_start: 0,
        }
    }
}

impl Settings {
    pub fn refresh_devices(&mut self) -> Result<()> {
        self.devices = enumerate_devices()?;
        Ok(())
    }
}

pub fn enumerate_devices() -> Result<Vec<OutputDevice>> {
    list_outputs(&[])
}

// WAVEOUTCAPS truncates device names at 31 UTF-16 units. Read the endpoint
// property for these entries so headsets remain identifiable in the picker.
fn endpoint_id(id: u32) -> Option<Vec<u16>> {
    const QUERY_FUNCTION_INSTANCE_ID: u32 = 0x0811;
    let mut key = [0u16; 512];
    let result = unsafe {
        waveOutMessage(
            id as HWAVEOUT,
            QUERY_FUNCTION_INSTANCE_ID,
            key.as_mut_ptr() as usize,
            std::mem::size_of_val(&key),
        )
    };
    if result != 0 || key[0] == 0 {
        return None;
    }
    let end = key.iter().position(|&u| u == 0)?;
    Some(key[..=end].to_vec())
}
fn endpoint_label(key: &[u16]) -> Option<String> {
    use winapi::{
        shared::{wtypes::VT_LPWSTR, wtypesbase::CLSCTX_INPROC_SERVER},
        um::{
            combaseapi::{CoCreateInstance, CoInitializeEx, CoUninitialize},
            functiondiscoverykeys_devpkey::PKEY_Device_FriendlyName,
            mmdeviceapi::{CLSID_MMDeviceEnumerator, IMMDeviceEnumerator},
            propidl::{PropVariantClear, PROPVARIANT},
        },
        Interface,
    };
    unsafe {
        if key.last() != Some(&0) {
            return None;
        }
        let init = CoInitializeEx(null_mut(), 0);
        let mut list: *mut IMMDeviceEnumerator = null_mut();
        let mut label = None;
        if CoCreateInstance(
            &CLSID_MMDeviceEnumerator,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IMMDeviceEnumerator::uuidof(),
            (&mut list as *mut *mut IMMDeviceEnumerator).cast(),
        ) >= 0
        {
            let mut device = null_mut();
            if (*list).GetDevice(key.as_ptr(), &mut device) >= 0 {
                let mut store = null_mut();
                if (*device).OpenPropertyStore(0, &mut store) >= 0 {
                    let mut prop: PROPVARIANT = zeroed();
                    if (*store).GetValue(&PKEY_Device_FriendlyName, &mut prop) >= 0
                        && prop.vt == VT_LPWSTR as u16
                    {
                        let p = *prop.data.pwszVal();
                        if !p.is_null() {
                            let n = winapi::um::winbase::lstrlenW(p);
                            if n > 0 {
                                label = Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                                    p, n as usize,
                                )));
                            }
                        }
                    }
                    PropVariantClear(&mut prop);
                    (*store).Release();
                }
                (*device).Release();
            }
            (*list).Release();
        }
        if init >= 0 {
            CoUninitialize();
        }
        label
    }
}

// Overlapping device queries can crash inside the Windows audio libraries.
static DEVICE_QUERY: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn list_outputs(known: &[OutputDevice]) -> Result<Vec<OutputDevice>> {
    let _query = DEVICE_QUERY.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let count = waveOutGetNumDevs();
        let mut devices = Vec::with_capacity(count as usize);
        for id in 0..count {
            let mut caps: WAVEOUTCAPSW = zeroed();
            if waveOutGetDevCapsW(id as usize, &mut caps, size_of::<WAVEOUTCAPSW>() as u32) != 0 {
                continue;
            }
            let name_units = std::ptr::read_unaligned(std::ptr::addr_of!(caps.szPname));
            let end = name_units
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(name_units.len());
            let endpoint = endpoint_id(id);
            let name = endpoint
                .as_ref()
                .and_then(|key| {
                    if end + 1 < name_units.len() {
                        return None;
                    }
                    known
                        .iter()
                        .find(|e| e.endpoint.as_ref() == Some(key))
                        .map(|e| e.name.clone())
                        .or_else(|| endpoint_label(key))
                })
                .unwrap_or_else(|| String::from_utf16_lossy(&name_units[..end]));
            devices.push(OutputDevice { id, name, endpoint });
        }
        Ok(devices)
    }
}

/// How much of the song the output has played. Asking Windows takes a while, and
/// the output moves on evenly, so the time between two readings is added here.
struct Position {
    start: Instant,
    /// Song samples per second of real time.
    hz: u32,
    /// Microseconds from `start` to the last reading in the upper half, samples
    /// in the lower half. The time is 0 while the output stands still.
    reading: AtomicU64,
}

impl Position {
    /// Most seconds to add. An output that stops is ahead by no more than this.
    const LIMIT: f64 = 0.03;

    fn new(hz: u32) -> Self {
        Self {
            start: Instant::now(),
            hz,
            reading: AtomicU64::new(0),
        }
    }
    fn micros(&self) -> u32 {
        (self.start.elapsed().as_micros() as u32).max(1)
    }
    fn samples(&self) -> u32 {
        self.reading.load(Ordering::Acquire) as u32
    }
    fn moving(&self) -> bool {
        self.reading.load(Ordering::Acquire) >> 32 != 0
    }
    fn update(&self, samples: u32) {
        let at = if samples == self.samples() {
            0
        } else {
            self.micros()
        };
        self.reading
            .store((at as u64) << 32 | samples as u64, Ordering::Release);
    }
    fn stop(&self, samples: u32) {
        self.reading.store(samples as u64, Ordering::Release);
    }
    /// Seconds of the song that have played.
    fn seconds(&self) -> f32 {
        let reading = self.reading.load(Ordering::Acquire);
        let (at, mut samples) = ((reading >> 32) as u32, reading as u32 as f64);
        if at != 0 {
            let age = self.micros().wrapping_sub(at) as f64 * 1e-6;
            samples += age.min(Self::LIMIT) * self.hz as f64;
        }
        (samples / RATE as f64) as f32
    }
}

pub struct Audio {
    worker_tx: SyncSender<SongCommand>,
    worker: Option<thread::JoinHandle<()>>,
    preview_gain: Option<Arc<AtomicU32>>,
    position: Arc<Position>,
    wall_target: Arc<AtomicU32>,
    rate: f32,
    base: f32,
    paused: bool,
    t: f32,
    last: Instant,
    pub end: f32,
    route_name: String,
    beats: Arc<Mutex<Beats>>,
}

enum SongCommand {
    PreviewTail { from: usize, pcm: Vec<u8> },
    Pause(bool, SyncSender<()>),
    Stop,
}

#[derive(Clone, Copy)]
enum Playback {
    Once(usize),
    Held(usize),
    Preview,
}

struct SongBuffer {
    header: Box<WAVEHDR>,
    samples: Vec<f32>,
    prepared: bool,
    queued: bool,
}

impl SongBuffer {
    fn new(frames: usize) -> Self {
        Self {
            header: Box::new(unsafe { zeroed() }),
            samples: vec![0.; frames * MIX_CHANNELS],
            prepared: false,
            queued: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct WallDsp {
    cutoff_hz: f64,
    low_left: [f32; 2],
    low_right: [f32; 2],
}

impl WallDsp {
    fn new() -> Self {
        Self {
            cutoff_hz: NORMAL_CUTOFF_HZ as f64,
            low_left: [0.0; 2],
            low_right: [0.0; 2],
        }
    }

    fn process(&mut self, pcm: &[u8], output: &mut [i16], target_inside: bool, sample_rate: u32) {
        let frames = (pcm.len() / 4).min(output.len() / MIX_CHANNELS);
        let target = if target_inside {
            WALL_CUTOFF_HZ as f64
        } else {
            NORMAL_CUTOFF_HZ as f64
        };
        let sample_rate = sample_rate.max(1) as f64;
        let ramp = 1.0 - (-(WALL_CUTOFF_SMOOTHING as f64) / sample_rate).exp();
        for frame in 0..frames {
            self.cutoff_hz += (target - self.cutoff_hz) * ramp;
            if (target - self.cutoff_hz).abs() < 1.0 {
                self.cutoff_hz = target;
            }
            let input = frame * 4;
            let out = frame * MIX_CHANNELS;
            let left = i16::from_le_bytes([pcm[input], pcm[input + 1]]) as f32;
            let right = i16::from_le_bytes([pcm[input + 2], pcm[input + 3]]) as f32;
            if self.cutoff_hz >= (NORMAL_CUTOFF_HZ - 1.0) as f64 {
                self.low_left = [left; 2];
                self.low_right = [right; 2];
                output[out] = left as i16;
                output[out + 1] = right as i16;
                continue;
            }
            let alpha =
                (1.0 - (-std::f64::consts::TAU * self.cutoff_hz / sample_rate).exp()) as f32;
            let mut l = left;
            let mut r = right;
            for stage in 0..2 {
                self.low_left[stage] += alpha * (l - self.low_left[stage]);
                self.low_right[stage] += alpha * (r - self.low_right[stage]);
                l = self.low_left[stage];
                r = self.low_right[stage];
            }
            output[out] = l.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            output[out + 1] = r.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
        output[frames * MIX_CHANNELS..].fill(0);
    }
}

impl Audio {
    pub fn extend_preview(&mut self, pcm: &[u8], start: f32, length: f32) {
        let first = ((start * RATE as f32).floor() as usize).min(pcm.len() / 4);
        let last = (((start + length) * RATE as f32).ceil() as usize).min(pcm.len() / 4);
        let used = (self.end * RATE as f32).round() as usize;
        if first + used >= last {
            return;
        }
        // A seek can give the resampler a different phase. Blend 10 ms at
        // matching song times without changing the length of the preview.
        let from = used.saturating_sub(RATE as usize / 100);
        let tail = SongCommand::PreviewTail {
            from: from * 4,
            pcm: pcm[(first + from) * 4..last * 4].to_vec(),
        };
        if self.worker_tx.try_send(tail).is_ok() {
            self.end = (last - first) as f32 / RATE as f32;
        }
    }
    /// Existing default-device entry point, retained for callers and tests.
    #[cfg(test)]
    pub fn play(pcm: Vec<u8>, start: f32, rate: f32) -> Result<Self> {
        Self::play_with_settings(Arc::new(pcm), start, rate, &Settings::default())
    }

    pub fn play_with_settings(
        pcm: Arc<Vec<u8>>,
        start: f32,
        rate: f32,
        settings: &Settings,
    ) -> Result<Self> {
        ensure!(!pcm.is_empty(), "No audio decoded");
        ensure!(pcm.len() % 4 == 0, "PCM is not stereo 16-bit audio");
        ensure!(start.is_finite(), "Invalid playback start");
        let end = seconds(&pcm);
        let start = start.clamp(0.0, (end - 0.1).max(0.0));
        let offset = (start * RATE as f32).floor() as usize * 4;
        Self::play_range(pcm, start, end, rate, settings, Playback::Once(offset))
    }

    /// Open the song at a position without playing it until the first unpause.
    pub fn hold_with_settings(
        pcm: Arc<Vec<u8>>,
        start: f32,
        rate: f32,
        settings: &Settings,
    ) -> Result<Self> {
        ensure!(!pcm.is_empty(), "No audio decoded");
        ensure!(start.is_finite(), "Invalid playback start");
        let end = seconds(&pcm);
        let start = start.clamp(0.0, (end - 0.1).max(0.0));
        let offset = (start * RATE as f32).floor() as usize * 4;
        Self::play_range(pcm, start, end, rate, settings, Playback::Held(offset))
    }

    /// Loop the preview on the existing output until the selection changes.
    pub fn preview(pcm: &[u8], start: f32, end: f32, settings: &Settings) -> Result<Self> {
        ensure!(pcm.len() % 4 == 0, "PCM is not stereo 16-bit audio");
        ensure!(
            start.is_finite() && end.is_finite(),
            "Invalid preview range"
        );
        let duration = seconds(pcm);
        let start = start.clamp(0.0, duration);
        let end = end.clamp(start, duration);
        ensure!(end > start, "Preview slice is empty");
        let first = (start * RATE as f32).floor() as usize * 4;
        let last = ((end * RATE as f32).ceil() as usize * 4).min(pcm.len());
        Self::play_range(
            Arc::new(pcm[first..last].to_vec()),
            start,
            end,
            1.0,
            settings,
            Playback::Preview,
        )
    }

    fn play_range(
        pcm: Arc<Vec<u8>>,
        start: f32,
        end: f32,
        rate: f32,
        settings: &Settings,
        playback: Playback,
    ) -> Result<Self> {
        ensure!(pcm.len() % 4 == 0, "PCM is not stereo 16-bit audio");
        ensure!(rate.is_finite() && rate > 0.0, "Invalid playback rate");
        let offset = match playback {
            Playback::Once(offset) | Playback::Held(offset) => offset,
            Playback::Preview => 0,
        };
        ensure!(offset < pcm.len(), "Audio start is out of range");
        let hz = (RATE as f32 * rate).round();
        ensure!(
            hz >= 1.0 && hz <= 768_000.0,
            "Playback rate is out of range"
        );
        let hz = hz as u32;
        let (worker_tx, worker_rx) = mpsc::sync_channel(4);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let position = Arc::new(Position::new(hz));
        let worker_position = Arc::clone(&position);
        let wall_target = Arc::new(AtomicU32::new(0));
        let beats = Arc::new(Mutex::new(Beats::default()));
        let gain = safe_gain(settings.volume);
        let preview_gain =
            matches!(playback, Playback::Preview).then(|| Arc::new(AtomicU32::new(gain.to_bits())));
        let source = Source {
            pcm,
            cursor: offset,
            preview_gain: preview_gain.clone(),
            gain,
            hz,
            dsp: WallDsp::new(),
            wall_target: Arc::clone(&wall_target),
            beats: Arc::clone(&beats),
            mixer: Mixer::default(),
            block: Vec::new(),
        };
        let held = matches!(playback, Playback::Held(_));
        let worker_settings = settings.clone();
        let worker = thread::spawn(move || {
            song_worker(
                source,
                held,
                worker_settings,
                worker_position,
                worker_rx,
                ready_tx,
            );
        });
        let route_name = match ready_rx.recv().context("Song audio worker did not start")? {
            Ok(route_name) => route_name,
            Err(message) => {
                let _ = worker.join();
                bail!("{message}");
            }
        };
        Ok(Self {
            worker_tx,
            worker: Some(worker),
            preview_gain,
            position,
            wall_target,
            rate,
            base: start,
            paused: matches!(playback, Playback::Held(_)),
            t: start,
            last: Instant::now(),
            end,
            route_name,
            beats,
        })
    }

    pub fn route_name(&self) -> &str {
        &self.route_name
    }

    /// Coalesce slider events without reopening the device or seeking the clip.
    pub fn set_preview_volume(&self, volume: f32) {
        if let Some(target) = &self.preview_gain {
            target.store(safe_gain(volume).to_bits(), Ordering::Relaxed);
        }
    }

    /// Muffle music while the player is inside a wall. The change is applied to
    /// newly streamed audio with the same 150 Hz target and 8/s cutoff smoothing
    /// used by Beat Saber 1.40.8's MainAudioEffects component.
    pub fn set_in_wall(&self, inside: bool) {
        self.wall_target.store(u32::from(inside), Ordering::Relaxed);
    }

    pub fn pause(&mut self, pause: bool) {
        if pause == self.paused {
            return;
        }
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        if self
            .worker_tx
            .send(SongCommand::Pause(pause, ack_tx))
            .is_ok()
        {
            let _ = ack_rx.recv();
        }
        if pause {
            let device_time = self.base + self.position.seconds();
            self.t = self.t.max(device_time.min(self.end));
        }
        self.paused = pause;
        self.last = Instant::now();
    }

    /// Song time where playback began, and song time of the last update.
    pub fn span(&self) -> (f32, f32) {
        (self.base, self.t)
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    pub fn time(&mut self) -> f32 {
        if self.paused {
            return self.t;
        }
        let now = Instant::now();
        let estimated = self.t + (now - self.last).as_secs_f32() * self.rate;
        self.last = now;
        let worker_pos = self.base + self.position.seconds();
        let t = if self.t < self.end - 0.05 && worker_pos < self.end - 0.025 {
            estimated.clamp(worker_pos - 0.01, worker_pos + 0.025 * self.rate)
        } else {
            estimated
        };
        self.t = t.max(self.t);
        self.t
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.worker_tx.send(SongCommand::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn append_preview(clip: &mut Vec<u8>, from: usize, tail: &[u8]) {
    let overlap = clip.len() - from;
    let frames = (overlap / 4) as i32;
    for (i, (before, after)) in clip[from..]
        .chunks_exact_mut(2)
        .zip(tail.chunks_exact(2))
        .enumerate()
    {
        let a = i16::from_le_bytes([before[0], before[1]]) as i32;
        let b = i16::from_le_bytes([after[0], after[1]]) as i32;
        let step = (i / 2 + 1) as i32;
        let mixed = (a * (frames - step) + b * step) / frames;
        before.copy_from_slice(&(mixed as i16).to_le_bytes());
    }
    clip.extend_from_slice(&tail[overlap..]);
}

// Mix the last 40 ms with the beginning of the next pass. Work on
// the output only so a late arriving full preview can still extend the clip.
fn preview_buffer(pcm: &[u8], cursor: &mut usize, out: &mut [i16]) {
    let frames = pcm.len() / 4;
    let fade = (RATE as usize / 25).min(frames / 2);
    let mut pos = *cursor / 4;
    for frame in out.chunks_exact_mut(2) {
        if pos == frames {
            pos = fade;
        }
        for (ch, value) in frame.iter_mut().enumerate() {
            let sample = |i: usize| {
                let at = i * 4 + ch * 2;
                i16::from_le_bytes([pcm[at], pcm[at + 1]]) as i32
            };
            *value = if pos < frames - fade {
                sample(pos)
            } else {
                let i = pos - (frames - fade);
                let weight = (i + 1) as i32;
                (sample(pos) * (fade as i32 - weight) + sample(i) * weight) / fade as i32
            } as i16;
        }
        pos += 1;
    }
    *cursor = pos * 4;
}

/// What the output of a song plays next.
struct Source {
    pcm: Arc<Vec<u8>>,
    /// Byte of the song after the last block.
    cursor: usize,
    /// Only looping previews accept live music volume changes.
    preview_gain: Option<Arc<AtomicU32>>,
    gain: f32,
    /// Samples of the song that the output plays in a second.
    hz: u32,
    dsp: WallDsp,
    wall_target: Arc<AtomicU32>,
    beats: Arc<Mutex<Beats>>,
    mixer: Mixer,
    block: Vec<i16>,
}

impl Source {
    /// Fill the next block. The output goes on after the end of the song,
    /// because the sounds of its last notes can still follow.
    fn fill(&mut self, out: &mut [f32]) {
        self.block.resize(out.len(), 0);
        if let Some(target) = &self.preview_gain {
            preview_buffer(&self.pcm, &mut self.cursor, &mut self.block);
            let next = f32::from_bits(target.load(Ordering::Relaxed));
            preview_level(&self.block, out, self.gain, next);
            self.gain = next;
            return;
        }
        let rest = self.pcm.get(self.cursor..).unwrap_or_default();
        let bytes = rest.len().min(out.len() * size_of::<i16>());
        let inside = self.wall_target.load(Ordering::Relaxed) != 0;
        self.dsp
            .process(&rest[..bytes], &mut self.block, inside, self.hz);
        // Windows limits the sum of all sounds, so nothing has to be cut off here.
        for (out, sample) in out.iter_mut().zip(&self.block) {
            *out = *sample as f32 * self.gain / 32768.;
        }
        // Hit sounds join after the filter, so a wall only muffles the music.
        if let Ok(mut beats) = self.beats.lock() {
            let start = (self.cursor / 4) as f64 / RATE as f64;
            let rate = self.hz as f64 / RATE as f64;
            self.mixer.add(&mut beats, start, rate, out);
        }
        self.cursor += out.len() * size_of::<i16>();
    }
}

/// Fade over one output block (10 ms) so the slider doesn't make clicks.
fn preview_level(samples: &[i16], out: &mut [f32], start: f32, end: f32) {
    let frames = out.len() / 2;
    let step = (end - start) / frames.max(1) as f32;
    for (i, (dst, src)) in out
        .chunks_exact_mut(2)
        .zip(samples.chunks_exact(2))
        .enumerate()
    {
        let gain = (start + step * (i + 1) as f32) / 32768.;
        dst[0] = src[0] as f32 * gain;
        dst[1] = src[1] as f32 * gain;
    }
}

#[test]
fn preview_level_ramps_in_stereo_and_reaches_the_requested_volume() {
    let mut out = [0.; 8];
    let pcm = [16384; 8];
    preview_level(&pcm, &mut out, 0., 1.);
    assert_eq!(out, [0.125, 0.125, 0.25, 0.25, 0.375, 0.375, 0.5, 0.5]);
    preview_level(&pcm, &mut out, 1., 0.);
    assert_eq!(out, [0.375, 0.375, 0.25, 0.25, 0.125, 0.125, 0., 0.]);
}

fn song_worker(
    mut source: Source,
    held: bool,
    settings: Settings,
    position: Arc<Position>,
    commands: Receiver<SongCommand>,
    ready: SyncSender<std::result::Result<String, String>>,
) {
    let fmt = format(WAVE_FORMAT_IEEE_FLOAT, source.hz);
    let (out, route_name) = match open_output(&fmt, &settings) {
        Ok(output) => output,
        Err(error) => {
            let _ = ready.send(Err(format!("Song output failed: {error:#}")));
            return;
        }
    };
    // The buffers last equally long at every song speed.
    let frames = SONG_CHUNK_FRAMES * source.hz as usize / RATE as usize;
    let mut stream: Vec<SongBuffer> = (0..SONG_BUFFER_COUNT)
        .map(|_| SongBuffer::new(frames.max(1)))
        .collect();
    unsafe {
        for buffer in &mut stream {
            buffer.header.lpData = buffer.samples.as_mut_ptr().cast();
            buffer.header.dwBufferLength = (buffer.samples.len() * size_of::<f32>()) as u32;
            let result = waveOutPrepareHeader(out, &mut *buffer.header, HEADER);
            if result != 0 {
                let _ = ready.send(Err(format!("waveOutPrepareHeader failed ({result})")));
                close_song_output(out, &mut stream);
                return;
            }
            buffer.prepared = true;
        }
    }
    if held {
        // Pause before queueing so no sound escapes.
        unsafe {
            waveOutPause(out);
        }
    }
    for buffer in &mut stream {
        if let Err(error) = queue_song_buffer(out, buffer, &mut source) {
            let _ = ready.send(Err(format!("Initial song buffer failed: {error:#}")));
            close_song_output(out, &mut stream);
            return;
        }
    }
    if ready.send(Ok(route_name)).is_err() {
        close_song_output(out, &mut stream);
        return;
    }

    let mut clock_origin = Instant::now();
    let mut started = clock_origin;
    let mut paused = held;
    let mut paused_samples = 0u32;
    let mut running = true;
    while running {
        let command = if paused {
            commands
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            // The output starts in uneven steps, and the song time keeps its
            // distance from them for the rest of the song.
            let even = position.moving() && started.elapsed() > Duration::from_secs(1);
            commands.recv_timeout(Duration::from_millis(if even { 8 } else { 1 }))
        };
        match command {
            Ok(SongCommand::PreviewTail { from, pcm: tail }) => {
                append_preview(Arc::make_mut(&mut source.pcm), from, &tail);
            }
            Ok(SongCommand::Pause(next_paused, ack)) => {
                if next_paused != paused {
                    unsafe {
                        if next_paused {
                            waveOutPause(out);
                            paused_samples = wave_position(out, &fmt, clock_origin);
                            position.stop(paused_samples);
                            paused = true;
                        } else {
                            let rewind =
                                Duration::from_secs_f64(paused_samples as f64 / source.hz as f64);
                            started = Instant::now();
                            clock_origin = started.checked_sub(rewind).unwrap_or(started);
                            waveOutRestart(out);
                            paused = false;
                        }
                    }
                }
                let _ = ack.send(());
            }
            Ok(SongCommand::Stop) => running = false,
            Err(mpsc::RecvTimeoutError::Disconnected) => running = false,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !running || paused {
            continue;
        }
        position.update(wave_position(out, &fmt, clock_origin));
        for buffer in &mut stream {
            if buffer.queued
                && unsafe { std::ptr::read_volatile(std::ptr::addr_of!(buffer.header.dwFlags)) }
                    & WAVE_HEADER_DONE
                    != 0
            {
                buffer.queued = false;
            }
            if !buffer.queued && queue_song_buffer(out, buffer, &mut source).is_err() {
                running = false;
                break;
            }
        }
    }
    close_song_output(out, &mut stream);
}

fn queue_song_buffer(out: HWAVEOUT, buffer: &mut SongBuffer, source: &mut Source) -> Result<()> {
    source.fill(&mut buffer.samples);
    let result = unsafe { waveOutWrite(out, &mut *buffer.header, HEADER) };
    ensure!(result == 0, "waveOutWrite failed ({result})");
    buffer.queued = true;
    Ok(())
}

fn wave_position(out: HWAVEOUT, fmt: &WAVEFORMATEX, clock_origin: Instant) -> u32 {
    let sample_rate = fmt.nSamplesPerSec;
    unsafe {
        let mut time: MMTIME = zeroed();
        time.wType = TIME_SAMPLES;
        if waveOutGetPosition(out, &mut time, size_of::<MMTIME>() as u32) != 0 {
            return (clock_origin.elapsed().as_secs_f64() * sample_rate as f64) as u32;
        }
        let union = time.u;
        match time.wType {
            TIME_SAMPLES => *union.sample(),
            TIME_BYTES => *union.cb() / fmt.nBlockAlign as u32,
            _ => (*union.ms() as u64 * sample_rate as u64 / 1000) as u32,
        }
    }
}

fn close_song_output(out: HWAVEOUT, stream: &mut [SongBuffer]) {
    unsafe {
        waveOutReset(out);
        for buffer in stream {
            if buffer.prepared {
                waveOutUnprepareHeader(out, &mut *buffer.header, HEADER);
            }
        }
        waveOutClose(out);
    }
}

fn format(tag: u16, hz: u32) -> WAVEFORMATEX {
    let bits = if tag == WAVE_FORMAT_IEEE_FLOAT {
        32
    } else {
        16
    };
    let frame = MIX_CHANNELS as u16 * bits / 8;
    WAVEFORMATEX {
        wFormatTag: tag,
        nChannels: MIX_CHANNELS as u16,
        nSamplesPerSec: hz,
        nAvgBytesPerSec: hz * frame as u32,
        nBlockAlign: frame,
        wBitsPerSample: bits,
        cbSize: 0,
    }
}

fn headset_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("quest") || name.contains("meta") || name.contains("oculus")
}

fn open_output(fmt: &WAVEFORMATEX, settings: &Settings) -> Result<(HWAVEOUT, String)> {
    let devices = list_outputs(&settings.devices).unwrap_or_else(|_| settings.devices.clone());
    let mut candidates: Vec<(u32, String)> = Vec::new();
    let mut push = |id: u32, name: String| {
        if !candidates.iter().any(|(existing, _)| *existing == id) {
            candidates.push((id, name));
        }
    };
    if let OutputRoute::Device(id) = settings.route {
        // Windows renumbers outputs when Link connects or disconnects.
        if let Some(saved) = settings.devices.iter().find(|device| device.id == id) {
            if let Some(live) = devices
                .iter()
                .find(|device| device.endpoint.is_some() && device.endpoint == saved.endpoint)
                .or_else(|| {
                    devices
                        .iter()
                        .find(|device| device.name == saved.name && device.id == id)
                })
                .or_else(|| devices.iter().find(|device| device.name == saved.name))
            {
                push(live.id, live.name.clone());
            }
        }
    }
    if settings.route == OutputRoute::Headset {
        for device in &devices {
            if headset_name(&device.name) {
                push(device.id, device.name.clone());
            }
        }
    }
    push(u32::MAX, "Windows default".to_owned());
    for device in &devices {
        push(device.id, device.name.clone());
    }

    let mut errors = Vec::new();
    for (id, name) in candidates {
        let mut out = null_mut();
        let err = unsafe { waveOutOpen(&mut out, id, fmt, 0, 0, 0) };
        if err == 0 {
            return Ok((out, name));
        }
        errors.push(format!("{name}: waveOutOpen failed ({err})"));
    }
    bail!("Could not open any audio output: {}", errors.join("; "))
}

#[derive(Clone)]
struct Voice {
    sound: usize,
    position: usize,
    gain: f32,
    /// Frames until a fade in ends.
    fade: usize,
}

impl Voice {
    fn new(sound: usize, gain: f32) -> Self {
        Self {
            sound,
            position: 0,
            gain,
            fade: 0,
        }
    }

    fn skip(mut self, frames: usize) -> Self {
        self.position = frames * MIX_CHANNELS;
        self.fade = if frames > 0 { FADE_IN } else { 0 };
        self
    }
}

struct MixBuffer {
    header: Box<WAVEHDR>,
    samples: Vec<i16>,
    prepared: bool,
    queued: bool,
}

impl MixBuffer {
    fn new() -> Self {
        Self {
            header: Box::new(unsafe { zeroed() }),
            samples: vec![0; MIX_FRAMES * MIX_CHANNELS],
            prepared: false,
            queued: false,
        }
    }
}

enum HitCommand {
    /// Sound, volume and the frames to leave out at its start.
    Play(usize, f32, usize),
    Stop,
}

/// Background waveOut mixer. `hit()` only enqueues a short command and never waits for audio.
pub struct HitFeedback {
    tx: SyncSender<HitCommand>,
    sound: AtomicUsize,
    volume: AtomicU32,
    on_beat: AtomicBool,
    offset: AtomicU32,
    start: AtomicU32,
    sounds: Arc<Vec<Vec<i16>>>,
    /// Seconds of silence cut from the start of each sound.
    leads: Vec<f32>,
    error: Arc<Mutex<Option<String>>>,
    route_name: String,
    _worker: thread::JoinHandle<()>,
}

impl HitFeedback {
    /// Creates the mixer and opens its output. Call during setup, outside the frame loop.
    pub fn new(settings: &Settings) -> Result<Self> {
        let (sounds, leads) = load_hit_sounds()?;
        let sounds = Arc::new(sounds);
        let (tx, rx) = mpsc::sync_channel(HIT_QUEUE);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let error = Arc::new(Mutex::new(None));
        let worker_error = Arc::clone(&error);
        let worker_sounds = Arc::clone(&sounds);
        let worker_settings = settings.clone();
        let worker = thread::spawn(move || {
            hit_worker(worker_settings, worker_sounds, rx, ready_tx, worker_error)
        });
        match ready_rx.recv().context("Hitsound mixer did not start")? {
            Ok(route_name) => Ok(Self {
                tx,
                sound: AtomicUsize::new(settings.hit_sound.index()),
                volume: AtomicU32::new(safe_gain(settings.hit_volume).to_bits()),
                on_beat: AtomicBool::new(settings.on_beat),
                offset: AtomicU32::new(settings.hit_offset),
                start: AtomicU32::new(settings.hit_start),
                sounds,
                leads,
                error,
                route_name,
                _worker: worker,
            }),
            Err(message) => {
                let _ = worker.join();
                bail!("{message}")
            }
        }
    }

    /// Enqueue one successful hit event. False means the short queue is full or stopped.
    pub fn hit(&self) -> bool {
        self.cut(true)
    }

    pub fn cut(&self, good: bool) -> bool {
        let volume = f32::from_bits(self.volume.load(Ordering::Relaxed));
        let command = if good {
            let ms = if self.on_beat() {
                0
            } else {
                self.start.load(Ordering::Relaxed)
            };
            let skip = (ms * RATE / 1000) as usize;
            HitCommand::Play(self.sound.load(Ordering::Relaxed), volume, skip)
        } else {
            HitCommand::Play(HitSound::ALL.len(), volume * 0.67, 0)
        };
        match self.tx.try_send(command) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// Good cuts sound on their beat, so they go through `beats`.
    pub fn on_beat(&self) -> bool {
        self.on_beat.load(Ordering::Relaxed)
    }

    /// Seconds from the start of the audible sound to its beat.
    pub fn early(&self) -> f32 {
        let lead = self.leads[self.sound.load(Ordering::Relaxed)];
        self.offset.load(Ordering::Relaxed) as f32 * 0.001 - lead
    }

    /// Replace the beats around the current song time. They stop with the song.
    pub fn beats(&self, song: &Audio, beats: &[Beat]) {
        // The output can be mixing right now. The next frame is early enough then.
        let Ok(mut waiting) = song.beats.try_lock() else {
            return;
        };
        let sounds = Sounds {
            all: Arc::clone(&self.sounds),
            chosen: self.sound.load(Ordering::Relaxed),
            volume: f32::from_bits(self.volume.load(Ordering::Relaxed)),
            early: self.early(),
        };
        let late = waiting.replace(beats, sounds);
        drop(waiting);
        if late {
            self.cut(true);
        }
    }

    /// Apply sound and gain changes from the settings UI to future hit events.
    pub fn update_settings(&self, settings: &Settings) {
        self.on_beat.store(settings.on_beat, Ordering::Relaxed);
        self.offset.store(settings.hit_offset, Ordering::Relaxed);
        self.start.store(settings.hit_start, Ordering::Relaxed);
        self.sound
            .store(settings.hit_sound.index(), Ordering::Relaxed);
        self.volume
            .store(safe_gain(settings.hit_volume).to_bits(), Ordering::Relaxed);
    }

    /// Returns the most recent mixer error, if playback failed after startup.
    pub fn last_error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|error| error.clone())
    }

    pub fn route_name(&self) -> &str {
        &self.route_name
    }
}

impl Drop for HitFeedback {
    fn drop(&mut self) {
        let _ = self.tx.try_send(HitCommand::Stop);
    }
}

fn safe_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn hit_worker(
    settings: Settings,
    sounds: Arc<Vec<Vec<i16>>>,
    rx: Receiver<HitCommand>,
    ready: SyncSender<std::result::Result<String, String>>,
    error_state: Arc<Mutex<Option<String>>>,
) {
    let fmt = format(WAVE_FORMAT_PCM, RATE);
    let (out, route) = match open_output(&fmt, &settings) {
        Ok(opened) => opened,
        Err(error) => {
            let message = format!("Hitsound output failed: {error:#}");
            let _ = ready.send(Err(message.clone()));
            set_error(&error_state, message);
            return;
        }
    };
    let mut buffers = [MixBuffer::new(), MixBuffer::new()];
    let mut setup_error = None;
    unsafe {
        for buffer in &mut buffers {
            buffer.header.lpData = buffer.samples.as_mut_ptr().cast();
            buffer.header.dwBufferLength = (buffer.samples.len() * size_of::<i16>()) as u32;
            let result = waveOutPrepareHeader(out, &mut *buffer.header, HEADER);
            if result != 0 {
                setup_error = Some(format!("Could not prepare hitsound buffer ({result})"));
                break;
            }
            buffer.prepared = true;
        }
    }
    if let Some(message) = setup_error {
        unsafe {
            waveOutReset(out);
            for buffer in &mut buffers {
                if buffer.prepared {
                    waveOutUnprepareHeader(out, &mut *buffer.header, HEADER);
                }
            }
            waveOutClose(out);
        }
        let _ = ready.send(Err(message.clone()));
        set_error(&error_state, message);
        return;
    }
    let _ = ready.send(Ok(route.clone()));

    let mut voices = Vec::<Voice>::new();
    let mut stopped = false;
    while !stopped {
        let mut command = if voices.is_empty() {
            rx.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            // A receive timeout can wake 16 ms late, after both buffers ran out.
            thread::sleep(Duration::from_millis(2));
            rx.try_recv()
        };
        loop {
            match command {
                Ok(HitCommand::Play(sound, gain, skip)) => {
                    voices.push(Voice::new(sound.min(sounds.len() - 1), gain).skip(skip))
                }
                Ok(HitCommand::Stop) | Err(TryRecvError::Disconnected) => {
                    stopped = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
            command = rx.try_recv();
        }
        if stopped {
            break;
        }
        for buffer in &mut buffers {
            if buffer.queued
                && unsafe { std::ptr::read_volatile(std::ptr::addr_of!(buffer.header.dwFlags)) }
                    & WAVE_HEADER_DONE
                    != 0
            {
                buffer.queued = false;
            }
            if buffer.queued || voices.is_empty() {
                continue;
            }
            mix_block(&mut buffer.samples, &mut voices, &sounds);
            let result = unsafe { waveOutWrite(out, &mut *buffer.header, HEADER) };
            if result != 0 {
                set_error(
                    &error_state,
                    format!("Hitsound waveOutWrite failed on {route} ({result})"),
                );
                stopped = true;
                break;
            }
            buffer.queued = true;
        }
    }
    unsafe {
        waveOutReset(out);
        for buffer in &mut buffers {
            if buffer.prepared {
                waveOutUnprepareHeader(out, &mut *buffer.header, HEADER);
            }
        }
        waveOutClose(out);
    }
}

fn set_error(state: &Mutex<Option<String>>, message: String) {
    if let Ok(mut error) = state.lock() {
        *error = Some(message);
    }
}

fn mix_block(output: &mut [i16], voices: &mut Vec<Voice>, sounds: &[Vec<i16>]) {
    output.fill(0);
    for voice in voices.iter_mut() {
        let sound = &sounds[voice.sound];
        let frames = ((sound.len().saturating_sub(voice.position)) / MIX_CHANNELS)
            .min(output.len() / MIX_CHANNELS);
        for frame in 0..frames {
            voice.fade = voice.fade.saturating_sub(1);
            let gain = voice.gain * (1. - voice.fade as f32 / FADE_IN as f32);
            let source = voice.position + frame * MIX_CHANNELS;
            let target = frame * MIX_CHANNELS;
            for channel in 0..MIX_CHANNELS {
                let sum = output[target + channel] as f32 + sound[source + channel] as f32 * gain;
                output[target + channel] = sum.clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            }
        }
        voice.position += frames * MIX_CHANNELS;
    }
    voices.retain(|voice| voice.position < sounds[voice.sound].len());
}

// ChroViewer core/clock/hitsounds.ts uses oscillators for the default good
// and bad cuts. Render their exponential gain envelopes once at startup.
fn tone(good: bool) -> Vec<i16> {
    let (hz, decay, duration) = if good {
        (880., 0.035, 0.040)
    } else {
        (180., 0.070, 0.075)
    };
    let mut out = Vec::new();
    for i in 0..(duration * RATE as f32) as usize {
        let t = i as f32 / RATE as f32;
        let cycle = (hz * t).fract();
        let wave = if good {
            (std::f32::consts::TAU * cycle).sin()
        } else if cycle < 0.5 {
            1.
        } else {
            -1.
        };
        let gain = 0.0001f32.powf((t / decay).min(1.));
        out.extend([((wave * gain) * 32767.).round() as i16; 2]);
    }
    out
}
/// Every sound without the silence at its start, and the seconds of silence.
fn load_hit_sounds() -> Result<(Vec<Vec<i16>>, Vec<f32>)> {
    // The tones have no file, so they count as made for Beat Saber.
    let usual = HIT_OFFSET as f32 * 0.001;
    Ok([
        (tone(true), usual),
        decode_wav(include_bytes!("../assets/hitsounds/ChromapperTick.wav"))?,
        decode_wav(include_bytes!("../assets/hitsounds/OsuHitsound.wav"))?,
        decode_wav(include_bytes!("../assets/hitsounds/ThumpyHitsound.wav"))?,
        decode_wav(include_bytes!("../assets/hitsounds/GalxHitsound.wav"))?,
        decode_wav(include_bytes!("../assets/hitsounds/RabbitViewerTick.wav"))?,
        (tone(false), usual),
    ]
    .into_iter()
    .unzip())
}

fn decode_wav(wav: &[u8]) -> Result<(Vec<i16>, f32)> {
    ensure!(
        wav.get(0..4) == Some(&b"RIFF"[..]),
        "Hitsound is not a RIFF WAV"
    );
    ensure!(
        wav.get(8..12) == Some(&b"WAVE"[..]),
        "Hitsound is not a WAV file"
    );
    let mut cursor = 12usize;
    let mut format_data = None;
    let mut sample_data = None;
    while cursor + 8 <= wav.len() {
        let id = &wav[cursor..cursor + 4];
        let length = u32::from_le_bytes(wav[cursor + 4..cursor + 8].try_into()?) as usize;
        let first = cursor + 8;
        let last = first
            .checked_add(length)
            .context("Malformed hitsound WAV")?;
        ensure!(last <= wav.len(), "Truncated hitsound WAV chunk");
        if id == b"fmt " {
            format_data = Some(&wav[first..last]);
        } else if id == b"data" {
            sample_data = Some(&wav[first..last]);
        }
        cursor = last + (length & 1);
    }
    let format_data = format_data.context("Hitsound WAV has no format chunk")?;
    let sample_data = sample_data.context("Hitsound WAV has no sample data")?;
    ensure!(format_data.len() >= 16, "Malformed hitsound WAV format");
    let encoding = u16::from_le_bytes(format_data[0..2].try_into()?);
    let channels = u16::from_le_bytes(format_data[2..4].try_into()?) as usize;
    let rate = u32::from_le_bytes(format_data[4..8].try_into()?);
    let bits = u16::from_le_bytes(format_data[14..16].try_into()?);
    ensure!(
        encoding == 1 && bits == 16,
        "Hitsound WAV must use 16-bit PCM"
    );
    ensure!(
        (channels == 1 || channels == 2) && rate > 0,
        "Unsupported hitsound layout"
    );
    let frame_bytes = channels * 2;
    ensure!(
        sample_data.len() % frame_bytes == 0,
        "Malformed hitsound sample data"
    );
    let input_frames = sample_data.len() / frame_bytes;
    let output_frames =
        ((input_frames as u64 * RATE as u64 + rate as u64 / 2) / rate as u64) as usize;
    let mut output = Vec::with_capacity(output_frames * MIX_CHANNELS);
    for frame in 0..output_frames {
        let position = frame as f64 * rate as f64 / RATE as f64;
        let left_frame = (position.floor() as usize).min(input_frames.saturating_sub(1));
        let right_frame = (left_frame + 1).min(input_frames.saturating_sub(1));
        let fraction = (position - left_frame as f64) as f32;
        for channel in 0..MIX_CHANNELS {
            let source_channel = if channels == 1 { 0 } else { channel };
            let left_offset = left_frame * frame_bytes + source_channel * 2;
            let right_offset = right_frame * frame_bytes + source_channel * 2;
            let left =
                i16::from_le_bytes(sample_data[left_offset..left_offset + 2].try_into()?) as f32;
            let right =
                i16::from_le_bytes(sample_data[right_offset..right_offset + 2].try_into()?) as f32;
            output.push((left + (right - left) * fraction).round() as i16);
        }
    }
    let first = output
        .chunks_exact(2)
        .position(|frame| frame.iter().any(|v| v.unsigned_abs() > 32))
        .unwrap_or(0);
    output.drain(..first * 2);
    Ok((output, first as f32 / RATE as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm_sine(hz: f32, frames: usize) -> Vec<u8> {
        (0..frames)
            .flat_map(|i| {
                let sample = (10_000.0
                    * (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin())
                .round() as i16;
                sample.to_le_bytes().into_iter().chain(sample.to_le_bytes())
            })
            .collect()
    }

    #[test]
    fn preview_wraps_with_stereo_crossfade_and_accepts_late_extension() {
        let mut clip: Vec<u8> = (1i16..=6)
            .flat_map(|i| [100 * i, -100 * i])
            .flat_map(i16::to_le_bytes)
            .collect();
        let mut cursor = 0;
        let mut out = [0; 20];
        preview_buffer(&clip, &mut cursor, &mut out);
        assert_eq!(&out[..6], &[100, -100, 200, -200, 300, -300]);
        assert_eq!(&out[6..12], &out[12..18]);
        assert!(out.chunks_exact(2).all(|p| p[0] > 0 && p[0] == -p[1]));
        clip.extend(
            (7i16..=24)
                .flat_map(|i| [100 * i, -100 * i])
                .flat_map(i16::to_le_bytes),
        );
        preview_buffer(&clip, &mut cursor, &mut out);
        assert!(out.contains(&1100));
    }
    #[test]
    fn preview_continuation_blends_both_channels_at_the_same_song_position() {
        let stereo = |levels: &[i16]| {
            levels
                .iter()
                .flat_map(|&v| [v, -v])
                .flat_map(i16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let mut intro = stereo(&[10, 20, 30, 40, 50]);
        append_preview(&mut intro, 12, &stereo(&[60, 70, 80, 90]));
        assert_eq!(intro, stereo(&[10, 20, 30, 50, 70, 80, 90]));
    }

    #[test]
    fn wall_filter_bypasses_normal_audio_exactly() {
        let input = pcm_sine(1_000.0, RATE as usize / 20);
        let mut dsp = WallDsp::new();
        let mut output = vec![0; input.len() / 2];
        dsp.process(&input, &mut output, false, RATE);
        let decoded: Vec<i16> = input
            .chunks_exact(2)
            .map(|sample| i16::from_le_bytes([sample[0], sample[1]]))
            .collect();
        assert_eq!(output, decoded);
    }

    #[test]
    fn wall_filter_reduces_high_frequencies_and_keeps_stereo_separate() {
        let frames = RATE as usize;
        let input = pcm_sine(1_000.0, frames);
        let mut dsp = WallDsp::new();
        let mut output = vec![0; input.len() / 2];
        dsp.process(&input, &mut output, true, RATE);
        let tail = &output[(frames - RATE as usize / 10) * MIX_CHANNELS..];
        let rms = (tail
            .iter()
            .map(|sample| (*sample as f64).powi(2))
            .sum::<f64>()
            / tail.len() as f64)
            .sqrt();
        assert!(rms < 900.0, "1 kHz RMS after wall filter was {rms}");
        for frame in output.chunks_exact(2) {
            assert_eq!(frame[0], frame[1]);
        }
    }

    #[test]
    fn wall_cutoff_ramps_in_and_out_without_a_parameter_step() {
        let mut dsp = WallDsp::new();
        let silence = vec![0; RATE as usize / 10 * 4];
        let mut output = vec![0; silence.len() / 2];
        dsp.process(&silence, &mut output, true, RATE);
        assert!(dsp.cutoff_hz < NORMAL_CUTOFF_HZ as f64);
        assert!(dsp.cutoff_hz > WALL_CUTOFF_HZ as f64);
        let inside_cutoff = dsp.cutoff_hz;
        dsp.process(&silence, &mut output, false, RATE);
        assert!(dsp.cutoff_hz > inside_cutoff);
        assert!(dsp.cutoff_hz < NORMAL_CUTOFF_HZ as f64);
        for _ in 0..20 {
            dsp.process(&silence, &mut output, false, RATE);
        }
        assert_eq!(dsp.cutoff_hz, NORMAL_CUTOFF_HZ as f64);
    }

    #[test]
    fn wall_cutoff_ramp_uses_real_output_sample_rate() {
        let frames_1x = RATE as usize / 2;
        let frames_15x = frames_1x * 3 / 2;
        let silence_1x = vec![0; frames_1x * 4];
        let silence_15x = vec![0; frames_15x * 4];
        let mut out_1x = vec![0; frames_1x * MIX_CHANNELS];
        let mut out_15x = vec![0; frames_15x * MIX_CHANNELS];
        let mut at_1x = WallDsp::new();
        let mut at_15x = WallDsp::new();
        at_1x.process(&silence_1x, &mut out_1x, true, RATE);
        at_15x.process(&silence_15x, &mut out_15x, true, RATE * 3 / 2);
        assert!((at_1x.cutoff_hz - at_15x.cutoff_hz).abs() < 0.1);
    }

    #[test]
    fn bundled_hitsounds_decode_as_stereo_pcm() -> Result<()> {
        let (sounds, leads) = load_hit_sounds()?;
        ensure!(sounds.len() == HitSound::all().len() + 1);
        ensure!(sounds.len() == leads.len());
        for (sound, lead) in sounds.iter().zip(leads) {
            ensure!(!sound.is_empty());
            ensure!(sound.len() % MIX_CHANNELS == 0);
            // At the usual offset every hit lands on its beat.
            ensure!((lead - HIT_OFFSET as f32 * 0.001).abs() < 0.006, "{lead}");
        }
        Ok(())
    }

    #[test]
    fn mixer_overlaps_and_clamps_voices() {
        let sounds = [vec![30_000; 4], vec![30_000; 4], vec![], vec![], vec![]];
        let mut voices = vec![Voice::new(0, 1.), Voice::new(1, 1.)];
        let mut output = [0; 4];
        mix_block(&mut output, &mut voices, &sounds);
        assert_eq!(output, [i16::MAX; 4]);
        assert!(voices.is_empty());
    }

    #[test]
    fn a_start_offset_skips_into_the_sound_with_a_short_fade() {
        // 50 quiet frames, then 150 loud ones.
        let sounds = [[vec![1000; 100], vec![2000; 300]].concat()];
        let mut output = [0; 400];
        let mut voices = vec![Voice::new(0, 1.).skip(50)];
        mix_block(&mut output, &mut voices, &sounds);
        assert!(output[0] > 0 && output[0] < 50, "{}", output[0]);
        assert!(output[..2 * FADE_IN].is_sorted());
        assert_eq!(output[2 * FADE_IN..300], [2000; 300 - 2 * FADE_IN]);
        assert_eq!(output[300..], [0; 100]);
        assert!(voices.is_empty());
        // Nothing is left of a sound that is shorter than the offset.
        voices.push(Voice::new(0, 1.).skip(500));
        mix_block(&mut output, &mut voices, &sounds);
        assert_eq!(output, [0; 400]);
        assert!(voices.is_empty());
    }

    #[test]
    fn hit_sounds_share_the_frames_of_their_song() {
        // The song clicks on the left side, the hit sound on the right side.
        let play = |hz: u32, early: f32, [click, frames]: [usize; 2], looping: bool| {
            let mut pcm = vec![0; frames * 4];
            pcm[click * 4..][..2].copy_from_slice(&16_384i16.to_le_bytes());
            let mut beats = Beats::default();
            let beat = Beat {
                id: 0,
                t: 0.1,
                gain: 1.,
                cut: false,
            };
            let sounds = Sounds {
                all: Arc::new(vec![vec![0, 16_384]]),
                chosen: 0,
                volume: 1.,
                early,
            };
            beats.replace(&[beat], sounds);
            let mut source = Source {
                pcm: Arc::new(pcm),
                cursor: 480 * 4,
                preview_gain: looping.then(|| Arc::new(AtomicU32::new(0.5f32.to_bits()))),
                gain: 0.5,
                hz,
                dsp: WallDsp::new(),
                wall_target: Arc::default(),
                beats: Arc::new(Mutex::new(beats)),
                mixer: Mixer::default(),
                block: Vec::new(),
            };
            let mut heard = Vec::new();
            for _ in 0..60 {
                let mut out = [0.; 200];
                source.fill(&mut out);
                heard.extend_from_slice(&out);
            }
            [0, 1].map(|side| {
                let mut frames = heard.chunks_exact(2).map(|frame| frame[side]);
                let first = frames.position(|v| v != 0.)?;
                Some((480 + first, heard[first * 2 + side]))
            })
        };
        let click = [4800, 10_000];
        for hz in [RATE, RATE * 3 / 2, RATE * 17 / 20, RATE / 2] {
            let both = [Some((4800, 0.25)), Some((4800, 0.5))];
            assert_eq!(play(hz, 0., click, false), both, "{hz}");
        }
        // An earlier start is the same real time at every song speed.
        assert_eq!(play(72_000, 0.01, click, false)[1], Some((4080, 0.5)));
        assert_eq!(play(24_000, 0.01, click, false)[1], Some((4560, 0.5)));
        // Notes can follow after the end of the song. Previews have none.
        let short = [Some((1000, 0.25)), Some((4800, 0.5))];
        assert_eq!(play(RATE, 0., [1000, 3000], false), short);
        assert_eq!(play(RATE, 0., click, true)[1], None);
    }
}

#[test]
fn the_song_moves_on_between_two_readings() {
    // At double speed, two song samples play for each one at the usual speed.
    let position = Position::new(RATE * 2);
    let wait = || thread::sleep(Duration::from_millis(40));
    wait();
    assert_eq!(position.seconds(), 0.);
    position.update(RATE);
    assert!(position.moving());
    assert!((1. ..1.06).contains(&position.seconds()));
    wait();
    assert_eq!(position.seconds(), 1.06);
    // The same reading again means that the output stands still.
    position.update(RATE);
    assert!(!position.moving());
    assert_eq!(position.seconds(), 1.);
    position.update(RATE * 2);
    assert!(position.seconds() >= 2.);
    position.stop(RATE * 3);
    wait();
    assert_eq!(position.seconds(), 3.);
    assert_eq!(position.samples(), RATE * 3);
}

/// Held by tests that play sound. Windows can stop every stream for about a
/// second while another test opens many of them.
#[cfg(test)]
pub(crate) static DEVICE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
#[ignore = "uses the Windows default audio device with a silent PCM buffer"]
fn windows_playback_and_pause() -> Result<()> {
    use std::{thread::sleep, time::Duration};
    let _device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let preview = Audio::preview(&vec![0; RATE as usize], 0., 0.25, &Settings::default())?;
    sleep(Duration::from_millis(870));
    assert!(preview.position.samples() > RATE / 2);
    drop(preview);
    for rate in [1.0, 1.5] {
        let mut a = Audio::play(vec![0; RATE as usize * 4 * 12], 0.0, rate)?;
        sleep(Duration::from_millis(200)); // allow device startup before measuring
        let start = a.position.samples();
        sleep(Duration::from_millis(1_050)); // deliberately no render-thread polling
        let finish = a.position.samples();
        let delta_seconds = finish.saturating_sub(start) as f64 / (RATE as f64 * rate as f64);
        println!(
            "waveOut device {} at {rate}x advanced {} samples ({delta_seconds:.3}s normalized)",
            a.route_name,
            finish.saturating_sub(start)
        );
        ensure!(
            (0.90..=1.20).contains(&delta_seconds),
            "device position advanced {delta_seconds:.3}s during 1.05s at {rate}x on {}",
            a.route_name
        );
        let rendered_time = a.time();
        ensure!(
            rendered_time > 0.90 * rate,
            "render clock did not follow device at {rate}x"
        );
        a.pause(true);
        let paused_samples = a.position.samples();
        sleep(Duration::from_millis(120));
        assert_eq!(paused_samples, a.position.samples());
        a.pause(false);
        sleep(Duration::from_millis(150));
        ensure!(
            a.position.samples() > paused_samples,
            "device position did not resume at {rate}x"
        );
    }
    Ok(())
}

#[test]
#[ignore = "plays a short, quiet example when PULSECUT_AUDIO_MAP is set"]
fn headset_music_and_hits() -> Result<()> {
    let Some(folder) = std::env::var_os("PULSECUT_AUDIO_MAP") else {
        return Ok(());
    };
    let song = crate::map::song(Path::new(&folder))?;
    let pcm = decode(&song.audio)?;
    let mut settings = Settings {
        route: OutputRoute::Headset,
        volume: 0.08,
        hit_volume: 0.12,
        ..Default::default()
    };
    let hits = HitFeedback::new(&settings)?;
    let mut a = Audio::play_with_settings(Arc::new(pcm), 30., 1., &settings)?;
    println!("Music and hit output {}", a.route_name());
    assert_eq!(a.route_name(), hits.route_name());
    if settings.devices.iter().any(|d| headset_name(&d.name)) {
        assert!(headset_name(a.route_name()));
    }
    let wait = |ms| thread::sleep(Duration::from_millis(ms));
    wait(400);
    ensure!(a.time() > 30.12, "music clock stalled");
    ensure!(hits.hit());
    wait(220);
    a.pause(true);
    wait(260);
    for &sound in HitSound::all() {
        settings.hit_sound = sound;
        hits.update_settings(&settings);
        ensure!(hits.hit());
        wait(170);
    }
    ensure!(hits.cut(false));
    wait(250);
    ensure!(hits.last_error().is_none());
    a.pause(false);
    wait(300);
    Ok(())
}
