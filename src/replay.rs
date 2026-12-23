//! Local recordings, BeatLeader export and playback of supported replay files.
use crate::{
    bsor,
    game::{verify, Game, Mods},
    hsv::Profile,
    library::install,
    map::{Chart, Song},
    math::{Pose, V},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub const STORE: &str = "PulsecutReplays";
#[derive(Debug, Clone, Copy)]
pub enum Outcome {
    Clear,
    Fail,
    Restart,
    Quit,
    Unknown,
}
pub mod export;
pub struct LocalRun {
    pub meta: Value,
    frames: Vec<Frame>,
    pub notes: Vec<export::Note>,
    walls: Vec<export::Wall>,
    heights: Vec<(f32, f32)>,
}
impl LocalRun {
    pub fn bsor(mut self) -> Result<Vec<u8>> {
        let notes = &mut self.notes;
        notes.sort_by_key(|n| n.award.0);
        for n in notes.iter_mut() {
            n.time = n.award.1;
            if n.event == 0 {
                [n.before, n.after] = n.beatleader_ratings;
            }
            if n.event <= 1 {
                let positive = n.normal.dot(n.point - n.position) <= 0.;
                n.speed = f32::from_bits(n.speed.to_bits() & !1 | positive as u32);
            }
            // BSOR bombs use color -1 and direction 9. The internal journal uses 3 and 8.
            if n.event == 3 {
                n.id -= 39;
            }
        }
        for wall in &mut self.walls {
            wall.energy = wall.exit_energy;
        }
        export::encode(&self.meta, &self.frames, notes, &self.walls, &self.heights)
    }
}

const MAGIC: &[u8; 8] = b"PCUT0001";
const WITH_HEIGHT: &[u8; 8] = b"PCUT0002";
const MAX_FRAMES: usize = 1_200_000;
const STRIDE: usize = 25 * 4;
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub t: f32,
    pub dt: f32,
    measured: [Option<f32>; 2],
    pub head: Pose,
    pub hands: [Option<Pose>; 2],
    pub pause: f32,
}

fn values(p: Pose) -> [f32; 7] {
    [p.p.0, p.p.1, p.p.2, p.q[0], p.q[1], p.q[2], p.q[3]]
}
fn pose(a: &[f32], unity: bool) -> Pose {
    let k = if unity { -1. } else { 1. };
    Pose {
        p: V(a[0], a[1], k * a[2]),
        q: [k * a[3], k * a[4], a[5], a[6]],
    }
}
fn mods_string(m: Mods) -> String {
    // The order in which BeatLeader's recorder lists them.
    let fade = m.vision == 1;
    [
        if fade { "DA" } else { "" },
        ["", "FS", "SF", "SS"][m.speed],
        if fade {
            ""
        } else {
            ["", "", "GN", "NA"][m.vision]
        },
        if m.no_bombs { "NB" } else { "" },
        if m.life == 1 { "NF" } else { "" },
        if m.no_walls { "NO" } else { "" },
        if m.strict { "SA" } else { "" },
        if m.small { "SC" } else { "" },
        if m.pro { "PM" } else { "" },
        ["", "", "IF", "BE"][m.life],
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(",")
}
pub struct Capture {
    meta: Value,
    frames: Vec<Frame>,
    pause: f32,
    pause_events: Vec<(f32, u64, u64, u64)>,
    nonplaying: Vec<HeightInput>,
}
// A detector-only update precedes the numbered gameplay frame. No head
// rotation, horizontal position, hand or score is recorded in the pause menu.
struct HeightInput {
    before: usize,
    t: f32,
    dt: f32,
    eye_y: f32,
}
impl Capture {
    pub fn new(
        song: &Song,
        diff: usize,
        mods: Mods,
        start: f32,
        offset: f32,
        placement: (Option<f32>, f32, bool),
        left: bool,
        profile: &Profile,
    ) -> Self {
        let d = &song.diffs[diff];
        let profile = &profile.source;
        let dir = d
            .file
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy();
        let meta = json!({
            "timestamp":SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs()),
            "title":song.title, "songSubName":song.subtitle, "artist":song.artist,
            "mapper":d.mapper, "levelAuthorName":song.level_authors, "bpm":song.bpm,
            "allMappers":song.all_mappers,
            "label":d.label, "environment":d.environment, "folder":dir,
            "start":start, "offset":offset, "spawnValue":placement.0.unwrap_or(d.offset),
            "half":placement.0, "height":placement.1, "autoHeight":placement.2,
            "profile":profile, "mods":mods_string(mods), "leftHanded":left
        });
        Self {
            meta,
            frames: Vec::with_capacity(16384),
            pause: 0.,
            pause_events: vec![],
            nonplaying: vec![],
        }
    }
    pub fn record_pause(&mut self, t: f32, elapsed: Duration, start: SystemTime) {
        self.pause += elapsed.as_secs_f32();
        let unix_ms =
            |s: SystemTime| s.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let start = unix_ms(start);
        let end = unix_ms(SystemTime::now()).max(start);
        self.pause_events
            .push((t, elapsed.as_millis() as u64, start, end));
    }
    pub fn set_play_settings(
        &mut self,
        colors: [[f32; 4]; 3],
        trail: f32,
        haptics: bool,
        offsets: Option<[[f32; 6]; 2]>,
    ) {
        self.meta["playColors"] = json!(colors);
        self.meta["saberTrailIntensity"] = trail.into();
        self.meta["arcsHapticFeedback"] = haptics.into();
        if let Some(offsets) = offsets {
            self.meta["controllerOffsets"] = json!(offsets);
        }
    }
    pub fn height_input(&mut self, t: f32, dt: f32, eye_y: f32) {
        if self.frames.len() + self.nonplaying.len() < MAX_FRAMES {
            self.nonplaying.push(HeightInput {
                before: self.frames.len(),
                t,
                dt,
                eye_y,
            });
        }
    }
    /// Which game version's rules apply, and whether the chart has objects
    /// that Beat Saber 1.40 plays or scores differently.
    pub fn set_rules(&mut self, version: &str, recent: bool) {
        self.meta["rules"] = version.into();
        if recent {
            self.meta["recentObjects"] = true.into();
        }
    }
    pub fn set_hash(&mut self, hash: &str) {
        self.meta["hash"] = hash.into();
    }
    pub fn set_device(&mut self, device: &crate::xr::Device) {
        self.meta["platform"] = device.platform().into();
        if !device.runtime.is_empty() {
            self.meta["xrRuntime"] = device.runtime.as_str().into();
            self.meta["headNode"] = "Head Tracking - OpenXR".into();
        }
        if let Some(steam) = &device.steam_hmd {
            self.meta["steamHmd"] = json!(steam);
        }
        if !device.headset.is_empty() {
            self.meta["hmd"] = device.headset.as_str().into();
        }
        // Keep the last known profiles through tracking loss. BeatLeader
        // records XRNode.RightHand, ScoreSaber accepts both hands.
        for (key, name) in ["controllerLeft", "controllerRight"]
            .into_iter()
            .zip(&device.controllers)
        {
            if !name.is_empty() {
                self.meta[key] = name.as_str().into();
            }
        }
        self.meta["controller"] = self.meta["controllerRight"].clone();
    }
    // With calibration off, blades use OpenXR's aim space. Measure its
    // transform from grip space once tracking has settled, as in ReplayRecorder.
    pub fn sample_offsets(&mut self, hands: [Option<Pose>; 2], grips: [Option<Pose>; 2]) {
        if self.frames.len() < 10
            || self.meta["controllerOffsets"].is_array()
            || self.meta["aimOffsets"].is_array()
        {
            return;
        }
        if let ([Some(l), Some(r)], [Some(gl), Some(gr)]) = (hands, grips) {
            let local = |g: Pose, blade| values(crate::controllers::compose(g.inverse(), blade));
            self.meta["aimOffsets"] = json!([local(gl, l), local(gr, r)]);
        }
    }
    pub fn local_run(&self, g: &Game, chart: &Chart, end: Outcome, time: f32) -> Option<LocalRun> {
        let journal = g.journal.as_ref()?;
        let mut meta = self.meta.clone();
        // Preserve the menu selection locally. Both services only apply NF
        // if No Fail actually kept the player alive.
        meta["selectedMods"] = self.meta["mods"].clone();
        let mut applied = g.m;
        if applied.life == 1 && !g.score.depleted {
            applied.life = 0;
        }
        meta["mods"] = mods_string(applied).into();
        meta["score"] = g.score.raw.into();
        meta["pendingCuts"] = journal.pending_cuts().into();
        meta["scores"] = json!(journal.scores);
        meta["combos"] = json!(journal.combos);
        meta["multipliers"] = json!(journal.multipliers);
        meta["energies"] = json!(journal.energies);
        meta["pauseEvents"] = json!(self.pause_events);
        meta["wallEvents"] = json!(journal
            .walls
            .iter()
            .map(|event| {
                let wall = &chart.walls[event.index];
                let [x, y, width, height] = wall.replay_grid;
                json!([
                    event.time,
                    event.exit_time.unwrap_or(time).max(event.time),
                    event.energy,
                    wall.t,
                    wall.end - wall.t,
                    x,
                    y,
                    width,
                    height
                ])
            })
            .collect::<Vec<_>>());
        meta["modifiedScore"] = g.score.adjusted(g.m).into();
        meta["badCutsCount"] = g.score.bad.into();
        meta["missedCount"] = g.score.missed.into();
        meta["maxCombo"] = g.score.best.into();
        meta["fullCombo"] =
            (g.score.bad + g.score.missed + g.score.hazards + g.score.walls == 0).into();
        meta["failed"] = g.failed().into();
        meta["failTime"] = (if g.failed() { time.max(0.) } else { 0. }).into();
        meta["endSongTime"] = time.max(0.).into();
        let practice = meta["start"].as_f64().unwrap_or(0.) > 0.;
        meta["practiceSpeed"] = (if practice { g.m.rate() } else { 0. }).into();
        meta["end"] = (if practice {
            "Practice".to_owned()
        } else {
            format!("{end:?}")
        })
        .into();
        meta["mode"] = "VR".into();
        meta["exportComplete"] = (self.frames.len() + self.nonplaying.len() < MAX_FRAMES).into();
        if let Some(n) = chart.notes.last() {
            // A custom jump on the last Noodle note is local to that object.
            let half = meta["half"]
                .as_f64()
                .map_or_else(|| chart.half_at(n, time), |x| x as f32);
            meta["jumpDistance"] = (half * 2. * chart.speed_at(time)).into();
            // BeatLeader reads the distance before the first speed change.
            let first = meta["half"]
                .as_f64()
                .map_or_else(|| n.half_at_speed(chart.speed), |x| x as f32);
            meta["startJumpDistance"] = (first * 2. * chart.speed).into();
        }
        Some(LocalRun {
            meta,
            frames: self.frames.clone(),
            notes: journal.notes.clone(),
            walls: journal.walls.clone(),
            heights: journal.heights.clone(),
        })
    }
    pub fn push(&mut self, t: f32, dt: f32, head: Pose, hands: [Option<Pose>; 2]) {
        if self.frames.len() < MAX_FRAMES {
            self.frames.push(Frame {
                t,
                dt,
                head,
                hands,
                measured: [None; 2],
                pause: std::mem::take(&mut self.pause),
            });
        }
    }
    pub fn save(mut self, dir: &Path, score: u64, failed: bool) -> Result<PathBuf> {
        ensure!(
            !self.frames.is_empty() && self.frames.len() + self.nonplaying.len() < MAX_FRAMES,
            "replay length outside limits"
        );
        fs::create_dir_all(dir)?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros();
        let name = dir.join(format!("{stamp}.pcut"));
        let tmp = name.with_extension("part");
        self.meta["score"] = score.into();
        self.meta["failed"] = failed.into();
        let header = serde_json::to_vec(&self.meta)?;
        ensure!(header.len() <= 65536, "replay header too large");
        let mut file = BufWriter::with_capacity(65536, fs::File::create_new(&tmp)?);
        let result = (|| -> Result<()> {
            self.nonplaying.retain(|s| s.before < self.frames.len());
            file.write_all(if self.nonplaying.is_empty() {
                MAGIC
            } else {
                WITH_HEIGHT
            })?;
            file.write_all(&(header.len() as u32).to_le_bytes())?;
            file.write_all(&header)?;
            if !self.nonplaying.is_empty() {
                file.write_all(&(self.nonplaying.len() as u32).to_le_bytes())?;
                for s in self.nonplaying {
                    file.write_all(&(s.before as u32).to_le_bytes())?;
                    for v in [s.t, s.dt, s.eye_y] {
                        file.write_all(&v.to_le_bytes())?;
                    }
                }
            }
            for frame in self.frames {
                let [a, b] = frame.hands;
                let mask = u8::from(a.is_some()) + 2 * u8::from(b.is_some());
                for x in [frame.t, frame.dt, frame.pause, mask as f32]
                    .into_iter()
                    .chain(values(frame.head))
                    .chain(values(a.unwrap_or_default()))
                    .chain(values(b.unwrap_or_default()))
                {
                    file.write_all(&x.to_le_bytes())?;
                }
            }
            file.flush()?;
            drop(file);
            fs::rename(&tmp, &name)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result.map(|_| name)
    }
}
pub(crate) fn recording_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let stamp = name.strip_suffix(".pcut")?;
    if stamp.is_empty() || !stamp.bytes().all(|n| n.is_ascii_digit()) {
        return None;
    }
    Some(dir.join(name))
}
pub(crate) fn local_header(path: &Path) -> Result<Value> {
    header(&mut fs::File::open(path)?)
}
fn review(path: &Path) -> Option<Value> {
    let p = path.with_extension("review.json");
    if fs::metadata(&p).ok()?.len() > 1024 * 1024 {
        return None;
    }
    let v: Value = serde_json::from_slice(&fs::read(p).ok()?).ok()?;
    (v["format"] == "pulsecut.review.1").then_some(v)
}
pub(crate) fn clear_review(path: &Path) -> Option<Value> {
    review(path).filter(|v| {
        v["end"] == "Clear"
            && v["practice"] == false
            && v["playback"] == false
            && v["autoplay"] == false
    })
}
fn header(file: &mut impl Read) -> Result<Value> {
    let mut tag = [0; 8];
    file.read_exact(&mut tag)?;
    ensure!(
        &tag == MAGIC || &tag == WITH_HEIGHT,
        "not a Pulsecut replay"
    );
    let mut n = [0; 4];
    file.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    ensure!(n <= 65536, "oversized replay header");
    let mut buf = vec![0; n];
    file.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

pub struct Movie {
    pub source: &'static str,
    pub meta: Value,
    pub mods: Mods,
    pub frames: Vec<Frame>,
    pub profile: Option<Profile>,
    pub cursor: usize,
    pub start: f32,
    pub offset: f32,
    pub speed: f32,
    pub fixed: bool,
    heights: Vec<(f32, f32)>,
    tracking: Option<crate::map::HeightTracker>,
    nonplaying: Vec<HeightInput>,
    next_input: usize,
    cuts: Vec<bsor::Note>,
    walls: Vec<f32>,
    beats: Vec<verify::Beat>,
    scores: Vec<(f32, u64)>,
}
pub(crate) fn recorded_jump_seconds(
    distance: f32,
    ss_spawn: Option<f32>,
    speed: f32,
    end_speed: f32,
) -> f32 {
    // ScoreSaber can record distance at the final NJS. Its spawn value
    // can be a beat offset, so only use seconds corroborated by distance.
    if let Some(half) = ss_spawn.filter(|_| speed != end_speed) {
        let expected = 2. * half * end_speed;
        if half > 0. && distance > 0. && (distance - expected).abs() <= distance * 1e-5 {
            return half;
        }
    }
    distance * 0.5 / speed
}

impl Movie {
    fn make(source: &'static str, meta: Value, frames: Vec<Frame>) -> Result<Self> {
        ensure!(
            !frames.is_empty() && frames.len() <= MAX_FRAMES,
            "missing or oversized replay"
        );
        let mods = verify::playback_mods(meta["mods"].as_str().unwrap_or(""))
            .context("Unsupported replay modifiers")?;
        let start = meta["start"].as_f64().unwrap_or(0.) as f32;
        let offset = meta["offset"].as_f64().unwrap_or(0.) as f32;
        ensure!(
            (0.0..=86400.).contains(&start) && offset.abs() <= 0.31,
            "Invalid replay start"
        );
        for f in &frames {
            ensure!(
                (-60.0..=86400.).contains(&f.t)
                    && (0.0..=86400.).contains(&f.dt)
                    && (0.0..=86400.).contains(&f.pause),
                "Invalid frame time"
            );
            for p in std::iter::once(f.head).chain(f.hands.into_iter().flatten()) {
                ensure!(
                    p.p.len() <= 10000. && p.q.iter().all(|x| x.abs() <= 1.01),
                    "Invalid pose"
                );
            }
        }
        let profile = if meta["profile"].is_object() {
            Profile::from_bytes(&serde_json::to_vec(&meta["profile"])?).ok()
        } else {
            None
        };
        Ok(Self {
            source,
            meta,
            frames,
            mods,
            start,
            offset,
            speed: 1.,
            fixed: false,
            profile,
            cursor: 0,
            heights: vec![],
            tracking: None,
            nonplaying: vec![],
            next_input: 0,
            cuts: vec![],
            walls: vec![],
            beats: vec![],
            scores: vec![],
        })
    }
    pub fn end(&self) -> f32 {
        self.frames.last().unwrap().t
    }
    pub fn load(path: &Path) -> Result<Self> {
        ensure!(
            fs::metadata(path)?.len() <= 128 * 1024 * 1024,
            "Replay larger than 128 MB"
        );
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        match ext.as_str() {
            "bsor" => Self::bl(&fs::read(path)?),
            "dat" | "ssreplay" | "replay" => Self::ss(&crate::hub::ss("read", path)?),
            "pcut" => Self::local(&fs::read(path)?),
            _ => bail!("Choose a .pcut, .dat or .bsor replay"),
        }
    }
    pub fn local(mut bytes: &[u8]) -> Result<Self> {
        let extended = bytes.starts_with(WITH_HEIGHT);
        let meta = header(&mut bytes)?;
        let mut inputs = vec![];
        if extended {
            let mut raw = [0; 4];
            bytes.read_exact(&mut raw)?;
            let n = u32::from_le_bytes(raw) as usize;
            ensure!(
                meta["autoHeight"] == true && n <= MAX_FRAMES && n * 16 <= bytes.len(),
                "Invalid detector stream"
            );
            let (data, rest) = bytes.split_at(n * 16);
            bytes = rest;
            let mut previous = 0;
            for row in data.chunks_exact(16) {
                let before = u32::from_le_bytes(row[..4].try_into()?) as usize;
                let [t, dt, eye_y] = std::array::from_fn(|i| {
                    f32::from_le_bytes(row[i * 4 + 4..i * 4 + 8].try_into().unwrap())
                });
                ensure!(
                    before >= previous
                        && before < bytes.len() / STRIDE
                        && (-60.0..=86400.).contains(&t)
                        && (0.0..=86400.).contains(&dt)
                        && (0.0..=100.).contains(&eye_y),
                    "Invalid detector input"
                );
                inputs.push(HeightInput {
                    before,
                    t,
                    dt,
                    eye_y,
                });
                previous = before;
            }
        }
        ensure!(
            bytes.len() % STRIDE == 0 && bytes.len() / STRIDE + inputs.len() <= MAX_FRAMES,
            "Invalid frame data"
        );
        let frames = bytes
            .chunks_exact(STRIDE)
            .map(|b| {
                let a: [f32; 25] = std::array::from_fn(|i| {
                    f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
                });
                Frame {
                    t: a[0],
                    dt: a[1],
                    measured: [None; 2],
                    pause: a[2],
                    head: pose(&a[4..], false),
                    hands: std::array::from_fn(|i| {
                        (a[3] as u8 & (1 << i) != 0).then(|| pose(&a[11 + i * 7..], false))
                    }),
                }
            })
            .collect();
        let mut movie = Self::make("Pulsecut", meta, frames)?;
        movie.nonplaying = inputs;
        Ok(movie)
    }
    pub fn bl(bytes: &[u8]) -> Result<Self> {
        let (events, m) = bsor::from_bytes(bytes)?;
        let mut meta = json!({"title":m.title,"hash":m.hash,"label":m.label,"score":events.score,"start":m.start,
            "mods":events.modifiers,"height":m.height,"jump":m.jump,"gameVersion":events.version,"leftHanded":m.left_handed});
        let precise = if let Some(extension) = m.pulsecut {
            for key in [
                "height",
                "offset",
                "end",
                "endSongTime",
                "mode",
                "half",
                "failed",
                "profile",
                "rules",
            ] {
                if let Some(value) = extension.get(key) {
                    meta[key] = value.clone();
                }
            }
            let dt: Vec<f32> = serde_json::from_value(extension["frameDt"].clone())?;
            let pauses: Vec<f32> = serde_json::from_value(extension["framePause"].clone())?;
            let hands: Vec<u8> = extension
                .get("frameHands")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()?
                .unwrap_or_else(|| vec![3; m.frames.len()]);
            ensure!(
                dt.len() == m.frames.len()
                    && pauses.len() == dt.len()
                    && hands.len() == dt.len()
                    && hands.iter().all(|v| *v <= 3),
                "Invalid Pulsecut precision stream"
            );
            Some((dt, pauses, hands))
        } else {
            None
        };
        let mut pauses = m.pauses.into_iter().peekable();
        let mut previous = m.start;
        let rate = verify::playback_mods(&events.modifiers)
            .context("Unsupported replay modifiers")?
            .rate();
        let frames = m
            .frames
            .into_iter()
            .enumerate()
            .map(|(i, frame)| {
                let t = frame.time;
                let mut pause = 0.;
                while pauses.peek().is_some_and(|x| x.0 < t) {
                    pause += pauses.next().unwrap().1
                }
                Frame {
                    t,
                    head: frame.head,
                    hands: if let Some((_, _, masks)) = &precise {
                        std::array::from_fn(|h| {
                            if masks[i] & (1 << h) != 0 {
                                frame.hands[h]
                            } else {
                                None
                            }
                        })
                    } else {
                        frame.hands
                    },
                    pause: precise.as_ref().map_or(pause, |(_, pauses, _)| pauses[i]),
                    dt: precise
                        .as_ref()
                        .map_or_else(|| frame.elapsed(&mut previous, rate), |(dts, _, _)| dts[i]),
                    measured: frame.measured,
                }
            })
            .collect();
        let mut movie = Self::make("BeatLeader", meta, frames)?;
        movie.heights = m.heights;
        movie.beats = verify::schedule(&events);
        movie.cuts = events.notes;
        movie.walls = events.walls.iter().map(|w| w.time).collect();
        Ok(movie)
    }
    pub fn ss(bytes: &[u8]) -> Result<Self> {
        let mut meta: Value = serde_json::from_slice(bytes)?;
        ensure!(meta.is_object(), "Bad ScoreSaber data");
        meta["leftHanded"] = (meta["left_handed"] == true).into();
        let pauses: Vec<(f32, f32)> =
            serde_json::from_value(meta["pauses"].take()).unwrap_or_default();
        let mut pauses = pauses.into_iter().peekable();
        let rows = meta["frames"].take();
        let rows = rows.as_array().context("Missing ScoreSaber frames")?;
        ensure!(rows.len() <= MAX_FRAMES, "Too many ScoreSaber frames");
        let mut frames = Vec::with_capacity(rows.len());
        for row in rows {
            let nums = row
                .as_array()
                .filter(|n| n.len() == 22)
                .context("Wrong ScoreSaber frame size")?;
            let mut a = [0.; 22];
            for (t, n) in a.iter_mut().zip(nums) {
                *t = n.as_f64().context("Invalid coordinate")? as f32;
            }
            let mut pause = 0.;
            while pauses.peek().is_some_and(|p| p.0 < a[0]) {
                pause += pauses.next().unwrap().1;
            }
            frames.push(Frame {
                t: a[0],
                pause,
                head: pose(&a[1..], true),
                hands: [Some(pose(&a[8..], true)), Some(pose(&a[15..], true))],
                ..Frame::default()
            });
        }
        let heights = meta["heights"].take();
        let scores = meta["scores"].take();
        let schedule = meta["schedule"].take();
        let cuts = meta["cuts"].take();
        let walls = meta["walls"].take();
        let mut movie = Self::make("ScoreSaber", meta, frames)?;
        if !schedule.is_null() {
            let items: Vec<(f32, i32, i32, i32, i32)> = serde_json::from_value(schedule)?;
            movie.beats = items
                .into_iter()
                .map(|(beat_time, x, y, color, gameplay)| verify::Beat {
                    beat_time,
                    grid: [x, y],
                    hand: color as usize,
                    link: gameplay == 3,
                    bomb: gameplay == 1 || !matches!(color, 0 | 1),
                })
                .collect();
        }
        movie.heights = serde_json::from_value(heights).unwrap_or_default();
        movie.heights.sort_by(|a, b| a.0.total_cmp(&b.0));
        movie.scores = serde_json::from_value(scores).unwrap_or_default();
        movie.walls = serde_json::from_value(walls).unwrap_or_default();
        if !cuts.is_null() {
            type Cut = (f32, i32, i32, f32, f32, f32, f32, i32);
            for (time, _, event, distance, before, after, beat_time, _) in
                serde_json::from_value::<Vec<Cut>>(cuts)?
            {
                ensure!((1..=4).contains(&event), "Invalid replay judgment");
                movie.cuts.push(bsor::Note {
                    time,
                    event: event - 1,
                    distance,
                    before,
                    after,
                    beat_time,
                    ..Default::default()
                });
            }
        }
        movie.scores.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(movie)
    }

    fn jump_seconds(&self, speed: f32, end_speed: f32) -> Option<f32> {
        if let Some(half) = self.meta["half"].as_f64() {
            return Some(half as f32);
        }
        let distance = self.meta["jump"].as_f64()? as f32;
        let spawn = (self.source == "ScoreSaber")
            .then(|| self.meta["spawnValue"].as_f64().map(|v| v as f32))
            .flatten();
        Some(recorded_jump_seconds(distance, spawn, speed, end_speed))
    }

    pub fn locate(
        &self,
        songs: &[Song],
        selected: Option<(usize, usize)>,
    ) -> Result<(usize, usize)> {
        locate_chart(songs, &self.meta, selected, &self.beats)
    }
    pub fn load_chart(&self, song: &Song, diff: usize) -> Result<Chart> {
        let version = self.meta["rules"]
            .as_str()
            .or(self.meta["gameVersion"].as_str());
        let rules = crate::map::lanes::Rules::of(version.unwrap_or(""))
            .handed(self.meta["leftHanded"] == true);
        let c = crate::map::load_timed(song, diff, 1., rules)?;
        if !self.beats.is_empty() {
            let events = &self.beats;
            let indices =
                verify::align(&c, events).context("Replay does not match this chart version")?;
            if let Some((timed, _)) = verify::replay_timing(song, diff, rules, &c, events, &indices)
            {
                return Ok(timed);
            }
        }
        Ok(c)
    }
    // Interactive playback follows the recorder. Keep prepare/step independent
    // for offline motion verification, which must never read saved points.
    pub fn viewer(&mut self, c: &mut Chart) -> Result<Game> {
        let mut game = self.prepare(c)?.with_visuals();
        if !self.cuts.is_empty() {
            ensure!(
                self.cuts.len() == self.beats.len(),
                "Incomplete replay judgments"
            );
            let indices = verify::align(c, &self.beats).context("Mismatched replay notes")?;
            game.play_recording(indices, &self.cuts, &self.walls);
        }
        Ok(game)
    }
    pub fn view_step(&mut self, c: &mut Chart, g: &mut Game, t: f32) -> Frame {
        let frame = self.step(c, g, t);
        if self.source != "Pulsecut" {
            if !self.scores.is_empty() {
                g.score.raw = self.saved(t);
            }
            if self.cursor == self.frames.len() || (!self.cuts.is_empty() && g.recording_finished())
            {
                if let Some(total) = self.meta["score"].as_u64() {
                    g.score.raw = total;
                }
            }
        }
        frame
    }
    pub fn prepare(&mut self, c: &mut Chart) -> Result<Game> {
        let h = self.meta["height"]
            .as_f64()
            .filter(|x| (0.4..=3.5).contains(x))
            .unwrap_or(1.8) as f32;
        let half = self
            .jump_seconds(c.speed, c.speed_at(self.end()))
            .filter(|v| (0.1..=5.).contains(v));
        c.place_recorded(half, |t| {
            crate::map::spawn_height(&self.heights, t).unwrap_or(h)
        });
        self.tracking =
            (self.meta["autoHeight"] == true).then(|| crate::map::HeightTracker::new(c, h));
        self.cursor = 0;
        self.next_input = 0;
        Ok(Game::new(c, self.mods, self.start))
    }
    pub fn step(&mut self, c: &mut Chart, g: &mut Game, t: f32) -> Frame {
        while let Some(&f) = self.frames.get(self.cursor).filter(|f| f.t <= t) {
            if f.pause > 0. {
                g.resume(f.pause)
            }
            if self.source == "Pulsecut" {
                if let Some(tr) = &mut self.tracking {
                    while let Some(s) = self
                        .nonplaying
                        .get(self.next_input)
                        .filter(|s| s.before == self.cursor)
                    {
                        tr.update(c, s.t, s.dt, s.eye_y, !self.mods.no_walls);
                        self.next_input += 1;
                    }
                    if f.head.p.1 > 0. {
                        tr.update(c, f.t, f.dt, f.head.p.1, !self.mods.no_walls)
                    }
                }
                g.tick_frame(c, f.t, f.hands, f.head.p, f.dt);
            } else if self.source == "BeatLeader" {
                g.evaluate_frame(c, f.t, f.hands, f.head.p, f.dt, f.measured);
            } else {
                g.tick(c, f.t, f.hands, f.head.p);
            }
            self.cursor += 1;
        }
        self.frames[self.cursor.saturating_sub(1)]
    }
    pub fn saved(&self, t: f32) -> u64 {
        let i = self.scores.partition_point(|x| x.0 <= t);
        if i > 0 {
            self.scores[i - 1].1
        } else if self.scores.is_empty() {
            self.meta["score"].as_u64().unwrap_or(0)
        } else {
            0
        }
    }
    pub fn label(&self, t: f32) -> String {
        format!(
            "{} replay     {}×     {} score {}     {}:{:02}",
            self.source,
            self.speed,
            if self.scores.is_empty() {
                "Final"
            } else {
                "Recorded"
            },
            crate::scene::hud::grouped(self.saved(t)),
            t as u32 / 60,
            t as u32 % 60
        )
    }
}

// Read the saved total only after replaying every input frame. This exercises
// the viewer itself, including its chart lookup, pause and placement logic.
fn compare_file(file: &Path, songs: &[Song]) -> Result<(String, u64, u64)> {
    let mut m = Movie::load(file)?;
    let (i, j) = m.locate(songs, None)?;
    let mut c = m.load_chart(&songs[i], j)?;
    let mut game = m.prepare(&mut c)?;
    m.step(&mut c, &mut game, f32::INFINITY);
    ensure!(
        m.cursor == m.frames.len(),
        "replay ended before all poses were read"
    );
    let saved = m.meta["score"]
        .as_u64()
        .context("missing saved base score")?;
    let name = format!(
        "{} / {} / {}",
        m.source, songs[i].title, songs[i].diffs[j].label
    );
    Ok((name, game.score.raw, saved))
}
pub fn verify_files(path: &Path, root: &Path) -> Result<()> {
    let mut files = if path.is_dir() {
        fs::read_dir(path)?
            .map(|p| p.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?
    } else {
        vec![path.to_owned()]
    };
    files.retain(|p| {
        p.is_file()
            && p.extension().is_some_and(|x| {
                ["pcut", "dat", "bsor", "ssreplay", "replay"]
                    .iter()
                    .any(|ext| x.eq_ignore_ascii_case(ext))
            })
    });
    ensure!(!files.is_empty(), "No compatible replay files found");
    files.sort();
    let songs = crate::library::index(root)?;
    let (mut tested, mut exact) = (0, 0);
    let mut skipped = std::collections::BTreeMap::new();
    for f in &files {
        match compare_file(f, &songs) {
            Ok((name, raw, saved)) => {
                tested += 1;
                exact += usize::from(raw == saved);
                if files.len() == 1 || raw != saved {
                    println!("{name} | playback {raw}, recorded {saved}");
                }
            }
            Err(e) => {
                let error = e.to_string();
                let reason = error.split(" for ").next().unwrap_or(&error);
                *skipped.entry(reason.to_owned()).or_insert(0usize) += 1;
                if files.len() == 1 {
                    eprintln!("{e:#}")
                }
            }
        }
    }
    for (why, count) in skipped {
        println!("Skipped {count} for {why}")
    }
    if files.iter().any(|p| {
        p.extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("bsor"))
    }) {
        println!("BeatLeader playback uses recorded blade speeds where available. Use --verify-motion for independent comparisons.");
    }
    println!(
        "Replay playback: {exact}/{tested} exact base scores, {} skipped.",
        files.len() - tested
    );
    ensure!(
        exact == files.len(),
        "Replay comparison incomplete or different"
    );
    Ok(())
}

pub fn list() -> Result<(Vec<Value>, String)> {
    let mut out = Vec::new();
    let mut errors = 0;
    let home = install().join("UserData");
    let ss = home.join(r"ScoreSaber\Replays");
    let mut status = String::new();
    if ss.is_dir() {
        match crate::hub::ss("list", &ss)
            .and_then(|b| Ok(serde_json::from_slice::<Vec<Value>>(&b)?))
        {
            Ok(items) => {
                for mut v in items {
                    v["source"] = "ScoreSaber".into();
                    out.push(v)
                }
            }
            Err(e) => status = format!("ScoreSaber import failed. {e}"),
        }
    }
    for (dir, ext, src) in [
        (PathBuf::from(STORE), "pcut", "Pulsecut"),
        (home.join(r"BeatLeader\Replays"), "bsor", "BeatLeader"),
    ] {
        if !dir.exists() {
            continue;
        }
        for p in fs::read_dir(dir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)))
        {
            let meta = if ext == "bsor" {
                bsor::summary(&p).map(|(r,m)|json!({"title":m.title,"label":m.label,"score":r.score,"hash":m.hash,"mods":r.modifiers,"failed":r.fail_time>0.,"start":m.start}))
            } else {
                local_header(&p).map(|mut meta| {
                    if !meta.is_object() {
                        return meta;
                    }
                    if let Some(mut r) = review(&p)
                        .filter(|r| r["base"] == meta["score"] && r["label"] == meta["label"])
                    {
                        meta["end"] = r["end"].take();
                        meta["score"] = r["adjusted"].take();
                    }
                    meta["hsv"] = meta["profile"].is_object().into();
                    if let Some(obj) = meta.as_object_mut() {
                        obj.remove("profile");
                    }
                    meta
                })
            };
            if let Ok(mut v @ Value::Object(_)) = meta {
                v["source"] = src.into();
                v["file"] = json!(p);
                out.push(v);
            } else {
                errors += 1
            }
        }
    }
    if errors > 0 {
        status += &format!(" Skipped {errors} unreadable files.")
    }
    for row in &mut out {
        row["stamp"] = json!(row["file"]
            .as_str()
            .and_then(|p| fs::metadata(p)
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok())
            .map(|d| d.as_secs())
            .unwrap_or(0));
    }
    out.sort_by_key(|v| std::cmp::Reverse(v["stamp"].as_u64()));
    Ok((out, status))
}

// SongCore maps ID to an installed folder name. No path supplied by a
// recording or cache is ever opened as a chart.
pub fn locate(
    songs: &[Song],
    meta: &Value,
    selected: Option<(usize, usize)>,
) -> Result<(usize, usize)> {
    locate_chart(songs, meta, selected, &[])
}
fn locate_chart(
    songs: &[Song],
    meta: &Value,
    selected: Option<(usize, usize)>,
    beats: &[verify::Beat],
) -> Result<(usize, usize)> {
    let title = meta["title"].as_str().context("Replay missing title")?;
    let label = meta["label"]
        .as_str()
        .context("Replay missing difficulty")?;
    let hash = meta["hash"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches("custom_level_");
    let mut dirs = vec![];
    if let Some(s) = meta["folder"].as_str() {
        dirs.push(s.to_owned());
    }
    if hash.len() == 40 {
        let path = install().join(r"UserData\SongCore\SongHashData.dat");
        if let Some(Value::Object(data)) = fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
        {
            for (p, v) in data {
                if v["songHash"]
                    .as_str()
                    .is_some_and(|x| x.eq_ignore_ascii_case(hash))
                {
                    if let Some(name) = Path::new(&p).file_name() {
                        dirs.push(name.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    // Built-in songs are stored under their level ID.
    dirs.push(hash.to_owned());
    let mut candidates = vec![];
    let check_hash = hash.len() == 40 && hash.bytes().all(|v| v.is_ascii_hexdigit());
    for (i, s) in songs.iter().enumerate() {
        let known = s
            .audio
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| dirs.iter().any(|v| name.eq_ignore_ascii_case(v)));
        let selected_song = selected.is_some_and(|p| p.0 == i);
        if !known
            && !(selected_song && check_hash)
            && !s.title.trim().eq_ignore_ascii_case(title.trim())
        {
            continue;
        }
        for (j, d) in s.diffs.iter().enumerate() {
            if d.label.eq_ignore_ascii_case(label) {
                candidates.push((known, (i, j)))
            }
        }
    }
    if check_hash {
        candidates.sort_by_key(|c| (!c.0, Some(c.1) != selected));
        for (_, pair) in &candidates {
            if let Some(folder) = songs[pair.0].diffs[pair.1].file.parent() {
                if crate::hub::chart_hash(folder).is_ok_and(|v| v.eq_ignore_ascii_case(hash)) {
                    return Ok(*pair);
                }
            }
        }
        bail!("Matching chart version missing for {title} ({label})")
    }
    if candidates.iter().any(|x| x.0) {
        candidates.retain(|x| x.0)
    }
    if !beats.is_empty() && candidates.len() > 1 {
        // A converted built-in level can share its name with unrelated
        // custom maps. Require the complete beat sequence before selecting.
        candidates.retain(|&(_, (i, j))| {
            crate::map::load(&songs[i], j)
                .ok()
                .is_some_and(|c| verify::align(&c, beats).is_some())
        });
        ensure!(
            !candidates.is_empty(),
            "Replay does not match this chart version"
        );
    }
    if let Some(pair) = selected.filter(|p| candidates.iter().any(|x| x.1 == *p)) {
        return Ok(pair);
    }
    ensure!(
        !candidates.is_empty(),
        "No local chart for {title} ({label})"
    );
    ensure!(
        candidates.len() == 1,
        "Multiple chart versions. Select the matching map first."
    );
    Ok(candidates[0].1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_run_preserves_late_controller_bindings_pauses_and_wall_exits() {
        let chart = crate::game::tests::chart_from_json(
            r#"{"obstacles":[{"b":1,"d":2,"x":1,"y":0,"w":2,"h":5}]}"#,
        );
        let mut game = Game::new(&chart, Mods::default(), 0.);
        game.record_replay();
        let mut cap = Capture {
            meta: json!({"start":0., "mods":""}),
            frames: vec![],
            pause: 0.,
            pause_events: vec![],
            nonplaying: vec![],
        };
        let mut device = crate::xr::Device {
            runtime: "SteamVR".into(),
            headset: "Index".into(),
            controllers: ["Left A".into(), String::new()],
            steam_hmd: Some(["Valve".into(), "Index".into()]),
        };
        cap.set_device(&device);
        assert!(cap.meta.get("controllerRight").is_none());
        cap.frames.resize(10, Frame::default());
        let grip = Pose {
            p: V(0., 1., 0.),
            q: [0., 1., 0., 0.],
        };
        let aim = Pose {
            p: V(0.25, 1., 0.),
            ..grip
        };
        cap.sample_offsets([Some(aim); 2], [Some(grip); 2]);
        assert_eq!(
            cap.meta["aimOffsets"][1],
            json!([-0.25, 0., 0., 0., 0., 0., 1.])
        );
        device.controllers = ["Left B".into(), "Right C".into()];
        cap.set_device(&device);
        device.controllers = Default::default();
        cap.set_device(&device);
        cap.record_pause(
            0.5,
            Duration::from_millis(1250),
            UNIX_EPOCH + Duration::from_secs(80),
        );
        for (time, x) in [(0.56, 0.), (0.57, 0.), (0.58, 0.), (0.59, 1.), (0.60, 0.)] {
            game.tick(&chart, time, [None; 2], V(x, 1.6, 0.));
        }
        let r = cap.local_run(&game, &chart, Outcome::Quit, 0.61).unwrap();
        assert_eq!(r.meta["xrRuntime"], "SteamVR");
        assert_eq!(r.meta["hmd"], "Index");
        assert_eq!(r.meta["controllerLeft"], "Left B");
        assert_eq!(r.meta["controllerRight"], "Right C");
        assert_eq!(r.meta["controller"], "Right C");
        assert_eq!(r.meta["headNode"], "Head Tracking - OpenXR");
        assert_eq!(r.meta["steamHmd"][1], "Index");
        assert_eq!(r.meta["pauseEvents"][0][1], 1250);
        assert_eq!(r.meta["pauseEvents"][0][2], 80000);
        let walls = r.meta["wallEvents"].as_array().unwrap();
        assert_eq!(walls.len(), 2);
        assert_eq!(walls[0][1], json!(0.59f32));
        assert_eq!(walls[1][1], json!(0.61f32));
        assert_eq!(
            walls[0].as_array().unwrap()[3..],
            [
                json!(0.5),
                json!(1.0),
                json!(1),
                json!(0),
                json!(2),
                json!(5)
            ]
        );
    }

    #[test]
    fn no_fail_applies_only_when_energy_runs_out() {
        let chart = Chart::default();
        let mods = Mods {
            life: 1,
            speed: 1,
            vision: 1,
            ..Default::default()
        };
        let mut game = Game::new(&chart, mods, 0.);
        game.record_replay();
        let cap = Capture {
            meta: json!({"mods":mods_string(mods),"start":0.}),
            frames: vec![],
            pause: 0.,
            pause_events: vec![],
            nonplaying: vec![],
        };
        for depleted in [false, true] {
            game.score.raw = 100000;
            game.score.depleted = depleted;
            game.score.energy = if depleted { 0. } else { 0.3 };
            let run = cap.local_run(&game, &chart, Outcome::Clear, 100.).unwrap();
            assert_eq!(run.meta["selectedMods"], "DA,FS,NF");
            assert_eq!(
                run.meta["mods"],
                if depleted { "DA,FS,NF" } else { "DA,FS" }
            );
            assert_eq!(run.meta["modifiedScore"], game.score.adjusted(mods));
        }
        assert_eq!(cap.meta["mods"], "DA,FS,NF");
    }
    #[test]
    fn offline_replay_export_check() -> Result<()> {
        // Optional compatibility fixture. Re-run saved poses through the live
        // journal and encoder entirely offline.
        let Some(file) = std::env::var_os("PULSECUT_EXPORT_TEST_RECORDING") else {
            return Ok(());
        };
        let dir = std::env::var_os("PULSECUT_EXPORT_TEST_MAP").unwrap();
        let song = crate::map::song(Path::new(&dir))?;
        let mut m = Movie::load(Path::new(&file))?;
        let (_, diff) = m.locate(std::slice::from_ref(&song), None)?;
        let mut chart = m.load_chart(&song, diff)?;
        let mut game = m.prepare(&mut chart)?;
        game.record_replay();
        let height = m.meta["height"].as_f64().unwrap() as f32;
        for i in 0..m.frames.len() {
            let t = m.frames[i].t;
            m.step(&mut chart, &mut game, t);
            game.journal.as_mut().unwrap().height(
                t,
                m.tracking.as_ref().map_or(height, |tr| tr.current_height()),
            );
        }
        assert_eq!(game.score.raw, m.saved(m.end()));
        let end = m.end();
        let mut cap = Capture {
            meta: m.meta,
            frames: m.frames,
            pause: 0.,
            pause_events: vec![],
            nonplaying: m.nonplaying,
        };
        cap.set_device(&crate::xr::Device {
            runtime: "Oculus".into(),
            headset: "Oculus Quest2".into(),
            controllers: [
                "Oculus Touch Controller OpenXR".into(),
                "Oculus Touch Controller OpenXR".into(),
            ],
            ..Default::default()
        });
        // Exercise the standard saber offsets in the external viewer check
        // even with recordings from before calibration was saved.
        if !cap.meta["aimOffsets"].is_array() && !cap.meta["controllerOffsets"].is_array() {
            cap.meta["controllerOffsets"] =
                json!([[0.125, 0., -0.25, 0., 90., 0.], [0., 0.5, 0., 0., 0., 0.]]);
        }
        let r = cap.local_run(&game, &chart, Outcome::Clear, end).unwrap();
        let notes = r.notes.len();
        let mods = r.meta["mods"].clone();
        let heights = r.heights.clone();
        let bytes = r.bsor()?;
        let mut bl = Movie::bl(&bytes)?;
        assert!(!heights.is_empty());
        assert_eq!(bl.heights, heights);
        assert_eq!(bl.saved(end), game.score.raw);
        assert_eq!(bl.frames.len(), cap.frames.len());
        let mut replay_chart = bl.load_chart(&song, diff)?;
        let mut played = bl.prepare(&mut replay_chart)?;
        bl.step(&mut replay_chart, &mut played, f32::INFINITY);
        assert_eq!(played.score.raw, game.score.raw);
        eprintln!(
            "Offline round trip. {} frames, {} notes, {} points, mods {}",
            bl.frames.len(),
            notes,
            game.score.raw,
            mods
        );
        fs::write("target/offline-viewer-check.bsor", bytes)?;
        Ok(())
    }
    #[test]
    fn detector_only_frames_survive_rewind_without_scoring() {
        let mut cap = Capture {
            meta: json!({"start":0.,"mods":"","autoHeight":true,"height":1.7}),
            frames: vec![],
            pause: 0.,
            pause_events: vec![],
            nonplaying: vec![],
        };
        let head = Pose {
            p: V(0., 1.6, 0.),
            ..Pose::default()
        };
        cap.height_input(0., 0.01, 0.);
        cap.push(0., 0.01, head, [None; 2]);
        cap.height_input(0., 0.1, 1.2);
        cap.record_pause(0., Duration::from_millis(100), SystemTime::now());
        cap.push(0.01, 0.01, head, [None; 2]);
        // Recording names are timestamps, so parallel tests need separate folders.
        let dir = std::env::temp_dir().join(format!("pulsecut-detector-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = cap.save(&dir, 0, false).unwrap();
        let data = fs::read(&file).unwrap();
        fs::remove_file(file).unwrap();
        fs::remove_dir(&dir).unwrap();
        assert!(data.starts_with(WITH_HEIGHT));
        let mut m = Movie::local(&data).unwrap();
        assert_eq!(m.frames.len(), 2);
        let mut chart = Chart::default();
        let mut live = crate::map::HeightTracker::new(&chart, 1.7);
        for (song, dt, eye) in [
            (0., 0.01, 0.),
            (0., 0.01, 1.6),
            (0., 0.1, 1.2),
            (0.01, 0.01, 1.6),
        ] {
            live.update(&mut chart, song, dt, eye, true);
        }
        for _ in 0..2 {
            let mut g = m.prepare(&mut chart).unwrap();
            m.step(&mut chart, &mut g, 1.);
            let tr = m.tracking.as_ref().unwrap();
            assert_eq!(tr.current_height(), live.current_height());
            assert_eq!(tr.momentum(), live.momentum());
            assert_eq!(g.score.raw, 0);
        }
        assert!(Movie::local(&data[..data.len() - STRIDE]).is_err());
    }
    #[test]
    fn local_round_trip_preserves_absent_hand_pause_and_time() {
        let mut cap = Capture {
            meta: json!({"start":0.,"mods":"FS,SA"}),
            frames: vec![],
            pause: 0.,
            pause_events: vec![],
            nonplaying: vec![],
        };
        cap.record_pause(0., Duration::from_secs(4), SystemTime::now());
        cap.push(0.2, 0.01, Pose::default(), [None, Some(Pose::default())]);
        let temp = std::env::temp_dir();
        let file = cap.save(&temp, 101, false).unwrap();
        let b = fs::read(&file).unwrap();
        fs::remove_file(file).unwrap();
        let m = Movie::local(&b).unwrap();
        assert_eq!(m.saved(0.), 101);
        assert!(m.frames[0].hands[0].is_none());
        assert_eq!(m.frames[0].pause, 4.);
        assert_eq!(m.frames[0].dt, 0.01);
        assert!(m.mods.strict);
        assert_eq!(m.mods.rate(), 1.2);
        assert!(Movie::local(&b[..b.len() - 1]).is_err());
    }
    #[test]
    fn score_saber_jump_distance_at_export_can_use_a_different_speed() {
        let mut movie = Movie::make(
            "ScoreSaber",
            json!({"jump":42.0,"spawnValue":0.75}),
            vec![Frame::default()],
        )
        .unwrap();
        assert_eq!(movie.jump_seconds(14., 28.), Some(0.75));
        // This field can also be a beat offset. Keep the normal distance
        // calculation when there is no evidence that it is a duration.
        movie.meta["spawnValue"] = json!(0.25);
        assert_eq!(movie.jump_seconds(14., 28.), Some(1.5));
        movie.meta["spawnValue"] = json!(0.75);
        movie.source = "BeatLeader";
        assert_eq!(movie.jump_seconds(14., 28.), Some(1.5));
    }
    #[test]
    fn playback_uses_recorded_cut_even_without_controllers() {
        for source in ["ScoreSaber", "BeatLeader"] {
            let mut c = crate::game::tests::chart_from_json(
                r#"{"_notes":[{"_time":1,"_lineIndex":1,"_lineLayer":1,"_type":0,"_cutDirection":0}],"_obstacles":[]}"#,
            );
            let t = c.notes[0].t;
            let mut m = Movie::make(
                source,
                json!({"score":112}),
                vec![
                    Frame {
                        t,
                        ..Default::default()
                    },
                    Frame {
                        t: t + 1.,
                        ..Default::default()
                    },
                ],
            )
            .unwrap();
            m.cuts.push(bsor::Note {
                time: t,
                beat_time: t,
                kind: 1,
                grid: [1, 1],
                before: 1.,
                after: 1.,
                ..Default::default()
            });
            m.beats = verify::schedule(&bsor::Replay {
                notes: m.cuts.clone(),
                ..Default::default()
            });
            for _ in 0..2 {
                let mut g = m.viewer(&mut c).unwrap();
                m.view_step(&mut c, &mut g, t);
                assert_eq!(g.score.combo, 1);
                assert_eq!(g.feedback[0].total, 115);
                assert_eq!(g.score.raw, 112);
            }
        }
    }
    #[test]
    fn score_saber_pose_is_converted_and_bad_frames_fail() {
        let a = json!({"frames":[[0.1,1,2,3,0,0,0,1,1,2,3,0,0,0,1,1,2,3,0,0,0,1]],"scores":[[0.1,115]]});
        let movie = Movie::ss(&serde_json::to_vec(&a).unwrap()).unwrap();
        assert_eq!(movie.frames[0].head.p, V(1., 2., -3.));
        assert_eq!(movie.saved(0.2), 115);
        assert!(Movie::ss(br#"{"frames":[[4]]}"#).is_err());
    }
}
