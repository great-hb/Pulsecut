//! Recompute base scores from judgment data without reading player names or uploading anything.
use super::{rated_components, Game, Kind, Mods, Score};
use crate::{
    bsor::{self, Motion, Replay},
    library, map,
    replay::scoresaber::File,
};
use anyhow::{ensure, Result};
use std::{collections::BTreeMap, fs, path::Path};

pub(crate) fn recompute(r: &Replay) -> u64 {
    with_pending(r, &[])
}

fn recorded_kind(n: &bsor::Note) -> Kind {
    match n.kind {
        2 | 9 => Kind::Head,
        3 => Kind::Tail,
        4 => Kind::Chain,
        5 => Kind::Link,
        6 | 7 | 10 => Kind::Both,
        _ => Kind::Tap,
    }
}

fn recorded_points(n: &bsor::Note) -> u32 {
    let k = recorded_kind(n);
    let (a, b, c) = rated_components(k, n.before, n.after, n.distance);
    if k == Kind::Link {
        k.max()
    } else {
        a + b + c
    }
}

// Unfinished good cuts advance combo and multiplier before they pay any points.
// Keep this separate from the strict, event-only comparison.
fn with_pending(r: &Replay, pending: &[f32]) -> u64 {
    let mut score = Score::default();
    let mut walls = r.walls.iter().peekable();
    let mut pending = pending.iter().peekable();
    for n in &r.notes {
        loop {
            let wall = walls.peek().map_or(f32::INFINITY, |w| w.time);
            let cut = pending.peek().map_or(f32::INFINITY, |&&t| t);
            if wall.min(cut) > n.time {
                break;
            }
            if wall <= cut {
                score.wall();
                walls.next();
            } else {
                score.hit(0);
                pending.next();
            }
        }
        let k = recorded_kind(n);
        match n.event {
            0 => score.hit(recorded_points(n)),
            1 | 2 => score.fault(k, n.event == 1),
            3 => score.fault(Kind::Bomb, true),
            _ => {}
        }
    }
    score.raw
}

fn scoresaber_file(path: &Path) -> bool {
    path.extension().is_some_and(|x| {
        ["dat", "ssreplay", "replay"]
            .iter()
            .any(|e| x.eq_ignore_ascii_case(e))
    })
}
fn scoresaber_events(file: File) -> Result<Replay> {
    let score = file.scores.last().map_or(-1, |s| s.1);
    let events = file.cuts;
    ensure!(
        score >= 0 && !events.is_empty(),
        "Missing ScoreSaber judgments or invalid score"
    );
    let mut notes = Vec::with_capacity(events.len());
    for c in events {
        // ScoreSaber stores the game enum directly, BSOR packs it in the note ID.
        let kind = match c.kind {
            _ if c.event == 4 => 1,
            kind @ 1..=5 => kind,
            6 | 7 => 6,
            8 => 5,
            _ => anyhow::bail!("Unsupported ScoreSaber scoring type {}", c.kind),
        };
        notes.push(bsor::Note {
            time: c.time,
            kind,
            event: c.event - 1,
            distance: c.distance,
            before: c.before,
            after: c.after,
            beat_time: c.beat,
            hand: c.hand.max(0) as usize,
            ..Default::default()
        });
    }
    // ScoreSaber records in award order. Restore contact order before
    // advancing the multiplier. Use the same within-frame priority as Game.
    notes.sort_by(|a, b| {
        let priority = |n: &bsor::Note| {
            if n.event == 0 {
                recorded_kind(n).max()
            } else {
                u32::MAX
            }
        };
        a.time
            .total_cmp(&b.time)
            .then_with(|| a.beat_time.total_cmp(&b.beat_time))
            .then_with(|| priority(a).cmp(&priority(b)))
            .then_with(|| b.hand.cmp(&a.hand))
    });
    Ok(Replay {
        version: format!("ScoreSaber format {}", file.version),
        score,
        fail_time: file.fail_time,
        notes,
        walls: file
            .walls
            .into_iter()
            .map(|time| bsor::Wall {
                time,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    })
}
fn read_events(file: &Path) -> Result<Replay> {
    if scoresaber_file(file) {
        scoresaber_events(File::open(file)?)
    } else {
        bsor::read(file)
    }
}
fn files(path: &Path, include_ss: bool) -> Result<Vec<std::path::PathBuf>> {
    let paths = if path.is_dir() {
        fs::read_dir(path)?
            .map(|e| e.map(|v| v.path()))
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|p| {
                p.is_file()
                    && (p
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("bsor"))
                        || (include_ss && scoresaber_file(p)))
            })
            .collect::<Vec<_>>()
    } else {
        vec![path.to_owned()]
    };
    ensure!(!paths.is_empty(), "No compatible replay files found");
    Ok(paths)
}
pub fn run(path: &Path, report: Option<&Path>) -> Result<()> {
    let paths = files(path, true)?;
    let count = paths.len();
    let mut events = 0;
    let (mut higher, mut lower) = (0, 0);
    let mut groups = BTreeMap::new();
    let mut failed = 0;
    for file in paths {
        let r = match read_events(&file) {
            Ok(r) => r,
            Err(e) => {
                if failed < 3 {
                    eprintln!("Unreadable replay: {}", e.root_cause())
                }
                failed += 1;
                continue;
            }
        };
        let value = recompute(&r);
        let delta = value as i64 - r.score as i64;
        events += r.notes.len();
        higher += usize::from(delta > 0);
        lower += usize::from(delta < 0);
        if !path.is_dir() || delta != 0 {
            println!(
                "{} events, {} wall contacts, calculated {value}, recorded {}, difference {delta}",
                r.notes.len(),
                r.walls.len(),
                r.score
            );
        }
        let group = groups
            .entry((r.version.clone(), r.fail_time > 0.))
            .or_insert([0usize; 3]);
        group[0] += 1;
        group[1] += usize::from(delta == 0);
        group[2] += r.notes.len();
    }
    let mut mismatches = 0;
    for ((version, fail), [total, matched, notes]) in groups {
        println!(
            "{version} {}: {matched}/{total} exact base scores across {notes} recorded events",
            if fail {
                "failure recorded"
            } else {
                "no failure flagged"
            }
        );
        mismatches += total - matched;
    }
    if let Some(file) = report {
        serde_json::to_writer_pretty(
            fs::File::create_new(file)?,
            &serde_json::json!({
                "format":"pulsecut.events.1",  "files":count, "unreadable":failed,
                "events":events, "matched":count-failed-mismatches, "higher":higher, "lower":lower
            }),
        )?;
    }
    ensure!(
        failed == 0 && mismatches == 0,
        "{mismatches} score mismatches, {failed} unreadable replays"
    );
    Ok(())
}

pub(crate) fn playback_mods(value: &str) -> Option<Mods> {
    let mut m = Mods::default();
    for token in value.split(',') {
        match token.trim() {
            "" => {}
            "NF" => m.life = 1,
            "IF" => m.life = 2,
            "BE" => m.life = 3,
            "FS" => m.speed = 1,
            "SF" => m.speed = 2,
            "SS" => m.speed = 3,
            "NB" => m.no_bombs = true,
            "NO" => m.no_walls = true,
            "DA" => m.vision = 1,
            "GN" => m.vision = 2,
            "NA" => m.vision = 3,
            "SA" => m.strict = true,
            "PM" => m.pro = true,
            "SC" => m.small = true,
            _ => return None,
        }
    }
    Some(m)
}

// Both containers can identify the same scheduled chart object. Keep
// outcomes, contact times and scores out of chart matching and tempo fitting.
pub(crate) struct Beat {
    pub beat_time: f32,
    pub grid: [i32; 2],
    pub hand: usize,
    pub link: bool,
    pub bomb: bool,
}

pub(crate) fn schedule(r: &Replay) -> Vec<Beat> {
    r.notes
        .iter()
        .map(|n| Beat {
            beat_time: n.beat_time,
            grid: n.grid,
            hand: n.hand,
            link: n.kind == 5,
            bomb: n.event == 3,
        })
        .collect()
}

pub(crate) fn align(chart: &map::Chart, beats: &[Beat]) -> Option<Vec<usize>> {
    let mut used = vec![false; chart.notes.len()];
    beats
        .iter()
        .map(|e| {
            let a = chart.notes.partition_point(|n| n.t < e.beat_time - 0.002);
            let b = chart.notes.partition_point(|n| n.t <= e.beat_time + 0.002);
            // One saber can cut a whole stack on the same beat. Its contacts
            // need not be recorded in the chart's source order.
            let index = (a..b)
                .filter(|&i| {
                    let n = &chart.notes[i];
                    !n.fake
                        && !used[i]
                        && if e.bomb {
                            n.kind == Kind::Bomb
                        } else {
                            n.kind != Kind::Bomb && n.hand == e.hand
                        }
                })
                .min_by_key(|&i| {
                    let n = &chart.notes[i];
                    (
                        (n.kind == Kind::Link) != e.link,
                        n.grid != e.grid,
                        (n.t - e.beat_time).abs().to_bits(),
                    )
                })?;
            used[index] = true;
            Some(index)
        })
        .collect()
}

// Fit one scale through the origin using scheduled beats only. No hit
// times, cut measurements or results participate in the estimate.
fn clock_scale(pairs: &[(f32, f32)]) -> Option<f64> {
    if pairs.len() < 32 {
        return None;
    }
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    let (mut xy, mut xx) = (0., 0.);
    for &(local, scheduled) in pairs {
        lo = lo.min(local);
        hi = hi.max(local);
        xy += local as f64 * scheduled as f64;
        xx += local as f64 * local as f64;
    }
    let k = xy / xx;
    if hi - lo < 10.
        || !(1e-6..=1e-4).contains(&(k - 1.).abs())
        || pairs
            .iter()
            .any(|&(x, y)| (x as f64 * k - y as f64).abs() > 0.00005)
    {
        return None;
    }
    Some(k)
}

pub(crate) fn replay_timing(
    song: &map::Song,
    diff: usize,
    rules: map::lanes::Rules,
    c: &map::Chart,
    beats: &[Beat],
    indices: &[usize],
) -> Option<(map::Chart, f64)> {
    let pairs: Vec<_> = indices
        .iter()
        .zip(beats)
        .map(|(&i, e)| (c.notes[i].t, e.beat_time))
        .collect();
    let scale = clock_scale(&pairs)?;
    let revised = map::load_timed(song, diff, scale, rules).ok()?;
    if align(&revised, beats)?.as_slice() != indices
        || indices
            .iter()
            .zip(beats)
            .any(|(&i, e)| (revised.notes[i].t - e.beat_time).abs() > 0.00005)
    {
        return None;
    }
    Some((revised, scale))
}

struct Audit {
    raw: u64,
    decisions: usize,
    points: usize,
    good: usize,
    pending: Vec<f32>,
    differences: Vec<serde_json::Value>,
}

struct Comparison {
    original: Option<Audit>,
    scale: f64,
    poses: Audit,
    measured: Audit,
}

fn simulate(r: &Replay, m: &Motion, songs: &[map::Song]) -> Result<Comparison, &'static str> {
    let mods = playback_mods(&r.modifiers).ok_or("unsupported modifiers")?;
    if m.frames.is_empty() {
        return Err("no pose frames");
    }
    if r.notes.is_empty() {
        return Err("no judgments");
    }
    // Resolve by chart metadata and check every recorded event against the
    // map. Reject ambiguous versions instead of choosing by their score.
    let mut titles = songs
        .iter()
        .filter(|s| s.title.trim().eq_ignore_ascii_case(m.title.trim()))
        .peekable();
    if titles.peek().is_none() {
        return Err("title missing from library");
    }
    let schedule = schedule(r);
    let beats = schedule.as_slice();
    let rules = map::lanes::Rules::of(
        m.pulsecut
            .as_ref()
            .and_then(|v| v["rules"].as_str())
            .unwrap_or(&r.version),
    )
    .handed(m.left_handed);
    let mut candidates = titles.flat_map(|s| {
        s.diffs.iter().enumerate().filter_map(move |(i, d)| {
            if d.label != m.label {
                return None;
            }
            let c = map::load_timed(s, i, 1., rules).ok()?;
            let indices = align(&c, beats)?;
            Some((c, indices, s, i))
        })
    });
    let (mut c, indices, song, diff) = candidates
        .next()
        .ok_or("no matching difficulty and event sequence")?;
    // Duplicate imports can differ in cover or preview metadata while
    // producing exactly the same notes, walls, jumps and timing.
    if candidates.any(|(other, ..)| other != c) {
        return Err("multiple matching charts");
    }
    let mut scale = 1.;
    let mut local = None;
    if let Some((updated, k)) = replay_timing(song, diff, rules, &c, beats, &indices) {
        local = Some(evaluate(r, m, &mut c, &indices, mods, false));
        c = updated;
        scale = k;
    }
    let poses = evaluate(r, m, &mut c, &indices, mods, false);
    let measured = evaluate(r, m, &mut c, &indices, mods, true);
    Ok(Comparison {
        original: local,
        scale,
        poses,
        measured,
    })
}

fn evaluate(
    r: &Replay,
    m: &Motion,
    c: &mut map::Chart,
    indices: &[usize],
    mods: Mods,
    with_speed: bool,
) -> Audit {
    let last = r.notes.last().unwrap().time;
    let half = m.jump * 0.5 / c.speed;
    c.place_recorded((0.1..=5.).contains(&half).then_some(half), |t| {
        crate::map::spawn_height(&m.heights, t).unwrap_or(if m.height > 0. {
            m.height
        } else {
            1.8
        })
    });
    let mut game = Game::new(c, mods, m.start);
    let mut hits = vec![None; c.notes.len()];
    let mut pauses = m.pauses.iter().copied().peekable();
    let mut previous = m.start;
    for frame in &m.frames {
        let time = frame.time;
        // Duplicate timestamps refresh orientation without generating
        // a sweep. Apply the pause duration to the first moving frame.
        while pauses.peek().is_some_and(|&(p, _)| p < time) {
            game.resume(pauses.next().unwrap().1);
        }
        let dt = frame.elapsed(&mut previous, mods.rate());
        if with_speed {
            game.evaluate_frame(c, time, frame.hands, frame.head.p, dt, frame.measured);
        } else {
            game.tick_frame(c, time, frame.hands, frame.head.p, dt);
        }
        for &hit in &game.feedback {
            hits[hit.note_index] = Some(hit);
        }
    }
    let mut audit = Audit {
        raw: game.score.raw,
        decisions: 0,
        points: 0,
        good: 0,
        pending: Vec::new(),
        differences: Vec::new(),
    };
    let mut recorded = vec![false; c.notes.len()];
    for (e, &i) in r.notes.iter().zip(indices) {
        recorded[i] = true;
        if e.event == 0 {
            audit.good += 1;
        }
        let expected = (e.event == 0).then(|| recorded_points(e));
        let Some(h) = hits[i] else {
            audit.differences.push(serde_json::json!({"index":i,"songTime":e.beat_time,"recordedTime":e.time,"recorded":e.event,"expectedPoints":expected,"simulated":null}));
            continue;
        };
        let event = match h.fault {
            0 => 0,
            4 => 2,
            3 => 3,
            _ => 1,
        };
        if event != e.event || expected.is_some_and(|v| v != h.total) {
            audit.differences.push(serde_json::json!({"index":i,"songTime":e.beat_time,"recordedTime":e.time,"simulatedTime":h.t,
                "recorded":e.event,"simulated":event,"expectedPoints":expected,"simulatedPoints":h.total,
                "before":h.before,"center":h.accuracy,"after":h.after}));
        }
        if event != e.event {
            continue;
        }
        audit.decisions += 1;
        if event == 0 && h.total == recorded_points(e) {
            audit.points += 1;
        }
    }
    for f in &game.follow {
        let h = game.feedback[f.feedback];
        if !recorded[h.note_index] && h.t < last {
            audit.pending.push(h.t);
        }
    }
    audit.pending.sort_by(f32::total_cmp);
    audit
}

pub fn motion(path: &Path, root: &Path, report: Option<&Path>) -> Result<()> {
    let paths = files(path, false)?;
    let songs = library::index(root)?;
    let (mut exact, mut audited, mut events, mut decisions, mut good, mut points) =
        (0, 0, 0, 0, 0, 0);
    let (mut strict, mut reconstructed) = (0, 0);
    let (mut local_exact, mut retimed, mut assisted, mut assisted_decisions, mut assisted_points) =
        (0, 0, 0, 0, 0);
    let (mut local_decisions, mut local_points) = (0, 0);
    let mut skipped = BTreeMap::new();
    let mut rows = Vec::new();
    for file in &paths {
        let (r, m) = bsor::motion(file)?;
        let raw = recompute(&r);
        strict += usize::from(raw == r.score as u64);
        let result = match simulate(&r, &m, &songs) {
            Ok(a) => a,
            Err(reason) => {
                if report.is_some() {
                    rows.push(
                        serde_json::json!({"chart":m.hash,"difficulty":m.label,"skipped":reason}),
                    );
                }
                reconstructed += usize::from(raw == r.score as u64);
                *skipped.entry(reason).or_insert(0usize) += 1;
                continue;
            }
        };
        let Comparison {
            original,
            scale,
            poses: a,
            measured,
        } = result;
        let baseline = original.as_ref().unwrap_or(&a);
        let local = baseline.raw;
        local_decisions += baseline.decisions;
        local_points += baseline.points;
        local_exact += usize::from(local == r.score as u64);
        retimed += usize::from(scale != 1.);
        assisted += usize::from(measured.raw == r.score as u64);
        assisted_decisions += measured.decisions;
        assisted_points += measured.points;
        let adjusted = with_pending(&r, &a.pending);
        if report.is_some() {
            let detail = |audit: &Audit| {
                serde_json::json!({
                    "score":audit.raw, "matched":audit.decisions, "matchingPoints":audit.points,
                    "differences":audit.differences
                })
            };
            rows.push(serde_json::json!({
                "chart":m.hash,"difficulty":m.label,"version":r.version,"modifiers":r.modifiers,
                "frames":m.frames.len(),"recorded":r.score,"judgments":r.notes.len(),"good":a.good,
                "localTiming":detail(baseline),"clockScale":scale,
                "motion":a.raw,"matched":a.decisions,"matchingPoints":a.points,"differences":a.differences,
                "speedAssisted":detail(&measured),"recordedEvents":raw,"withInferredPending":adjusted
            }));
        }
        if !path.is_dir()
            || !a.pending.is_empty()
            || raw != r.score as u64
            || scale != 1.
            || measured.raw != r.score as u64
            || !measured.differences.is_empty()
            || a.raw != r.score as u64
            || a.decisions != r.notes.len()
            || a.good != a.points
        {
            println!("{} / {} | local {local}, poses {}, with measured speed {}, recorded {}, events {}, events with {} inferred pending cuts {}",m.title,m.label,a.raw,measured.raw,r.score,raw,a.pending.len(),adjusted);
        }
        reconstructed += usize::from(adjusted == r.score as u64);
        exact += usize::from(a.raw == r.score as u64);
        audited += 1;
        events += r.notes.len();
        decisions += a.decisions;
        good += a.good;
        points += a.points;
    }
    if let Some(file) = report {
        let out = fs::File::create_new(file)?;
        serde_json::to_writer_pretty(
            out,
            &serde_json::json!({
                "format":"pulsecut.motion.2","tested":audited,
                "skipped":paths.len()-audited,"judgments":events,"good":good,
                "localTimingExact":local_exact,"retimed":retimed,"exact":exact,
                "speedAssistedExact":assisted,"runs":rows
            }),
        )?;
    }
    for (reason, count) in skipped {
        println!("Skipped {count} for {reason}");
    }
    println!("Poses with unmodified local timing: {local_exact}/{audited} exact totals, {local_decisions}/{events} matching judgments, {local_points}/{good} identical good cut values.");
    println!("Poses with replay beat timing ({retimed} adjusted): {exact}/{audited} exact totals, {decisions}/{events} matching judgments, {points}/{good} identical good cut values. {} skipped.",paths.len()-audited);
    println!("With recorded blade speeds: {assisted}/{audited} exact totals, {assisted_decisions}/{events} matching judgments, {assisted_points}/{good} identical good cut values.");
    println!(
        "Recorded judgments: {strict}/{} exact. With inferred pending cuts: {reconstructed}/{}.",
        paths.len(),
        paths.len()
    );
    ensure!(
        audited > 0
            && local_exact == audited
            && local_decisions == events
            && local_points == good
            && assisted == audited
            && assisted_decisions == events
            && assisted_points == good
            && exact == audited
            && audited == paths.len()
            && decisions == events
            && points == good,
        "Motion comparison incomplete or different"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsor::{Note, Wall};
    use crate::replay::scoresaber::Cut;
    #[test]
    fn scoresaber_events_recompute_without_a_chart_or_running_scores() {
        let read = |score, rows: &[(f32, i32, i32, [f32; 3], f32, i32)], walls: &[f32]| {
            scoresaber_events(File {
                version: "3.1.0".into(),
                scores: vec![(0., score)],
                cuts: rows
                    .iter()
                    .map(|&(time, kind, event, rating, beat, hand)| Cut {
                        time,
                        kind,
                        event,
                        distance: rating[0],
                        before: rating[1],
                        after: rating[2],
                        beat,
                        hand,
                    })
                    .collect(),
                walls: walls.to_vec(),
                ..Default::default()
            })
        };
        let rows = [
            (1.2, 7, 1, [0.; 3], 1., 1),
            (1., 1, 1, [0., 1., 1.], 1., 0),
            (2., 8, 1, [0.; 3], 2., 0),
            (3., 0, 4, [0.; 3], 3., -1),
            (4., 4, 1, [0., 1., 1.], 4., 1),
        ];
        let r = read(123, &rows, &[1.5]).unwrap();
        assert_eq!(recompute(&r), 115 + 230 + 20 + 85);
        let reversed = [(1., 1, 1, [0., 1., 1.], 1., 0), (1., 1, 1, [0.; 3], 1., 1)];
        assert_eq!(recompute(&read(0, &reversed, &[]).unwrap()), 15 + 230);
        assert!(read(0, &[], &[]).is_err());
        assert!(read(0, &[(1., 9, 1, [0., 1., 1.], 1., 0)], &[]).is_err());
    }
    #[test]
    fn clock_fit_requires_a_single_small_consistent_drift() {
        let mut anchors: Vec<_> = (1..=64).map(|i| (i as f32, i as f32 * 0.999988)).collect();
        assert!((clock_scale(&anchors).unwrap() - 0.999988).abs() < 1e-7);
        assert!(clock_scale(&anchors[..10]).is_none());
        anchors[10].1 += 0.0002;
        assert!(clock_scale(&anchors).is_none());
        for k in [1., 0.99, 1.002] {
            for (x, y) in &mut anchors {
                *y = *x * k;
            }
            assert!(clock_scale(&anchors).is_none());
        }
    }
    #[test]
    fn pending_swing_can_increase_multiplier_without_an_award() {
        let r = Replay {
            notes: vec![Note {
                time: 2.,
                kind: 1,
                distance: 0.06,
                ..Note::default()
            }],
            ..Replay::default()
        };
        assert_eq!(recompute(&r), 12);
        assert_eq!(with_pending(&r, &[1.99]), 24);
        assert_eq!(with_pending(&r, &[2.01]), 12);
    }

    #[test]
    fn recorded_total_is_only_used_for_comparison() {
        let full = Note {
            time: 1.,
            kind: 1,
            before: 1.2,
            after: 1.,
            ..Note::default()
        };
        let mut replay = Replay {
            notes: vec![
                full.clone(),
                full.clone(),
                Note {
                    time: 3.,
                    kind: 4,
                    ..full.clone()
                },
                Note {
                    time: 4.,
                    kind: 5,
                    ..full
                },
            ],
            walls: vec![Wall {
                time: 2.,
                energy: 0.5,
            }],
            ..Replay::default()
        };
        assert_eq!(recompute(&replay), 115 + 230 + 85 + 40);
        replay.score = 42;
        assert_eq!(recompute(&replay), 470);
    }
}
