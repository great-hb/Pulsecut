//! Replay opt-in 1.40.8 telemetry through the live engine. Expected events never
//! enter Game or drive the simulation. Traces are diagnostics, never credentials.
use super::{Blade as Endpoints, Feedback, Game, Kind, Mods, Pose, V};
use crate::{
    library,
    map::{self, Chart, Song},
    replay,
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Write},
    path::Path,
};

const MAX_BYTES: u64 = 256 * 1024 * 1024;
const SAMPLE_LIMIT: usize = 12;

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        ensure!(self.0.len() >= n, "truncated trace");
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn int(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn count(&mut self) -> Result<u32> {
        let value = self.int()?;
        ensure!(
            value >= 0,
            "negative counter {value} with {} trace bytes remaining",
            self.0.len()
        );
        Ok(value as u32)
    }
    fn float(&mut self) -> Result<f32> {
        let x = f32::from_le_bytes(self.take(4)?.try_into()?);
        ensure!(x.is_finite(), "nonfinite sample");
        Ok(x)
    }
    fn vector(&mut self) -> Result<V> {
        // Unity looks down +Z, Pulsecut down -Z.
        Ok(V(self.float()?, self.float()?, -self.float()?))
    }
    fn blade(&mut self, world: bool) -> Result<Blade> {
        let base = self.vector()?;
        let tip = self.vector()?;
        let ray = tip - base;
        let time = self.float()?;
        let speed = self.float()?;
        let length = ray.len();
        ensure!(
            base.len() < 100. && (0.01..=10.).contains(&length) && speed >= 0.,
            "invalid blade sample"
        );
        Ok(Blade {
            endpoints: Endpoints { base, tip, time },
            angle: if world { Some(self.float()?) } else { None },
            speed,
            length,
        })
    }
}

struct Blade {
    endpoints: Endpoints,
    angle: Option<f32>,
    speed: f32,
    length: f32,
}
struct State {
    raw: u32,
    adjusted: u32,
    combo: u32,
    mult: u32,
    energy: f32,
}
struct Frame {
    index: u32,
    t: f32,
    dt: f32,
    scaled: f32,
    head: V,
    world_head: Option<Pose>,
    blades: [Blade; 2],
    height: f32,
    half: f32,
    state: Option<State>,
    paused_since_last: bool,
}
struct Contact {
    frame: u32,
    t: f32,
    beat: f32,
    grid: [i32; 2],
    color: i32,
    kind: i32,
    hand: i32,
    flags: i32,
    position: V,
    distance: f32,
    speed: f32,
}
struct Award {
    frame: u32,
    t: f32,
    verdict: u32,
    mult: u32,
    total: u32,
    parts: [u32; 3],
    ratings: Option<[f32; 2]>,
}
struct End {
    frame: u32,
    outcome: u32,
    song: f32,
    signed_raw: i32,
    adjusted: u32,
    best: u32,
    energy: f32,
    invalid: bool,
}
struct HeightInput {
    index: u32,
    song: f32,
    scaled: f32,
    eye_y: f32,
}
struct Trace {
    meta: Value,
    detector: Vec<HeightInput>,
    frames: Vec<Frame>,
    contacts: BTreeMap<u32, Contact>,
    awards: HashMap<u32, Award>,
    walls: Vec<(u32, f32)>,
    pauses: usize,
    end: End,
}
fn decode(bytes: &[u8]) -> Result<Trace> {
    let mut r = Reader(bytes);
    let world = match r.take(8)? {
        b"PCVR0001" => false,
        b"PCVR0002" => true,
        _ => bail!("unsupported trace format"),
    };
    let size = r.count()? as usize;
    ensure!(size <= 65536, "oversized header");
    let meta: Value = serde_json::from_slice(r.take(size)?)?;
    ensure!(
        world == matches!(meta["plugin"].as_str(), Some("0.3.0" | "0.4.0" | "0.5.0")),
        "recorder and trace format disagree"
    );
    let mut detector: Vec<HeightInput> = vec![];
    let continuous = meta["plugin"] == "0.5.0" && meta["automatic"] == true;
    let mut last_input: Option<u32> = None;
    let mut frames: Vec<Frame> = vec![];
    let mut contacts = BTreeMap::new();
    let mut awards = HashMap::new();
    let mut walls = vec![];
    let (mut pauses, mut pause, mut resumed) = (0, None, false);
    let end = loop {
        ensure!(!r.0.is_empty(), "missing completion record");
        let tag = r.byte()?;
        let index = r.count()?;
        match tag {
            b'H' => {
                let (song, scaled, eye_y) = (r.float()?, r.float()?, r.float()?);
                ensure!(
                    (continuous
                        || (meta["plugin"] == "0.4.0" && frames.is_empty() && pause.is_none()))
                        && meta["automatic"] == true
                        && detector.len() < 1_500_000
                        && last_input.map_or(true, |p| p.checked_add(1) == Some(index))
                        && song.abs() <= 86400.
                        && (0.0..=60.).contains(&scaled)
                        && eye_y.abs() < 100.,
                    "invalid or discontinuous detector frame {index}"
                );
                last_input = Some(index);
                detector.push(HeightInput {
                    index,
                    song,
                    scaled,
                    eye_y,
                });
            }
            b'F' => {
                ensure!(
                    frames.len() < 1_500_000 && pause.is_none(),
                    "too many frames or sample during pause"
                );
                let (t, dt, scaled) = (r.float()?, r.float()?, r.float()?);
                let head = r.vector()?;
                let rot = r.vector()?;
                let w = r.float()?;
                ensure!(
                    head.len() < 100. && (rot.dot(rot) + w * w - 1.).abs() < 0.01,
                    "invalid tracked head"
                );
                ensure!(
                    dt > 0. && dt <= 60. && scaled >= 0. && t.abs() <= 86400.,
                    "invalid frame time"
                );
                if let Some(last) = frames.last() {
                    ensure!(index > last.index, "out-of-order frame {index}");
                }
                if continuous || frames.is_empty() {
                    ensure!(
                        last_input.map_or(true, |p| p.checked_add(1) == Some(index)),
                        "missing or overlapping detector frame before {index}"
                    );
                }
                last_input = Some(index);
                frames.push(Frame {
                    index,
                    t,
                    dt,
                    scaled,
                    head,
                    world_head: if world {
                        let p = r.vector()?;
                        let v = r.vector()?;
                        let w = r.float()?;
                        ensure!(
                            p.len() < 100. && (v.dot(v) + w * w - 1.).abs() < 0.001,
                            "invalid world transform"
                        );
                        // A reflected rotation axis is a pseudovector.
                        Some(Pose {
                            p,
                            q: [-v.0, -v.1, -v.2, w],
                        })
                    } else {
                        None
                    },
                    blades: [r.blade(world)?, r.blade(world)?],
                    height: r.float()?,
                    half: r.float()?,
                    state: None,
                    paused_since_last: resumed,
                });
                resumed = false;
            }
            b'S' => {
                let f = frames.last_mut().context("state without frame")?;
                ensure!(
                    f.index == index && f.state.is_none(),
                    "duplicate or unmatched score state {index}"
                );
                f.state = Some(State {
                    raw: r.count()?,
                    adjusted: r.count()?,
                    combo: r.count()?,
                    mult: r.count()?,
                    energy: r.float()?,
                });
            }
            b'C' => {
                let id = r.count()?;
                ensure!(contacts.len() < 300000, "too many contacts");
                let c = Contact {
                    frame: index,
                    t: r.float()?,
                    beat: r.float()?,
                    grid: [r.int()?, r.int()?],
                    color: r.int()?,
                    kind: r.int()?,
                    hand: r.int()?,
                    flags: r.int()?,
                    position: r.vector()?,
                    distance: r.float()?,
                    speed: r.float()?,
                };
                ensure!(
                    (0..=2).contains(&c.color)
                        && (-1..=1).contains(&c.hand)
                        && (0..=15).contains(&c.flags),
                    "invalid contact {id}"
                );
                ensure!(contacts.insert(id, c).is_none(), "duplicate contact {id}");
            }
            b'J' => {
                let id = r.count()?;
                ensure!(awards.len() < 300000, "too many judgments");
                let a = Award {
                    frame: index,
                    t: r.float()?,
                    verdict: r.count()?,
                    mult: r.count()?,
                    total: r.count()?,
                    parts: [r.count()?, r.count()?, r.count()?],
                    ratings: if world {
                        Some([r.float()?, r.float()?])
                    } else {
                        None
                    },
                };
                ensure!(
                    a.verdict <= 3 && a.total <= 115 && a.mult <= 8,
                    "invalid judgment {id}"
                );
                ensure!(awards.insert(id, a).is_none(), "duplicate judgment {id}");
            }
            b'W' => {
                ensure!(walls.len() < 300000, "too many wall entries");
                walls.push((index, r.float()?));
            }
            b'P' => {
                ensure!(pause.is_none(), "duplicate pause");
                pause = Some(r.float()?);
                pauses += 1;
            }
            b'U' => {
                let duration = r.float()? - pause.take().context("resume without pause")?;
                ensure!((0.0..=86400.).contains(&duration), "invalid pause duration");
                resumed = true;
            }
            b'Z' => {
                let end = End {
                    frame: index,
                    outcome: r.count()?,
                    song: r.float()?,
                    signed_raw: r.int()?,
                    adjusted: r.count()?,
                    best: r.count()?,
                    energy: r.float()?,
                    invalid: r.byte()? != 0,
                };
                ensure!(
                    r.count()? as usize == frames.len()
                        && r.count()? as usize == contacts.len()
                        && r.count()? as usize == awards.len(),
                    "record count mismatch"
                );
                ensure!(r.0.is_empty(), "trailing data after results");
                break end;
            }
            _ => bail!("unknown record {tag}"),
        }
    };
    ensure!(
        !frames.is_empty() && !contacts.is_empty(),
        "empty trace or no note judgments"
    );
    ensure!(
        end.frame >= frames.last().unwrap().index && pause.is_none(),
        "invalid end frame or open pause"
    );
    ensure!(
        awards.keys().all(|id| contacts.contains_key(id)),
        "judgment with no contact"
    );
    Ok(Trace {
        meta,
        detector,
        frames,
        contacts,
        awards,
        walls,
        pauses,
        end,
    })
}

impl Trace {
    // Legacy 0.1.0 captures used BS Utils, which negated the final
    // multiplied score on vetoed clears. New recordings have no such marker.
    fn reference_raw(&self) -> Result<u32> {
        let value = self.end.signed_raw;
        if value >= 0 {
            return Ok(value as u32);
        }
        ensure!(
            self.end.outcome == 1 && self.meta["plugin"] == "0.1.0" && self.meta["veto"] == true,
            "negative final score without a vetoed clear"
        );
        let raw = value.checked_abs().context("invalid signed final score")? as u32;
        let awarded: u64 = self
            .awards
            .values()
            .map(|a| u64::from(a.mult) * u64::from(a.total))
            .sum();
        ensure!(
            awarded == u64::from(raw),
            "vetoed final score {value} disagrees with recorded awards {awarded}"
        );
        Ok(raw)
    }
}

#[derive(Default)]
struct Diff {
    counts: BTreeMap<&'static str, usize>,
    examples: BTreeMap<&'static str, Vec<Value>>,
}
impl Diff {
    fn add(&mut self, reason: &'static str, example: impl FnOnce() -> Value) {
        *self.counts.entry(reason).or_default() += 1;
        let samples = self.examples.entry(reason).or_default();
        if samples.len() < SAMPLE_LIMIT {
            samples.push(example());
        }
    }
    fn field(&mut self, reason: &'static str, frame: u32, reference: u64, simulated: u64) {
        if reference != simulated {
            self.add(
                reason,
                || json!({"frame":frame,"game":reference,"pulsecut":simulated}),
            );
        }
    }
    fn energy(&mut self, reason: &'static str, frame: u32, reference: f32, simulated: f32) {
        if (reference - simulated).abs() > 0.00001 {
            self.add(
                reason,
                || json!({"frame":frame,"game":reference,"pulsecut":simulated}),
            );
        }
    }
}

fn number(meta: &Value, key: &str) -> Result<f32> {
    let x = meta[key]
        .as_f64()
        .with_context(|| format!("missing {key}"))? as f32;
    ensure!(x.is_finite(), "nonfinite setting {key}");
    Ok(x)
}
#[derive(Clone, Copy)]
struct Settings {
    mods: Mods,
    fixed: Option<f32>,
    height: f32,
    automatic: bool,
}

fn settings(m: &Value) -> Result<Settings> {
    ensure!(m["version"] == "1.40.8_7379", "unsupported game version");
    match m["plugin"].as_str() {
        Some("0.1.0") => ensure!(m["veto"] == true, "missing legacy submission veto"),
        Some("0.2.0" | "0.3.0" | "0.4.0" | "0.5.0") => ensure!(
            m.get("veto").is_none(),
            "unexpected legacy field in passive recording"
        ),
        _ => bail!("unsupported recorder version"),
    }
    ensure!(
        m["practice"] == false && m["left"] == false,
        "practice or left-handed play"
    );
    ensure!(
        m["mode"] == "Solo"
            && m["label"]
                .as_str()
                .is_some_and(|s| s.starts_with("Standard ")),
        "only solo Standard is comparable"
    );
    let hash = m["hash"]
        .as_str()
        .and_then(|s| s.strip_prefix("custom_level_"))
        .context("custom chart ID required")?;
    ensure!(
        hash.len() == 40 && hash.bytes().all(|v| v.is_ascii_hexdigit()),
        "invalid custom chart hash"
    );
    let tokens = m["mods"].as_str().context("missing modifiers")?;
    for group in [["NF", "BE", "IF"], ["FS", "SS", "SF"], ["DA", "GN", "NA"]] {
        ensure!(
            tokens.split(',').filter(|s| group.contains(s)).count() <= 1,
            "conflicting modifiers"
        );
    }
    let mods = super::verify::playback_mods(tokens).context("unsupported modifiers")?;
    ensure!(
        (number(m, "speed")? - mods.rate()).abs() < 1e-5,
        "unsupported playback rate"
    );
    let height = number(m, "height")?;
    ensure!((0.5..=3.).contains(&height), "invalid player height");
    let automatic = m["automatic"]
        .as_bool()
        .context("missing automatic height flag")?;
    let value = number(m, "jumpValue")?;
    let fixed = match m["jumpType"].as_str() {
        Some("JumpDuration") if (0.1..=5.).contains(&value) => Some(value),
        Some("BeatOffset") if value == 0. => None,
        _ => bail!("unsupported jump setting or nonzero dynamic offset"),
    };
    Ok(Settings {
        mods,
        fixed,
        height,
        automatic,
    })
}

struct Prediction {
    contact: u32,
    finalized: Option<u32>,
    speed: f32,
    hit: Feedback,
}

fn match_index(chart: &Chart, c: &Contact, used: &[bool]) -> Result<usize> {
    let lo = chart.notes.partition_point(|n| n.t < c.beat - 0.002);
    let hi = chart.notes.partition_point(|n| n.t <= c.beat + 0.002);
    let mut candidates = (lo..hi).filter(|&i| {
        let n = &chart.notes[i];
        !used[i]
            && !n.fake
            && (if c.color == 2 {
                n.kind == Kind::Bomb
            } else {
                n.kind != Kind::Bomb
                    && n.hand == c.color as usize
                    && (n.kind == Kind::Link) == matches!(c.kind, 5 | 8)
            })
            && n.grid == c.grid
    });
    let first = candidates.next().context("no matching note")?;
    ensure!(candidates.next().is_none(), "ambiguous stack");
    Ok(first)
}
fn same_kind(recorded: i32, simulated: Kind) -> bool {
    matches!(
        (recorded, simulated),
        (0, Kind::Bomb)
            | (1, Kind::Tap)
            | (2, Kind::Head)
            | (3, Kind::Tail)
            | (4, Kind::Chain)
            | (5, Kind::Link)
            | (6, Kind::Both)
            | (7, Kind::Both)
            | (8, Kind::Link)
    )
}
fn verdict(fault: u8) -> u32 {
    match fault {
        0 => 0,
        3 => 3,
        4 => 2,
        _ => 1,
    }
}
fn compare_notes(t: &Trace, chart: &Chart, hits: &[Option<Prediction>], diff: &mut Diff) -> Value {
    let mut used = vec![false; chart.notes.len()];
    let mut categories = BTreeMap::<String, usize>::new();
    let mut plus = 0;
    let mut minus = 0;
    let mut equal = 0;
    for (&id, c) in &t.contacts {
        let a = t.awards.get(&id);
        if a.is_none() {
            diff.add(
                "unfinalizedReference",
                || json!({"id":id,"frame":c.frame,"time":c.t}),
            );
        }
        let i = match match_index(chart, c, &used) {
            Ok(i) => i,
            Err(e) => {
                diff.add("unmatchedReference",||json!({"id":id,"frame":c.frame,"songTime":c.beat,"grid":c.grid,"reason":e.to_string()}));
                continue;
            }
        };
        used[i] = true;
        let n = &chart.notes[i];
        *categories.entry(format!("{:?}", n.kind)).or_default() += 1;
        if !same_kind(c.kind, n.kind) {
            diff.add(
                "scoringType",
                || json!({"index":i,"game":c.kind,"pulsecut":format!("{:?}",n.kind)}),
            );
        }
        let Some(p) = &hits[i] else {
            diff.add(
                "missingInPulsecut",
                || json!({"index":i,"frame":c.frame,"time":c.t,"game":a.map(|v|v.verdict)}),
            );
            continue;
        };
        let h = p.hit;
        let key = || {
            json!({"index":i,"beatTime":c.beat,"gameFrame":c.frame,"pulsecutFrame":p.contact,
            "gameTime":c.t,"pulsecutTime":h.t,"gameHand":c.hand,"pulsecutHand":if h.fault==4{-1}else{h.hand as i32},
            "gameFlags":c.flags,"gameSpeed":c.speed,"pulsecutSpeed":p.speed})
        };
        if p.contact != c.frame || (c.t - h.t).abs() > 0.0001 {
            diff.add("contactTime", key);
        }
        if c.hand != if h.fault == 4 { -1 } else { h.hand as i32 } {
            diff.add("cutHand", key);
        }
        if c.hand >= 0 && c.color != 2 && h.fault != 4 {
            if (c.flags & 1 != 0) != (p.speed > 2.) {
                diff.add("speedThreshold", key);
            }
            if (c.speed - p.speed).abs() > 0.01 {
                diff.add("contactSpeed", key);
            }
        }
        if c.hand >= 0 && (c.position - h.pos).len() > 0.001 {
            diff.add("position",||json!({"index":i,"frame":c.frame,"distanceMeters":(c.position-h.pos).len(),
                "game":[c.position.0,c.position.1,c.position.2],"pulsecut":[h.pos.0,h.pos.1,h.pos.2]}));
        }
        let Some(a) = a else { continue };
        if a.frame < c.frame || a.frame > t.end.frame || a.t + 0.0001 < c.t {
            diff.add("invalidReferenceTiming", key);
        }
        if a.verdict != verdict(h.fault) {
            diff.add(
                "judgment",
                || json!({"contact":key(),"game":a.verdict,"pulsecut":verdict(h.fault)}),
            );
        }
        if p.finalized != Some(a.frame) {
            diff.add(
                "completionFrame",
                || json!({"index":i,"game":a.frame,"gameTime":a.t,"pulsecut":p.finalized}),
            );
        } else if let Ok(at) = t.frames.binary_search_by_key(&a.frame, |f| f.index) {
            if (a.t - t.frames[at].t).abs() > 0.0001 {
                diff.add(
                    "completionTime",
                    || json!({"index":i,"frame":a.frame,"game":a.t,"pulsecut":t.frames[at].t}),
                );
            }
        }
        if a.verdict == 0 && h.fault == 0 {
            if (c.distance - h.cut_offset.len()).abs() > 0.001 {
                diff.add(
                    "centerDistance",
                    || json!({"index":i,"game":c.distance,"pulsecut":h.cut_offset.len()}),
                );
            }
            diff.field(
                "awardMultiplier",
                c.frame,
                a.mult as u64,
                h.multiplier as u64,
            );
        }
        // Reference-only diagnostics. Fixed portions of a score have no
        // variable swing to compare, even when a buffer exports a rating.
        if let Some(ratings) = a.ratings.filter(|_| a.verdict == 0 && h.fault == 0) {
            let pre = matches!(n.kind, Kind::Tap | Kind::Head | Kind::Chain);
            let post = matches!(n.kind, Kind::Tap | Kind::Tail);
            if pre && (ratings[0] - h.ratings[0]).abs() > 0.00001
                || post && (ratings[1] - h.ratings[1]).abs() > 0.00001
            {
                diff.add(
                    "swingRating",
                    || json!({"contact":key(),"game":ratings,"pulsecut":h.ratings}),
                );
            }
        }
        if a.total > h.total {
            minus += 1;
        } else if a.total < h.total {
            plus += 1;
        } else {
            equal += 1;
        }
        let parts = [h.before, h.accuracy, h.after];
        if a.total != h.total || a.parts != parts {
            diff.add("cutPoints",||json!({"contact":key(),"game":a.total,"pulsecut":h.total,"gameParts":a.parts,
                "pulsecutParts":parts,"gameRatings":a.ratings,"pulsecutRatings":h.ratings,"gameDistance":c.distance,"pulsecutDistance":h.cut_offset.len()}));
        }
    }
    for (i, p) in hits.iter().enumerate() {
        if let Some(p) = p {
            if !used[i] {
                diff.add("extraInPulsecut",||json!({"index":i,"frame":p.contact,"time":p.hit.t,"verdict":verdict(p.hit.fault)}));
            }
        } else if t.end.outcome == 1
            && !used[i]
            && !chart.notes[i].fake
            && chart.notes[i].kind != Kind::Bomb
        {
            diff.add(
                "missingFromBoth",
                || json!({"index":i,"beatTime":chart.notes[i].t}),
            );
        }
    }
    json!({"kinds":categories,"equalPoints":equal,"pulsecutHigher":plus,"pulsecutLower":minus})
}

fn evaluate(t: &Trace, mut chart: Chart, config: Settings) -> Result<Value> {
    ensure!(
        matches!(t.end.outcome, 1 | 2),
        "quit or restart without a final result"
    );
    ensure!(chart.count > 0, "no scoring objects");
    let raw = t.reference_raw()?;
    let first = &t.frames[0];
    // Only legacy recordings need a second pass seeded by a detector result.
    let startup = !matches!(t.meta["plugin"].as_str(), Some("0.4.0" | "0.5.0"))
        && config.automatic
        && first.t == 0.
        && first.height != config.height;
    if startup {
        ensure!(
            (0.5..=3.).contains(&first.height),
            "invalid initial detector height"
        );
    }
    let mut result = simulate(t, &mut chart, config, raw, startup)?;
    if startup {
        // Report the settings-only control even if the initialized run agrees.
        let control = simulate(t, &mut chart, config, raw, false)?;
        result["fromSettingsOnly"] = json!({
            "status":control["status"], "raw":control["raw"], "notes":control["notes"],
            "differences":control["differences"],"examples":control["examples"],
            "maxAutoHeightError":control["diagnostics"]["maxAutoHeightError"]
        });
    }
    Ok(result)
}

fn simulate(
    t: &Trace,
    chart: &mut Chart,
    config: Settings,
    raw: u32,
    startup: bool,
) -> Result<Value> {
    let Settings {
        mods,
        fixed,
        height,
        automatic,
    } = config;
    chart.place(fixed, |_| height);
    let mut tracker = automatic.then(|| map::HeightTracker::new(chart, height));
    let head_frames = t.detector.partition_point(|s| s.index < t.frames[0].index);
    let mut inputs = t.detector.iter().peekable();
    let mut missing_height_frames = 0;
    let mut first_gap = None;
    if startup {
        if let Some(h) = &mut tracker {
            h.restore_startup(t.frames[0].height);
        }
    }
    let mut game = Game::new(chart, mods, 0.);
    let mut predictions: Vec<Option<Prediction>> = (0..chart.notes.len()).map(|_| None).collect();
    let mut diff = Diff::default();
    if t.end.invalid {
        diff.add("invalidatedByGame", || json!({"frame":t.end.frame}));
    }
    let mut wall_frames = vec![];
    let mut failure = None;
    let mut dt_total = 0f64;
    let mut peak_dt = 0f32;
    let mut max_speed_error = 0f32;
    let mut max_angle_error: Option<f32> = None;
    let mut max_height_error = 0f32;
    let mut max_clock_error = 0f32;
    let mut max_length_error = 0f32;
    let mut max_scaled_error = 0f32;
    let mut states = 0;
    let mut first_zero = None;
    let mut prev: Option<&Frame> = None;
    if (number(&t.meta, "njs")? - chart.speed).abs() > 1e-4 {
        diff.add(
            "njs",
            || json!({"game":t.meta["njs"],"pulsecut":chart.speed}),
        );
    }
    for f in &t.frames {
        let index = f.index;
        dt_total += f.dt as f64;
        peak_dt = peak_dt.max(f.dt);
        max_scaled_error = max_scaled_error.max((f.scaled - f.dt).abs());
        if let Some(h) = &mut tracker {
            while let Some(input) = inputs.next_if(|s| s.index < index) {
                h.update(chart, input.song, input.scaled, input.eye_y, !mods.no_walls);
            }
        }
        if let Some(old) = prev {
            if automatic
                && f.paused_since_last
                && index > old.index + 1
                && t.meta["plugin"] != "0.5.0"
            {
                missing_height_frames += index - old.index - 1;
                first_gap.get_or_insert(index);
                diff.add("missingPauseInputs",||json!({"after":old.index,"next":index,
                    "reason":"Recorder skipped head positions during pause. Subsequent predictions assume frozen height."}));
            }
            if !f.paused_since_last && index != old.index + 1 {
                diff.add("frameGap", || json!({"after":old.index,"next":index}));
            }
            if f.t < old.t - 0.0001 {
                diff.add(
                    "songClockReversed",
                    || json!({"frame":index,"before":old.t,"after":f.t}),
                );
            }
            if !f.paused_since_last {
                for hand in 0..2 {
                    let elapsed = f.blades[hand].endpoints.time - old.blades[hand].endpoints.time;
                    max_clock_error = max_clock_error.max((elapsed - f.scaled).abs());
                }
            }
        }
        prev = Some(f);
        if let Some(h) = &mut tracker {
            // The height sample precedes LateUpdate.
            let error = (f.height - h.current_height()).abs();
            max_height_error = max_height_error.max(error);
            if error > 0.00001 {
                diff.add(
                    "automaticHeight",
                    || json!({"frame":index,"game":f.height,"pulsecut":h.current_height()}),
                );
            }
            h.update(chart, f.t, f.scaled, f.head.1, !mods.no_walls);
        }
        if let Some(jump) = fixed {
            if f.t > 0. && f.half > 0. && (f.half - jump).abs() > 0.0001 {
                diff.add(
                    "jumpDuration",
                    || json!({"frame":index,"game":f.half,"pulsecut":jump}),
                );
            }
        }
        let old_walls = game.score.walls;
        // A live Pulsecut failure freezes the result, including pending swings.
        if failure.is_none() {
            // The movement clock already includes any gap across a pause.
            // Neither the recorded speed nor any award is supplied as input.
            game.advance(
                chart,
                f.t,
                f.head,
                f.blades.each_ref().map(|b| Some(b.endpoints)),
                f.scaled,
                true,
                [None; 2],
                f.world_head,
            );
        }
        for hand in 0..2 {
            let b = &f.blades[hand];
            if let (Some(reference), Some(actual)) = (b.angle, game.hands[hand].last_angle()) {
                let error = (reference - actual).abs();
                max_angle_error = Some(max_angle_error.unwrap_or(0.).max(error));
                if error > 0.0001 {
                    diff.add(
                        "segmentAngle",
                        || json!({"frame":index,"hand":hand,"game":reference,"pulsecut":actual}),
                    );
                }
            }
            max_speed_error = max_speed_error.max((b.speed - game.hands[hand].speed()).abs());
            max_length_error = max_length_error.max((b.length - 1.).abs());
            if (b.length - 1.).abs() > 0.001 {
                diff.add(
                    "bladeLength",
                    || json!({"frame":index,"hand":hand,"game":b.length,"pulsecut":1}),
                );
            }
        }
        if old_walls != game.score.walls {
            wall_frames.push(index);
        }
        if game.failed() && failure.is_none() {
            failure = Some(index);
        }
        for (idx, &hit) in game.feedback.iter().enumerate() {
            let p = predictions[hit.note_index].get_or_insert(Prediction {
                contact: index,
                finalized: None,
                speed: game.hands[hit.hand].speed(),
                hit,
            });
            if p.finalized.is_none() {
                p.hit = hit;
                if !game.follow.iter().any(|follow| follow.feedback == idx) {
                    p.finalized = Some(index);
                }
            }
        }
        if let Some(s) = &f.state {
            states += 1;
            if first_zero.is_none() && s.energy <= 0.00001 {
                first_zero = Some(index);
            }
            diff.field("frameRaw", index, s.raw as u64, game.score.raw);
            diff.field(
                "frameAdjusted",
                index,
                s.adjusted as u64,
                game.score.adjusted(mods),
            );
            diff.field("combo", index, s.combo as u64, game.score.combo as u64);
            diff.field("multiplier", index, s.mult as u64, game.score.mult as u64);
            diff.energy("energy", index, s.energy, game.score.energy);
        } else if index != t.end.frame {
            diff.add("missingState", || json!({"frame":index}));
        }
    }
    ensure!(states > 0, "no end-of-frame score samples");
    let notes = compare_notes(t, chart, &predictions, &mut diff);
    if t.walls.iter().map(|w| w.0).ne(wall_frames.iter().copied()) {
        diff.add("wallEntries", || {
            json!({"game":t.walls.iter().take(20).collect::<Vec<_>>(),
             "pulsecut":wall_frames.iter().take(20).collect::<Vec<_>>()})
        });
    }
    let end = &t.end;
    diff.field("finalRaw", end.frame, raw as u64, game.score.raw);
    diff.field(
        "finalAdjusted",
        end.frame,
        end.adjusted as u64,
        game.score.adjusted(mods),
    );
    diff.field(
        "bestCombo",
        end.frame,
        end.best as u64,
        game.score.best as u64,
    );
    diff.energy("finalEnergy", end.frame, end.energy, game.score.energy);
    if (end.outcome == 2) != failure.is_some() {
        diff.add(
            "failure",
            || json!({"gameFailed":end.outcome==2,"pulsecutFailedAt":failure}),
        );
    }
    if end.outcome == 2 && failure != first_zero {
        diff.add(
            "failureFrame",
            || json!({"gameZeroEnergy":first_zero,"pulsecut":failure}),
        );
    }
    let mut judgments = [0usize; 4];
    for a in t.awards.values() {
        judgments[a.verdict as usize] += 1;
    }
    Ok(json!({
        "status":if diff.counts.is_empty(){"matched"}else{"different"},
        "chart":t.meta["hash"],"difficulty":t.meta["label"],"mods":t.meta["mods"],
        "version":t.meta["version"],"recorder":t.meta["plugin"],"plugins":t.meta["plugins"],
        "bladeSpace":if t.frames[0].world_head.is_some() {"world"}else{"player"},
        "automaticHeight":automatic,"fixedHalfJump":fixed,
        "heightStart":{"configured":height,"firstSample":t.frames[0].height,"restored":startup,"headFrames":head_frames},
        "heightGaps":{"recordedInputs":t.detector.len()-head_frames,"missingPausedFrames":missing_height_frames,"firstUnverifiedFrame":first_gap},
        "outcome":if end.outcome==1{"clear"}else{"fail"},"endTime":end.song,
        "frames":t.frames.len(),"states":states,"pauses":t.pauses,"contacts":t.contacts.len(),
        "good":judgments[0],"bad":judgments[1],"missed":judgments[2],"bombs":judgments[3],
        "wallEntries":t.walls.len(),"pulsecutWallEntries":wall_frames.len(),"notes":notes,
        "raw":{"game":raw,"recorded":end.signed_raw,"vetoSign":end.signed_raw<0,
               "pulsecut":game.score.raw,"delta":game.score.raw as i64-i64::from(raw)},
        "adjusted":{"game":end.adjusted,"pulsecut":game.score.adjusted(mods)},
        "diagnostics":{"meanFps":t.frames.len() as f64/dt_total,"maxFrameSeconds":peak_dt,"maxSpeedError":max_speed_error,"maxSegmentAngleError":max_angle_error,
           "maxBladeLengthError":max_length_error,"maxBladeClockError":max_clock_error,"maxScaledDeltaError":max_scaled_error,
           "maxAutoHeightError":max_height_error,"failedAtFrame":failure,"gameZeroEnergyAtFrame":first_zero},
        "differences":diff.counts,"examples":diff.examples
    }))
}

fn read_trace(path: &Path) -> Result<Trace> {
    ensure!(
        path.extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("pcvr")),
        "incomplete capture (.partial)"
    );
    let mut bytes = vec![];
    fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "trace exceeds 256 MiB");
    decode(&bytes)
}

// Input to the offline DLL comparison. Both histories receive only blade
// samples. A second test starts standardized tap swings at recorded contacts.
// Neither test uses recorded ratings, speed, judgments or score.
pub fn movement_samples(path: &Path, output: &Path) -> Result<()> {
    use std::io::{BufWriter, Write};
    let t = read_trace(path)?;
    ensure!(
        t.meta["version"] == "1.40.8_7379",
        "unexpected game version"
    );
    let mut out = BufWriter::new(fs::File::create_new(output)?);
    out.write_all(b"PCMOVE02")?;
    out.write_all(&(t.frames.len() as u32).to_le_bytes())?;
    let mut samples = super::movement::Samples::default();
    let mut starts = BTreeMap::new();
    for c in t.contacts.values().filter(|c| c.hand >= 0 && c.color != 2) {
        starts
            .entry((c.frame, c.hand as usize))
            .or_insert_with(Vec::new)
            .push(c.position);
    }
    for f in t.frames {
        out.write_all(&f.index.to_le_bytes())?;
        for (i, b) in f.blades.iter().enumerate() {
            let mut contacts = starts.remove(&(f.index, i)).unwrap_or_default();
            if let Some(pose) = f.world_head {
                for p in &mut contacts {
                    *p = pose.point(*p - f.head);
                }
            }
            samples.hand(&mut out, i, b.endpoints, &contacts)?;
        }
    }
    ensure!(starts.is_empty(), "contact without movement frame");
    samples.finish(&mut out)?;
    out.flush()?;
    Ok(())
}

fn compare_file(path: &Path, songs: &[Song]) -> Result<Value> {
    let t = read_trace(path)?;
    let config = settings(&t.meta)?;
    let (song, diff) = replay::locate(songs, &t.meta, None)?;
    evaluate(&t, map::load(&songs[song], diff)?, config)
}

pub fn run(path: &Path, root: &Path, report: Option<&Path>) -> Result<()> {
    let mut files = vec![];
    if path.is_dir() {
        for item in fs::read_dir(path)? {
            let p = item?.path();
            if p.extension().is_some_and(|s| {
                s.eq_ignore_ascii_case("pcvr") || s.eq_ignore_ascii_case("partial")
            }) {
                files.push(p);
            }
        }
        files.sort();
    } else {
        files.push(path.to_owned());
    }
    let songs = library::index(root)?;
    let mut runs = vec![];
    let (mut matched, mut different, mut incomplete) = (0, 0, 0);
    let mut restored = 0;
    let mut total_notes = 0u64;
    let mut gains = 0u64;
    let mut losses = 0u64;
    for file in files {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let mut row = match compare_file(&file, &songs) {
            Ok(v) => {
                total_notes += v["contacts"].as_u64().unwrap_or(0);
                gains += v["notes"]["pulsecutHigher"].as_u64().unwrap_or(0);
                losses += v["notes"]["pulsecutLower"].as_u64().unwrap_or(0);
                if v["status"] == "matched" {
                    matched += 1;
                } else {
                    different += 1;
                }
                let initialization = if v["heightStart"]["restored"] == true {
                    restored += 1;
                    " from first detector height"
                } else {
                    ""
                };
                println!(
                    "{name}  {}{initialization}  game {} / Pulsecut {}  {}",
                    v["status"].as_str().unwrap(),
                    v["raw"]["game"],
                    v["raw"]["pulsecut"],
                    v["differences"]
                );
                if v["raw"]["vetoSign"] == true {
                    println!("  BS Utils marked this clear as unranked. Recorded awards confirm the raw score.");
                }
                if let Some(control) = v.get("fromSettingsOnly") {
                    println!(
                        "  Starting from settings alone ({})  Pulsecut {}  {} higher, {} lower  {}",
                        control["status"].as_str().unwrap(),
                        control["raw"]["pulsecut"],
                        control["notes"]["pulsecutHigher"],
                        control["notes"]["pulsecutLower"],
                        control["differences"]
                    );
                }
                v
            }
            Err(e) => {
                incomplete += 1;
                println!("{name}  inconclusive  {e:#}");
                json!({"status":"inconclusive","reason":format!("{e:#}")})
            }
        };
        row["file"] = name.as_ref().into();
        runs.push(row);
    }
    println!("{matched} matched, {different} different, {incomplete} inconclusive. {total_notes} contacts. Higher on {gains} cuts, lower on {losses}.");
    if restored > 0 {
        println!("{restored} run(s) used the recorded initial height. The settings-only checks above are separate.");
    }
    if let Some(out) = report {
        let mut file = fs::File::create_new(out)
            .with_context(|| format!("create report {}", out.display()))?;
        serde_json::to_writer_pretty(
            &mut file,
            &json!({
                "format":"Pulsecut comparison 1","traces":runs.len(),
                "matched":matched,"different":different,"inconclusive":incomplete,"contacts":total_notes,
                "restoredInitialHeight":restored,
                "pulsecutHigherCuts":gains,"pulsecutLowerCuts":losses,"exampleLimitPerCategory":SAMPLE_LIMIT,
                "runs":runs
            }),
        )?;
        file.write_all(b"\n")?;
        println!("Saved {}", out.display());
    }
    ensure!(!runs.is_empty(), "no .pcvr or .partial traces");
    ensure!(
        different == 0 && incomplete == 0,
        "comparison has differences or incomplete evidence"
    );
    Ok(())
}
