//! Decodes songs and previews to 48 kHz stereo PCM without external tools.
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use symphonia::core::{
    audio::{Channels, SampleBuffer},
    codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL},
    errors::Error,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    probe::Hint,
};

const RATE: u64 = super::RATE as u64;
/// Decoded before the requested preview start, so the codec has settled.
const RUN_UP: f64 = 0.25;

/// A windowed sinc filter with one set of weights for each output phase.
struct Resampler {
    up: u64,
    down: u64,
    half: i64,
    taps: usize,
    weights: Vec<f32>,
    input: [Vec<f32>; 2],
    /// Song frame stored at the start of the input buffers.
    first: i64,
    written: u64,
    received: u64,
}
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term) = (1., 1.);
    for k in 1..40 {
        term *= (x / (2. * k as f64)).powi(2);
        sum += term;
    }
    sum
}
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0f32; 8];
    for (a, b) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for i in 0..8 {
            lanes[i] += a[i] * b[i];
        }
    }
    lanes.iter().sum()
}
impl Resampler {
    fn new(rate: u32) -> Result<Self> {
        ensure!((8_000..=384_000).contains(&rate), "Unsupported sample rate");
        let (mut a, mut b) = (RATE, rate as u64);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let (up, down) = (RATE / a, rate as u64 / a);
        let ratio = (up as f64 / down as f64).min(1.);
        let taps = ((32. / ratio / 8.).ceil() * 8.) as usize;
        let half = taps as i64 / 2;
        let cutoff = ratio * 0.97;
        let mut weights = Vec::new();
        if up != down {
            weights.reserve(taps * up as usize);
            for phase in 0..up {
                let start = weights.len();
                for i in 0..taps as i64 {
                    let x = (i + 1 - half) as f64 - phase as f64 / up as f64;
                    let angle = std::f64::consts::PI * cutoff * x;
                    let sinc = if angle == 0. { 1. } else { angle.sin() / angle };
                    let edge = (1. - (x / half as f64).powi(2)).max(0.);
                    weights.push((sinc * bessel(9. * edge.sqrt())) as f32);
                }
                let sum: f32 = weights[start..].iter().sum();
                weights[start..].iter_mut().for_each(|w| *w /= sum);
            }
        }
        // Silence before the song centers the filter on its first frame.
        let lead = vec![0.; half as usize];
        Ok(Self {
            up,
            down,
            half,
            taps,
            weights,
            input: [lead.clone(), lead],
            first: -half,
            written: 0,
            received: 0,
        })
    }
    fn push(&mut self, frames: &[[f32; 2]], out: &mut Vec<u8>) {
        self.received += frames.len() as u64;
        if self.up == self.down {
            frames.iter().for_each(|&f| write(f, out));
            return;
        }
        for (side, input) in self.input.iter_mut().enumerate() {
            input.extend(frames.iter().map(|f| f[side]));
        }
        self.drain(out);
    }
    fn drain(&mut self, out: &mut Vec<u8>) {
        loop {
            let at = self.written * self.down;
            let begin = ((at / self.up) as i64 + 1 - self.half - self.first) as usize;
            if begin + self.taps > self.input[0].len() {
                break;
            }
            let phase = (at % self.up) as usize * self.taps;
            let weights = &self.weights[phase..phase + self.taps];
            let side = |i: usize| dot(&self.input[i][begin..begin + self.taps], weights);
            write([side(0), side(1)], out);
            self.written += 1;
        }
        let at = (self.written * self.down / self.up) as i64 + 1 - self.half;
        let used = ((at - self.first).max(0) as usize).min(self.input[0].len());
        for input in &mut self.input {
            input.drain(..used);
        }
        self.first += used as i64;
    }
    fn finish(mut self, out: &mut Vec<u8>) {
        if self.up == self.down {
            return;
        }
        let total = (self.received * self.up).div_ceil(self.down);
        let left = total.saturating_sub(self.written) as usize * 4;
        let mut tail = Vec::new();
        for input in &mut self.input {
            input.resize(input.len() + self.taps, 0.);
        }
        self.drain(&mut tail);
        out.extend_from_slice(&tail[..left.min(tail.len())]);
    }
}
fn write(frame: [f32; 2], out: &mut Vec<u8>) {
    for sample in frame {
        // The cast keeps values outside the range at its ends.
        out.extend(((sample * 32768.).round_ties_even() as i16).to_le_bytes());
    }
}

/// How much of each source channel goes to the left and right.
fn gains(channels: Channels) -> Vec<[f32; 2]> {
    const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
    if channels.count() == 1 {
        return vec![[SIDE; 2]];
    }
    let left = Channels::REAR_LEFT | Channels::SIDE_LEFT | Channels::FRONT_LEFT_CENTRE;
    let right = Channels::REAR_RIGHT | Channels::SIDE_RIGHT | Channels::FRONT_RIGHT_CENTRE;
    let mut gains: Vec<[f32; 2]> = channels
        .iter()
        .map(|c| match c {
            Channels::FRONT_LEFT => [1., 0.],
            Channels::FRONT_RIGHT => [0., 1.],
            Channels::FRONT_CENTRE | Channels::REAR_CENTRE => [SIDE; 2],
            c if left.contains(c) => [SIDE, 0.],
            c if right.contains(c) => [0., SIDE],
            _ => [0.; 2],
        })
        .collect();
    let sum = |i: usize| gains.iter().map(|g| g[i]).sum::<f32>();
    let loudest = sum(0).max(sum(1)).max(1.);
    gains.iter_mut().flatten().for_each(|g| *g /= loudest);
    gains
}

struct Reader {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track: u32,
    rate: u32,
}
fn decoder(format: &dyn FormatReader) -> Result<(Box<dyn Decoder>, u32, u32)> {
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
        .context("No audio found")?;
    let decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .context("Unsupported audio format")?;
    let rate = track.codec_params.sample_rate.unwrap();
    Ok((decoder, track.id, rate))
}
fn open(source: Box<dyn MediaSource>, extension: Option<&str>) -> Result<Reader> {
    let mut hint = Hint::new();
    if let Some(extension) = extension {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(source, Default::default());
    let options = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    let format = symphonia::default::get_probe()
        .format(&hint, stream, &options, &Default::default())
        .context("Unsupported audio file")?
        .format;
    let (decoder, track, rate) = decoder(format.as_ref())?;
    Ok(Reader {
        format,
        decoder,
        track,
        rate,
    })
}
pub(super) fn file(path: &Path) -> Result<Box<dyn MediaSource>> {
    Ok(Box::new(std::fs::File::open(path)?))
}

/// Decodes everything, or only a start and length in seconds.
pub(super) fn pcm(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
    clip: Option<(f64, f64)>,
    mut cancel: Option<&mut dyn FnMut() -> bool>,
) -> Result<Vec<u8>> {
    let mut reader = open(source, extension)?;
    let mut resampler = Resampler::new(reader.rate)?;
    let (mut skip, mut limit) = (0, usize::MAX);
    if let Some((start, length)) = clip {
        skip = (start * reader.rate as f64).round() as u64;
        limit = (length * RATE as f64).round() as usize * 4;
        let run_up = (RUN_UP * reader.rate as f64) as u64;
        if skip > run_up {
            let to = SeekTo::TimeStamp {
                ts: skip - run_up,
                track_id: reader.track,
            };
            // Decoding from the start still finds the clip if this fails.
            if reader.format.seek(SeekMode::Accurate, to).is_ok() {
                reader.decoder.reset();
            }
        }
    }
    let mut out = Vec::new();
    let mut frames = Vec::new();
    let mut samples = None;
    while out.len() < limit {
        if cancel.as_mut().is_some_and(|cancel| cancel()) {
            bail!("Selection changed");
        }
        let packet = match reader.format.next_packet() {
            Ok(packet) => packet,
            // Another stream follows in the same file.
            Err(Error::ResetRequired) => {
                let (decoder, track, rate) = decoder(reader.format.as_ref())?;
                ensure!(rate == reader.rate, "The sample rate changes in this song");
                (reader.decoder, reader.track) = (decoder, track);
                samples = None;
                continue;
            }
            // A damaged end keeps the part before it.
            Err(_) => break,
        };
        if packet.track_id() != reader.track {
            continue;
        }
        let Ok(audio) = reader.decoder.decode(&packet) else {
            continue;
        };
        let (count, spec) = (audio.frames(), *audio.spec());
        if count == 0 {
            continue;
        }
        let (buffer, gains) = samples.get_or_insert_with(|| {
            let buffer = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
            (buffer, gains(spec.channels))
        });
        buffer.copy_interleaved_ref(audio);
        let early = if clip.is_some() {
            skip.saturating_sub(packet.ts()).min(count as u64) as usize
        } else {
            0
        };
        frames.clear();
        for frame in buffer.samples().chunks_exact(gains.len()).skip(early) {
            let mut mixed = [0.; 2];
            for (sample, gain) in frame.iter().zip(gains.iter()) {
                mixed[0] += sample * gain[0];
                mixed[1] += sample * gain[1];
            }
            frames.push(mixed);
        }
        resampler.push(&frames, &mut out);
    }
    resampler.finish(&mut out);
    out.truncate(limit);
    Ok(out)
}
