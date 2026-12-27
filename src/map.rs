//! Beatmap timing and object placement adapted from ChroViewer (see NOTICE.md).
pub(crate) mod lanes;
mod mirror;
mod noodle;
mod rotation;
use crate::math::V;
use anyhow::{ensure, Context, Result};
pub(crate) use noodle::ArcMotion;
use noodle::{Animation, Lane, WallMotion};
use serde_json::Value as J;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

fn get<'a>(o: &'a J, keys: &str) -> &'a J {
    keys.split('|').find_map(|k| o.get(k)).unwrap_or(&J::Null)
}
fn num(o: &J, fallback: f32) -> f32 {
    o.as_f64()
        .map(|n| n as f32)
        .or_else(|| o.as_str()?.parse().ok())
        .filter(|x| x.is_finite())
        .unwrap_or(fallback)
}
fn n(o: &J, k: &str) -> f32 {
    num(get(o, k), 0.)
}
fn s<'a>(o: &'a J, k: &str) -> &'a str {
    get(o, k).as_str().unwrap_or("")
}
fn list(o: &J) -> &[J] {
    o.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn read(path: &Path) -> Result<J> {
    let raw = fs::read(path).with_context(|| path.display().to_string())?;
    let txt = match raw.get(..2) {
        Some([0xff, 0xfe]) | Some([0xfe, 0xff]) => {
            ensure!(raw.len() % 2 == 0, "partial UTF-16 word");
            let words: Vec<_> = raw[2..]
                .chunks_exact(2)
                .map(|pair| {
                    if raw[0] == 0xff {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            String::from_utf16(&words)?
        }
        _ => String::from_utf8(raw)?,
    };
    Ok(
        serde_json::from_str(txt.trim_start_matches('\u{feff}').trim_end_matches('\0'))
            .with_context(|| path.display().to_string())?,
    )
}
fn child(dir: &Path, file: &str) -> Result<PathBuf> {
    ensure!(
        !file.is_empty()
            && Path::new(file)
                .components()
                .all(|p| matches!(p, Component::Normal(_) | Component::CurDir)),
        "invalid map filename"
    );
    Ok(dir.join(file))
}
#[derive(Debug, Clone)]
pub struct Diff {
    pub label: String,
    pub mapper: String,
    pub environment: String,
    pub file: PathBuf,
    pub speed: f32,
    pub(crate) offset: f32,
    pub tags: u8,
    noodle: bool,
    // Version 4 maps keep their lighting in a separate file.
    lights: Option<PathBuf>,
}
#[derive(Clone)]
pub struct Song {
    pub title: String,
    pub subtitle: String,
    pub artist: String,
    pub level_authors: String,
    pub all_mappers: String,
    pub cover: Option<PathBuf>,
    pub preview: (f32, f32),
    pub audio: PathBuf,
    pub bpm: f32,
    pub diffs: Vec<Diff>,
    /// Comes with the installed game and has no level hash.
    pub built_in: bool,
    pub length: Option<f32>,
    timing: Option<PathBuf>,
    offset: f32,
}
impl Song {
    /// The game version whose rules a new run on this chart follows.
    pub(crate) fn version(&self, index: usize, newer: bool) -> &'static str {
        if newer || self.needs_newer(index) {
            lanes::NEWER
        } else {
            lanes::BASE
        }
    }
    /// Whether this chart always follows the newer rules.
    pub(crate) fn needs_newer(&self, index: usize) -> bool {
        self.built_in_id()
            .zip(self.diffs.get(index))
            .is_some_and(|(id, diff)| crate::ost::needs_newer(id, &diff.label))
    }
    /// The level ID of a built-in song, which is also its folder name.
    pub(crate) fn built_in_id(&self) -> Option<&str> {
        self.audio
            .parent()
            .filter(|_| self.built_in)?
            .file_name()?
            .to_str()
    }
}
// ScoreSaber credits the whole level, with all mappers before the lighters.
// BeatLeader credits just the mappers from that same list.
fn level_authors(info: &J) -> (String, String) {
    let legacy = s(info, "_levelAuthorName").trim();
    if !legacy.is_empty() {
        let names: Vec<_> = legacy.split([',', '&']).map(str::trim).collect();
        return (credit(&names), names.join(","));
    }
    let mut names = Vec::new();
    let mut mappers = String::new();
    for role in ["mappers", "lighters"] {
        for d in list(&info["difficultyBeatmaps"]) {
            for name in list(&d["beatmapAuthors"][role])
                .iter()
                .filter_map(J::as_str)
            {
                let name = name.trim();
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        if role == "mappers" {
            mappers = names.join(",");
        }
    }
    (credit(&names), mappers)
}
fn credit(names: &[&str]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} & {last}", rest.join(", ")),
    }
}

pub fn song(dir: &Path) -> Result<Song> {
    let info = read(&dir.join("Info.dat"))?;
    let bpm = num(
        info.get("_beatsPerMinute").unwrap_or(&info["audio"]["bpm"]),
        0.,
    );
    ensure!(bpm > 0. && bpm < 10000., "invalid BPM");
    let mut diffs = vec![];
    let mut parse = |mode: &str, d: &J| -> Result<()> {
        let file = child(dir, s(d, "_beatmapFilename|beatmapDataFilename"))?;
        let name = s(d, "_difficulty|difficulty");
        let speed = n(d, "_noteJumpMovementSpeed|noteJumpMovementSpeed");
        let speed = if speed > 0. {
            speed
        } else {
            match name {
                "ExpertPlus" => 16.,
                "Expert" => 12.,
                _ => 10.,
            }
        };
        let custom = get(d, "_customData|customData");
        let noodle = list(get(custom, "_requirements|requirements"))
            .iter()
            .any(|r| {
                r.as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("Noodle Extensions"))
            });
        let environments = list(get(&info, "_environmentNames|environmentNames"));
        let indexed = get(d, "_environmentNameIdx|environmentNameIdx")
            .as_u64()
            .and_then(|index| environments.get(index as usize))
            .and_then(J::as_str);
        let rotated = matches!(mode, "360Degree" | "90Degree");
        let environment = [
            indexed.unwrap_or(""),
            if rotated {
                s(&info, "_allDirectionsEnvironmentName")
            } else {
                ""
            },
            s(&info, "_environmentName"),
            environments.first().and_then(J::as_str).unwrap_or(""),
        ]
        .into_iter()
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or("");
        diffs.push(Diff {
            label: format!("{} {}", mode, name.replace("Plus", "+")),
            environment: environment.to_owned(),
            mapper: info["_levelAuthorName"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    list(&d["beatmapAuthors"]["mappers"])
                        .iter()
                        .filter_map(J::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                }),
            file,
            speed,
            offset: n(d, "_noteJumpStartBeatOffset|noteJumpStartBeatOffset"),
            tags: list(get(custom, "_requirements|requirements"))
                .iter()
                .chain(list(get(custom, "_suggestions|suggestions")))
                .filter_map(J::as_str)
                .fold(0, |bits, tag| {
                    bits | match tag.to_ascii_lowercase().as_str() {
                        "vivify" => 1,
                        "chroma" => 2,
                        "noodle extensions" => 4,
                        "mapping extensions" => 8,
                        _ => 0,
                    }
                }),
            noodle,
            lights: child(dir, s(d, "lightshowDataFilename")).ok(),
        });
        Ok(())
    };
    for set in list(&info["_difficultyBeatmapSets"]) {
        for d in list(&set["_difficultyBeatmaps"]) {
            parse(s(set, "_beatmapCharacteristicName"), d)?;
        }
    }
    for d in list(&info["difficultyBeatmaps"]) {
        parse(s(d, "characteristic"), d)?;
    }
    ensure!(!diffs.is_empty(), "no difficulties");
    let pick =
        |k: &str, x: &J, field: &str| info[k].as_str().unwrap_or_else(|| s(x, field)).to_owned();
    let (level_authors, all_mappers) = level_authors(&info);
    Ok(Song {
        title: pick("_songName", &info["song"], "title"),
        subtitle: pick("_songSubName", &info["song"], "subTitle"),
        artist: pick("_songAuthorName", &info["song"], "author"),
        level_authors,
        all_mappers,
        cover: child(dir, s(&info, "_coverImageFilename|coverImageFilename")).ok(),
        preview: (
            num(
                &info["_previewStartTime"],
                n(&info["audio"], "previewStartTime"),
            )
            .max(0.),
            num(
                &info["_previewDuration"],
                n(&info["audio"], "previewDuration"),
            ),
        ),
        audio: child(dir, &pick("_songFilename", &info["audio"], "songFilename"))?,
        timing: child(dir, s(&info["audio"], "audioDataFilename")).ok(),
        bpm,
        diffs,
        built_in: info["builtIn"] == true,
        length: Some(n(&info["audio"], "songDuration")).filter(|v| *v > 0.),
        offset: n(&info, "_songTimeOffset"),
    })
}

#[derive(Default, PartialEq)]
struct Tempo(Vec<(f32, f32, f32)>);
impl Tempo {
    fn new(song: &Song, map: &J) -> Result<Self> {
        let mut points = vec![(0., song.offset, song.bpm)];
        // Mixed-version installations may include v3 beatmaps in a v4
        // song folder. Their own BPM events remain authoritative.
        if let Some(path) = song.timing.as_ref().filter(|_| {
            map["colorNotesData"].is_array()
                || map["version"].as_str().is_some_and(|v| v.starts_with("4."))
        }) {
            let audio = read(path)?;
            let hz = n(&audio, "songFrequency");
            for e in list(&audio["bpmData"]) {
                let beats = n(e, "eb") - n(e, "sb");
                let dt = n(e, "ei") - n(e, "si");
                if beats > 0. && hz > 0. && dt > 0. {
                    let time = n(e, "si") / hz;
                    let bpm = (beats as f64 * hz as f64 / dt as f64 * 60.) as f32;
                    if time.is_finite() && bpm.is_finite() && bpm > 0. {
                        points.push((n(e, "sb"), time, bpm));
                    }
                }
            }
        }
        if points.len() > 1 {
            // The measured regions replace the song's own tempo.
            points.remove(0);
        } else {
            let mut changes = Vec::new();
            // Legacy _customData._BPMChanges stores the editor's grid.
            // V2 note beats already reflect those adjustments.
            for e in list(&map["bpmEvents"]).iter().chain(
                list(&map["_events"])
                    .iter()
                    .filter(|e| n(e, "_type") == 100.),
            ) {
                let bpm = n(e, "m|_BPM|_bpm|_floatValue");
                let spb = 60. / bpm;
                let beat = n(e, "b|_time");
                if bpm > 0. && spb.is_finite() && beat.is_finite() {
                    changes.push((beat, bpm));
                }
            }
            changes.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (beat, bpm) in changes {
                let &(b, t, k) = points.last().unwrap();
                let time = beat_seconds(t, beat, b, k);
                if beat >= b && time.is_finite() {
                    points.push((beat, time, bpm));
                }
            }
        }
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self(points))
    }
    fn bpm_at(&self, b: f32) -> f32 {
        self.0[self.0.partition_point(|x| x.0 <= b).saturating_sub(1)].2
    }
    fn at(&self, b: f32) -> f32 {
        // Like the game, a beat on a boundary still belongs to the tempo
        // before it. The next region can start a rounding step away.
        let (beat, t, bpm) = self.0[self.0.partition_point(|x| x.0 < b).saturating_sub(1)];
        beat_seconds(t, b, beat, bpm)
    }
}
fn beat_seconds(t: f32, b: f32, start: f32, bpm: f32) -> f32 {
    // Round once at the song clock. A rounded seconds-per-beat reciprocal
    // moves a fast note enough to cross a center-score boundary.
    (t as f64 + (b as f64 - start as f64) / bpm as f64 * 60.) as f32
}
#[cfg(test)]
fn half_jump(speed: f32, offset: f32, bpm: f32) -> f32 {
    base_jump(speed, offset, bpm) as f32
}
pub(crate) fn base_jump(speed: f32, offset: f32, bpm: f32) -> f64 {
    let step = 60. / bpm;
    let mut h = 4.;
    while speed * step * h > 17.999 && h > 0.000001 {
        h *= 0.5
    }
    (h + offset).max(0.25) as f64 * step as f64
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Tap,
    Head,
    Tail,
    Both,
    Chain,
    Link,
    Bomb,
}
impl Kind {
    pub fn max(self) -> u32 {
        match self {
            Self::Chain => 85,
            Self::Link => 20,
            Self::Bomb => 0,
            _ => 115,
        }
    }
}
#[derive(Clone, PartialEq)]
pub struct Note {
    pub t: f32,
    pub p: V,
    pub grid: [i32; 2],
    pub(crate) direction: i32,
    /// Degrees around the player in 90 and 360 degree charts.
    pub(crate) turn: i32,
    /// Leaning does not move the lanes of 90 and 360 degree charts.
    pub(crate) still: bool,
    pub hand: usize,
    pub angle: f32,
    pub any: bool,
    pub kind: Kind,
    pub fake: bool,
    pub speed: f32,
    pub half: f32,
    pub spawn_ahead: f32,
    chart_half: f64,
    variable_jump: bool,
    pub link_window: f32,
    /// Start of a link's chain, and the order in which the game creates links.
    pub(crate) chain: (f32, usize),
    pub burst_head: bool,
    pub arc_head: bool,
    base_y: f32,
    custom_jump: bool,
    start: V,
    flip: f32,
    no_gravity: bool,
    no_look: bool,
    pub(crate) ignore_bad: [bool; 3],
    pub(crate) link: Option<u32>,
    custom_direction: bool,
    anim: Option<Box<Animation>>,
}
pub struct Sample {
    pub p: V,
    pub size: V,
    pub opacity: f32,
    pub arrow: f32,
    pub tint: Option<[f32; 4]>,
    pub interactive: bool,
    pub axes: [V; 3],
    pub(crate) lane: Option<Lane>,
}
// Unit vectors along the tile's local right, up and front face. Both the
// renderer and the collision pass need exactly the same basis.
pub fn axes(angle: f32, face: V) -> [V; 3] {
    let (s, c) = angle.sin_cos();
    let right = V(c, s, 0.);
    let up = V(-s, c, 0.);
    let z = V(0., 0., 1.);
    let tilt = |v: V| v - (face + z) * (face.dot(v) / (1. + face.2));
    [tilt(right), tilt(up), face]
}
pub const HIT_DEPTH: f32 = 0.90;

// ChroViewer's note-look-rotation.ts. These offsets affect the up axis
// carried between frames and can move the edge of the box across a blade.
const ROTATIONS: [V; 10] = [
    V(-0.9543871, -0.1183784, 0.2741019),
    V(0.7680854, -0.08805521, 0.6342642),
    V(-0.6780157, 0.306681, -0.6680131),
    V(0.1255014, 0.9398643, 0.3176546),
    V(0.365105, -0.3664974, -0.8557909),
    V(-0.8790653, -0.06244748, -0.4725934),
    V(0.01886305, -0.8065798, 0.5908241),
    V(-0.1455435, 0.8901445, 0.4318099),
    V(0.07651193, 0.9474725, -0.3105508),
    V(0.1306983, -0.2508438, -0.9591639),
];

impl Note {
    fn set_height(&mut self, h: f32) {
        if !self.no_gravity {
            self.p.1 = self.base_y + height_offset(h);
        }
    }
    // The jump clock rounds elapsed time before dividing by duration.
    // Calculating directly from the time left changes near-center crossings.
    pub(crate) fn elapsed(&self, time: f32, half: f32) -> f32 {
        (time as f64 - (self.t as f64 - half as f64)) as f32
    }
    // Time since the jump began. A map animation can replace this clock.
    fn jump_time(&self, time: f32, half: f32) -> f32 {
        self.anim
            .as_ref()
            .and_then(|a| a.clock(time))
            .filter(|_| time >= self.t - half)
            .map_or_else(|| self.elapsed(time, half), |k| 2. * half * k)
    }
    /// The speed of this note while the chart moves at `speed`.
    pub(crate) fn own_speed(&self, speed: f32) -> f32 {
        if self.custom_jump {
            self.speed
        } else {
            speed
        }
    }
    /// The note's place while the chart moves at `speed`.
    pub(crate) fn sample_at(&self, time: f32, head: V, speed: f32) -> Sample {
        self.at_speed(time, head, self.own_speed(speed))
    }
    /// Song time that decides when the note appears. The links of a chain
    /// all appear together with its start.
    pub(crate) fn appears_for(&self) -> f32 {
        if self.kind == Kind::Link {
            self.chain.0
        } else {
            self.t
        }
    }
    pub(crate) fn half_at_speed(&self, speed: f32) -> f32 {
        if self.variable_jump {
            jump_seconds(self.chart_half, self.speed, speed)
        } else {
            self.half
        }
    }
    pub fn turns(&self) -> bool {
        !self.no_look
            && !self.burst_head
            && matches!(self.kind, Kind::Tap | Kind::Both | Kind::Head | Kind::Tail)
    }
    pub fn sample(&self, time: f32) -> Sample {
        self.at_head(time, V(0., 1.6, 0.))
    }
    pub fn at_head(&self, time: f32, head: V) -> Sample {
        self.at_speed(time, head, self.speed)
    }
    // The note in its lane, before the map moves it or it turns.
    fn resting(&self, elapsed: f32, duration: f32, head: V, speed: f32) -> Sample {
        let u = (elapsed / duration).clamp(0., 2.);
        let v = (u * 2.).min(1.);
        let swap = if v < 0.5 {
            2. * v * v
        } else {
            1. - 2. * (1. - v).powi(2)
        };
        let avoid = if u < 0.5 {
            (0.5 - 0.5 * (u * std::f32::consts::TAU * 2.).cos())
                * self.flip
                * if self.flip > 0. { 0.45 } else { 0.15 }
        } else {
            0.
        };
        let y = if self.no_gravity {
            self.p.1
        } else {
            let half = duration as f64;
            let gravity = jump_gravity(self.p.1 - self.start.1, duration);
            let velocity = (gravity * duration) as f64;
            let t = (elapsed as f64).clamp(0., half * 2.);
            (self.start.1 as f64 + velocity * t - gravity as f64 * t * t * 0.5) as f32 + avoid
        };
        // The head offset is added at each end before the unclamped lerp.
        let depth = speed * duration;
        let lean = if self.still {
            0.
        } else {
            lanes::turned(head, -self.turn).2
        };
        let from = lean - (HIT_DEPTH + depth);
        let to = lean - (HIT_DEPTH - depth);
        let z = if elapsed < 0. {
            from + elapsed * 200.
        } else {
            (from as f64 + (to as f64 - from as f64) * (u * 0.5) as f64) as f32
        };
        let p = V(
            if v >= 1. {
                self.p.0
            } else {
                self.start.0 + (self.p.0 - self.start.0) * swap
            },
            y,
            z,
        );
        Sample {
            axes: [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)],
            p,
            size: V(1., 1., 1.),
            opacity: 1.,
            arrow: 1.,
            tint: None,
            interactive: true,
            lane: None,
        }
    }
    fn at_speed(&self, time: f32, head: V, speed: f32) -> Sample {
        let duration = self.half_at_speed(speed);
        let elapsed = self.jump_time(time, duration);
        let u = (elapsed / duration).clamp(0., 2.);
        let angle = self.angle
            * if self.no_look {
                1.
            } else {
                ((u * 4.).min(1.) * std::f32::consts::FRAC_PI_2).sin()
            };
        let mut sample = self.resting(elapsed, duration, head, speed);
        if let Some(a) = &self.anim {
            let anchor = V(self.p.0, self.p.1, elapsed.min(0.) * 200.);
            a.apply(time, elapsed / (duration * 2.), anchor, &mut sample);
        }
        let mut face = V(0., 0., 1.);
        // Chain heads and links share their path's orientation, even when
        // the head is far from the player's line of sight.
        if self.turns() {
            let way = sample.way(head);
            let nearest = if self.still {
                HIT_DEPTH + lanes::turned(head, -self.turn).2
            } else {
                HIT_DEPTH
            };
            let sight = V(way.0, way.1 * 0.2, way.2.max(nearest));
            face = face.mix(sight.unit(), u.min(1.)).unit();
        }
        sample.face(axes(angle, face));
        sample
    }
}
#[derive(PartialEq)]
pub struct Wall {
    pub(crate) replay_id: i32,
    pub(crate) replay_grid: [i32; 4],
    pub t: f32,
    pub end: f32,
    pub center: V,
    pub ext: V,
    pub fake: bool,
    pub(crate) turn: i32,
    overhead: bool,
    motion: Option<Box<WallMotion>>,
    // Bottom and height from the chart, before the player height offset.
    bottom: f32,
    rise: f32,
    limits: [bool; 2],
    spawn_ahead: f32,
}

impl Wall {
    pub(crate) fn spawn_ahead(&self) -> f32 {
        self.spawn_ahead
    }
    // Obstacles keep the jump offset of their spawn frame. The bottom cannot
    // drop below 0.1 m and the top is cut off at 3.1 m. Noodle walls skip
    // the lower limit, and a custom height also skips the upper one.
    fn set_height(&mut self, h: f32) {
        let mut y = self.bottom + height_offset(h);
        if self.limits[0] {
            y = y.max(0.1);
        }
        let mut rise = self.rise;
        if self.limits[1] {
            rise = rise.min(3.1 - y);
        }
        self.center.1 = y + rise * 0.5;
        self.ext.1 = rise.abs() * 0.5;
    }
}
fn height_offset(h: f32) -> f32 {
    ((h - 1.8) * 0.5).clamp(-0.2, 0.6)
}

#[derive(PartialEq)]
struct SpeedChange {
    time: f32,
    relative: f32,
    easing: i32,
}
// In beat-offset mode slower sections extend the jump. Faster sections
// preserve the initial duration. Fixed-duration jumps bypass both changes.
pub(crate) fn jump_seconds(half: f64, base: f32, speed: f32) -> f32 {
    (half / (speed.max(0.01) / base).min(1.) as f64) as f32
}
// Spawn uses the minimum speed ratio before the float conversion in
// ManualUpdate. The quotient itself rounds before adding moveDuration.
pub(crate) fn spawn_seconds(half: f64, base: f32, slowest: f32) -> f32 {
    0.5 + (half / (slowest.max(0.01) as f64 / base as f64).min(1.)) as f32
}
pub(crate) fn jump_gravity(height: f32, half: f32) -> f32 {
    (2. * height as f64 / (half as f64 * half as f64)) as f32
}
fn minimum_speed(changes: &[SpeedChange], base: f32) -> f32 {
    (base + changes.iter().map(|e| e.relative).fold(0., f32::min)).max(0.01)
}
/// The game's curves between two speed changes, by their number in the map
/// file. It ignores the sine, cubic, quart, quint and expo curves and holds
/// the old speed until the next change.
fn speed_curve(easing: i32, t: f32) -> f32 {
    let pow = |x: f32, y: f32| (x as f64).powf(y as f64) as f32;
    let sin = |x: f32| (x as f64).sin() as f32;
    let bounce = |t: f32| {
        if t < 372. / 1023. {
            7.5625 * t * t
        } else if t < 744. / 1023. {
            let t = t - 558. / 1023.;
            7.5625 * t * t + 0.75
        } else if t < 930. / 1023. {
            let t = t - 837. / 1023.;
            7.5625 * t * t + 0.9375
        } else {
            let t = t - 21. / 22.;
            7.5625 * t * t + 63. / 64.
        }
    };
    let third = std::f32::consts::PI * 2. / 3.;
    let ninth = std::f32::consts::PI * 4. / 9.;
    match easing {
        0 => t,
        1 => t * t,
        2 => 1. - (1. - t) * (1. - t),
        3 if t < 0.5 => 2. * t * t,
        3 => -1. + (4. - 2. * t) * t,
        19 => 1. - (1. - pow(t, 2.)).sqrt(),
        20 => (1. - pow(t - 1., 2.)).sqrt(),
        21 if t < 0.5 => (1. - (1. - pow(2. * t, 2.)).sqrt()) / 2.,
        21 => ((1. - pow(-2. * t + 2., 2.)).sqrt() + 1.) / 2.,
        22 => 2.70158 * t * t * t - 1.70158 * t * t,
        23 => 1. + 2.70158 * pow(t - 1., 3.) + 1.70158 * pow(t - 1., 2.),
        24 if t < 0.5 => pow(2. * t, 2.) * (7.189819 * t - 2.5949094) / 2.,
        24 => (pow(2. * t - 2., 2.) * (3.5949094 * (t * 2. - 2.) + 2.5949094) + 2.) / 2.,
        25..=27 if t == 0. || t == 1. => t,
        25 => -pow(2., 10. * t - 10.) * sin((t * 10. - 10.75) * third),
        26 => pow(2., -10. * t) * sin((t * 10. - 0.75) * third) + 1.,
        27 if t < 0.5 => -(pow(2., 20. * t - 10.) * sin((20. * t - 11.125) * ninth)) / 2.,
        27 => pow(2., -20. * t + 10.) * sin((20. * t - 11.125) * ninth) / 2. + 1.,
        28 => 1. - bounce(1. - t),
        29 => bounce(t),
        30 if t < 0.5 => (1. - bounce(1. - 2. * t)) / 2.,
        30 => (1. + bounce(2. * t - 1.)) / 2.,
        100 if t < 0.517 => 5.014 * t * t * t,
        100 => {
            let t = 1.665 * (t - 0.4) - 1.;
            1. + 2.70158 * pow(t, 3.) + 1.70158 * pow(t, 2.)
        }
        101 if t < 0.3 => 37.037 * t * t * t,
        101 => pow(2., -10. * (t - 0.2)) * sin(t * 10. * third) + 1.,
        102 if t < 372. / 1023. => 20.796 * t * t * t,
        102 => bounce(t),
        _ => 0.,
    }
}
fn speed_events(m: &J, tempo: &Tempo) -> Vec<SpeedChange> {
    let mut events: Vec<_> = list(&m["njsEvents"])
        .iter()
        .map(|node| {
            let d = data(m, node, "njsEventData", "i");
            (
                tempo.at(n(node, "b")),
                n(d, "d"),
                n(d, "p") == 1.,
                n(d, "e") as i32,
            )
        })
        .collect();
    if events.is_empty() {
        return Vec::new();
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![SpeedChange {
        time: 0.,
        relative: 0.,
        easing: 0,
    }];
    let mut last = 0.;
    for (time, delta, previous, easing) in events {
        if !previous {
            last = delta
        }
        out.push(SpeedChange {
            time,
            relative: last,
            easing,
        })
    }
    out
}
/// Notes per second over the chart, for the graph in the HUD.
#[derive(PartialEq, Default)]
pub struct DensityGraph {
    /// Time and height from the first note to the last. The busiest window reaches 5 / 6.
    pub points: Vec<(f32, f32)>,
    /// When the busiest window begins.
    pub peak: f32,
    pub key: u32,
}
impl DensityGraph {
    /// Count the notes in windows of equal length, about two seconds each.
    pub fn new(times: &[f32]) -> Self {
        let (Some(&first), Some(&last)) = (times.first(), times.last()) else {
            return Self::default();
        };
        let length = last - first;
        if !length.is_finite() || length <= 0. {
            return Self::default();
        }
        let windows = (length / 2.).ceil().clamp(8., 300.) as usize;
        let step = length / windows as f32;
        let mut notes = vec![0u32; windows];
        for time in times {
            notes[(((time - first) / step) as usize).min(windows - 1)] += 1;
        }
        // Several windows often share the highest count. The notes around them decide.
        let busiest = (0..windows)
            .rev()
            .max_by_key(|&i| {
                let near = &notes[i.saturating_sub(1)..(i + 2).min(windows)];
                (notes[i], near.iter().sum::<u32>())
            })
            .unwrap_or(0);
        let most = notes[busiest];
        let mut points = vec![(first, 0.)];
        points.extend(notes.iter().enumerate().map(|(i, &n)| {
            let middle = first + (i as f32 + 0.5) * step;
            (middle, n as f32 / (1.2 * most as f32))
        }));
        points.push((last, 0.));
        let key = points.iter().fold(0x811c9dc5u32, |key, point| {
            (key ^ point.1.to_bits()).wrapping_mul(0x01000193)
        });
        Self {
            points,
            peak: first + busiest as f32 * step,
            key,
        }
    }
}
#[derive(PartialEq)]
pub struct NoteArc {
    pub start: f32,
    pub end: f32,
    pub hand: usize,
    pub head: Option<usize>,
    pub tail: Option<usize>,
    // Degrees around the player, taken from the head of the arc.
    pub turn: i32,
    /// A note or the end of a chain sits at the start.
    pub held: bool,
    /// Whether a saber can pull it in. A map can turn this off.
    pub live: bool,
    // Height each end rises from and settles at, before the player height.
    rise: [(f32, f32); 2],
    lift: f32,
    // Speed and half jump that a map gives this arc.
    jump: Option<(f32, f32)>,
    anim: Option<Box<Animation>>,
    // XY in lane space, Z as a fraction of the travel distance.
    pub path: Box<[V]>,
}

/// An arc or chain as written in the chart, before it is tied to notes.
struct Slider<'a> {
    chain: bool,
    fake: bool,
    o: &'a J,
    head: &'a J,
    tail: &'a J,
    custom: &'a J,
    start: f32,
    end: f32,
    from: V,
    to: V,
}

// Bake cubic samples once. Normalized depth keeps the path valid at any NJS.
fn arc_path(
    (from, hd, mu, head): (V, i32, f32, bool),
    (to, td, tm, tail): (V, i32, f32, bool),
    bend: i32,
) -> Box<[V]> {
    let swing = |dir| {
        if dir == 8 {
            V(0., 0., 0.)
        } else {
            V(0., -1., 0.).rz(direction(dir).to_radians())
        }
    };
    let h = swing(hd);
    let t = swing(td);
    let a = V(from.0, from.1, 0.) + h * if head { 0.225 } else { 0.0225 };
    let b = V(to.0, to.1, 1.) - t * if tail { 0.225 } else { 0.0225 };
    let p = a + h * (2.5 * mu.clamp(-100., 100.));
    let q = b - t * (2.5 * tm.clamp(-100., 100.));
    const STEPS: usize = 40;
    let mut out = Vec::with_capacity(STEPS + 1);
    out.push(a);
    let mut cubic = |a: V, p: V, q: V, b: V| {
        for i in 1..=STEPS {
            let u = i as f32 / STEPS as f32;
            let v = 1. - u;
            out.push(
                a * (v * v * v) + p * (3. * v * v * u) + q * (3. * v * u * u) + b * (u * u * u),
            );
        }
    };
    let same_plane = (direction(hd) - direction(td)).abs() % 180. == 0.;
    if from.0 == to.0 && same_plane && matches!(bend, 1 | 2) {
        let side = if bend == 1 {
            V(h.1, -h.0, 0.)
        } else {
            V(-h.1, h.0, 0.)
        };
        let mid = a.mix(b, 0.5) + side * 2.5;
        let handle = |x: f32, y: f32, m: f32| {
            if (x - y).abs() < 0.00001 {
                0.
            } else {
                ((x - m).abs() + (y - m).abs()) * 0.25 * (x - y).signum()
            }
        };
        let delta = V(handle(p.0, q.0, mid.0), handle(p.1, q.1, mid.1), -0.15);
        cubic(a, p, mid + delta, mid);
        cubic(mid, mid - delta, q, b);
    } else {
        cubic(a, p, q, b);
    }
    out.into_boxed_slice()
}

#[derive(PartialEq, Default)]
pub struct Chart {
    tempo: Tempo,
    pub bounds: Option<(f32, f32)>,
    pub density: Vec<u32>,
    pub graph: DensityGraph,
    wall_half: f64,
    /// Jump times for the offsets a player can choose, from closest to furthest.
    offset_halves: [f64; 5],
    fixed_half: Option<f32>,
    pub notes: Vec<Note>,
    pub walls: Vec<Wall>,
    pub arcs: Vec<NoteArc>,
    pub count: usize,
    pub max_score: u64,
    pub lead: f32,
    pub speed: f32,
    pub noodle: bool,
    /// Only the right saber is in play.
    pub one_saber: bool,
    /// Mirrored for left-handed play.
    pub left: bool,
    /// Notes come from several directions.
    pub rotates: bool,
    /// Uses objects that Beat Saber 1.40 plays or scores differently.
    pub(crate) recent: bool,
    pub(crate) still: bool,
    changes: Vec<SpeedChange>,
    wall_ends: Vec<f32>,
    wall_padding: f32,
    pub(crate) fake_tail: f32,
    arc_ends: Vec<f32>,
}
impl Chart {
    pub fn skip(&self, t: f32, duration: f32, enabled: [bool; 2]) -> Option<(f32, bool)> {
        let (first, last) = self.bounds?;
        let intro = first - (self.lead + 0.5).max(2.);
        if enabled[0] && first > 5. && t < intro {
            return Some((intro, true));
        }
        if enabled[1] && duration - last >= 5. && t > last + 0.5 && t < duration - 1.5 {
            return Some((duration - 1.5, false));
        }
        None
    }
    pub fn beat_info(&self, beat: i32) -> (f32, f32) {
        let b = beat as f32;
        (self.tempo.at(b).max(0.), self.tempo.bpm_at(b))
    }
    pub fn beat_limit(&self, time: f32) -> i32 {
        let &(b, t, bpm) = self
            .tempo
            .0
            .iter()
            .rev()
            .find(|x| x.1 <= time)
            .unwrap_or(&self.tempo.0[0]);
        (b + (time - t) * bpm / 60.).floor().max(0.) as i32
    }

    pub(crate) fn changes_speed(&self) -> bool {
        !self.changes.is_empty()
    }
    pub fn speed_at(&self, time: f32) -> f32 {
        self.speed_known(time, time)
    }
    /// The speed at a time when only the changes up to `known` were read.
    pub(crate) fn speed_known(&self, time: f32, known: f32) -> f32 {
        if self.changes.is_empty() {
            return self.speed;
        }
        let end = self.changes.partition_point(|e| e.time <= known);
        if end == 0 {
            return self.speed;
        }
        let prev = &self.changes[end - 1];
        let mut delta = prev.relative;
        if let Some(next) = self.changes.get(end) {
            let u = ((time - prev.time) / (next.time - prev.time))
                .min(1.)
                .max(0.);
            delta += (next.relative - delta) * speed_curve(next.easing, u);
        }
        (self.speed + delta).max(0.01)
    }
    /// Sabers that are in play.
    pub fn blades<T>(&self, mut hands: [Option<T>; 2]) -> [Option<T>; 2] {
        if let Some(idle) = self.idle_hand() {
            hands[idle] = None;
        }
        hands
    }
    /// The hand without a saber in One saber charts.
    pub fn idle_hand(&self) -> Option<usize> {
        self.one_saber.then_some(usize::from(self.left))
    }
    /// How far the viewer's position moves a lane along itself. Beat Saber
    /// leaves the lanes in place in 90 and 360 degree charts.
    pub(crate) fn depth(&self, head: V, turn: i32) -> f32 {
        if self.still {
            0.
        } else {
            lanes::turned(head, -turn).2
        }
    }
    pub fn note_speed(&self, n: &Note, time: f32) -> f32 {
        n.own_speed(self.speed_at(time))
    }
    pub fn half_at(&self, n: &Note, time: f32) -> f32 {
        n.half_at_speed(self.speed_at(time))
    }
    pub fn sample(&self, n: &Note, time: f32, head: V) -> Sample {
        n.at_speed(time, head, self.note_speed(n, time))
    }
    // The path is baked in lane space. Follow each attached block through
    // its jump, without dragging the visible curve out to the distant
    // approach track or following a missed block behind the player.
    pub fn arc_offset(&self, note: &Note, anchor: V, time: f32, eye: V, speed: f32) -> V {
        let half = self.half_at(note, time);
        let t = time.clamp(note.t - half, note.t);
        let pace = self.note_speed(note, time);
        let duration = note.half_at_speed(pace);
        let p = note.resting(t - note.t + duration, duration, eye, pace).p;
        V(
            p.0 - anchor.0,
            p.1 - anchor.1,
            p.2 - (self.depth(eye, note.turn) - HIT_DEPTH - (note.t - t) * speed),
        )
    }
    pub fn arc_half(&self, arc: &NoteArc, time: f32) -> f32 {
        if let Some((_, half)) = arc.jump {
            return half;
        }
        // An arc does not take over a jump the map gave only to its note.
        arc.head
            .map(|i| &self.notes[i])
            .filter(|n| !n.custom_jump)
            .map_or_else(
                || self.wall_jump(self.speed_at(time)),
                |n| self.half_at(n, time),
            )
    }
    pub fn arc_speed(&self, arc: &NoteArc, time: f32) -> f32 {
        arc.jump
            .map_or_else(|| self.speed_at(time), |(speed, _)| speed)
    }
    pub(crate) fn arc_motion(
        &self,
        arc: &NoteArc,
        time: f32,
        jump: (f32, f32),
        eye: V,
    ) -> Option<ArcMotion> {
        let plane = self.depth(eye, arc.turn) - HIT_DEPTH;
        let anim = arc.anim.as_ref()?;
        Some(ArcMotion::new(
            anim,
            time,
            (arc.start, arc.end),
            jump,
            plane,
        ))
    }
    pub fn arc_lift(&self, arc: &NoteArc) -> f32 {
        arc.lift
    }
    /// How far each end is moved by a note that skips its rise, and how high
    /// it still has to rise once its jump begins. A map moves an arc on its
    /// own, so a moved note does not drag it along.
    pub fn arc_ends(&self, arc: &NoteArc, time: f32, eye: V, speed: f32) -> [(V, f32); 2] {
        let last = arc.path.len() - 1;
        let end = |note: Option<usize>, point: usize, (floor, top): (f32, f32)| {
            match note.map(|i| &self.notes[i]) {
                // The offset already contains the player height.
                Some(n) if n.no_gravity => {
                    let moved = self.arc_offset(n, arc.path[point], time, eye, speed);
                    (moved - V(0., arc.lift, 0.), 0.)
                }
                _ => (V::ZERO, top + arc.lift - floor),
            }
        };
        [
            end(arc.head, 0, arc.rise[0]),
            end(arc.tail, last, arc.rise[1]),
        ]
    }
    /// Places the notes for a replay that saved one jump time. A time that fits
    /// one of the game's beat offsets came from that setting, where slower
    /// sections of the chart make the jump longer. Any other time stays fixed.
    /// Fixed times come in steps of 50 ms. A saved time that fits both settings
    /// is ambiguous and counts as fixed.
    pub fn place_recorded(&mut self, saved: Option<f32>, height: impl Fn(f32) -> f32) {
        let steps = |half: f32| half / 0.05;
        let fixed = |half: f32| (steps(half) - steps(half).round()).abs() < 0.0005;
        let offset = saved.filter(|&half| self.changes_speed() && !fixed(half));
        let offset = offset.and_then(|saved| {
            self.offset_halves
                .into_iter()
                .find(|&half| (half as f32 - saved).abs() < 0.00001)
        });
        let Some(half) = offset else {
            return self.place(saved, height);
        };
        self.wall_half = half;
        for note in self.notes.iter_mut().filter(|n| !n.custom_jump) {
            note.chart_half = half;
        }
        self.place(None, height);
    }
    /// Configure a freshly loaded chart. Explicit per-note Noodle jumps take precedence.
    pub fn place(&mut self, fixed: Option<f32>, height: impl Fn(f32) -> f32) {
        self.fixed_half = fixed;
        self.lead = if self.arcs.is_empty() {
            0.
        } else {
            0.5 + fixed.unwrap_or(self.wall_half as f32)
        };
        self.fake_tail = 0.3;
        let slowest = minimum_speed(&self.changes, self.speed);
        for note in &mut self.notes {
            note.half = fixed
                .filter(|_| !note.custom_jump)
                .unwrap_or(note.chart_half as f32);
            note.variable_jump = !self.changes.is_empty() && fixed.is_none() && !note.custom_jump;
            note.spawn_ahead = if note.variable_jump {
                spawn_seconds(note.chart_half, note.speed, slowest)
            } else {
                0.5 + note.half
            };
            self.lead = self.lead.max(note.spawn_ahead);
            if note.fake {
                self.fake_tail = self.fake_tail.max(note.half)
            }
            let h = height(note.t - note.spawn_ahead);
            note.set_height(h);
        }
        let ahead =
            0.5 + fixed.unwrap_or_else(|| jump_seconds(self.wall_half, self.speed, slowest));
        for arc in &mut self.arcs {
            let ahead = arc.jump.map_or(ahead, |(_, half)| 0.5 + half);
            self.lead = self.lead.max(ahead);
            arc.lift = height_offset(height(arc.start - ahead));
        }
        for wall in &mut self.walls {
            let jump = wall.motion.as_ref().and_then(|m| m.jump);
            wall.spawn_ahead = jump.map_or(ahead, |j| 0.5 + j.1);
            wall.set_height(height(wall.t - wall.spawn_ahead));
        }
    }
    pub fn wall_jump(&self, speed: f32) -> f32 {
        self.fixed_half
            .unwrap_or_else(|| jump_seconds(self.wall_half, self.speed, speed))
    }
    // Prefix maxima keep long overlapping objects alive while skipping expired groups.
    pub fn wall_range(&self, from: f32, to: f32) -> std::ops::Range<usize> {
        self.wall_ends.partition_point(|&end| end < from)..self.walls.partition_point(|w| w.t <= to)
    }
    pub(crate) fn nearby_walls(&self, t: f32, before: f32, after: f32) -> std::ops::Range<usize> {
        let pad = if self.wall_padding > 0. {
            self.wall_padding
                .max(self.wall_jump(self.speed_at(t)) + 0.5)
        } else {
            0.
        };
        self.wall_range(t - before.max(pad), t + after.max(pad))
    }
    pub fn active_arcs(&self, time: f32) -> &[NoteArc] {
        let start = self.arc_ends.partition_point(|&end| end < time);
        let stop = self
            .arcs
            .partition_point(|arc| arc.start <= time + self.lead);
        &self.arcs[start.min(stop)..stop]
    }
    /// Highest scoreable note rate within a rolling window, in notes per second.
    pub fn peak_nps(&self, window_seconds: f32) -> f32 {
        if !window_seconds.is_finite() || window_seconds <= 0. {
            return 0.;
        }
        let scoreable = |note: &Note| !note.fake && note.kind != Kind::Bomb;
        let (mut left, mut active, mut peak) = (0, 0, 0);
        for right in 0..self.notes.len() {
            if !scoreable(&self.notes[right]) {
                continue;
            }
            active += 1;
            while self.notes[right].t - self.notes[left].t > window_seconds {
                if scoreable(&self.notes[left]) {
                    active -= 1;
                }
                left += 1;
            }
            peak = peak.max(active);
        }
        peak as f32 / window_seconds
    }
}
/// The height a replay had saved when an object spawned at `time`. Objects due
/// before the song starts spawn in the last frame at time zero, before that
/// frame updates the height.
pub(crate) fn spawn_height(heights: &[(f32, f32)], time: f32) -> Option<f32> {
    let end = heights.partition_point(|h| h.0 <= time.max(0.));
    let end = if time < 0. {
        end.saturating_sub(1)
    } else {
        end
    };
    heights.get(end.saturating_sub(1)).map(|h| h.1)
}
// Only newly spawned notes pick up the measured height. Ducking under
// overhead obstacles must not pull the next notes toward the floor.
pub struct HeightTracker {
    height: f32,
    weight: f32,
    spawns: Vec<(f32, usize)>,
    next: usize,
    wall_spawns: Vec<(f32, usize)>,
    next_wall: usize,
    wall: usize,
    resume: f32,
}
impl HeightTracker {
    const RISE: f32 = 16.;
    const FALL: f32 = 2.;
    const RESPONSE: f32 = 4.;
    const DECAY: f32 = 0.9;
    fn gain(delta: f32) -> f32 {
        if delta > 0. {
            Self::RISE
        } else {
            Self::FALL
        }
    }

    pub fn momentum(&self) -> f32 {
        self.weight
    }
    pub fn current_height(&self) -> f32 {
        self.height
    }
    // The first saber callback can follow one detector update at song time
    // zero. From rest, change = 4 * gain * (eye_error * dt)^2 with the
    // sign of eye_error. Recover just the initial momentum before any cuts.
    pub fn restore_startup(&mut self, first_height: f32) {
        let change = first_height - self.height;
        self.weight = Self::DECAY
            * change.signum()
            * (change.abs() * Self::gain(change) / Self::RESPONSE).sqrt();
        self.height = first_height;
    }
    pub fn new(c: &Chart, height: f32) -> Self {
        let mut spawns: Vec<_> = c
            .notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.t - n.spawn_ahead, i))
            .collect();
        spawns.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut wall_spawns: Vec<_> = c
            .walls
            .iter()
            .enumerate()
            .map(|(i, w)| (w.t - w.spawn_ahead, i))
            .collect();
        wall_spawns.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        Self {
            height,
            weight: 0.,
            spawns,
            next: 0,
            wall_spawns,
            next_wall: 0,
            wall: 0,
            resume: 0.,
        }
    }
    pub fn update(&mut self, c: &mut Chart, t: f32, dt: f32, eye_y: f32, walls: bool) {
        while let Some(&(time, i)) = self.spawns.get(self.next) {
            if time > t {
                break;
            }
            c.notes[i].set_height(self.height);
            self.next += 1;
        }
        while let Some(&(time, i)) = self.wall_spawns.get(self.next_wall) {
            if time > t {
                break;
            }
            c.walls[i].set_height(self.height);
            self.next_wall += 1;
        }
        if walls {
            while let Some(w) = c.walls.get(self.wall) {
                if w.t > t + 0.5 {
                    break;
                }
                if w.overhead && !w.fake {
                    self.resume = self.resume.max(w.end + 0.5)
                }
                self.wall += 1;
            }
        }
        // A detector update runs before the first tracked pose. At that
        // point the local eye position is still the zero vector.
        if t < self.resume || !eye_y.is_finite() || eye_y < 0. {
            return;
        }
        let delta = eye_y + 0.1 - self.height;
        let dt = dt.clamp(0., 0.3);
        let dt = dt as f64;
        self.weight = (self.weight as f64 + delta as f64 * dt * Self::gain(delta) as f64) as f32;
        let blend = (dt * self.weight.abs() as f64 * Self::RESPONSE as f64
            / (1. + 0.1f32 as f64 * t as f64)) as f32;
        let target = (eye_y + 0.1) as f64;
        self.height = (self.height as f64
            + (target - self.height as f64) * blend.clamp(0., 1.) as f64)
            as f32;
        self.weight *= Self::DECAY;
    }
}
/// Noodle Extensions only acts on charts that require it. In any other chart,
/// even one that suggests it, the game ignores this data. Chroma's colors stay.
fn drop_noodle_data(map: &mut J) {
    const COLOR: [&str; 2] = ["color", "_color"];
    fn keep(o: &mut J, keys: &[&str]) {
        if let Some(o) = o.as_object_mut() {
            o.retain(|k, _| keys.contains(&k.as_str()) || COLOR.contains(&k.as_str()));
        }
    }
    for key in [
        "_notes",
        "colorNotes",
        "bombNotes",
        "_obstacles",
        "obstacles",
        "_sliders",
        "sliders",
        "burstSliders",
        "colorNotesData",
        "bombNotesData",
        "obstaclesData",
    ] {
        for o in map
            .get_mut(key)
            .and_then(J::as_array_mut)
            .into_iter()
            .flatten()
        {
            for custom in ["customData", "_customData"] {
                let Some(custom) = o.get_mut(custom) else {
                    continue;
                };
                keep(custom, &["track", "_track", "animation", "_animation"]);
                for animation in ["animation", "_animation"] {
                    if let Some(animation) = custom.get_mut(animation) {
                        keep(animation, &[]);
                    }
                }
            }
        }
    }
    for custom in ["customData", "_customData"] {
        let Some(custom) = map.get_mut(custom).and_then(J::as_object_mut) else {
            continue;
        };
        custom.retain(|k, _| !k.starts_with("fake"));
        for events in ["customEvents", "_customEvents"] {
            let Some(events) = custom.get_mut(events).and_then(J::as_array_mut) else {
                continue;
            };
            events.retain(|e| matches!(s(e, "t|_type"), "AnimateTrack" | "AssignPathAnimation"));
            for event in events {
                for data in ["d", "_data"] {
                    if let Some(data) = event.get_mut(data) {
                        keep(
                            data,
                            &[
                                "track",
                                "_track",
                                "duration",
                                "_duration",
                                "easing",
                                "_easing",
                                "repeat",
                            ],
                        );
                    }
                }
            }
        }
    }
}
fn grid(x: f32, y: f32, noodle: bool) -> V {
    // Noodle Extensions uses one linear relationship for the jump
    // apex of all rows, including fractional and out-of-grid positions.
    if noodle {
        return V((x - 1.5) * 0.6, 0.858333 + 0.525 * y, -HIT_DEPTH);
    }
    let x = if x >= 1000. {
        x / 1000. - 2.5
    } else if x <= -1000. {
        x / 1000. - 0.5
    } else {
        x - 1.5
    };
    let y = if y.abs() >= 1000. { y / 1000. - 1. } else { y };
    V(
        x * 0.6,
        if y == 1. {
            1.4
        } else if y == 2. {
            1.9
        } else {
            0.85 + y * 0.6
        },
        -HIT_DEPTH,
    )
}
pub(crate) fn direction(d: i32) -> f32 {
    match d {
        0 => -180.,
        2 => -90.,
        3 => 90.,
        4 => -135.,
        5 => 135.,
        6 => -45.,
        7 => 45.,
        1000..=1999 => 1360. - d as f32,
        // Mapping Extensions dots with a rotation.
        2000..=2360 => 2000. - d as f32,
        _ => 0.,
    }
}
fn data<'a>(m: &'a J, o: &'a J, k: &str, i: &str) -> &'a J {
    if m[k].is_array() {
        &m[k][n(o, i) as usize]
    } else {
        o
    }
}
// Explain why a chart has nothing to play. Light shows are intentional, while
// objects or formats the loader could not use are reported as unsupported.
fn unplayable(m: &J, diff: &Diff) -> &'static str {
    const OBJECTS: [&str; 10] = [
        "_notes",
        "_obstacles",
        "_sliders",
        "colorNotes",
        "bombNotes",
        "obstacles",
        "sliders",
        "burstSliders",
        "arcs",
        "chains",
    ];
    let lit = |m: &J| {
        // Legacy event type 100 changes the tempo.
        list(&m["_events"]).iter().any(|e| n(e, "_type") != 100.)
            || [
                "basicBeatmapEvents",
                "colorBoostBeatmapEvents",
                "lightColorEventBoxGroups",
                "lightRotationEventBoxGroups",
                "lightTranslationEventBoxGroups",
                "vfxEventBoxGroups",
                "basicEvents",
                "colorBoostEvents",
                "eventBoxGroups",
            ]
            .iter()
            .any(|k| !list(&m[*k]).is_empty())
    };
    if OBJECTS.iter().any(|k| !list(&m[*k]).is_empty()) {
        "Unsupported chart, Pulsecut could not read its notes"
    } else if lit(m)
        || diff
            .lights
            .as_ref()
            .and_then(|file| read(file).ok())
            .is_some_and(|m| lit(&m))
    {
        "Light show, no notes to play"
    } else if OBJECTS.iter().any(|k| m[*k].is_array()) {
        "Empty chart, no notes or lights"
    } else {
        "Unsupported chart, unknown format"
    }
}
pub fn load(song: &Song, index: usize) -> Result<Chart> {
    load_for(song, index, lanes::Rules::of(song.version(index, false)))
}
/// Loads a chart with the rules the player chose.
pub(crate) fn load_for(song: &Song, index: usize, rules: lanes::Rules) -> Result<Chart> {
    load_timed(song, index, 1., rules)
}

// Rebuild from the original beats, so walls, links, arcs, jumps and NJS
// changes all use the same clock. Only replay comparison requests a scale.
pub(crate) fn load_timed(
    song: &Song,
    index: usize,
    scale: f64,
    rules: lanes::Rules,
) -> Result<Chart> {
    let diff = &song.diffs[index];
    let rotates = matches!(diff.label.split(' ').next(), Some("90Degree" | "360Degree"));
    let mut m = read(&diff.file)?;
    if !diff.noodle {
        drop_noodle_data(&mut m);
    }
    let mut tempo = Tempo::new(song, &m)?;
    if scale != 1. {
        ensure!(
            (0.9999..=1.0001).contains(&scale)
                && tempo
                    .0
                    .iter()
                    .all(|&(beat, time, _)| beat == 0. && time == 0.),
            "Replay timing requires constant tempo and zero offset"
        );
        for point in &mut tempo.0 {
            point.2 = (point.2 as f64 / scale) as f32;
        }
    }
    let changes = speed_events(&m, &tempo);
    let slowest = minimum_speed(&changes, diff.speed);
    let stored_walls = m["obstaclesData"].is_array();
    let cd = get(&m, "customData|_customData");
    let old = m["_notes"].is_array() && !m["colorNotes"].is_array() && !m["bombNotes"].is_array();
    let loader = noodle::Loader::new(cd, &tempo, old);
    let turns = lanes::Turns::new(&m, rules.early);
    let mut link_ids = std::collections::HashMap::new();
    // The parts notes and chain links share. The caller fills in the rest.
    let plain = |o: &J, c: &J, beat: f32, p: V| {
        let flag = |k: &str| get(c, k).as_bool() == Some(true);
        let speed = num(
            get(c, "noteJumpMovementSpeed|_noteJumpMovementSpeed"),
            diff.speed,
        )
        .max(0.01);
        let offset = num(
            get(c, "noteJumpStartBeatOffset|_noteJumpStartBeatOffset"),
            diff.offset,
        );
        let custom_jump = !get(c,"noteJumpMovementSpeed|_noteJumpMovementSpeed|noteJumpStartBeatOffset|_noteJumpStartBeatOffset").is_null();
        let variable_jump = !changes.is_empty() && !custom_jump;
        let bpm = if variable_jump {
            (song.bpm as f64 / scale) as f32
        } else {
            tempo.bpm_at(beat)
        };
        let chart_half = base_jump(speed, offset, bpm);
        let half = chart_half as f32;
        let turn = turns.of(o, c);
        Note {
            t: tempo.at(beat),
            p,
            base_y: p.1,
            grid: [0; 2],
            direction: 8,
            turn,
            still: rotates && !rules.lean,
            hand: 0,
            angle: 0.,
            any: true,
            kind: Kind::Tap,
            fake: old && flag("_fake") || flag("uninteractable") || c["_interactable"] == false,
            speed,
            half,
            link_window: 0.,
            chain: (0., 0),
            burst_head: false,
            arc_head: false,
            custom_jump,
            variable_jump,
            chart_half,
            spawn_ahead: if variable_jump {
                spawn_seconds(chart_half, speed, slowest)
            } else {
                0.5 + half
            },
            start: p,
            flip: 0.,
            no_gravity: flag("disableNoteGravity|_disableNoteGravity"),
            no_look: flag("disableNoteLook|_disableNoteLook"),
            ignore_bad: [
                flag("disableBadCutDirection"),
                flag("disableBadCutSaberType"),
                flag("disableBadCutSpeed"),
            ],
            link: None,
            custom_direction: false,
            anim: loader.animation(c, turn),
        }
    };
    let mut notes = vec![];
    for (src, key, bomb, fake) in [
        (&m, "_notes", false, false),
        (&m, "colorNotes", false, false),
        (&m, "bombNotes", true, false),
        (cd, "fakeColorNotes", false, true),
        (cd, "fakeBombNotes", true, true),
    ] {
        // Some editors leave a full legacy copy alongside the modern arrays.
        if key == "_notes" && (m["colorNotes"].is_array() || m["bombNotes"].is_array()) {
            continue;
        }
        for o in list(&src[key]) {
            let d = data(
                &m,
                o,
                if bomb {
                    "bombNotesData"
                } else {
                    "colorNotesData"
                },
                "i",
            );
            let hand = n(d, "c|_type") as usize;
            let bomb = bomb || hand == 3;
            if !bomb && hand > 1 {
                continue;
            }
            let c = get(d, "customData|_customData");
            let coords = get(c, "coordinates|_position");
            let x = num(&coords[0], n(d, "x|_lineIndex") - 2.) + 2.;
            let y = num(&coords[1], n(d, "y|_lineLayer"));
            let mut p = grid(x, y, diff.noodle);
            if !diff.noodle && coords[1].is_number() {
                p.1 = 0.85 + y * 0.6;
            }
            let dir = n(d, "d|_cutDirection") as i32;
            let angle = num(&c["_cutDirection"], direction(dir) + n(d, "a"));
            let turned_dot = (2000..=2360).contains(&dir);
            // Noodle turns the arrow of a version 2 note from a downward one.
            let turned_arrow = diff.noodle && c["_cutDirection"].is_number() && dir != 8;
            let link = c["link"].as_str().filter(|k| !k.is_empty()).map(|k| {
                let id = link_ids.len() as u32;
                *link_ids.entry(k).or_insert(id)
            });
            let base = plain(o, c, n(o, "b|_time"), p);
            notes.push(Note {
                grid: [n(d, "x|_lineIndex") as i32, n(d, "y|_lineLayer") as i32],
                direction: if turned_arrow && !turned_dot { 1 } else { dir },
                hand: hand.min(1),
                angle: angle.to_radians(),
                any: dir == 8 || turned_dot,
                kind: if bomb { Kind::Bomb } else { Kind::Tap },
                fake: fake || base.fake,
                link,
                custom_direction: c["_cutDirection"].is_number() || turned_dot,
                ..base
            });
        }
    }
    let mut sliders = vec![];
    for (chain, fake, objects) in [
        (false, false, get(&m, "sliders|arcs|_sliders")),
        (true, false, get(&m, "burstSliders|chains|_burstSliders")),
        (true, true, &cd["fakeBurstSliders"]),
    ] {
        for o in list(objects) {
            let [head, tail] = if chain {
                [("colorNotesData", "i"), ("chainsData", "ci")]
            } else {
                [("colorNotesData", "hi"), ("colorNotesData", "ti")]
            }
            .map(|(list, index)| data(&m, o, list, index));
            let custom = get(o, "customData|_customData");
            let coords = get(custom, "coordinates|_position");
            let tail_coords = get(custom, "tailCoordinates|_tailPosition");
            sliders.push(Slider {
                chain,
                fake,
                o,
                head,
                tail,
                custom,
                start: tempo.at(n(o, "b|hb|_headTime")),
                end: tempo.at(n(o, "tb|_tailTime")),
                from: grid(
                    num(&coords[0], n(head, "x|_headLineIndex") - 2.) + 2.,
                    num(&coords[1], n(head, "y|_headLineLayer")),
                    diff.noodle,
                ),
                to: grid(
                    num(&tail_coords[0], n(tail, "tx|_tailLineIndex|x") - 2.) + 2.,
                    num(&tail_coords[1], n(tail, "ty|_tailLineLayer|y")),
                    diff.noodle,
                ),
            });
        }
    }
    // On the same beat Beat Saber takes arcs first, and chains first in
    // version 4 charts. The last one decides how a shared head scores.
    if m["chainsData"].is_array() || m["arcsData"].is_array() {
        sliders.sort_by_key(|s| !s.chain);
    }
    let mut slider_times: Vec<_> = sliders.iter().flat_map(|s| [s.start, s.end]).collect();
    slider_times.sort_by(f32::total_cmp);
    notes.sort_by(|a, b| a.t.total_cmp(&b.t));
    // Left-handed play works some pairs out again after mirroring. Beat Saber
    // never gets to the last notes of each color there.
    let last = [0, 1].map(|hand| {
        notes
            .iter()
            .rfind(|n| n.hand == hand && n.kind != Kind::Bomb)
            .map_or(0., |n| n.t)
    });
    let mut i = 0;
    while i < notes.len() {
        let j = notes.partition_point(|x| x.t <= notes[i].t + 0.001);
        let group = &mut notes[i..j];
        // A pair of same-color notes may share one tilted cut window. It
        // replaces the angle offsets written in the chart.
        for hand in 0..2 {
            let mut pair = group
                .iter_mut()
                .filter(|n| n.hand == hand && n.kind != Kind::Bomb && !n.fake);
            let (Some(a), Some(b), None) = (pair.next(), pair.next(), pair.next()) else {
                continue;
            };
            let (guide, other) = if a.any { (b, a) } else { (a, b) };
            if guide.custom_direction
                || other.custom_direction
                || (guide.direction != other.direction && !other.any)
            {
                continue;
            }
            // Window angles are measured on the uniform lane grid, before
            // player height and the compressed upper rows affect placement.
            let delta = V(
                guide.grid[0] as f32 - other.grid[0] as f32,
                guide.grid[1] as f32 - other.grid[1] as f32,
                0.,
            );
            let axis = if guide.any {
                90.
            } else {
                direction(guide.direction) - 90.
            };
            let mut tilt =
                (delta.1.atan2(delta.0).to_degrees() - axis + 90.).rem_euclid(180.) - 90.;
            // Side by side dots turn either way, depending on which comes first.
            if guide.any && delta.1 == 0. && delta.0 < 0. {
                tilt = 90.;
            }
            if guide.any || tilt.abs() <= 40. {
                guide.angle = (direction(guide.direction) + tilt).to_radians();
                // Beat Saber pairs notes again after mirroring, so the dot leans
                // the same way for left-handed play. The mirror negates this.
                let extra = if !other.any || !(4..=7).contains(&guide.direction) {
                    0.
                } else if rules.left && guide.t < last[hand] - 0.001 {
                    -45.
                } else {
                    45.
                };
                other.angle = (direction(other.direction) + tilt + extra).to_radians();
            }
        }
        for k in 0..group.len() {
            let p = group[k].p;
            let rank = group
                .iter()
                .filter(|x| (x.p.0 - p.0).abs() < 0.0001 && x.p.1 < p.1)
                .count();
            group[k].start.1 = 0.25 + rank as f32 * 0.6;
        }
        // Two crossed notes swap lanes on the way in. Beat Saber leaves them
        // alone when an arc or chain starts or ends there, Noodle does not.
        let near = slider_times.partition_point(|&x| x < group[0].t - 0.001);
        let slider = slider_times
            .get(near)
            .is_some_and(|&x| x <= group[0].t + 0.001);
        let mut colored = group.iter_mut().filter(|x| x.kind != Kind::Bomb);
        if let (Some(a), Some(b), None) = (colored.next(), colored.next(), colored.next()) {
            let dx = a.p.0 - b.p.0;
            if (diff.noodle || !slider)
                && a.hand != b.hand
                && (a.hand == 0 && dx > 0. || a.hand == 1 && dx < 0.)
            {
                let dy = a.p.1 - b.p.1;
                // In the same row the right note goes over the left one. That is
                // decided after mirroring, so left-handed play swaps the two.
                let side = if dx * dy < 0.
                    || dy == 0. && rules.left && a.t < last[0].max(last[1]) - 0.001
                {
                    -dx.signum()
                } else {
                    dx.signum()
                };
                a.start.0 = b.p.0;
                b.start.0 = a.p.0;
                a.flip = side;
                b.flip = -side;
            }
        }
        for note in group {
            if let Some([x, y]) = note.anim.as_ref().and_then(|a| a.flip) {
                if let Some(x) = x {
                    note.start.0 = x
                }
                if let Some(y) = y {
                    note.flip = y
                }
            }
        }
        i = j;
    }
    let own_jump = |c: &J, beat: f32| {
        let speed = get(c, "noteJumpMovementSpeed|_noteJumpMovementSpeed");
        let offset = get(c, "noteJumpStartBeatOffset|_noteJumpStartBeatOffset");
        (!speed.is_null() || !offset.is_null()).then(|| {
            let speed = num(speed, diff.speed).max(0.01);
            let half = base_jump(speed, num(offset, diff.offset), tempo.bpm_at(beat));
            (speed, half as f32)
        })
    };
    let mut walls = vec![];
    let mut wall_padding: f32 = 0.;
    for (fake, objects) in [
        (false, get(&m, "obstacles|_obstacles")),
        (true, &cd["fakeObstacles"]),
    ] {
        for o in list(objects) {
            let d = data(&m, o, "obstaclesData", "i");
            let b = n(o, "b|_time");
            let t = tempo.at(b);
            let end = tempo.at(b + n(d, "d|_duration"));
            let c = get(d, "customData|_customData");
            let pos = get(c, "coordinates|_position");
            let size = get(c, "size|_scale");
            let x = num(&pos[0], n(d, "x|_lineIndex") - 2.);
            let mut layer = if n(d, "_type") == 1. { 2. } else { n(d, "y") };
            // The game puts version 4 walls on unknown layers at the bottom.
            let top = if stored_walls && rules.tall { 4. } else { 2. };
            if stored_walls && !(0. ..=top).contains(&layer) {
                layer = 0.;
            }
            let y = num(&pos[1], layer);
            let w = num(&size[0], n(d, "w|_width")) * 0.6;
            // Noodle subtracts both widths when it mirrors a wall that has a
            // custom width but no custom position.
            let shift = if rules.left
                && diff.noodle
                && size[0].is_number()
                && !pos[0].is_number()
                && n(d, "w|_width").abs() < 1000.
            {
                n(d, "w|_width") * 0.6
            } else {
                0.
            };
            let h = num(&size[1], num(&d["h"], 5. - y)) * 0.6;
            let custom = diff.noodle && c.is_object() || !pos.is_null() || !size.is_null();
            let grid_row = (0. ..=top).contains(&y);
            let limits = [!custom && grid_row, size[1].is_null() && grid_row];
            let turn = turns.of(o, c);
            let anim = loader.animation(c, turn);
            let jump = own_jump(c, b);
            let depth = size[2].as_f64().map(|v| v as f32 * 0.3);
            let motion = (anim.is_some() || jump.is_some() || depth.is_some()).then(|| {
                wall_padding = wall_padding.max(jump.map_or(0., |j| j.1) + 0.5);
                Box::new(WallMotion { anim, jump, depth })
            });
            walls.push(Wall {
                motion,
                replay_grid: [
                    n(d, "x|_lineIndex") as i32,
                    layer as i32,
                    n(d, "w|_width") as i32,
                    num(&d["h"], 5. - layer) as i32,
                ],
                // The mod adds ten times the item type here, and every obstacle
                // has type 0 in this game version.
                replay_id: n(d, "x|_lineIndex") as i32 * 100 + n(d, "w|_width") as i32,
                t,
                end,
                center: V(x * 0.6 + w * 0.5 + shift, 0.1 + y * 0.6 + h * 0.5, 0.),
                ext: V(w.abs() * 0.49, h.abs() * 0.5, (end - t) * diff.speed * 0.5),
                fake: fake
                    || old && c["_fake"] == true
                    || c["uninteractable"] == true
                    || c["_interactable"] == false,
                turn,
                overhead: y == 2.,
                bottom: 0.1 + y * 0.6,
                rise: h,
                limits,
                spawn_ahead: 0.,
            });
        }
    }
    let mut links = vec![];
    let mut arcs = vec![];
    for &Slider {
        chain,
        fake,
        o,
        head,
        tail,
        custom,
        start,
        end,
        from,
        to,
    } in &sliders
    {
        // Ends match every note in their place, whatever its color.
        let find = |time: f32, pos: V| -> Vec<usize> {
            let idx = notes.partition_point(|x: &Note| x.t < time - 0.001);
            notes[idx..]
                .iter()
                .take_while(|x| x.t <= time + 0.001)
                .enumerate()
                .filter(|(_, x)| x.fake == fake && x.kind != Kind::Bomb && (x.p - pos).len() < 0.01)
                .map(|(k, _)| idx + k)
                .collect()
        };
        let firsts = find(start, from);
        let lasts = if end - start > 0.001 {
            find(end, to)
        } else {
            vec![]
        };
        let (first, last) = (firsts.first().copied(), lasts.first().copied());
        for h in firsts {
            let note = &mut notes[h];
            note.kind = match note.kind {
                Kind::Tail | Kind::Both => Kind::Both,
                Kind::Head if chain && rules.heads => Kind::Head,
                _ if chain => Kind::Chain,
                _ => Kind::Head,
            };
            note.burst_head |= chain;
            note.arc_head |= !chain;
        }
        for t in lasts {
            notes[t].kind = match notes[t].kind {
                Kind::Head | Kind::Both | Kind::Chain => Kind::Both,
                _ => Kind::Tail,
            };
        }
        let hand = n(head, "c|_colorType|_type") as usize;
        if hand > 1 {
            continue;
        }
        if chain {
            // The head is the first slice, so one slice has no links.
            let count = n(tail, "sc|c|_sliceCount").clamp(1., 512.) as usize;
            let squish = n(tail, "s|_squishAmount");
            let squish = if squish < 0.001 { 1. } else { squish };
            let head_angle =
                direction(n(head, "d|_headCutDirection|_cutDirection") as i32).to_radians();
            let head_dir = V(head_angle.sin(), -head_angle.cos(), 0.);
            let tail_rel = to - from;
            let inter = head_dir * (tail_rel.len() * 0.5);
            let [x, y] = ["x|_headLineIndex", "y|_headLineLayer"].map(|k| n(head, k) as i32);
            let [tail_x, tail_y] =
                ["tx|_tailLineIndex", "ty|_tailLineLayer"].map(|k| n(tail, k) as i32);
            // Links rise from the height their head starts at. A chain keeps
            // its links when it has no head note.
            let floor = first.map_or(0.25 + y as f32 * 0.6, |h| notes[h].start.1);
            let base = plain(o, custom, n(o, "b|_headTime"), from);
            let order = links.len();
            for j in 1..count {
                let u = j as f32 / (count - 1) as f32;
                let t = u * squish;
                let q = 1. - t;
                let p = from + inter * (2. * q * t) + tail_rel * (t * t);
                let tangent = inter * (2. * q) + (tail_rel - inter) * (2. * t);
                links.push(Note {
                    // The game keeps full precision until the final time.
                    t: (start as f64 + (end as f64 - start as f64) * u as f64) as f32,
                    p,
                    base_y: p.1,
                    start: V(p.0, floor, p.2),
                    grid: if j + 1 == count {
                        [tail_x, tail_y]
                    } else {
                        [x, y]
                    },
                    hand,
                    angle: std::f32::consts::FRAC_PI_2 + tangent.1.atan2(tangent.0),
                    kind: Kind::Link,
                    fake: fake || base.fake,
                    link_window: u * ((end - start) * 0.5),
                    chain: (start, order + j),
                    ..base.clone()
                });
            }
        } else if end > start {
            // An arc can start or end in empty space. Each end supplies
            // its fixed swing component independently.
            let v4 = m["arcsData"].is_array();
            let meta = data(&m, o, "arcsData", "ai");
            let dir = |value: &J, index: Option<usize>| {
                value
                    .as_i64()
                    .map(|x| x as i32)
                    .unwrap_or_else(|| index.map_or(8, |i| notes[i].direction))
            };
            let hd = dir(get(head, "d|_headCutDirection"), first);
            let td = dir(
                get(tail, if v4 { "d" } else { "tc|_tailCutDirection" }),
                last,
            );
            let mu = num(
                get(
                    meta,
                    if v4 {
                        "m"
                    } else {
                        "mu|_headControlPointLengthMultiplier"
                    },
                ),
                1.,
            );
            let tm = num(
                get(
                    meta,
                    if v4 {
                        "tm"
                    } else {
                        "tmu|_tailControlPointLengthMultiplier"
                    },
                ),
                1.,
            );
            let bend = n(
                meta,
                if v4 {
                    "a"
                } else {
                    "m|_sliderMidAnchorMode|_midAnchorMode"
                },
            ) as i32;
            // The end of a chain holds an arc like a note does.
            let held = first.is_some()
                || sliders.iter().any(|s| {
                    s.chain && (s.end - start).abs() <= 0.001 && (s.to - from).len() < 0.01
                });
            arcs.push(NoteArc {
                start,
                end,
                hand,
                head: first,
                tail: last,
                turn: turns.of(o, custom),
                held,
                live: get(custom, "uninteractable") != true,
                rise: [(first, from), (last, to)].map(|(note, at)| {
                    let layer = if diff.noodle {
                        (at.1 - 0.858333) / 0.525
                    } else if at.1 == 1.4 {
                        1.
                    } else if at.1 == 1.9 {
                        2.
                    } else {
                        (at.1 - 0.85) / 0.6
                    };
                    let floor = note.map_or(0.25 + layer * 0.6, |i| notes[i].start.1);
                    (floor, at.1)
                }),
                lift: 0.,
                jump: own_jump(custom, n(o, "b|hb|_headTime")).filter(|_| diff.noodle),
                anim: loader
                    .arc(custom, turns.of(o, custom))
                    .filter(|_| diff.noodle),
                path: arc_path((from, hd, mu, held), (to, td, tm, last.is_some()), bend),
            });
        }
    }
    // Preserve endpoint indices while merging the generated chain links.
    let original = notes.len();
    notes.extend(links);
    let mut indexed: Vec<_> = notes.into_iter().enumerate().collect();
    // Notes on the same beat keep the order in which the game spawns them,
    // because it also reports their misses in that order.
    indexed.sort_by(|a, b| a.1.t.total_cmp(&b.1.t));
    let mut remap = vec![0; original];
    let notes: Vec<_> = indexed
        .into_iter()
        .enumerate()
        .map(|(new, (old, n))| {
            if old < original {
                remap[old] = new;
            }
            n
        })
        .collect();
    for arc in &mut arcs {
        arc.head = arc.head.map(|i| remap[i]);
        arc.tail = arc.tail.map(|i| remap[i]);
    }
    let lead = notes.iter().map(|n| n.spawn_ahead).fold(0., f32::max);
    // The maximum score counts the cheapest of simultaneous notes first.
    let mut points: Vec<_> = notes
        .iter()
        .filter(|n| !n.fake && n.kind != Kind::Bomb)
        .map(|n| (n.t, n.kind.max()))
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut count = 0;
    let mut max_score = 0;
    for (_, most) in points {
        count += 1;
        max_score += most as u64
            * match count {
                1 => 1,
                2..=5 => 2,
                6..=13 => 4,
                _ => 8,
            };
    }
    if notes.is_empty() && walls.is_empty() {
        anyhow::bail!(unplayable(&m, diff));
    }
    walls.sort_by(|a, b| a.t.total_cmp(&b.t));
    arcs.sort_by(|a, b| a.start.total_cmp(&b.start));
    let prefix = |last: &mut f32, end: f32| {
        *last = last.max(end);
        Some(*last)
    };
    let wall_ends = walls
        .iter()
        .map(|w| w.end)
        .scan(f32::NEG_INFINITY, prefix)
        .collect();
    let arc_ends = arcs
        .iter()
        .map(|arc| arc.end)
        .scan(f32::NEG_INFINITY, prefix)
        .collect();
    let mut first = f32::INFINITY;
    let mut last = f32::NEG_INFINITY;
    let mut density = Vec::new();
    for n in notes.iter().filter(|n| !n.fake) {
        first = first.min(n.t);
        last = last.max(n.t);
        if n.kind != Kind::Bomb && n.kind != Kind::Link && (0.0..86400.).contains(&n.t) {
            let i = n.t as usize;
            if density.len() <= i {
                density.resize(i + 1, 0);
            }
            density[i] += 1;
        }
    }
    for w in walls
        .iter()
        .filter(|w| !w.fake && w.center.0.abs() < w.ext.0 + 0.58)
    {
        first = first.min(w.t);
        last = last.max(w.end);
    }
    let graph = DensityGraph::new(
        &notes
            .iter()
            .filter(|n| !n.fake && !matches!(n.kind, Kind::Bomb | Kind::Link))
            .map(|n| n.t)
            .collect::<Vec<_>>(),
    );
    let recent = stored_walls && walls.iter().any(|w| w.replay_grid[1] > 2)
        || rules.heads
            && notes
                .iter()
                .any(|n| n.kind == Kind::Head && n.burst_head && n.arc_head);
    let mut chart = Chart {
        bounds: (first <= last).then_some((first, last)),
        density,
        graph,
        wall_half: base_jump(diff.speed, diff.offset, (song.bpm as f64 / scale) as f32),
        offset_halves: [-0.5, -0.25, 0., 0.25, 0.5].map(|extra| {
            let bpm = (song.bpm as f64 / scale) as f32;
            base_jump(diff.speed, diff.offset + extra, bpm)
        }),
        fixed_half: None,
        tempo,
        fake_tail: notes
            .iter()
            .filter(|n| n.fake)
            .map(|n| n.half)
            .fold(0.3, f32::max),
        notes,
        walls,
        arcs,
        count,
        max_score,
        lead,
        speed: diff.speed,
        noodle: diff.noodle,
        one_saber: diff.label.starts_with("OneSaber "),
        rotates,
        recent,
        still: rotates && !rules.lean,
        changes,
        wall_ends,
        wall_padding,
        arc_ends,
        left: false,
    };
    if rules.left {
        chart.mirror();
    }
    Ok(chart)
}

#[cfg(test)]
mod tests {
    use super::mirror::flip;
    use super::*;
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    fn fixture(files: &[(&str, &str)]) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "beat-saber-map-{}-{id}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        for (name, contents) in files {
            fs::write(dir.join(name), contents).unwrap();
        }
        dir
    }
    fn remove_fixture(dir: &Path) {
        let _ = fs::remove_dir_all(dir);
    }
    fn v2_info(file: &str) -> String {
        format!(
            r#"{{"_beatsPerMinute":120,"_songName":"Fixture","_songFilename":"song.ogg","_difficultyBeatmapSets":[{{"_beatmapCharacteristicName":"Standard","_difficultyBeatmaps":[{{"_difficulty":"Expert","_beatmapFilename":"{file}","_noteJumpMovementSpeed":1,"_noteJumpStartBeatOffset":0}}]}}]}}"#
        )
    }

    #[test]
    fn speed_changes_follow_the_games_curves() {
        // Worked out by hand from the game's formulas.
        for (easing, t, want) in [
            (0, 0.25, 0.25),
            (1, 0.5, 0.25),
            (2, 0.5, 0.75),
            (3, 0.75, 0.875),
            (19, 0.6, 0.2),
            (20, 0.4, 0.8),
            (22, 0.5, -0.0876975),
            (29, 0.5, 0.765625),
            (28, 0.5, 0.234375),
            (100, 0.5, 0.62675),
            (101, 0.2, 0.296296),
            (101, 0.45, 1.0),
            (102, 0.2, 0.166368),
            (102, 0.5, 0.765625),
            // Ignored by the game, which waits for the next change.
            (-1, 0.9, 0.),
            (4, 0.9, 0.),
            (18, 0.9, 0.),
        ] {
            let got = speed_curve(easing, t);
            assert!((got - want).abs() < 1e-4, "{easing} at {t}: {got}");
        }
        for easing in [0, 1, 2, 3, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30] {
            assert!(speed_curve(easing, 0.).abs() < 1e-5, "{easing}");
            assert!((speed_curve(easing, 1.) - 1.).abs() < 1e-5, "{easing}");
        }
    }
    #[test]
    fn left_handed_charts_are_mirrored() {
        let dir = fixture(&[
            (
                "Info.dat",
                &v2_info("Expert.dat")
                    .replace("Standard", "OneSaber")
                    .replace(
                    "\"_difficulty\"",
                    "\"_customData\":{\"_requirements\":[\"Noodle Extensions\"]},\"_difficulty\"",
                ),
            ),
            (
                "Expert.dat",
                r#"{"version":"3.2.0","rotationEvents":[{"b":9,"e":0,"r":30}],
                "colorNotes":[{"b":2,"x":2,"y":0,"c":0,"d":1,"a":20},{"b":2,"x":1,"y":0,"c":1,"d":4},{"b":4,"x":0,"y":1,"c":0,"d":0},{"b":10,"x":3,"y":2,"c":1,"d":3},
                {"b":12,"x":1,"y":0,"c":1,"d":1,"customData":{"coordinates":[-3,1],"localRotation":[10,20,30],"worldRotation":[5,40,0],"track":"a","animation":{"offsetPosition":[[1,2,3,0],[4,0,1,1]]}}}],
                "bombNotes":[{"b":3,"x":0,"y":0}],
                "obstacles":[{"b":5,"x":0,"y":0,"w":1,"h":5,"d":1},{"b":6,"x":2,"y":2,"w":2,"h":3,"d":1}],
                "sliders":[{"b":4,"tb":10,"x":0,"y":1,"c":0,"d":0,"tx":3,"ty":2,"tc":3,"mu":1,"tmu":1,"m":1}],
                "burstSliders":[{"b":10,"tb":11,"x":3,"y":2,"c":1,"d":3,"tx":1,"ty":1,"sc":4,"s":1}],
                "customData":{"customEvents":[{"b":0,"t":"AnimateTrack","d":{"track":"a","duration":30,"offsetWorldRotation":[[0,0,0,0],[0,90,20,1]]}},
                {"b":0,"t":"AssignTrackParent","d":{"parentTrack":"p","childrenTracks":["a"],"position":[2,0,1],"rotation":[0,15,0]}}]}}"#,
            ),
        ]);
        let song = song(&dir).unwrap();
        let right = load(&song, 0).unwrap();
        let left = load_for(&song, 0, lanes::Rules::default().handed(true)).unwrap();
        remove_fixture(&dir);
        assert_eq!((right.idle_hand(), left.idle_hand()), (Some(0), Some(1)));
        assert_eq!((left.count, left.max_score), (right.count, right.max_score));
        let near = |a: V, b: V| assert!((a - b).len() < 0.0001, "{a:?} {b:?}");
        let head = V(0.2, 1.7, -0.1);
        for (a, b) in right.notes.iter().zip(&left.notes) {
            assert_eq!(b.grid, [3 - a.grid[0], a.grid[1]]);
            assert_eq!(
                b.hand,
                if a.kind == Kind::Bomb {
                    a.hand
                } else {
                    1 - a.hand
                }
            );
            assert!(((a.angle + b.angle).cos() - 1.).abs() < 0.0001);
            for step in 0..12 {
                let time = a.t - a.half + step as f32 * a.half / 8.;
                let (p, q) = (a.at_head(time, head), b.at_head(time, flip(head)));
                let mut expected = flip(p.p);
                // Crossed notes in one row swap which of them goes over the other.
                if a.flip != b.flip {
                    expected.1 = q.p.1;
                }
                near(expected, q.p);
            }
        }
        for (a, b) in right.walls.iter().zip(&left.walls) {
            near(flip(a.center), b.center);
        }
        let grids: Vec<_> = left
            .walls
            .iter()
            .map(|w| (w.replay_grid[0], w.replay_id))
            .collect();
        assert_eq!(grids, [(3, 301), (0, 2)]);
        assert_eq!(
            (left.arcs[0].hand, left.arcs[0].turn),
            (1, -right.arcs[0].turn)
        );
        for (a, b) in right.arcs[0].path.iter().zip(left.arcs[0].path.iter()) {
            near(flip(*a), *b);
        }
        let turned = left
            .notes
            .iter()
            .find(|n| n.t == 5. && n.kind != Kind::Link)
            .unwrap();
        assert_eq!((turned.turn, turned.direction), (-30, 2));
    }

    #[test]
    fn paired_dots_lean_the_same_way_left_handed() {
        // Beat Saber sets this tilt again after mirroring the chart.
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{"version":"3.3.0","colorNotes":[{"b":2,"x":0,"y":1,"c":0,"d":6},{"b":2,"x":1,"y":2,"c":0,"d":8},{"b":4,"x":0,"y":1,"c":0,"d":6},{"b":4,"x":1,"y":2,"c":0,"d":8}]}"#,
            ),
        ]);
        let song = song(&dir).unwrap();
        for left in [false, true] {
            let chart = load_for(&song, 0, lanes::Rules::default().handed(left)).unwrap();
            // The last pair keeps the mirrored tilt, as it does in the game.
            for (at, want) in [(0, 45.), (1, if left { -45. } else { 45. })] {
                let dot = chart.notes.iter().filter(|n| n.any).nth(at).unwrap();
                let tilt: f32 = (dot.angle - direction(8).to_radians()).to_degrees();
                assert!(
                    (tilt - want)
                        .rem_euclid(180.)
                        .min((want - tilt).rem_euclid(180.))
                        < 0.01,
                    "left {left}, pair {at}: {tilt}"
                );
            }
        }
        remove_fixture(&dir);
    }
    #[test]
    fn left_handed_mod_charts_match_the_mods() {
        let info = v2_info("Expert.dat").replace(
            "\"_difficulty\"",
            "\"_customData\":{\"_requirements\":[\"Noodle Extensions\"]},\"_difficulty\"",
        );
        let dir = fixture(&[
            ("Info.dat", &info),
            (
                "Expert.dat",
                r#"{"_version":"2.2.0","_notes":[
                {"_time":4,"_lineIndex":2,"_lineLayer":0,"_type":0,"_cutDirection":1},{"_time":4,"_lineIndex":1,"_lineLayer":0,"_type":1,"_cutDirection":1},
                {"_time":6,"_lineIndex":2,"_lineLayer":1,"_type":0,"_cutDirection":1},{"_time":6,"_lineIndex":1,"_lineLayer":0,"_type":1,"_cutDirection":1},
                {"_time":8,"_lineIndex":0,"_lineLayer":0,"_type":0,"_cutDirection":2090},{"_time":10,"_lineIndex":0,"_lineLayer":0,"_type":0,"_cutDirection":1090},
                {"_time":12,"_lineIndex":0,"_lineLayer":0,"_type":0,"_cutDirection":3,"_customData":{"_cutDirection":30}},
                {"_time":14,"_lineIndex":1,"_lineLayer":0,"_type":0,"_cutDirection":1,"_customData":{"_track":"a"}}],
                "_obstacles":[{"_time":5,"_lineIndex":0,"_type":0,"_duration":1,"_width":1,"_customData":{"_scale":[2,1]}},
                {"_time":5,"_lineIndex":0,"_type":0,"_duration":1,"_width":1,"_customData":{"_position":[1,0],"_scale":[2,1]}}],
                "_customData":{"_customEvents":[{"_time":0,"_type":"AssignTrackParent","_data":{"_parentTrack":"p","_childrenTracks":["a"],"_position":[2,0,0]}}]}}"#,
            ),
        ]);
        let song = song(&dir).unwrap();
        let right = load(&song, 0).unwrap();
        let left = load_for(&song, 0, lanes::Rules::default().handed(true)).unwrap();
        remove_fixture(&dir);
        // The right-hand note of a crossed pair in one row goes over the other.
        for chart in [&right, &left] {
            assert_eq!(
                [chart.notes[0].flip, chart.notes[1].flip],
                if chart.left { [-1., 1.] } else { [1., -1.] }
            );
        }
        for i in 2..4 {
            assert_eq!(right.notes[i].flip, left.notes[i].flip);
        }
        let angles = |c: &Chart| [4, 5, 6].map(|i| c.notes[i].angle.to_degrees().round() as i32);
        assert_eq!(angles(&right), [-90, 270, 30]);
        assert_eq!(angles(&left).map(|a| a.rem_euclid(360)), [90, 90, 330]);
        assert!(right.notes[4].any && left.notes[4].any && !right.notes[5].any);
        assert_eq!(left.notes[4].direction, 2270);
        assert_eq!((right.notes[6].direction, left.notes[6].direction), (1, 1));
        // The start position of a version 2 parent stays on its side.
        let x = |c: &Chart| c.notes[7].at_head(c.notes[7].t, V(0., 1.7, 0.)).p.0;
        assert!((x(&right) - 0.9).abs() < 0.001 && (x(&left) - 1.5).abs() < 0.001);
        // One wall ends a chart width further left, the placed one is exact.
        assert!((left.walls[0].center.0 + right.walls[0].center.0 + 0.6).abs() < 0.001);
        assert!((left.walls[1].center.0 + right.walls[1].center.0).abs() < 0.001);
    }

    #[test]
    fn practice_tempo_and_skip_windows_follow_objects() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{"bpmEvents":[{"b":16,"m":60}],"colorNotes":[{"b":20,"x":0,"y":1,"c":0},{"b":21,"x":1,"y":1,"c":1}],"bombNotes":[{"b":23,"x":2,"y":1}]}"#,
            ),
        ]);
        let c = load(&song(&dir).unwrap(), 0).unwrap();
        remove_fixture(&dir);
        assert_eq!(c.beat_info(20), (12., 60.));
        assert_eq!(c.beat_limit(12.5), 20);
        let both = [true, true];
        let (at, intro) = c.skip(0., 25., both).unwrap();
        assert!(intro && at <= 10.);
        assert_eq!(c.skip(at, 25., both), None);
        assert_eq!(c.skip(0., 25., [false, true]), None);
        assert_eq!(c.skip(14., 25., both), None);
        assert_eq!(c.skip(16., 25., both), Some((23.5, false)));
        assert_eq!(c.skip(16., 25., [true, false]), None);
        assert_eq!(c.density.iter().sum::<u32>(), 2);
    }

    #[test]
    fn credits_and_environment_follow_map_format_and_selected_difficulty() {
        let info = v2_info("Expert.dat").replace(
            r#""_songName":"Fixture""#,
            r#""_songName":"Fixture","_songSubName":"Mix","_environmentName":"DefaultEnvironment","_levelAuthorName":"M""#,
        );
        let dir = fixture(&[("Info.dat", &info)]);
        let legacy = song(&dir).unwrap();
        assert_eq!(legacy.subtitle, "Mix");
        for (credit, shown, mappers) in [
            ("A & B", "A & B", "A,B"),
            ("A, B & C", "A, B & C", "A,B,C"),
            ("A,B", "A & B", "A,B"),
        ] {
            assert_eq!(
                level_authors(&serde_json::json!({"_levelAuthorName": credit})),
                (shown.to_owned(), mappers.to_owned())
            );
        }
        let tempo = Tempo(vec![(0., 0., 60.), (4., 4.5, 120.)]);
        assert_eq!(tempo.at(4.), 4.);
        assert_eq!(tempo.at(5.), 5.);
        assert_eq!(legacy.level_authors, "M");
        assert_eq!(legacy.diffs[0].environment, "DefaultEnvironment");
        fs::write(
            dir.join("Info.dat"),
            r#"{
            "song":{"title":"Song","subTitle":"Live","author":"Artist"},
            "audio":{"bpm":120,"songFilename":"Song.ogg"},
            "environmentNames":["First","Second"],
            "difficultyBeatmaps":[
                {"characteristic":"Standard","difficulty":"Hard","beatmapDataFilename":"H.dat",
                 "beatmapAuthors":{"mappers":["A"],"lighters":["L"]},"environmentNameIdx":0},
                {"characteristic":"Standard","difficulty":"Expert","beatmapDataFilename":"E.dat",
                 "beatmapAuthors":{"mappers":["B","A"],"lighters":["L"]},"environmentNameIdx":1}
            ]
        }"#,
        )
        .unwrap();
        let modern = song(&dir).unwrap();
        remove_fixture(&dir);
        assert_eq!(modern.subtitle, "Live");
        assert_eq!(modern.level_authors, "A, B & L");
        assert_eq!(modern.all_mappers, "A,B");
        assert_eq!(modern.diffs[1].mapper, "B, A");
        assert_eq!(modern.diffs[1].environment, "Second");
    }

    #[test]
    fn density_graph_counts_notes_in_equal_windows() {
        // Eight notes per second from 21 to 23, two per second before and after.
        let mut times: Vec<f32> = (0..=80).map(|i| 1. + i as f32 / 2.).collect();
        times.extend((0..12).map(|i| 21.1 + i as f32 / 6.2));
        times.sort_by(f32::total_cmp);
        let graph = DensityGraph::new(&times);
        assert_eq!(graph.points.len(), 22);
        assert_eq!((graph.points[0], graph.points[21]), ((1., 0.), (41., 0.)));
        assert!((graph.peak - 21.).abs() < 0.001);
        for (i, point) in graph.points[1..21].iter().enumerate() {
            let notes = [4., 16., 5.][usize::from(i == 10) + 2 * usize::from(i == 19)];
            assert!((point.0 - (2. + 2. * i as f32)).abs() < 0.001);
            assert!((point.1 - notes / 16. / 1.2).abs() < 0.001, "{i}");
        }
        // The notes around two equal windows decide which one is the peak.
        let tied = [0., 2., 2.3, 2.6, 10., 12., 12.3, 12.6, 14., 18.];
        assert_eq!(DensityGraph::new(&tied).peak, 12.);
        // Nothing to draw without two different times.
        assert!(DensityGraph::new(&[]).points.is_empty());
        assert!(DensityGraph::new(&[3., 3.]).points.is_empty());
        assert_eq!(DensityGraph::new(&[3., 4.]).points.len(), 10);
        let long: Vec<f32> = (0..9000).map(|i| i as f32).collect();
        assert_eq!(DensityGraph::new(&long).points.len(), 302);
    }
    #[test]
    fn noodle_difficulty_uses_linear_apex_for_notes_and_arc_endpoints() {
        let info = v2_info("Expert.dat").replace(r#""_difficulty":"Expert""#,
            r#""_difficulty":"Expert","_customData":{"_requirements":["Chroma","Noodle Extensions"]}"#);
        let dir = fixture(&[
            ("Info.dat", &info),
            (
                "Expert.dat",
                r#"{
            "colorNotes":[{"b":2,"x":0,"y":0,"c":0},{"b":3,"x":1,"y":1,"c":0},
                          {"b":4,"x":2,"y":1,"c":1,"customData":{"coordinates":[0,1.5]}}],
            "sliders":[{"b":2,"x":0,"y":0,"c":0,"tb":3,"tx":1,"ty":1}]
        }"#,
            ),
        ]);
        let mut chart = load(&song(&dir).unwrap(), 0).unwrap();
        remove_fixture(&dir);
        assert_eq!((chart.arcs[0].head, chart.arcs[0].tail), (Some(0), Some(1)));
        chart.place(Some(0.6), |_| 1.7);
        for (n, expected) in chart.notes.iter().zip([0.808333, 1.333333, 1.595833]) {
            assert!((n.sample(n.t).p.1 - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn v2_arcs_and_named_noodle_curves_load_from_fixture() {
        let dir = fixture(&[
            (
                "Info.dat",
                &v2_info("Expert.dat").replace(
                    r#""_noteJumpStartBeatOffset":0"#,
                    r#""_noteJumpStartBeatOffset":0,"_customData":{"_requirements":["Noodle Extensions"]}"#,
                ),
            ),
            (
                "Expert.dat",
                r#"{
              "_version":"2.0.0",
              "_notes":[
                {"_time":0,"_lineIndex":0,"_lineLayer":0,"_type":0,"_cutDirection":1,"_customData":{"_animation":{"_position":"rise"}}},
                {"_time":4,"_lineIndex":1,"_lineLayer":1,"_type":0,"_cutDirection":1},
                {"_time":6,"_lineIndex":2,"_lineLayer":1,"_type":0,"_cutDirection":1}
              ],
              "_sliders":[{"_headTime":4,"_headLineIndex":1,"_headLineLayer":1,"_headCutDirection":1,"_tailTime":6,"_tailLineIndex":2,"_tailLineLayer":1,"_colorType":0}],
              "_customData":{"_pointDefinitions":[{"_name":"rise","_points":[[0,0,0,0],[1,0,0,1]]}]}
            }"#,
            ),
        ]);
        let song = song(&dir).unwrap();
        let chart = load(&song, 0).unwrap();
        assert_eq!(chart.arcs.len(), 1);
        assert_eq!(chart.notes[1].kind, Kind::Head);
        assert_eq!(chart.notes[2].kind, Kind::Tail);
        let sample = chart.notes[0].sample(0.);
        assert!(
            (sample.p.0 - (-0.6)).abs() < 0.001,
            "named curve should offset the note halfway at hit time: {}",
            sample.p.0
        );
        remove_fixture(&dir);
    }

    #[test]
    fn light_shows_are_told_apart_from_unsupported_charts() {
        let check = |info: &str, map: &str, lights: &str, expected: &str| {
            let dir = fixture(&[
                ("Info.dat", info),
                ("Expert.dat", map),
                ("Lights.dat", lights),
            ]);
            let error = load(&song(&dir).unwrap(), 0).err().unwrap().to_string();
            remove_fixture(&dir);
            assert!(error.starts_with(expected), "{map} gave {error}");
        };
        let v2 = v2_info("Expert.dat");
        for (map, expected) in [
            (
                r#"{"_notes":[],"_obstacles":[],"_events":[{"_time":1,"_type":1,"_value":1}]}"#,
                "Light show",
            ),
            (
                r#"{"colorNotes":[],"lightColorEventBoxGroups":[{"b":1}]}"#,
                "Light show",
            ),
            (
                r#"{"_notes":[],"_events":[{"_time":1,"_type":100,"_floatValue":90}]}"#,
                "Empty chart",
            ),
            (
                r#"{"_notes":[{"_time":1,"_type":7}],"_events":[{"_time":1,"_type":1}]}"#,
                "Unsupported chart",
            ),
            (r#"{"somethingNew":[{"b":1}]}"#, "Unsupported chart"),
        ] {
            check(&v2, map, "{}", expected);
        }
        check(
            r#"{"version":"4.0.0","song":{"title":"Lights"},"audio":{"songFilename":"song.egg","bpm":120},
            "difficultyBeatmaps":[{"characteristic":"Standard","difficulty":"Expert",
            "beatmapDataFilename":"Expert.dat","lightshowDataFilename":"Lights.dat"}]}"#,
            r#"{"version":"4.0.0","colorNotes":[]}"#,
            r#"{"version":"4.0.0","basicEvents":[{"b":1,"i":0}]}"#,
            "Light show",
        );
    }

    #[test]
    fn legacy_editor_grid_does_not_retime_gameplay() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{
                "_version":"2.2.0",
                "_customData":{"_BPMChanges":[{"_time":4,"_BPM":60}]},
                "_notes":[{"_time":12,"_lineIndex":1,"_lineLayer":0,"_type":0,"_cutDirection":1}],
                "_obstacles":[{"_time":8,"_duration":2,"_lineIndex":0,"_width":1,"_type":0}]
            }"#,
            ),
        ]);
        let chart = load(&song(&dir).unwrap(), 0).unwrap();
        remove_fixture(&dir);
        assert_eq!(chart.notes[0].t, 6.);
        assert_eq!((chart.walls[0].t, chart.walls[0].end), (4., 5.));
    }

    #[test]
    fn v3_bpm_events_drive_note_seconds_and_local_jump_duration() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{
              "version":"3.3.0","bpmEvents":[{"b":4,"m":60}],
              "colorNotes":[{"b":0,"x":0,"y":0,"c":0,"d":1},{"b":4,"x":1,"y":0,"c":0,"d":1},{"b":8,"x":2,"y":0,"c":0,"d":1}],
              "bombNotes":[],"obstacles":[],"sliders":[],"burstSliders":[]
            }"#,
            ),
        ]);
        let song = song(&dir).unwrap();
        let chart = load(&song, 0).unwrap();
        assert!((chart.notes[0].t - 0.).abs() < 0.001);
        assert!((chart.notes[1].t - 2.).abs() < 0.001);
        assert!((chart.notes[2].t - 6.).abs() < 0.001);
        assert!((chart.notes[0].half - 2.).abs() < 0.001);
        assert!((chart.notes[1].half - 4.).abs() < 0.001);
        assert!((chart.peak_nps(10.) - 0.3).abs() < 0.001);
        remove_fixture(&dir);
    }

    #[test]
    fn jump_duration_cap_and_spawn_geometry_cover_exact_boundaries() {
        assert!((half_jump(8.999, 0., 120.) - 2.).abs() < 1e-6);
        assert!((half_jump(9., 0., 120.) - 1.).abs() < 1e-6);
        assert!((half_jump(1., -3.75, 120.) - 0.125).abs() < 1e-6);

        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{"colorNotes":[{"b":4,"x":2,"y":0,"c":0,"d":1}]}"#,
            ),
        ]);
        let chart = load(&song(&dir).unwrap(), 0).unwrap();
        remove_fixture(&dir);
        let mut note = chart.notes[0].clone();
        note.start.0 -= 0.4;
        let head = V(0.2, 1.6, 0.35);

        let spawn = note.at_head(note.t - note.half, head);
        let quarter = note.at_head(note.t - note.half * 0.75, head);
        let hit = note.at_head(note.t, head);
        let finish = note.at_head(note.t + note.half, head);
        assert!((spawn.p.0 - note.start.0).abs() < 1e-6);
        assert!((spawn.p.2 - (head.2 - 0.9 - note.speed * note.half)).abs() < 1e-6);
        assert!((quarter.p.0 - (note.start.0 + note.p.0) * 0.5).abs() < 1e-6);
        assert!((hit.p.0 - note.p.0).abs() < 1e-6);
        assert!((hit.p.2 - (head.2 - 0.9)).abs() < 1e-6);
        assert!((finish.p.2 - (head.2 - 0.9 + note.speed * note.half)).abs() < 1e-6);
    }

    #[test]
    fn modern_arrays_and_v3_tempo_override_legacy_duplicates_and_audio_regions() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Audio.dat",
                r#"{"songFrequency":1000,"bpmData":[{"sb":0,"eb":4,"si":0,"ei":4000}]}"#,
            ),
            (
                "Expert.dat",
                r#"{"version":"3.3.0","bpmEvents":[{"b":0,"m":150}],
            "_notes":[{"_time":5,"_lineIndex":1,"_type":0}],
            "colorNotes":[{"b":5,"x":1,"c":0,"d":1}]}"#,
            ),
        ]);
        let mut song = song(&dir).unwrap();
        song.timing = Some(dir.join("Audio.dat"));
        let c = load(&song, 0).unwrap();
        assert_eq!(c.count, 1);
        assert_eq!(c.notes[0].t, 2.);
        remove_fixture(&dir);
    }

    #[test]
    fn arc_handles_and_bend_follow_mapper_directions() {
        let a = (V(0., 1., 0.), 1, 0.5, true);
        let b = (V(0., 2., 0.), 0, 1., true);
        let path = arc_path(a, b, 0);
        assert!((path[0].1 - 0.775).abs() < 1e-5);
        assert!((path.last().unwrap().1 - 1.775).abs() < 1e-5);
        assert!((path[path.len() / 2].1 - (1.275 - 0.375 * 3.75)).abs() < 1e-5);
        for (bend, x) in [(1, -2.5), (2, 2.5)] {
            let path = arc_path(a, b, bend);
            let mid = path[path.len() / 2];
            assert!((mid.0 - x).abs() < 1e-5 && mid.2 == 0.5);
            assert!(path.windows(2).all(|w| w[0].2 < w[1].2));
        }
    }

    #[test]
    fn arc_components_do_not_require_both_endpoints() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{
              "colorNotes":[{"b":2,"x":1,"y":0,"c":0},{"b":3,"x":0,"y":1,"c":0}],
              "sliders":[
                {"b":1,"c":0,"x":2,"y":0,"tb":2,"tx":1,"ty":0},
                {"b":3,"c":0,"x":0,"y":1,"tb":4,"tx":1,"ty":2}
              ]}"#,
            ),
        ]);
        let c = load(&song(&dir).unwrap(), 0).unwrap();
        assert_eq!(c.notes[0].kind, Kind::Tail);
        assert_eq!(c.notes[1].kind, Kind::Head);
        assert_eq!(c.arcs.len(), 2);
        assert_eq!((c.arcs[0].head, c.arcs[0].tail), (None, Some(0)));
        assert_eq!((c.arcs[1].head, c.arcs[1].tail), (Some(1), None));
        assert_eq!(c.count, 2);
        remove_fixture(&dir);
    }

    #[test]
    fn arc_endpoints_follow_settling_notes_and_ignore_distant_approach() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{
                "colorNotes":[{"b":4,"x":0,"y":2,"c":0,"d":1},{"b":4.5,"x":2,"y":2,"c":0,"d":0}],
                "sliders":[{"b":4,"x":0,"y":2,"c":0,"d":1,"tb":4.5,"tx":2,"ty":2,"tc":0}]
            }"#,
            ),
        ]);
        let mut chart = load(&song(&dir).unwrap(), 0).unwrap();
        remove_fixture(&dir);
        chart.place(Some(0.6), |_| 1.7);
        let arc = &chart.arcs[0];
        let eye = V(0.1, 1.6, 0.47);
        for (i, anchor) in [
            (arc.head.unwrap(), arc.path[0]),
            (arc.tail.unwrap(), *arc.path.last().unwrap()),
        ] {
            let note = &chart.notes[i];
            let spawn = note.t - note.half;
            let offset = |time| chart.arc_offset(note, anchor, time, eye, chart.speed);
            assert!((offset(spawn - 0.4) - offset(spawn)).len() < 0.0001);
            assert!((offset(spawn).1 - offset(note.t).1).abs() > 0.1);
            for frame in 0..=72 {
                let time = spawn + frame as f32 / 120.;
                let base = V(
                    anchor.0,
                    anchor.1,
                    eye.2 - HIT_DEPTH - (note.t - time) * chart.speed,
                );
                let block = chart.sample(note, time, eye).p;
                assert!((base + offset(time) - block).len() < 0.0001);
            }
        }
    }

    #[test]
    fn active_arc_spawn_and_end_boundaries_are_inclusive() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{
              "colorNotes":[{"b":4,"x":1,"y":0,"c":0},{"b":6,"x":2,"y":1,"c":0}],
              "sliders":[{"b":4,"x":1,"y":0,"c":0,"tb":6,"tx":2,"ty":1}]
            }"#,
            ),
        ]);
        let chart = load(&song(&dir).unwrap(), 0).unwrap();
        remove_fixture(&dir);
        assert_eq!(chart.arcs.len(), 1);
        let spawn = chart.notes[0].t - chart.lead;
        let end = chart.notes[1].t;
        assert!(chart.active_arcs(spawn - 0.001).is_empty());
        assert_eq!(chart.active_arcs(spawn).len(), 1);
        assert_eq!(chart.active_arcs(end).len(), 1);
        assert!(chart.active_arcs(end + 0.001).is_empty());
    }

    #[test]
    fn paired_angles_use_lane_grid_and_repeated_placement_does_not_drift() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{"colorNotes":[
                {"b":6,"c":0,"x":0,"y":0,"d":1},{"b":6,"c":0,"x":1,"y":2,"d":1}
            ]}"#,
            ),
        ]);
        let mut c = load(&song(&dir).unwrap(), 0).unwrap();
        c.place(Some(0.6), |_| 1.6);
        c.place(Some(0.6), |_| 1.6);
        assert!((c.notes[0].p.1 - 0.75).abs() < 1e-5);
        for n in &c.notes {
            assert!((n.angle + 0.5_f32.atan()).abs() < 1e-5);
            assert_eq!(n.half, 0.6);
            let head = V(0., 1.6, 0.35);
            assert!((n.at_head(n.t, head).p.2 + 0.55).abs() < 1e-5);
        }
        remove_fixture(&dir);
    }

    #[test]
    fn a_shared_cut_window_replaces_written_angles() {
        let angles = |notes: &str| {
            let dir = fixture(&[
                ("Info.dat", &v2_info("Expert.dat")),
                ("Expert.dat", &format!(r#"{{"colorNotes":[{notes}]}}"#)),
            ]);
            let c = load(&song(&dir).unwrap(), 0).unwrap();
            remove_fixture(&dir);
            c.notes
                .iter()
                .map(|n| n.angle.to_degrees())
                .collect::<Vec<_>>()
        };
        let near = |a: Vec<f32>, b: f32| a.iter().all(|x| (x - b).abs() < 1e-3);
        let tilt = -0.5f32.atan().to_degrees();
        assert!(near(
            angles(
                r#"{"b":6,"c":0,"x":0,"y":0,"d":1,"a":20},{"b":6,"c":0,"x":1,"y":2,"d":1,"a":-15}"#
            ),
            tilt
        ));
        // Side by side dots turn by the order they are written in.
        let left = r#"{"b":6,"c":0,"x":0,"y":0,"d":8}"#;
        let right = r#"{"b":6,"c":0,"x":1,"y":0,"d":8}"#;
        assert!(near(angles(&format!("{left},{right}")), -90.));
        assert!(near(angles(&format!("{right},{left}")), 90.));
    }

    #[test]
    fn slower_map_sections_extend_beat_jumps_but_not_fixed_duration() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{"colorNotes":[{"b":12,"x":2,"c":0}],
              "njsEvents":[{"b":2,"i":0},{"b":4,"i":1}],
              "njsEventData":[{"d":-0.5,"e":-1},{"d":2,"e":-1}]}"#,
            ),
        ]);
        let mut chart = load(&song(&dir).unwrap(), 0).unwrap();
        let n = &chart.notes[0];
        assert_eq!(chart.lead, 4.5);
        assert_eq!(chart.half_at(n, 1.), 4.);
        assert_eq!(chart.half_at(n, 2.), 2.);
        chart.place(Some(0.6), |_| 1.7);
        assert_eq!(chart.lead, 1.1);
        assert_eq!(chart.half_at(&chart.notes[0], 1.), 0.6);
        chart.place(None, |_| 1.7);
        assert_eq!(chart.lead, 4.5);
        assert_eq!(chart.half_at(&chart.notes[0], 1.), 4.);
        // A quarter beat offset stretches in the slow section as well.
        chart.place_recorded(Some(2.125), |_| 1.7);
        assert_eq!(chart.half_at(&chart.notes[0], 1.), 4.25);
        // Half a beat gives 2.25 seconds, which is also a fixed setting.
        for fixed in [2.25, 0.6] {
            chart.place_recorded(Some(fixed), |_| 1.7);
            assert_eq!(chart.half_at(&chart.notes[0], 1.), fixed);
        }
        remove_fixture(&dir);
    }

    #[test]
    fn notes_due_before_the_song_use_the_height_of_its_first_frames() {
        let heights = [(0., 1.7), (0., 1.66), (0., 1.65), (0.1, 1.64)];
        assert_eq!(spawn_height(&heights, -0.4), Some(1.66));
        assert_eq!(spawn_height(&heights, 0.), Some(1.65));
        assert_eq!(spawn_height(&heights, 0.2), Some(1.64));
        assert_eq!(spawn_height(&heights[..1], -0.4), Some(1.7));
        assert_eq!(spawn_height(&[], -0.4), None);
    }

    #[test]
    fn variable_speed_uses_easing_step_and_previous_value() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{"colorNotes":[{"b":5,"x":2,"c":0}],
            "njsEvents":[{"b":4,"i":1},{"b":2,"i":0},{"b":6,"i":2}],
            "njsEventData":[{"d":4,"e":1},{"d":6,"e":-1},{"d":2,"p":1}]}"#,
            ),
        ]);
        let c = load(&song(&dir).unwrap(), 0).unwrap();
        for (time, delta) in [(0., 0.), (0.5, 1.), (1.5, 4.), (2., 6.), (3., 6.)] {
            assert_eq!(c.speed_at(time), c.speed + delta);
        }
        // The change at 2 seconds is still unread when the last frame was earlier.
        assert_eq!(c.speed_known(2.5, 1.9), c.speed + 4.);
        remove_fixture(&dir);
    }

    #[test]
    fn height_detector_accepts_a_zero_startup_eye_and_updates_at_frozen_song_time() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            ("Expert.dat", r#"{"colorNotes":[{"b":8,"x":1,"c":0}]}"#),
        ]);
        let mut c = load(&song(&dir).unwrap(), 0).unwrap();
        let mut h = HeightTracker::new(&c, 1.7);
        h.update(&mut c, 0., 0.01, 0., true);
        assert!((h.height - (1.7 - 8. * 0.016f32.powi(2))).abs() < 1e-6);
        let eye = h.height;
        for _ in 0..100 {
            h.update(&mut c, 1., 0.01, 1.42, true);
        }
        assert!(h.height < eye);
        remove_fixture(&dir);
    }
    #[test]
    fn height_tracker_recovers_one_startup_update() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            ("Expert.dat", r#"{"colorNotes":[{"b":8,"x":1,"c":0}]}"#),
        ]);
        let mut c = load(&song(&dir).unwrap(), 0).unwrap();
        for eye_y in [1.55, 1.60, 1.65] {
            let mut live = HeightTracker::new(&c, 1.7);
            let mut restored = HeightTracker::new(&c, 1.7);
            live.update(&mut c, 0., 1.2, eye_y, false);
            let expected = if eye_y < 1.6 {
                1.6982
            } else if eye_y > 1.6 {
                1.7144
            } else {
                1.7
            };
            assert!((live.height - expected).abs() < 1e-6);
            restored.restore_startup(live.height);
            assert!((live.weight - restored.weight).abs() < 2e-6);
            for i in 0..120 {
                let t = i as f32 / 120.;
                live.update(&mut c, t, 1. / 120., 1.58, false);
                restored.update(&mut c, t, 1. / 120., 1.58, false);
                assert!((live.height - restored.height).abs() < 1e-6);
            }
        }
        remove_fixture(&dir);
    }

    #[test]
    fn automatic_height_freezes_during_ducks_and_after_spawn() {
        let dir = fixture(&[
            ("Info.dat", &v2_info("Expert.dat")),
            (
                "Expert.dat",
                r#"{"colorNotes":[{"b":4,"x":1,"c":0},{"b":12,"x":1,"c":0}],
            "obstacles":[{"b":2,"y":2,"x":0,"d":2,"h":3,"w":4}]}"#,
            ),
        ]);
        let mut c = load(&song(&dir).unwrap(), 0).unwrap();
        c.place(Some(0.5), |_| 1.8);
        let mut h = HeightTracker::new(&c, 1.8);
        h.update(&mut c, 0.6, 0.1, 0.7, true);
        h.update(&mut c, 1., 0.1, 0.7, true);
        h.update(&mut c, 2.4, 0.1, 0.7, true);
        assert_eq!(h.height, 1.8);
        h.update(&mut c, 3., 0.1, 1.9, true);
        h.update(&mut c, 5., 0.1, 1.9, true);
        assert_eq!(c.notes[0].p.1, 0.85);
        assert!(c.notes[1].p.1 > 0.85);
        remove_fixture(&dir);
    }

    #[test]
    fn chains_follow_beat_saber_rules() {
        let chart = |body: &str| {
            let dir = fixture(&[("Info.dat", &v2_info("Expert.dat")), ("Expert.dat", body)]);
            let chart = load(&song(&dir).unwrap(), 0).unwrap();
            remove_fixture(&dir);
            chart
        };
        // The other color in the head's place still becomes the head. The last
        // link takes the tail's place and links rise from the head's height.
        let c = chart(
            r#"{"version":"3.3.0","colorNotes":[{"b":4,"x":1,"y":2,"c":0,"d":1},{"b":5,"x":2,"y":0,"c":1,"d":1}],
            "burstSliders":[{"b":4,"x":1,"y":2,"c":1,"d":1,"tb":5,"tx":2,"ty":0,"sc":4,"s":1}]}"#,
        );
        assert!(c.notes[0].kind == Kind::Chain);
        let links: Vec<_> = c.notes.iter().filter(|n| n.kind == Kind::Link).collect();
        assert_eq!(
            links.iter().map(|n| n.grid).collect::<Vec<_>>(),
            [[1, 2], [1, 2], [2, 0]]
        );
        assert!(links
            .iter()
            .all(|n| n.hand == 1 && n.flip == 0. && n.start.1 == c.notes[0].start.1));
        // A note at the end of a chain scores as an arc tail.
        assert!(c.notes.iter().any(|n| n.kind == Kind::Tail));
        // A chain without a head note keeps its links.
        let c = chart(
            r#"{"version":"3.3.0","colorNotes":[],
            "burstSliders":[{"b":4,"x":1,"y":1,"c":0,"d":1,"tb":5,"tx":1,"ty":0,"sc":3,"s":1}]}"#,
        );
        assert_eq!(c.notes.len(), 2);
        assert!(c
            .notes
            .iter()
            .all(|n| n.kind == Kind::Link && (n.start.1 - 0.85).abs() < 1e-6));
        // A note that starts an arc and a chain scores as an arc head.
        let c = chart(
            r#"{"version":"3.3.0","colorNotes":[{"b":4,"x":1,"y":2,"c":0,"d":1}],
            "sliders":[{"b":4,"x":1,"y":2,"c":0,"d":1,"tb":8,"tx":1,"ty":0,"tc":1}],
            "burstSliders":[{"b":4,"x":1,"y":2,"c":0,"d":1,"tb":5,"tx":1,"ty":0,"sc":3,"s":1}]}"#,
        );
        assert!(c.notes[0].kind == Kind::Head && c.notes[0].burst_head && c.notes[0].arc_head);
        let c = chart(
            r#"{"version":"4.0.0","colorNotes":[{"b":4,"i":0}],
            "colorNotesData":[{"x":1,"y":2,"c":0,"d":1},{"x":1,"y":0,"c":0,"d":1}],
            "arcs":[{"hb":4,"tb":8,"hi":0,"ti":1,"ai":0}],"arcsData":[{"m":1,"tm":1,"a":0}],
            "chains":[{"hb":4,"tb":5,"i":0,"ci":0}],"chainsData":[{"tx":1,"ty":0,"c":3,"s":1}]}"#,
        );
        assert!(c.notes[0].kind == Kind::Head && c.notes[0].burst_head);
        // Crossed notes swap lanes unless an arc or chain starts there.
        let crossed = |sliders: &str| {
            let c = chart(&format!(
                r#"{{"version":"3.3.0","colorNotes":[{{"b":4,"x":2,"y":0,"c":0,"d":1}},{{"b":4,"x":1,"y":0,"c":1,"d":1}}],
                "bombNotes":[{{"b":4,"x":0,"y":2}}],"burstSliders":[{sliders}]}}"#
            ));
            c.notes.iter().filter(|n| n.flip != 0.).count()
        };
        assert_eq!(crossed(""), 2);
        assert_eq!(
            crossed(r#"{"b":4,"x":2,"y":0,"c":0,"d":1,"tb":5,"tx":2,"ty":2,"sc":3,"s":1}"#),
            0
        );
    }

    #[test]
    fn high_walls_need_a_version_four_chart_and_newer_rules() {
        let walls = |body: &str, version: &str| {
            let dir = fixture(&[("Info.dat", &v2_info("Expert.dat")), ("Expert.dat", body)]);
            let chart = load_for(&song(&dir).unwrap(), 0, lanes::Rules::of(version)).unwrap();
            remove_fixture(&dir);
            let layers: Vec<_> = chart.walls.iter().map(|w| w.replay_grid[1]).collect();
            (layers, chart.recent)
        };
        let v4 = r#"{"version":"4.0.0","colorNotes":[{"b":4,"i":0}],"colorNotesData":[{"x":1,"y":0,"c":0,"d":1}],
            "obstacles":[{"b":5,"i":0},{"b":6,"i":1},{"b":7,"i":2},{"b":8,"i":3}],
            "obstaclesData":[{"x":0,"y":2,"d":1,"w":1,"h":3},{"x":0,"y":3,"d":1,"w":1,"h":1},
            {"x":0,"y":4,"d":1,"w":1,"h":1},{"x":0,"y":5,"d":1,"w":1,"h":1}]}"#;
        assert_eq!(walls(v4, "1.40.8"), (vec![2, 0, 0, 0], false));
        for version in [lanes::BASE, lanes::NEWER] {
            assert_eq!(walls(v4, version), (vec![2, 3, 4, 0], true));
        }
    }

    #[test]
    fn a_chain_with_one_slice_is_only_a_head() {
        let dir = fixture(&[
            (
                "Info.dat",
                r#"{"version":"4.0.0","song":{"title":"V4","author":"Fixture"},"audio":{"bpm":120,"songFilename":"song.ogg","audioDataFilename":"Audio.dat"},"difficultyBeatmaps":[{"characteristic":"Standard","difficulty":"Expert","beatmapDataFilename":"Expert.dat","noteJumpMovementSpeed":16,"noteJumpStartBeatOffset":0}]}"#,
            ),
            (
                "Audio.dat",
                r#"{"songFrequency":1000,"bpmData":[{"sb":0,"eb":8,"si":0,"ei":4000}]}"#,
            ),
            (
                "Expert.dat",
                r#"{
              "version":"4.0.0",
              "colorNotesData":[{"x":2,"y":1,"c":1,"d":1,"a":0}],
              "colorNotes":[{"b":4,"i":0,"r":0}],
              "chainsData":[{"tx":2,"ty":0,"c":1,"s":1}],
              "chains":[{"hb":4,"i":0,"ci":0,"hr":0,"tb":4,"tr":0}]
            }"#,
            ),
        ]);
        let chart = load(&song(&dir).unwrap(), 0).unwrap();
        assert_eq!(chart.notes.len(), 1);
        assert_eq!(chart.notes[0].kind, Kind::Chain);
    }
    #[test]
    fn v4_indexed_chain_uses_squish_and_scores_slice_count_links() {
        let dir = fixture(&[
            (
                "Info.dat",
                r#"{"version":"4.0.0","song":{"title":"V4","author":"Fixture"},"audio":{"bpm":120,"songFilename":"song.ogg","audioDataFilename":"Audio.dat"},"difficultyBeatmaps":[{"characteristic":"Standard","difficulty":"Expert","beatmapDataFilename":"Expert.dat","noteJumpMovementSpeed":1,"noteJumpStartBeatOffset":0}]}"#,
            ),
            (
                "Audio.dat",
                r#"{"songFrequency":1000,"bpmData":[{"sb":0,"eb":4,"si":0,"ei":2000},{"sb":4,"eb":8,"si":2000,"ei":6000}]}"#,
            ),
            (
                "Expert.dat",
                r#"{
              "version":"4.0.0",
              "colorNotesData":[{"x":0,"y":0,"c":0,"d":1,"a":0}],
              "colorNotes":[{"b":0,"i":0,"r":0},{"b":4,"i":0,"r":0}],
              "sliders":[{"hb":0,"hi":0,"hr":0,"tb":4,"ti":0,"tr":0}],
              "chainsData":[{"tx":2,"ty":1,"c":4,"s":0.5}],
              "chains":[{"hb":4,"i":0,"ci":0,"hr":0,"tb":8,"tr":0}]
            }"#,
            ),
        ]);
        let song = song(&dir).unwrap();
        assert_eq!(song.title, "V4");
        let chart = load(&song, 0).unwrap();
        assert_eq!(chart.count, 5);
        assert_eq!(
            chart.notes.iter().filter(|n| n.kind == Kind::Link).count(),
            3
        );
        assert_eq!(chart.notes[1].kind, Kind::Both);
        assert!(chart.notes[1].burst_head);
        assert!(!chart.notes[0].burst_head);
        assert_eq!(chart.notes[0].link_window, 0.);
        assert_eq!((chart.arcs[0].head, chart.arcs[0].tail), (Some(0), Some(1)));
        let link_windows: Vec<_> = chart
            .notes
            .iter()
            .filter(|n| n.kind == Kind::Link)
            .map(|n| n.link_window)
            .collect();
        assert_eq!(link_windows.len(), 3);
        assert!(chart
            .notes
            .iter()
            .filter(|n| n.kind == Kind::Link)
            .all(|n| !n.burst_head));
        for (window, expected) in link_windows.iter().zip([2. / 3., 4. / 3., 2.]) {
            assert!((*window - expected).abs() < 1e-6);
        }
        for n in &chart.notes[1..] {
            assert_eq!(chart.sample(n, n.t, V(0.4, 1.7, 0.)).axes[2], V(0., 0., 1.));
        }
        assert!(load_timed(&song, 0, 0.99999, lanes::Rules::default()).is_err());
        assert!((chart.notes[1].half - 4.).abs() < 0.001);
        assert!((chart.notes[2].t - (2. + 4. / 3.)).abs() < 0.001);
        assert!(
            (chart.notes[2].p.0 - (-0.8666667)).abs() < 0.002,
            "squished first link has wrong x position: {}",
            chart.notes[2].p.0
        );
        assert_eq!(chart.max_score, 465);
        assert!((chart.peak_nps(10.) - 0.5).abs() < 0.001);
        assert_eq!(chart.peak_nps(0.), 0.);
        remove_fixture(&dir);
    }
}
