//! Small, offline reader for BeatLeader's BSOR replay container.
//!
//! Identity and device fields are skipped. Playback and motion audits decode poses.

use crate::math::{Pose, V};
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};

const MAGIC: i32 = 0x442d_3d69;
const MAX_ITEMS: usize = 2_000_000;

#[derive(Debug, Clone, Default)]
pub struct Replay {
    /// Beat Saber game version from the replay info section.
    pub version: String,
    pub score: i32,
    pub modifiers: String,
    pub fail_time: f32,
    pub notes: Vec<Note>,
    pub walls: Vec<Wall>,
}

#[derive(Default)]
pub struct Motion {
    pub pulsecut: Option<serde_json::Value>,
    pub hash: String,
    pub title: String,
    pub label: String,
    pub jump: f32,
    pub height: f32,
    pub left_handed: bool,
    pub start: f32,
    pub frames: Vec<Frame>,
    pub heights: Vec<(f32, f32)>,
    /// Song time, elapsed seconds with the song clock stopped.
    pub pauses: Vec<(f32, f32)>,
}

#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub time: f32,
    pub fps: i32,
    pub head: Pose,
    pub hands: [Option<Pose>; 2],
    // Only the viewer and the explicitly assisted comparison use these.
    pub measured: [Option<f32>; 2],
}

impl Frame {
    /// BeatLeader stores round(timeScale / deltaTime). Keep the song clock
    /// for placement and use the frame interval for blade motion. Frozen
    /// frames during a pause must not create additional sweeps.
    pub fn elapsed(&self, previous: &mut f32, rate: f32) -> f32 {
        let elapsed = (self.time - *previous).max(0.) / rate;
        *previous = previous.max(self.time);
        if elapsed > 0. && self.fps > 0 {
            1. / self.fps as f32
        } else {
            elapsed
        }
    }
}

fn attach_speeds(frames: &mut [Frame], samples: &mut [(f32, usize, f32)]) {
    // Recorder order follows finalization, so a later cut can precede an
    // earlier one. Bind a sample only to its exact frame and physical hand.
    samples.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // A stack can have multiple entries at one instant. Ignore a hand if
    // the file gives contradictory measurements instead of picking one.
    let mut unique = Vec::new();
    for group in samples.chunk_by(|a, b| a.0 == b.0 && a.1 == b.1) {
        let first = group[0];
        if group.iter().all(|s| s.2 == first.2) {
            unique.push(first);
        }
    }
    for frame in frames {
        let first = unique.partition_point(|s| s.0 < frame.time);
        for &(_, hand, speed) in unique[first..].iter().take_while(|s| s.0 == frame.time) {
            frame.measured[hand] = Some(speed);
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    pub hand: usize,
    pub grid: [i32; 2],
    /// Note event time in seconds.
    pub time: f32,
    /// Scheduled beat time in seconds, independent of contact.
    pub beat_time: f32,
    /// Normalized BeatLeader scoring type, 1 through 6.
    pub kind: i32,
    /// BSOR event type: 0 good, 1 bad, 2 miss, 3 bomb.
    pub event: i32,
    pub before: f32,
    pub after: f32,
    pub distance: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wall {
    pub time: f32,
    pub energy: f32,
}

/// Reads a BSOR file without exposing personal metadata or replay pose data.
pub fn read(path: &Path) -> Result<Replay> {
    let bytes = without_poses(path).with_context(|| format!("reading BSOR {}", path.display()))?;
    parse(&bytes).with_context(|| format!("parsing BSOR {}", path.display()))
}

/// The file with an empty frame list. Poses are most of a replay, so they stay on the disk.
fn without_poses(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut bytes = Vec::new();
    (&mut file).take(65536).read_to_end(&mut bytes)?;
    if let Some((list, end)) = frame_list(&bytes) {
        // A file that ends inside the list is read as it is and reported by the parser.
        if end > bytes.len() && end as u64 <= size {
            bytes.truncate(list);
            bytes.extend([0; 4]);
            file.seek(SeekFrom::Start(end as u64))?;
        }
    }
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Start and end of the frame list when it directly follows the replay info.
fn frame_list(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut r = Reader::new(bytes);
    r.skip(5).ok()?;
    if r.u8().ok()? != 0 {
        return None;
    }
    read_info(&mut r, &mut Replay::default(), None).ok()?;
    if r.u8().ok()? != 1 {
        return None;
    }
    let list = r.offset;
    let count = r.count("frames").ok()?;
    Some((list, r.offset + count * 92))
}

fn parse(bytes: &[u8]) -> Result<Replay> {
    decode(bytes, None)
}

pub fn motion(path: &Path) -> Result<(Replay, Motion)> {
    from_bytes(&std::fs::read(path)?)
}

pub fn from_bytes(bytes: &[u8]) -> Result<(Replay, Motion)> {
    let mut data = Motion::default();
    let replay = decode(bytes, Some(&mut data))?;
    Ok((replay, data))
}

pub fn summary(path: &Path) -> Result<(Replay, Motion)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(65536)
        .read_to_end(&mut bytes)?;
    let mut r = Reader::new(&bytes);
    ensure!(
        r.i32()? == MAGIC && r.u8()? == 1 && r.u8()? == 0,
        "invalid BSOR header"
    );
    let (mut replay, mut data) = (Replay::default(), Motion::default());
    read_info(&mut r, &mut replay, Some(&mut data))?;
    Ok((replay, data))
}

fn decode(bytes: &[u8], mut motion: Option<&mut Motion>) -> Result<Replay> {
    let mut r = Reader::new(bytes);
    ensure!(r.i32()? == MAGIC, "invalid BeatLeader replay magic number");
    let format_version = r.u8()?;
    ensure!(
        format_version == 1,
        "unsupported BSOR format version {format_version}"
    );

    let mut replay = Replay::default();
    let mut speeds = Vec::new();
    let mut has_info = false;
    while !r.is_done() {
        match r.u8()? {
            0 => {
                ensure!(!has_info, "duplicate BSOR info");
                read_info(&mut r, &mut replay, motion.as_deref_mut())?;
                has_info = true;
            }
            1 => {
                if let Some(m) = motion.as_deref_mut() {
                    let count = r.count("frames")?;
                    ensure!(count <= r.remaining() / 92, "truncated replay frames");
                    m.frames.reserve(count);
                    for _ in 0..count {
                        let time = r.f32()?;
                        let fps = r.i32()?;
                        let head = r.pose()?;
                        let hands = [Some(r.pose()?), Some(r.pose()?)];
                        m.frames.push(Frame {
                            time,
                            fps,
                            head,
                            hands,
                            measured: [None; 2],
                        });
                    }
                } else {
                    skip_frames(&mut r)?
                }
            }
            2 => read_notes(
                &mut r,
                &mut replay.notes,
                motion.is_some().then_some(&mut speeds),
            )?,
            3 => read_walls(&mut r, &mut replay.walls)?,
            4 => {
                if let Some(m) = motion.as_deref_mut() {
                    for _ in 0..r.count("heights")? {
                        let height = r.f32()?;
                        m.heights.push((r.f32()?, height));
                    }
                    m.heights.sort_by(|a, b| a.0.total_cmp(&b.0));
                } else {
                    skip_fixed_records(&mut r, 8, "height")?
                }
            }
            5 => {
                if let Some(m) = motion.as_deref_mut() {
                    for _ in 0..r.count("pauses")? {
                        let duration = i64::from_le_bytes(r.take(8)?.try_into()?);
                        ensure!(duration >= 0, "negative BSOR pause duration");
                        m.pauses.push((r.f32()?, duration as f32));
                    }
                    m.pauses.sort_by(|a, b| a.0.total_cmp(&b.0));
                } else {
                    skip_fixed_records(&mut r, 12, "pause")?;
                }
            }
            6 => r.skip(56)?, // Two position/quaternion saber offsets.
            7 => {
                read_custom_data(&mut r, motion.as_deref_mut())?;
                // Section 7 ends the BSOR v1 payload. Some files have a
                // non-section trailer, which contains no scoring events.
                break;
            }
            section => bail!("unsupported BSOR section {section}"),
        }
    }
    ensure!(has_info, "missing BSOR info section");
    if let Some(m) = motion {
        attach_speeds(&mut m.frames, &mut speeds);
    }
    Ok(replay)
}

fn read_info(r: &mut Reader<'_>, replay: &mut Replay, motion: Option<&mut Motion>) -> Result<()> {
    r.skip_string()?; // BeatLeader plugin version.
    replay.version = r.string()?;
    r.skip_string()?; // Timestamp.

    // These strings can identify a player or their hardware. Consume without decoding
    // or retaining them, since none is part of the verifier API.
    r.skip_string()?; // Player ID.
    r.skip_string()?; // Player name.
    r.skip_string()?; // Platform.
    r.skip_string()?; // Tracking system.
    r.skip_string()?; // HMD.
    r.skip_string()?; // Controller.

    let hash = r.string()?;
    let title = r.string()?;
    r.skip_string()?; // Mapper.
    let difficulty = r.string()?;
    replay.score = r.i32()?;
    let mode = r.string()?;
    r.skip_string()?; // Environment.
    replay.modifiers = r.string()?;
    let jump = r.f32()?;
    let left_handed = r.u8()? != 0;
    let height = r.f32()?;
    let start = r.f32()?;
    if let Some(m) = motion {
        m.hash = hash;
        m.title = title;
        m.label = format!("{} {}", mode, difficulty.replace("Plus", "+"));
        m.jump = jump;
        m.left_handed = left_handed;
        m.height = height;
        m.start = start;
    }
    replay.fail_time = r.f32()?;
    let _speed = r.f32()?;
    Ok(())
}

fn skip_frames(r: &mut Reader<'_>) -> Result<()> {
    let count = r.count("frames")?;
    r.skip_records(count, 92)
}

fn read_notes(
    r: &mut Reader<'_>,
    notes: &mut Vec<Note>,
    mut speeds: Option<&mut Vec<(f32, usize, f32)>>,
) -> Result<()> {
    let count = r.count("notes")?;
    ensure!(count <= r.remaining() / 16, "truncated BSOR note list");
    notes.reserve(count);
    for _ in 0..count {
        let raw_id = r.i32()?;
        let time = r.f32()?;
        let beat_time = r.f32()?;
        let event = r.i32()?;
        ensure!(
            (0..=3).contains(&event),
            "unsupported BSOR note event {event}"
        );

        let (before, after, distance) = if event == 0 || event == 1 {
            // Cut info fields before distance occupy 56 bytes. Distance is followed
            // by cut angle, before rating, and after rating.
            r.skip(4)?;
            let speed = r.f32()?;
            r.skip(12)?;
            let saber = r.i32()?;
            if let Some(samples) = speeds.as_deref_mut() {
                if (0..=1).contains(&saber) && (0.0..=100.).contains(&speed) {
                    samples.push((time, saber as usize, speed));
                }
            }
            r.skip(32)?;
            let distance = r.f32()?;
            r.skip(4)?;
            let before = r.f32()?;
            let after = r.f32()?;
            (before, after, distance)
        } else {
            (0.0, 0.0, 0.0)
        };

        let unit = if raw_id < 100_000 { 100 } else { 100_000 };
        notes.push(Note {
            hand: (raw_id.rem_euclid(100) / 10) as usize,
            grid: [(raw_id / (10 * unit)) % 10, (raw_id / unit) % 10],
            time,
            beat_time,
            kind: normalized_kind(raw_id, event),
            event,
            before,
            after,
            distance,
        });
    }
    Ok(())
}

fn normalized_kind(raw_id: i32, event: i32) -> i32 {
    // Legacy IDs use four decimal digits per field. Newer IDs reserve seven digits
    // for scoring type and grid position. This width rule matches ChroViewer's parser.
    let id = i64::from(raw_id);
    let scoring_divisor = if raw_id < 100_000 {
        10_000_i64
    } else {
        10_000_000_i64
    };
    let raw_scoring_type = id.div_euclid(scoring_divisor);
    match raw_scoring_type {
        3 => 1,               // Standard tap.
        4 | 11 => 2,          // Slider/head scoring.
        5 => 3,               // Slider/tail scoring.
        6 => 4,               // Chain head.
        7 | 10 => 5,          // Link/chain element.
        8 | 9 | 12 => 6,      // Combined scoring.
        _ if event != 3 => 1, // ChroViewer treats unrecognized non-bomb IDs as taps.
        _ => 1,
    }
}

fn read_walls(r: &mut Reader<'_>, walls: &mut Vec<Wall>) -> Result<()> {
    let count = r.count("walls")?;
    ensure!(count <= r.remaining() / 16, "truncated BSOR wall list");
    walls.reserve(count);
    for _ in 0..count {
        r.skip(4)?; // Packed wall ID.
        let energy = r.f32()?;
        let time = r.f32()?;
        r.skip(4)?; // Spawn time is not part of the requested Wall API.
        walls.push(Wall { time, energy });
    }
    Ok(())
}

fn read_custom_data(r: &mut Reader<'_>, mut motion: Option<&mut Motion>) -> Result<()> {
    let count = r.count("custom data entries")?;
    ensure!(count <= r.remaining() / 8, "truncated BSOR custom data");
    for _ in 0..count {
        let key = r.string()?;
        let len = r.i32()?;
        ensure!(
            (0..=32 * 1024 * 1024).contains(&len),
            "oversized BSOR custom data"
        );
        let bytes = r.take(len as usize)?;
        if key == "pulsecut.meta" {
            if let Some(m) = &mut motion {
                ensure!(m.pulsecut.is_none(), "duplicate Pulsecut replay metadata");
                let value: serde_json::Value = serde_json::from_slice(bytes)?;
                // BeatLeader files only carry a short recorder label.
                if value.get("recorder").is_some() && value.get("frameDt").is_none() {
                    continue;
                }
                ensure!(
                    value["version"] == 1,
                    "unsupported Pulsecut replay metadata"
                );
                m.pulsecut = Some(value);
            }
        }
    }
    Ok(())
}

fn skip_fixed_records(r: &mut Reader<'_>, size: usize, label: &str) -> Result<()> {
    let count = r.count(label)?;
    r.skip_records(count, size)
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn is_done(&self) -> bool {
        self.offset == self.bytes.len()
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.offset)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .offset
            .checked_add(len)
            .context("BSOR offset overflow")?;
        ensure!(end <= self.bytes.len(), "truncated BSOR replay");
        let result = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(result)
    }

    fn skip(&mut self, len: usize) -> Result<()> {
        self.take(len).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into()?))
    }

    fn f32(&mut self) -> Result<f32> {
        let value = f32::from_le_bytes(self.take(4)?.try_into()?);
        ensure!(
            value.is_finite(),
            "BSOR replay contains a non-finite number"
        );
        Ok(value)
    }

    fn pose(&mut self) -> Result<Pose> {
        let p = V(self.f32()?, self.f32()?, -self.f32()?);
        let q = [-self.f32()?, -self.f32()?, self.f32()?, self.f32()?];
        Ok(Pose { p, q })
    }

    fn count(&mut self, label: &str) -> Result<usize> {
        let count = self.i32()?;
        ensure!(count >= 0, "negative BSOR {label} count");
        let count = count as usize;
        ensure!(
            count <= MAX_ITEMS,
            "BSOR {label} count is unreasonably large"
        );
        Ok(count)
    }

    fn string(&mut self) -> Result<String> {
        let len = self.count("string bytes")?;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).context("BSOR string contains invalid UTF-8")
    }

    fn skip_string(&mut self) -> Result<()> {
        let len = self.count("string bytes")?;
        self.skip(len)
    }

    fn skip_records(&mut self, count: usize, size: usize) -> Result<()> {
        let len = count
            .checked_mul(size)
            .context("BSOR record length overflow")?;
        self.skip(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn i32b(out: &mut Vec<u8>, value: i32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn f32b(out: &mut Vec<u8>, value: f32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn string(out: &mut Vec<u8>, value: &str) {
        i32b(out, value.len() as i32);
        out.extend_from_slice(value.as_bytes());
    }

    fn header() -> Vec<u8> {
        let mut bytes = Vec::new();
        i32b(&mut bytes, MAGIC);
        bytes.push(1);
        bytes
    }

    fn info(bytes: &mut Vec<u8>) {
        bytes.push(0);
        string(bytes, "plugin");
        string(bytes, "1.40.8");
        string(bytes, "timestamp");
        string(bytes, "private-player-id");
        string(bytes, "private-player-name");
        string(bytes, "private-platform");
        string(bytes, "tracking");
        string(bytes, "hmd");
        string(bytes, "controller");
        string(bytes, "hash");
        string(bytes, "song");
        string(bytes, "mapper");
        string(bytes, "ExpertPlus");
        i32b(bytes, 123456);
        string(bytes, "Standard");
        string(bytes, "environment");
        string(bytes, "NF,DA");
        f32b(bytes, 18.0);
        bytes.push(0);
        f32b(bytes, 1.7);
        f32b(bytes, 0.0); // start
        f32b(bytes, 1.0); // failure
        f32b(bytes, 0.85); // speed
    }

    fn cut_info(bytes: &mut Vec<u8>, distance: f32, before: f32, after: f32) {
        bytes.extend_from_slice(&[1, 1, 1, 0]);
        f32b(bytes, 12.0); // Saber speed.
        for value in [0.0; 3] {
            f32b(bytes, value);
        } // Saber direction.
        i32b(bytes, 0); // Saber type.
        f32b(bytes, 0.01); // Time deviation.
        f32b(bytes, 0.02); // Direction deviation.
        for value in [0.0; 6] {
            f32b(bytes, value);
        } // Point and normal.
        f32b(bytes, distance);
        f32b(bytes, 15.0); // Cut angle.
        f32b(bytes, before);
        f32b(bytes, after);
    }

    fn note(bytes: &mut Vec<u8>, id: i32, time: f32, spawn: f32, event: i32) {
        i32b(bytes, id);
        f32b(bytes, time);
        f32b(bytes, spawn);
        i32b(bytes, event);
        if event == 0 || event == 1 {
            cut_info(bytes, 0.12, 0.8, 0.6);
        }
    }

    #[test]
    fn reads_frame_clock_and_speed_without_adding_motion_on_pause() {
        let mut bytes = header();
        info(&mut bytes);
        bytes.push(1);
        i32b(&mut bytes, 3);
        for (time, fps) in [(1., 120), (1., 100), (1.25, 0)] {
            f32b(&mut bytes, time);
            i32b(&mut bytes, fps);
            for _ in 0..3 {
                for v in [0., 0., 0., 0., 0., 0., 1.] {
                    f32b(&mut bytes, v);
                }
            }
        }
        bytes.push(2);
        i32b(&mut bytes, 1);
        // Blue note but left physical saber in cut_info.
        note(&mut bytes, 30010, 1., 1.02, 1);
        let (_, m) = from_bytes(&bytes).unwrap();
        let mut previous = 0.;
        assert_eq!(m.frames[0].elapsed(&mut previous, 1.25), 1. / 120.);
        assert_eq!(m.frames[0].measured, [Some(12.), None]);
        assert_eq!(m.frames[1].elapsed(&mut previous, 1.25), 0.);
        assert_eq!(m.frames[2].elapsed(&mut previous, 1.25), 0.2);
        assert_eq!(m.frames[2].measured, [None; 2]);
    }

    #[test]
    fn measured_speed_is_specific_to_an_unambiguous_hand_and_frame() {
        let mut frames = [
            Frame {
                time: 2.,
                ..Frame::default()
            },
            Frame {
                time: 2.00001,
                ..Frame::default()
            },
        ];
        let mut samples = [
            (2., 1, 3.),
            (2., 0, 1.),
            (2., 0, 2.),
            (1., 0, 4.),
            (2., 1, 3.),
        ];
        attach_speeds(&mut frames, &mut samples);
        assert_eq!(frames[0].measured, [None, Some(3.)]);
        assert_eq!(frames[1].measured, [None, None]);
    }

    #[test]
    fn parses_modern_and_legacy_ids_and_preserves_file_order() {
        let mut bytes = header();
        info(&mut bytes);
        bytes.push(2);
        i32b(&mut bytes, 3);
        // New packed layout, raw scoring type 8 normalizes to combined scoring.
        note(
            &mut bytes,
            8 * 10_000_000 + 2 * 1_000_000 + 100_000 + 31,
            2.0,
            1.5,
            0,
        );
        // Legacy packed layout, raw scoring type 7 normalizes to link.
        note(&mut bytes, 7 * 10_000 + 1_000 + 100 + 22, 1.0, 0.5, 1);
        // Legacy tap miss has no cut payload.
        note(&mut bytes, 3 * 10_000 + 10, 3.0, 2.5, 2);

        let replay = parse(&bytes).unwrap();
        assert_eq!(replay.version, "1.40.8");
        assert_eq!(replay.score, 123456);
        assert_eq!(replay.modifiers, "NF,DA");
        assert_eq!(replay.fail_time, 1.0);
        assert_eq!(replay.notes.len(), 3);
        assert_eq!(replay.notes[0].grid, [2, 1]);
        assert_eq!(replay.notes[1].grid, [1, 1]);
        assert_eq!((replay.notes[0].kind, replay.notes[0].event), (6, 0));
        assert_eq!((replay.notes[1].kind, replay.notes[1].event), (5, 1));
        assert_eq!((replay.notes[2].kind, replay.notes[2].event), (1, 2));
        assert_eq!(replay.notes[0].time, 2.0);
        assert_eq!(replay.notes[1].time, 1.0);
        assert_eq!(replay.notes[0].beat_time, 1.5);
        assert_eq!(replay.notes[0].before, 0.8);
        assert_eq!(replay.notes[0].after, 0.6);
        assert_eq!(replay.notes[0].distance, 0.12);
        assert_eq!(replay.notes[2].before, 0.0);
    }

    #[test]
    fn parses_walls_and_omits_personal_and_pose_fields() {
        let mut bytes = header();
        info(&mut bytes);
        bytes.push(1);
        i32b(&mut bytes, 1);
        bytes.extend_from_slice(&[0; 92]);
        bytes.push(3);
        i32b(&mut bytes, 1);
        i32b(&mut bytes, 321);
        f32b(&mut bytes, 0.75);
        f32b(&mut bytes, 9.0);
        f32b(&mut bytes, 7.5);

        let replay = parse(&bytes).unwrap();
        assert_eq!(
            replay.walls,
            vec![Wall {
                time: 9.0,
                energy: 0.75
            }]
        );
        // The public data model has no player identity or pose members.
        assert_eq!(replay.notes.len(), 0);
    }

    #[test]
    fn reading_past_the_poses_gives_the_same_result() {
        let mut bytes = header();
        info(&mut bytes);
        bytes.push(1);
        let list = bytes.len();
        i32b(&mut bytes, 2000);
        bytes.extend(vec![0; 2000 * 92]);
        bytes.push(2);
        i32b(&mut bytes, 2);
        note(&mut bytes, 30010, 1., 0.5, 0);
        note(&mut bytes, 30011, 2., 1.5, 2);
        bytes.push(3);
        i32b(&mut bytes, 1);
        i32b(&mut bytes, 321);
        f32b(&mut bytes, 0.75);
        f32b(&mut bytes, 9.);
        f32b(&mut bytes, 7.5);

        let path = std::env::temp_dir().join(format!("pulsecut-{}.bsor", std::process::id()));
        // Complete, cut off inside the poses, cut off after them, and a wrong frame count.
        let mut wrong = bytes.clone();
        wrong[list..list + 4].copy_from_slice(&(-1i32).to_le_bytes());
        let files = [
            bytes.clone(),
            bytes[..100_000].to_vec(),
            bytes[..bytes.len() - 3].to_vec(),
            wrong,
        ];
        for (i, file) in files.iter().enumerate() {
            std::fs::write(&path, file).unwrap();
            match (read(&path), parse(file)) {
                (Ok(a), Ok(b)) => {
                    assert_eq!((i, a.score, a.version), (0, b.score, b.version));
                    assert_eq!((a.notes, a.walls), (b.notes, b.walls));
                    assert!(without_poses(&path).unwrap().len() < 1000);
                }
                (Err(a), Err(b)) => {
                    assert!(i > 0);
                    assert_eq!(a.root_cause().to_string(), b.root_cause().to_string());
                }
                _ => panic!("only one reader accepts file {i}"),
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn decodes_pause_duration_only_for_motion_audit() {
        let mut bytes = header();
        info(&mut bytes);
        bytes.push(5);
        i32b(&mut bytes, 1);
        bytes.extend_from_slice(&95i64.to_le_bytes());
        f32b(&mut bytes, 38.25);
        let mut m = Motion::default();
        assert_eq!(
            parse(&bytes).unwrap().score,
            decode(&bytes, Some(&mut m)).unwrap().score
        );
        assert_eq!(m.pauses, vec![(38.25, 95.)]);
        bytes.pop();
        assert!(decode(&bytes, Some(&mut m)).is_err());
    }

    #[test]
    fn rejects_truncated_data_and_unknown_events() {
        let mut truncated = header();
        truncated.push(2);
        i32b(&mut truncated, 1);
        assert!(parse(&truncated).is_err());

        let mut unknown_event = header();
        unknown_event.push(2);
        i32b(&mut unknown_event, 1);
        note(&mut unknown_event, 30_010, 0.0, 0.0, 9);
        assert!(parse(&unknown_event).is_err());
    }

    #[test]
    fn trailing_bytes_after_custom_data_are_not_judgments() {
        let mut bytes = header();
        assert!(parse(&bytes).is_err());
        info(&mut bytes);
        bytes.extend([7, 0, 0, 0, 0]);
        bytes.extend([24; 128]);
        let replay = parse(&bytes).unwrap();
        assert!(replay.notes.is_empty());
        assert_eq!(replay.score, 123456);
    }

    #[test]
    fn normalizes_supported_scoring_types() {
        for (raw_type, expected) in [
            (3, 1),
            (4, 2),
            (5, 3),
            (6, 4),
            (7, 5),
            (8, 6),
            (9, 6),
            (11, 2),
            (12, 6),
        ] {
            assert_eq!(normalized_kind(raw_type * 10_000_000, 0), expected);
        }
    }
}
