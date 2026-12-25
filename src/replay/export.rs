//! BSOR v1 export for Pulsecut's live replay journal.
//!
//! BeatLeader's format is Unity-coordinate based. Pulsecut records in the
//! reflected right-handed space used by OpenXR, so vectors and poses are
//! converted at the boundary here.

use crate::{
    math::{Pose, V},
    replay::Frame,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const MOD_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAGIC: i32 = 0x442d_3d69;
const MAX_ITEMS: usize = 2_000_000;
const MAX_FRAMES: usize = 1_200_000;
const MAX_STRING_BYTES: usize = 65_536;
const MAX_CUSTOM_BYTES: usize = 32 * 1024 * 1024;
const MAX_REPLAY_BYTES: usize = 256 * 1024 * 1024;
const MAX_TIME: f32 = 86_400.0;
const MAX_COMPONENT: f32 = 1_000_000.0;

#[derive(Clone, Copy, Debug)]
pub struct Note {
    // Assigned when the game applies the multiplier, before follow-through.
    pub scoring_order: usize,
    // Order and song time of the multiplier in the BeatLeader file. Only a cut
    // more than 150 ms early gets it on a later frame.
    pub award: (usize, f32),
    pub id: i32,
    pub position: V,
    pub axes: [V; 3],
    pub angle_offset: f32,
    pub gameplay: i32,
    /// Lane direction in degrees. Positive is to the right.
    pub turn: i32,
    pub time: f32,
    pub beat_time: f32,
    pub event: i32,
    pub flags: [bool; 4],
    pub speed: f32,
    pub saber_dir: V,
    pub hand: usize,
    pub time_deviation: f32,
    pub direction_deviation: f32,
    pub point: V,
    pub normal: V,
    pub distance: f32,
    pub angle: f32,
    pub before: f32,
    pub after: f32,
    // Uncapped swing ratings, only used in the BeatLeader file.
    pub beatleader_ratings: [f32; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct Wall {
    pub index: usize,
    // False when the head was already inside another wall.
    pub penalty: bool,
    pub exit_time: Option<f32>,
    pub id: i32,
    pub energy: f32,
    // Energy on the frame in which the head left every wall. BeatLeader stores
    // this one and keeps 0 when the run ends inside a wall.
    pub exit_energy: f32,
    pub time: f32,
    pub spawn_time: f32,
}

/// Encode finalized journal events as a BSOR v1 replay.
pub fn encode(
    meta: &Value,
    frames: &[Frame],
    notes: &[Note],
    walls: &[Wall],
    heights: &[(f32, f32)],
) -> Result<Vec<u8>> {
    ensure!(!frames.is_empty(), "replay has no frames");
    ensure!(!notes.is_empty(), "replay has no judgments");
    ensure!(frames.len() <= MAX_FRAMES, "too many replay frames");
    ensure!(notes.len() <= MAX_ITEMS, "too many replay notes");
    ensure!(walls.len() <= MAX_ITEMS, "too many replay walls");
    ensure!(heights.len() <= MAX_ITEMS, "too many replay heights");

    let hash = required_string(meta, "hash")?;
    let title = required_string(meta, "title")?;
    let mods = required_string(meta, "mods")?;
    let label = required_string(meta, "label")?;
    let (mode_name, difficulty) = split_label(label)?;
    let source_mode = required_string(meta, "mode")?;
    ensure!(
        source_mode == "VR" || source_mode == "PC",
        "mode must be either VR or PC"
    );
    let end = required_string(meta, "end")?;
    let height = number(meta, "height", 0.4, 3.5)?;
    let start = number(meta, "start", 0.0, MAX_TIME)?;
    let jump_distance = number(
        meta,
        if meta["startJumpDistance"].is_null() {
            "jumpDistance"
        } else {
            "startJumpDistance"
        },
        0.0,
        1000.0,
    )?;
    let fail_time = number(meta, "failTime", 0.0, MAX_TIME)?;
    let practice_speed = number(meta, "practiceSpeed", 0.0, 10.0)?;
    let offset = number(meta, "offset", -0.31, 0.31)?;
    let score = meta
        .get("score")
        .and_then(Value::as_u64)
        .context("score must be a non-negative integer")?;
    ensure!(
        score <= i32::MAX as u64,
        "score exceeds the BSOR integer limit"
    );
    let failed = meta
        .get("failed")
        .and_then(Value::as_bool)
        .context("failed must be a boolean")?;
    ensure!(
        meta.get("exportComplete").and_then(Value::as_bool) == Some(true),
        "replay export is incomplete"
    );
    let half = optional_number(meta.get("half"), "half", 0.0, 30.0)?;
    let end_song_time = optional_number(meta.get("endSongTime"), "endSongTime", 0.0, MAX_TIME)?;

    let player_name = "Local Player";

    let mut frame_dts = Vec::with_capacity(frames.len());
    let mut frame_pauses = Vec::with_capacity(frames.len());
    for frame in frames {
        bounded(frame.t, -MAX_TIME, MAX_TIME, "frame time")?;
        bounded(frame.dt, 0.0, 60.0, "frame delta time")?;
        bounded(frame.pause, 0.0, MAX_TIME, "frame pause")?;
        validate_pose(frame.head, "head pose")?;
        for pose in frame.hands.into_iter().flatten() {
            validate_pose(pose, "hand pose")?;
        }
        frame_dts.push(frame.dt);
        frame_pauses.push(frame.pause);
    }
    for note in notes {
        bounded(note.time, -MAX_TIME, MAX_TIME, "note time")?;
        bounded(note.beat_time, -MAX_TIME, MAX_TIME, "note beat time")?;
        ensure!(
            (0..=3).contains(&note.event),
            "unsupported note event {}",
            note.event
        );
        ensure!(note.hand <= 1, "note hand is outside 0..=1");
        bounded(note.speed, 0.0, 1000.0, "saber speed")?;
        bounded(note.time_deviation, -MAX_TIME, MAX_TIME, "time deviation")?;
        bounded(
            note.direction_deviation,
            -MAX_TIME,
            MAX_TIME,
            "direction deviation",
        )?;
        validate_vector(note.saber_dir, "saber direction")?;
        validate_vector(note.point, "cut point")?;
        validate_vector(note.normal, "cut normal")?;
        bounded(note.distance, 0.0, MAX_COMPONENT, "cut distance")?;
        bounded(note.angle, -MAX_TIME, MAX_TIME, "cut angle")?;
        bounded(note.before, -MAX_TIME, MAX_TIME, "before rating")?;
        bounded(note.after, -MAX_TIME, MAX_TIME, "after rating")?;
    }
    for wall in walls {
        bounded(wall.energy, 0.0, 1.0, "wall energy")?;
        bounded(wall.time, -MAX_TIME, MAX_TIME, "wall time")?;
        bounded(wall.spawn_time, -MAX_TIME, MAX_TIME, "wall spawn time")?;
    }
    for &(time, player_height) in heights {
        bounded(time, -MAX_TIME, MAX_TIME, "height event time")?;
        bounded(player_height, 0.4, 3.5, "height event value")?;
    }

    let profile = meta.get("profile").filter(|v| !v.is_null()).cloned();
    let mut extension = json!({
    "version": 1, "recorder":"Pulsecut", "recorderVersion":MOD_VERSION,
        "offset": offset,
        "end": end,
        "endSongTime": end_song_time,
        "mode": source_mode,
        "half": half,
        "failed": failed,
        "frameDt": frame_dts,
        "framePause": frame_pauses,
        "frameHands": frames.iter().map(|f| u8::from(f.hands[0].is_some()) + 2 * u8::from(f.hands[1].is_some())).collect::<Vec<_>>(),
        "exportComplete": true,
    });
    for key in [
        "scores",
        "combos",
        "energies",
        "selectedMods",
        "multipliers",
        "height",
        "autoHeight",
        "pauseEvents",
        "wallEvents",
        "spawnValue",
        "xrRuntime",
        "hmd",
        "controllerLeft",
        "controllerRight",
        "playColors",
        "saberTrailIntensity",
        "arcsHapticFeedback",
        "songSubName",
        "artist",
        "bpm",
        "levelAuthorName",
        "modifiedScore",
        "badCutsCount",
        "missedCount",
        "maxCombo",
        "fullCombo",
        "rules",
    ] {
        if let Some(value) = meta.get(key) {
            extension[key] = value.clone();
        }
    }
    if let Some(profile) = profile {
        extension["profile"] = profile;
    }
    let extension =
        serde_json::to_vec(&extension).context("serializing Pulsecut replay metadata")?;
    ensure!(
        extension.len() <= MAX_CUSTOM_BYTES,
        "Pulsecut replay metadata is too large"
    );

    let left_handed = meta
        .get("leftHanded")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let timestamp = match meta["timestamp"].as_u64() {
        Some(started) => started,
        None => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("system clock predates the Unix epoch")?
            .as_secs(),
    };

    let mut out = Vec::new();
    put_i32(&mut out, MAGIC);
    out.push(1); // BSOR format version.

    out.push(0); // Info.
    put_string(&mut out, MOD_VERSION)?;
    put_string(
        &mut out,
        meta["rules"].as_str().unwrap_or(crate::map::lanes::BASE),
    )?;
    put_string(&mut out, &timestamp.to_string())?;
    put_string(&mut out, "0")?;
    put_string(&mut out, player_name)?;
    // The server and web viewer only recognize 5, 6 or 8 bytes here.
    let platform = match meta["platform"].as_str() {
        Some(value @ ("steam" | "oculuspc")) => value,
        _ => "PC VR",
    };
    put_string(&mut out, platform)?;
    put_string(&mut out, "OpenXR")?;
    let text = |key: &str| meta[key].as_str().filter(|v| !v.trim().is_empty());
    let steam = &meta["steamHmd"];
    let steam_name = steam[0]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(|make| format!("{make}{}", steam[1].as_str().unwrap_or_default()));
    put_string(
        &mut out,
        steam_name
            .as_deref()
            .or_else(|| text("hmd"))
            .or_else(|| text("headNode"))
            .unwrap_or("Unknown"),
    )?;
    put_string(
        &mut out,
        text("controllerRight")
            .or_else(|| text("controller"))
            .unwrap_or("Unknown"),
    )?;
    put_string(&mut out, hash)?;
    put_string(&mut out, title)?;
    put_string(
        &mut out,
        text("allMappers").or_else(|| text("mapper")).unwrap_or(""),
    )?;
    put_string(&mut out, &difficulty)?;
    put_i32(&mut out, score as i32);
    put_string(&mut out, &mode_name)?;
    // The chart's intended environment for replay viewers.
    put_string(&mut out, meta["environment"].as_str().unwrap_or(""))?;
    put_string(&mut out, mods)?;
    put_f32(&mut out, jump_distance);
    out.push(left_handed as u8);
    put_f32(
        &mut out,
        if meta["autoHeight"] == true {
            0.
        } else {
            height
        },
    );
    put_f32(&mut out, start);
    put_f32(&mut out, fail_time);
    put_f32(&mut out, practice_speed);

    out.push(1); // Frames.
    put_count(&mut out, frames.len())?;
    let mut previous_hands = [Pose::default(); 2];
    for frame in frames {
        put_f32(&mut out, frame.t);
        let fps = if frame.dt == 0.0 {
            0
        } else {
            (1.0 / frame.dt).round_ties_even() as i32
        };
        put_i32(&mut out, fps);
        put_pose(&mut out, frame.head);
        for hand in 0..2 {
            if let Some(pose) = frame.hands[hand] {
                previous_hands[hand] = pose;
            }
            put_pose(&mut out, previous_hands[hand]);
        }
    }

    out.push(2); // Notes in the supplied order.
    put_count(&mut out, notes.len())?;
    for note in notes {
        put_i32(&mut out, note.id);
        put_f32(&mut out, note.time);
        put_f32(&mut out, note.beat_time);
        put_i32(&mut out, note.event);
        if note.event == 0 || note.event == 1 {
            for flag in note.flags {
                out.push(flag as u8);
            }
            put_f32(&mut out, note.speed);
            put_vector(&mut out, note.saber_dir);
            put_i32(&mut out, note.hand as i32);
            put_f32(&mut out, note.time_deviation);
            put_f32(&mut out, note.direction_deviation);
            put_vector(&mut out, note.point);
            put_vector(&mut out, note.normal);
            put_f32(&mut out, note.distance);
            put_f32(&mut out, note.angle);
            put_f32(&mut out, note.before);
            put_f32(&mut out, note.after);
        }
    }

    out.push(3); // Walls.
                 // BeatLeader keeps one entry until the head leaves every wall.
    put_count(&mut out, walls.iter().filter(|w| w.penalty).count())?;
    for wall in walls.iter().filter(|w| w.penalty) {
        put_i32(&mut out, wall.id);
        put_f32(&mut out, wall.energy);
        put_f32(&mut out, wall.time);
        put_f32(&mut out, wall.spawn_time);
    }

    out.push(4); // Height samples are stored as height, then time.
    put_count(&mut out, heights.len())?;
    for &(time, player_height) in heights {
        put_f32(&mut out, player_height);
        put_f32(&mut out, time);
    }

    out.push(5);
    if let Some(events) = meta["pauseEvents"].as_array().filter(|p| !p.is_empty()) {
        put_count(&mut out, events.len())?;
        for event in events {
            let (t, ms, begin, end): (f32, u64, u64, u64) = serde_json::from_value(event.clone())?;
            bounded(t, -MAX_TIME, MAX_TIME, "pause time")?;
            // BeatLeader stores the difference between whole Unix seconds.
            let seconds = if begin != 0 && end >= begin {
                end / 1000 - begin / 1000
            } else {
                ms / 1000
            };
            put_i64(&mut out, seconds as i64);
            put_f32(&mut out, t);
        }
    } else {
        let pauses = frames.iter().filter(|frame| frame.pause > 0.0);
        put_count(&mut out, pauses.clone().count())?;
        for frame in pauses {
            put_i64(&mut out, frame.pause.round() as i64);
            put_f32(&mut out, frame.t);
        }
    }

    // BSOR section 6 stores left and right local poses in Unity coordinates.
    // Configured offsets are already shifted in Unity metres. Aim offsets
    // measured from uncalibrated controllers are in OpenXR coordinates.
    let offsets = if meta["controllerOffsets"].is_array() {
        let settings: [[f32; 6]; 2] = serde_json::from_value(meta["controllerOffsets"].clone())?;
        settings.map(|[x, y, z, rx, ry, rz]| Pose {
            p: V(x, y, -z),
            ..crate::controllers::transform([0., 0., 0., rx, ry, rz, 0.])
        })
    } else if meta["aimOffsets"].is_array() {
        let measured: [[f32; 7]; 2] = serde_json::from_value(meta["aimOffsets"].clone())?;
        measured.map(|a| super::pose(&a, false))
    } else {
        [Pose::default(); 2]
    };
    out.push(6);
    for offset in offsets {
        validate_pose(offset, "saber offset")?;
        put_pose(&mut out, offset);
    }

    out.push(7); // Custom data.
    put_count(&mut out, 1)?;
    put_string(&mut out, "pulsecut.meta")?;
    put_len(&mut out, extension.len())?;
    out.extend_from_slice(&extension);

    ensure!(
        out.len() <= MAX_REPLAY_BYTES,
        "encoded replay exceeds 256 MiB"
    );
    Ok(out)
}

fn required_string<'a>(meta: &'a Value, key: &str) -> Result<&'a str> {
    let value = meta
        .get(key)
        .and_then(Value::as_str)
        .with_context(|| format!("{key} must be a string"))?;
    check_string(value, key)?;
    Ok(value)
}

fn check_string(value: &str, label: &str) -> Result<()> {
    ensure!(
        value.len() <= MAX_STRING_BYTES,
        "{label} exceeds the BSOR string limit"
    );
    Ok(())
}

fn number(meta: &Value, key: &str, min: f32, max: f32) -> Result<f32> {
    number_value(meta.get(key), key, min, max)
}

fn optional_number(value: Option<&Value>, key: &str, min: f32, max: f32) -> Result<Option<f32>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => number_value(Some(value), key, min, max).map(Some),
    }
}

fn number_value(value: Option<&Value>, key: &str, min: f32, max: f32) -> Result<f32> {
    let raw = value
        .and_then(Value::as_f64)
        .with_context(|| format!("{key} must be a number"))?;
    ensure!(raw.is_finite(), "{key} must be finite");
    ensure!(
        raw >= min as f64 && raw <= max as f64,
        "{key} is outside supported bounds"
    );
    let result = raw as f32;
    ensure!(result.is_finite(), "{key} cannot be represented as an f32");
    Ok(result)
}

fn bounded(value: f32, min: f32, max: f32, label: &str) -> Result<()> {
    ensure!(value.is_finite(), "{label} must be finite");
    ensure!(
        value >= min && value <= max,
        "{label} is outside supported bounds"
    );
    Ok(())
}

fn split_label(label: &str) -> Result<(String, String)> {
    let words: Vec<_> = label.split_whitespace().collect();
    ensure!(words.len() >= 2, "label must contain a mode and difficulty");
    let difficulty = words[words.len() - 1].replace('+', "Plus");
    let mode = words[..words.len() - 1].join("");
    check_string(&mode, "mode")?;
    check_string(&difficulty, "difficulty")?;
    Ok((mode, difficulty))
}

fn validate_vector(value: V, label: &str) -> Result<()> {
    for component in [value.0, value.1, value.2] {
        bounded(component, -MAX_COMPONENT, MAX_COMPONENT, label)?;
    }
    Ok(())
}

fn validate_pose(pose: Pose, label: &str) -> Result<()> {
    validate_vector(pose.p, label)?;
    for component in pose.q {
        bounded(component, -2.0, 2.0, label)?;
    }
    Ok(())
}

fn put_string(out: &mut Vec<u8>, value: &str) -> Result<()> {
    check_string(value, "BSOR string")?;
    put_count(out, value.len())?;
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

fn put_count(out: &mut Vec<u8>, count: usize) -> Result<()> {
    ensure!(
        count <= MAX_ITEMS,
        "BSOR item count exceeds supported bounds"
    );
    put_len(out, count)
}

fn put_len(out: &mut Vec<u8>, count: usize) -> Result<()> {
    let count = i32::try_from(count).context("BSOR item count exceeds i32")?;
    put_i32(out, count);
    Ok(())
}

fn put_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_f32(out: &mut Vec<u8>, value: f32) {
    // Flipping an axis turns 0 into -0. Adding 0 makes it a plain zero again.
    out.extend_from_slice(&(value + 0.).to_le_bytes());
}

fn put_vector(out: &mut Vec<u8>, value: V) {
    put_f32(out, value.0);
    put_f32(out, value.1);
    put_f32(out, -value.2);
}

fn put_pose(out: &mut Vec<u8>, pose: Pose) {
    put_vector(out, pose.p);
    put_f32(out, -pose.q[0]);
    put_f32(out, -pose.q[1]);
    put_f32(out, pose.q[2]);
    put_f32(out, pose.q[3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsor;

    fn meta() -> Value {
        json!({
            "hash": "0123456789abcdef0123456789abcdef01234567",
            "title": "A Song",
            "label": "Standard Expert+",
            "mods": "NF,DA",
            "height": 1.7,
            "start": 0.0,
            "score": 123456,
            "failed": false,
            "half": 0.42,
            "jumpDistance": 18.0,
            "failTime": 0.0,
            "practiceSpeed": 0.0,
            "offset": 0.02,
            "profile": {"majorVersion": 3, "minorVersion": 7},
            "end": "clear",
            "endSongTime": 42.0,
            "mode": "VR",
            "exportComplete": true
        })
    }

    fn pose(p: V, q: [f32; 4]) -> Pose {
        Pose { p, q }
    }

    fn note(id: i32, event: i32) -> Note {
        Note {
            scoring_order: 0,
            award: (0, 0.),
            id,
            position: V::ZERO,
            axes: [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)],
            angle_offset: 0.,
            gameplay: 0,
            turn: 0,
            time: 1.25,
            beat_time: 1.2,
            event,
            flags: [true, false, true, false],
            speed: 12.5,
            saber_dir: V(1.0, 2.0, 3.0),
            hand: 1,
            time_deviation: -0.05,
            direction_deviation: 4.0,
            point: V(4.0, 5.0, 6.0),
            normal: V(7.0, 8.0, 9.0),
            distance: 0.12,
            angle: 15.0,
            before: 0.8,
            after: 0.6,
            beatleader_ratings: [0.8, 0.6],
        }
    }

    #[test]
    fn uses_openxr_device_names_and_pc_platforms_in_standard_header() {
        for (runtime, model, platform) in [
            ("Oculus", "Oculus Quest2", "oculuspc"),
            ("SteamVR/OpenXR", "Valve Index", "steam"),
            ("Other", "Device", "PC VR"),
        ] {
            let mut m = meta();
            let device = crate::xr::Device {
                runtime: runtime.into(),
                headset: model.into(),
                ..Default::default()
            };
            // Older local recordings may have additional identity fields.
            m["playerId"] = json!("private-fixture");
            m["playerName"] = json!("private-fixture");
            m["platform"] = device.platform().into();
            m["hmd"] = device.headset.into();
            let bytes = encode(&m, &[Frame::default()], &[note(32_111, 0)], &[], &[]).unwrap();
            assert!(!bytes.windows(15).any(|w| w == b"private-fixture"));
            let mut remaining = &bytes[6..];
            let fields: Vec<_> = (0..9)
                .map(|_| {
                    let len = u32::from_le_bytes(remaining[..4].try_into().unwrap()) as usize;
                    let name = std::str::from_utf8(&remaining[4..4 + len]).unwrap();
                    remaining = &remaining[4 + len..];
                    name
                })
                .collect();
            assert_eq!(fields[0], env!("CARGO_PKG_VERSION"));
            assert_eq!(&fields[3..5], &["0", "Local Player"]);
            assert_eq!(&fields[5..8], &[platform, "OpenXR", model]);
            assert!(matches!(fields[5].len(), 5 | 6 | 8));
        }
    }

    #[test]
    fn beatleader_auto_height_pause_and_local_saber_poses() {
        let mut m = meta();
        m["timestamp"] = json!(1797817406);
        m["steamHmd"] = json!(["Valve", "Index"]);
        m["controllerRight"] = json!("Index Controller OpenXR");
        m["allMappers"] = json!("Mapper A,Mapper B");
        m["autoHeight"] = true.into();
        m["pauseEvents"] = json!([[1.25, 1250, 10800, 12050]]);
        m["controllerOffsets"] =
            json!([[0.125, 0., -0.25, 0., 90., 0.], [0., 0.5, 0., 0., 0., 0.]]);
        let bytes = encode(
            &m,
            &[Frame::default()],
            &[note(32_111, 0)],
            &[],
            &[(0., 1.7)],
        )
        .unwrap();
        let (_, motion) = bsor::from_bytes(&bytes).unwrap();
        assert_eq!(motion.height, 0.);
        assert_eq!(motion.pauses, [(1.25, 2.)]);
        assert_eq!(
            motion.pulsecut.unwrap()["height"].as_f64().unwrap() as f32,
            1.7
        );
        for expected in [
            "1797817406",
            "ValveIndex",
            "Index Controller OpenXR",
            "Mapper A,Mapper B",
        ] {
            assert!(bytes
                .windows(expected.len())
                .any(|s| s == expected.as_bytes()));
        }
        let custom = bytes
            .windows(13)
            .position(|b| b == b"pulsecut.meta")
            .unwrap()
            - 9;
        assert_eq!(bytes[custom - 57], 6);
        assert_eq!(bytes[custom], 7);
        let poses = bytes[custom - 56..custom]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(poses[..3], [0.125, 0., -0.25]);
        assert!((poses[4] - 0.70710677).abs() < 1e-6 && (poses[6] - 0.70710677).abs() < 1e-6);
        assert_eq!(poses[7..], [0., 0.5, 0., 0., 0., 0., 1.]);
    }

    #[test]
    fn round_trips_award_order_chain_kinds_and_reflected_poses() {
        let frames = [
            Frame {
                t: 1.0,
                dt: 1.0 / 90.0,
                head: pose(V(1.0, 2.0, 3.0), [0.1, 0.2, 0.3, 0.9]),
                hands: [Some(pose(V(4.0, 5.0, 6.0), [0.0, 0.0, 0.0, 1.0])), None],
                ..Frame::default()
            },
            Frame {
                t: 1.01,
                dt: 1.0 / 90.0,
                hands: [None, Some(pose(V(-1.0, 0.5, 2.0), [0.0, 0.25, 0.0, 0.9]))],
                ..Frame::default()
            },
        ];
        let notes = [
            note(60_000_000 + 1_000_000 + 200_000 + 10, 0),
            note(70_000_000 + 2_000_000 + 100_000 + 20, 2),
        ];
        let bytes = encode(&meta(), &frames, &notes, &[], &[]).unwrap();
        let (replay, motion) = bsor::from_bytes(&bytes).unwrap();

        assert_eq!(replay.version, crate::map::lanes::BASE);
        assert_eq!(replay.score, 123456);
        assert_eq!(replay.notes.len(), 2);
        assert_eq!(replay.notes[0].kind, 4); // Chain head.
        assert_eq!(replay.notes[1].kind, 5); // Chain link.
        assert_eq!(
            replay.notes.iter().map(|n| n.event).collect::<Vec<_>>(),
            [0, 2]
        );
        // The reader converts Unity coordinates back to Pulsecut coordinates.
        assert_eq!(motion.frames[0].head.p, V(1.0, 2.0, 3.0));
        assert_eq!(motion.frames[0].head.q, [0.1, 0.2, 0.3, 0.9]);
        assert_eq!(motion.frames[1].hands[0].unwrap().p, V(4.0, 5.0, 6.0));
        assert_eq!(motion.frames[0].hands[1].unwrap().p, V::ZERO);
        assert_eq!(motion.frames[1].hands[1].unwrap().p, V(-1.0, 0.5, 2.0));
        assert_eq!(motion.frames[1].hands[1].unwrap().q, [0.0, 0.25, 0.0, 0.9]);
        let viewer = crate::replay::Movie::bl(&bytes).unwrap();
        assert_eq!(viewer.frames[0].dt, frames[0].dt);
        assert!(viewer.frames[0].hands[1].is_none());
        assert!(viewer.frames[1].hands[0].is_none());
        assert_eq!(
            viewer.frames[1].hands[1].unwrap().p,
            frames[1].hands[1].unwrap().p
        );
    }

    #[test]
    fn preserves_failure_pause_heights_and_pulsecut_precision_metadata() {
        let frames = [Frame {
            t: 6.0,
            dt: 0.01,
            pause: 1.25,
            ..Frame::default()
        }];
        let mut metadata = meta();
        metadata["failed"] = json!(true);
        metadata["failTime"] = json!(6.0);
        metadata["end"] = json!("fail");
        let bytes = encode(
            &metadata,
            &frames,
            &[note(30_000_000 + 100_000, 2)],
            &[],
            &[(0.0, 1.7), (6.0, 1.65)],
        )
        .unwrap();
        let (replay, motion) = bsor::from_bytes(&bytes).unwrap();

        assert_eq!(replay.fail_time, 6.0);
        assert_eq!(motion.pauses, [(6.0, 1.0)]);
        assert_eq!(motion.heights, [(0.0, 1.7), (6.0, 1.65)]);
        assert!(bytes
            .windows(b"pulsecut.meta".len())
            .any(|w| w == b"pulsecut.meta"));
        assert!(bytes.windows(b"frameDt".len()).any(|w| w == b"frameDt"));
        assert!(bytes
            .windows(b"framePause".len())
            .any(|w| w == b"framePause"));
        assert!(bytes.windows(b"profile".len()).any(|w| w == b"profile"));
        assert!(bytes.windows(b"1.25".len()).any(|w| w == b"1.25"));
        let viewer = crate::replay::Movie::bl(&bytes).unwrap();
        assert_eq!(viewer.frames[0].pause, 1.25);
        assert_eq!(viewer.frames[0].dt, frames[0].dt);
        assert_eq!(viewer.offset, metadata["offset"].as_f64().unwrap() as f32);
        if let Some(file) = std::env::var_os("PULSECUT_EXPORT_FIXTURE") {
            std::fs::write(file, &bytes).unwrap();
        }
    }

    #[test]
    fn flipped_axes_write_plain_zeros() {
        let mut bytes = vec![];
        put_pose(&mut bytes, Pose::default());
        let expected = [0_f32, 0., 0., 0., 0., 0., 1.].map(f32::to_le_bytes);
        assert_eq!(bytes, expected.concat());
    }

    #[test]
    fn keeps_frames_shorter_than_a_tenth_of_a_millisecond() {
        // BeatLeader's recorder has no upper limit for the frame rate, so one
        // very short frame must not stop the whole export.
        let frames = [(1., 0.01), (1.00005, 0.00005), (1.01, 0.00995)].map(|(t, dt)| Frame {
            t,
            dt,
            ..Frame::default()
        });
        let bytes = encode(&meta(), &frames, &[note(30_000_000, 2)], &[], &[]).unwrap();
        let (_, motion) = bsor::from_bytes(&bytes).unwrap();
        assert_eq!(motion.frames[1].fps, 20_000);
        // Files without exact frame times play back with the recorded rate.
        assert_eq!(motion.frames[1].elapsed(&mut 1., 1.), 1. / 20_000.);
        let viewer = crate::replay::Movie::bl(&bytes).unwrap();
        assert_eq!(viewer.frames[1].dt, frames[1].dt);
    }

    #[test]
    fn rejects_nonfinite_values_and_out_of_range_metadata() {
        let valid_frame = [Frame::default()];
        let valid_note = [note(30_000_000, 2)];
        let bad_frame = [Frame {
            dt: f32::NAN,
            ..Frame::default()
        }];
        assert!(encode(&meta(), &bad_frame, &valid_note, &[], &[]).is_err());

        let mut bad_meta = meta();
        bad_meta["score"] = json!(i32::MAX as u64 + 1);
        assert!(encode(&bad_meta, &valid_frame, &valid_note, &[], &[]).is_err());

        let mut bad_note = note(30_000_000, 4);
        bad_note.event = 4;
        assert!(encode(&meta(), &valid_frame, &[bad_note], &[], &[]).is_err());

        let mut incomplete = meta();
        incomplete["exportComplete"] = json!(false);
        assert!(encode(&incomplete, &valid_frame, &valid_note, &[], &[]).is_err());
    }
}
