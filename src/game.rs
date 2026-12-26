//! Live cut evaluation, with point definitions and multiplier progression from ChroViewer.
use crate::{
    map::{lanes::turned, Chart, Kind, Sample},
    math::{Pose, V},
};
use std::ops::Range;
pub mod mod_checks;
pub mod movement;
mod record;
pub use record::Journal;
pub(crate) mod heading;
mod links;
#[cfg(test)]
mod order_tests;
pub mod score_checks;
pub(crate) mod slides;
pub mod trace;
pub mod verify;

#[derive(Clone, Copy, Debug)]
pub struct Feedback {
    pub note_index: usize,
    pub t: f32,
    pub pos: V,
    pub kind: Kind,
    pub before: u32,
    pub after: u32,
    pub accuracy: u32,
    pub total: u32,
    pub fault: u8,
    pub hand: usize,
    pub multiplier: u32,
    // Unrounded values retained for trace diagnostics, before and after.
    pub ratings: [f32; 2],
    pub timing: f32,
    pub event: usize,
    pub failure_index: usize,
    pub cut_offset: V,
    /// Lane direction of the note in degrees.
    pub turn: i32,
}

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub speed: usize,
    pub life: usize,
    pub vision: usize,
    pub no_bombs: bool,
    pub no_walls: bool,
    pub strict: bool,
    pub small: bool,
    pub pro: bool,
    pub auto: bool,
}

impl Mods {
    pub fn rate(self) -> f32 {
        [1., 1.2, 1.5, 0.85].get(self.speed).copied().unwrap_or(1.)
    }

    pub fn factor(self, depleted: bool) -> i32 {
        (100. * self.multiplier(depleted)).round() as i32
    }

    // The 1.40.8 modifier list is accumulated in single precision in this order.
    // Rounding the displayed percentage first can change the final integer score.
    fn multiplier(self, depleted: bool) -> f32 {
        let mut value = 1.0_f32;
        if self.life == 1 && depleted {
            value -= 0.50;
        }
        if self.no_walls {
            value -= 0.05;
        }
        if self.no_bombs {
            value -= 0.10;
        }
        if self.vision == 1 {
            value += 0.07;
        }
        value += [0., 0.08, 0.10, -0.30][self.speed];
        if self.vision == 3 {
            value -= 0.30;
        }
        if self.vision == 2 {
            value += 0.11;
        }
        value.max(0.)
    }

    pub fn labels(self) -> [&'static str; 9] {
        [
            ["Normal", "Faster +8%", "Super fast +10%", "Slower -30%"]
                .get(self.speed)
                .copied()
                .unwrap_or("Normal"),
            ["Normal", "No fail", "One life", "Four lives"]
                .get(self.life)
                .copied()
                .unwrap_or("Normal"),
            ["Normal", "Fade arrows +7%", "Ghost +11%", "No arrows -30%"]
                .get(self.vision)
                .copied()
                .unwrap_or("Normal"),
            if self.no_bombs { "Off -10%" } else { "On" },
            if self.no_walls { "Off -5%" } else { "On" },
            if self.strict { "Strict" } else { "Normal" },
            if self.small { "Small" } else { "Normal" },
            if self.pro { "Pro" } else { "Normal" },
            if self.auto { "Autoplay" } else { "Manual" },
        ]
    }

    pub fn cycle(&mut self, i: usize) {
        match i {
            0 => self.speed = (self.speed + 1) % 4,
            1 => self.life = (self.life + 1) % 4,
            2 => self.vision = (self.vision + 1) % 4,
            3 => self.no_bombs = !self.no_bombs,
            4 => self.no_walls = !self.no_walls,
            5 => self.strict = !self.strict,
            6 => self.small = !self.small,
            7 => self.pro = !self.pro,
            _ => self.auto = !self.auto,
        }
    }
}

fn round_even(value: f32) -> u32 {
    value.round_ties_even().max(0.) as u32
}

fn cut_components(kind: Kind, before: f32, after: f32, dist: f32) -> (u32, u32, u32) {
    rated_components(kind, before / 100., after / 60., dist)
}
fn rated_components(kind: Kind, before: f32, after: f32, dist: f32) -> (u32, u32, u32) {
    if kind == Kind::Link || kind == Kind::Bomb {
        return (0, 0, 0);
    }
    let pre = match kind {
        Kind::Tail | Kind::Both => 70,
        _ => round_even(70. * before.clamp(0., 1.)),
    };
    let post = match kind {
        Kind::Head | Kind::Both => 30,
        Kind::Chain => 0,
        _ => round_even(30. * after.clamp(0., 1.)),
    };
    let accuracy = round_even(15. * (1. - (dist / 0.3).clamp(0., 1.)));
    (pre, post, accuracy)
}

/// Farthest a cut can pass from the center of a note and still earn this accuracy.
pub fn accuracy_radius(accuracy: u8) -> f32 {
    0.3 * (15.5 - accuracy as f32) / 15.
}
#[test]
fn accuracy_radius_is_the_scoring_boundary() {
    for accuracy in 10..=15 {
        let r = accuracy_radius(accuracy);
        let score = |dist| rated_components(Kind::Tap, 1., 1., dist).2;
        assert_eq!(score(r - 1e-4), accuracy as u32);
        assert_eq!(score(r + 1e-4), accuracy as u32 - 1);
    }
}

#[cfg(test)]
fn points(kind: Kind, before: f32, after: f32, dist: f32) -> u32 {
    if kind == Kind::Link || kind == Kind::Bomb {
        return kind.max();
    }
    let (pre, post, accuracy) = cut_components(kind, before, after, dist);
    pre + post + accuracy
}

fn hit_fault(bomb: bool, correct_hand: bool, correct_direction: bool) -> u8 {
    if bomb {
        3
    } else if !correct_hand {
        2
    } else if !correct_direction {
        1
    } else {
        0
    }
}

// Coordinates are reflected on Z relative to the installed comparer.
// Numeric comparisons deliberately treat +0 and -0 as the same coordinate.
fn compare_contacts((da, a): (f32, V), (db, b): (f32, V)) -> std::cmp::Ordering {
    let cmp = |x: f32, y: f32| x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal);
    cmp(da, db)
        .then_with(|| cmp(b.0, a.0))
        .then_with(|| cmp(b.1, a.1))
        .then_with(|| cmp(a.2, b.2))
}

pub struct Score {
    pub raw: u64,
    pub combo: u32,
    pub best: u32,
    pub mult: u32,
    pub progress: u32,
    pub missed: u32,
    pub bad: u32,
    pub hazards: u32,
    pub walls: u32,
    pub energy: f32,
    pub depleted: bool,
    pub last: u32,
    pending_energy: f32,
}

impl Default for Score {
    fn default() -> Self {
        Self {
            raw: 0,
            combo: 0,
            best: 0,
            mult: 1,
            progress: 0,
            missed: 0,
            bad: 0,
            hazards: 0,
            walls: 0,
            energy: 0.5,
            depleted: false,
            last: 0,
            pending_energy: 0.,
        }
    }
}

impl Score {
    fn for_life(life: usize) -> Self {
        Self {
            energy: if life >= 2 { 1. } else { 0.5 },
            ..Self::default()
        }
    }

    pub fn adjusted(&self, m: Mods) -> u64 {
        (self.raw as f32 * m.multiplier(self.depleted)).floor() as u64
    }

    fn energy(&mut self, m: Mods, delta: f32) {
        if self.depleted {
            return;
        }
        if m.life >= 2 {
            if delta < 0. {
                let damage = [0., 0., 1., 0.25].get(m.life).copied().unwrap_or(1.);
                self.energy = (self.energy - damage).clamp(0., 1.);
            }
        } else {
            self.energy = (self.energy + delta).clamp(0., 1.);
        }
        self.energy = self.energy.clamp(0., 1.);
        if self.energy <= 1e-5 {
            self.energy = 0.;
            self.depleted = true;
        }
    }

    // Combo and energy see contacts immediately. ScoreController
    // processes a separate queue ordered by beat and execution priority.
    fn contact(&mut self, kind: Kind, fault: u8) {
        if fault == 0 {
            self.combo += 1;
            self.best = self.best.max(self.combo);
        } else {
            self.combo = 0;
        }
        self.pending_energy += match (kind, fault) {
            (Kind::Bomb, _) => -0.15,
            (Kind::Link, 0) => 0.002,
            (Kind::Link, 4) => -0.03,
            (Kind::Link, _) => -0.025,
            (_, 0) => 0.01,
            (_, 4) => -0.15,
            _ => -0.10,
        };
    }

    fn finish_energy(&mut self, m: Mods, inside: bool, dt: f32) {
        // A wall causes one combo break on entry but drains energy on
        // every overlapping frame, before the combined note delta.
        if inside && dt > 0. {
            self.energy(m, -1.3 * dt);
        }
        let change = std::mem::take(&mut self.pending_energy);
        if change != 0. {
            self.energy(m, change)
        }
    }

    fn hit(&mut self, value: u32) {
        if self.mult < 8 {
            self.progress += 1;
            if self.progress >= self.mult * 2 {
                self.mult *= 2;
                self.progress = 0;
            }
        }
        self.raw += value as u64 * self.mult as u64;
        self.last = value;
    }

    fn fault(&mut self, k: Kind, bad: bool) {
        self.progress = 0;
        self.mult = (self.mult / 2).max(1);
        self.last = 0;
        if k == Kind::Bomb {
            self.hazards += 1;
        } else if bad {
            self.bad += 1;
        } else {
            self.missed += 1;
        }
    }

    fn wall(&mut self) {
        self.combo = 0;
        self.progress = 0;
        self.mult = (self.mult / 2).max(1);
        self.last = 0;
        self.walls += 1;
    }
}

mod swing;
pub use swing::collision_checks;
use swing::{Blade, Collider, Hand, Rating};
struct Follow {
    hand: usize,
    rating: Rating,
    mult: u32,
    feedback: usize,
    possible: u64,
}

pub struct Game {
    pub(crate) practice_start: f32,
    pub(crate) first_note_time: Option<f32>,
    pub(crate) fade_depth: Vec<Option<f32>>,
    pub journal: Option<Journal>,
    pub head: V,
    facing: Vec<Option<[V; 3]>>,
    visual_facing: Vec<Option<[V; 3]>>,
    link_depth: Vec<f32>,
    links: Option<links::Links>,
    previous_speed: f32,
    /// Jump speed worked out at the end of the last frame. Everything that
    /// moves in the next frame uses it.
    speed: f32,
    speed_changed: bool,
    /// Speed changes up to this time have been read.
    speed_known: f32,
    /// Jump speed that moved the notes of the current frame.
    pace: f32,
    pub score: Score,
    // HUD only. Finalize maximum points with the actual award, so pending
    // swings and skipped practice notes cannot briefly lower accuracy.
    judged: u32,
    pub fc_cut: [u64; 2],
    pub hud_possible: u64,
    pub combo_break: Option<f32>,
    /// Song time when energy first reached zero. It never recovers afterwards.
    pub energy_empty: Option<f32>,
    pub rate: f32,
    pub m: Mods,
    pub done: Vec<bool>,
    pub feedback: Vec<Feedback>,
    event: usize,
    failure_counts: [usize; 4],
    hands: [Hand; 2],
    follow: Vec<Follow>,
    last: f32,
    pause_elapsed: f32,
    blade_clock: f32,
    cursor: usize,
    pub(crate) inside_wall: bool,
    pub(crate) heading: heading::Heading,
    pub(crate) slides: slides::Slides,
    // Every wall around the head last frame. Replays log each entry, while
    // the combo and multiplier react only to the first.
    touching: Vec<usize>,
    wall_transform: Option<(f32, V, f32)>,
    /// Jump speed when each wall appeared, in chart order. A wall keeps the
    /// hit box length it had then, even if the speed changes later.
    wall_speeds: Vec<f32>,
    recording: Option<std::collections::VecDeque<(f32, Option<(usize, crate::bsor::Note)>)>>,
    /// Whether a recording cuts each note well.
    good_cuts: Option<Vec<bool>>,
    pending: Vec<(usize, u8, usize)>,
}

pub fn visible(chart: &Chart, t: f32) -> Range<usize> {
    chart.notes.partition_point(|n| n.t < t - chart.fake_tail)
        ..chart.notes.partition_point(|n| n.t <= t + chart.lead)
}

const WALL_DEPTH: f32 = 0.65;

pub fn wall_z(center: f32, speed: f32, t: f32) -> f32 {
    -WALL_DEPTH + (t - center) * speed
}

impl Game {
    pub(crate) fn practice(chart: &Chart, m: Mods, target: f32) -> Self {
        Self::begin(chart, m, (target - 1.).max(0.), target)
    }

    pub fn new(chart: &Chart, m: Mods, start: f32) -> Self {
        Self::begin(chart, m, start, f32::NEG_INFINITY)
    }

    fn begin(chart: &Chart, m: Mods, start: f32, practice_start: f32) -> Self {
        let cursor = chart.notes.partition_point(|n| n.t < practice_start);
        let score = Score::for_life(m.life);
        let done: Vec<_> = chart
            .notes
            .iter()
            .map(|x| x.t < start.max(practice_start))
            .collect();
        Self {
            practice_start,
            first_note_time: chart.notes[cursor..]
                .iter()
                .find(|n| !n.fake && !(m.no_bombs && n.kind == Kind::Bomb))
                .map(|n| n.t),
            fade_depth: Vec::new(),
            journal: None,
            head: V::ZERO,
            facing: vec![None; chart.notes.len()],
            visual_facing: Vec::new(),
            link_depth: vec![0.; chart.notes.len()],
            links: links::Links::new(chart, &done).filter(|_| !m.auto),
            previous_speed: 0.,
            speed: chart.speed_at(start),
            speed_changed: false,
            speed_known: start,
            pace: chart.speed_at(start),
            score,
            judged: 0,
            fc_cut: [0; 2],
            hud_possible: 0,
            combo_break: None,
            energy_empty: None,
            rate: m.rate(),
            m,
            done,
            feedback: Vec::with_capacity(64),
            event: 0,
            failure_counts: [0; 4],
            hands: Default::default(),
            follow: Vec::with_capacity(32),
            last: start,
            pause_elapsed: 0.,
            blade_clock: 0.,
            cursor,
            inside_wall: false,
            heading: Default::default(),
            slides: Default::default(),
            touching: Vec::new(),
            wall_transform: None,
            wall_speeds: Vec::new(),
            recording: None,
            good_cuts: None,
            pending: Vec::with_capacity(32),
        }
    }

    pub(crate) fn song_time(&self) -> f32 {
        self.last
    }
    pub fn with_visuals(mut self) -> Self {
        self.visual_facing.resize(self.done.len(), None);
        if matches!(self.m.vision, 1 | 2) {
            self.fade_depth.resize(self.done.len(), None);
        }
        self
    }
    pub fn visual_sample(&self, chart: &Chart, i: usize, time: f32) -> crate::map::Sample {
        let mut s = chart.sample(&chart.notes[i], time, self.head);
        if let Some(&Some(axes)) = self.visual_facing.get(i) {
            s.face(axes);
        }
        s
    }

    pub fn failed(&self) -> bool {
        self.score.depleted && self.m.life != 1
    }

    pub fn sample(&self, chart: &Chart, i: usize, time: f32) -> crate::map::Sample {
        let mut s = chart.notes[i].sample_at(time, self.head, self.pace);
        if let Some(axes) = self.facing[i] {
            s.face(axes);
        }
        s
    }

    // Movement uses elapsed real time, including menu time. The song
    // clock, walls and energy must remain frozen while paused.
    pub fn resume(&mut self, seconds: f32) {
        self.pause_elapsed += seconds.max(0.);
    }

    fn feedback(
        &mut self,
        note_index: usize,
        t: f32,
        pos: V,
        kind: Kind,
        fault: u8,
        timing: f32,
        components: (u32, u32, u32),
    ) -> usize {
        let (before, after, accuracy) = if fault == 0 { components } else { (0, 0, 0) };
        let index = self.feedback.len();
        self.event += 1;
        // Each HSV picker advances independently of successful hits and other faults.
        let failure_index = if (1..=4).contains(&fault) && timing <= 0.5 {
            let count = &mut self.failure_counts[fault as usize - 1];
            *count += 1;
            *count - 1
        } else {
            0
        };
        self.feedback.push(Feedback {
            failure_index,
            note_index,
            t,
            pos,
            kind,
            before,
            after,
            accuracy,
            total: if fault == 0 && kind == Kind::Link {
                kind.max()
            } else {
                before + after + accuracy
            },
            fault,
            hand: 0,
            multiplier: self.score.mult,
            ratings: [0.; 2],
            timing,
            event: self.event - 1,
            cut_offset: V::ZERO,
            turn: 0,
        });
        index
    }

    pub(crate) fn play_recording(
        &mut self,
        indices: Vec<usize>,
        cuts: &[crate::bsor::Note],
        walls: &[f32],
    ) {
        let mut good = vec![false; self.done.len()];
        for (&i, cut) in indices.iter().zip(cuts) {
            good[i] = cut.event == 0;
        }
        self.good_cuts = Some(good);
        let mut queue: Vec<_> = walls.iter().map(|&t| (t, None)).collect();
        queue.extend(
            indices
                .into_iter()
                .zip(cuts.iter().cloned())
                .map(|(i, n)| (n.time, Some((i, n)))),
        );
        queue.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.recording = Some(queue.into());
    }
    /// Blade speed in metres per second, smoothed like the original's.
    pub(crate) fn blade_speed(&self, hand: usize) -> f32 {
        self.hands[hand].speed()
    }
    /// Whether a note gets a good cut, when that is known before it happens.
    pub(crate) fn known_cut(&self, note: usize) -> Option<bool> {
        if self.m.auto {
            return Some(true);
        }
        self.good_cuts.as_ref().map(|good| good[note])
    }
    pub(crate) fn recording_finished(&self) -> bool {
        self.recording.as_ref().is_some_and(|q| q.is_empty())
    }
    fn recorded_hits(&mut self, c: &Chart, now: f32) {
        while let Some((time, hit)) = self.recording.as_mut().and_then(|q| {
            if q.front().is_some_and(|e| e.0 <= now) {
                q.pop_front()
            } else {
                None
            }
        }) {
            let Some((idx, cut)) = hit else {
                self.score.wall();
                self.combo_break.get_or_insert(time);
                continue;
            };
            self.done[idx] = true;
            let n = &c.notes[idx];
            let fault = match cut.event {
                0 => 0,
                2 => 4,
                3 => 3,
                _ => 1,
            };
            let parts = rated_components(n.kind, cut.before, cut.after, cut.distance);
            let value = if n.kind == Kind::Link {
                n.kind.max()
            } else {
                parts.0 + parts.1 + parts.2
            };
            self.score.contact(n.kind, fault);
            if n.kind != Kind::Bomb {
                self.judged += 1;
                let possible = u64::from(n.kind.max())
                    * match self.judged {
                        1 => 1,
                        2..=5 => 2,
                        6..=13 => 4,
                        _ => 8,
                    };
                self.hud_possible += possible;
                if fault == 0 {
                    self.fc_cut[0] += u64::from(value) * possible / u64::from(n.kind.max().max(1));
                    self.fc_cut[1] += possible;
                }
            }
            if fault == 0 {
                self.score.hit(value);
            } else {
                self.combo_break.get_or_insert(time);
                self.score.fault(n.kind, fault != 4);
            }
            let p = self.sample(c, idx, time).p;
            let i = self.feedback(idx, time, p, n.kind, fault, time - n.t, parts);
            self.feedback[i].hand = n.hand.min(1);
            self.feedback[i].turn = n.turn;
            self.feedback[i].ratings = [cut.before, cut.after];
        }
    }
    fn expire_feedback(&mut self, now: f32) {
        let mut expired = self
            .feedback
            .partition_point(|feedback| feedback.t < now - 0.7 * self.rate);
        // At high playback speeds a crossing can keep its rating alive longer
        // than the visible feedback. Never discard its multiplier or score.
        for f in &self.follow {
            expired = expired.min(f.feedback);
        }
        if expired == 0 {
            return;
        }
        self.feedback.drain(..expired);
        self.follow.retain_mut(|follow| {
            if follow.feedback < expired {
                false
            } else {
                follow.feedback -= expired;
                true
            }
        });
    }

    pub fn tick(&mut self, c: &Chart, t: f32, poses: [Option<Pose>; 2], head: V) {
        // Replays and autoplay have a song clock, but no precise device clock.
        let elapsed = (t - self.last).max(0.) / self.rate;
        self.tick_frame(c, t, poses, head, elapsed);
    }

    // Song time determines where notes are. Measured time between poses
    // determines blade speed and swing duration, even during audio drift.
    pub fn tick_frame(
        &mut self,
        c: &Chart,
        t: f32,
        poses: [Option<Pose>; 2],
        head: V,
        elapsed: f32,
    ) {
        self.evaluate_frame(c, t, poses, head, elapsed, [None; 2]);
    }

    // A recorded speed is a measurement at one instant. It cannot create
    // a sweep, change the filter's history or supply a judgment or score.
    pub(crate) fn evaluate_frame(
        &mut self,
        c: &Chart,
        t: f32,
        poses: [Option<Pose>; 2],
        head: V,
        elapsed: f32,
        measured: [Option<f32>; 2],
    ) {
        let advanced = elapsed > 0. && elapsed.is_finite();
        let blade_dt = if advanced {
            elapsed + std::mem::take(&mut self.pause_elapsed)
        } else {
            0.
        };
        self.blade_clock += blade_dt;
        let blades = c.blades(poses.map(|p| p.map(|p| Blade::from_pose(p, self.blade_clock))));
        self.advance(
            c,
            t,
            head,
            blades,
            if advanced { elapsed } else { 0. },
            advanced,
            measured,
            None,
        );
        if !c.arcs.is_empty() {
            self.slides
                .advance(c, self.last, c.blades(poses), elapsed, &self.feedback);
        }
        if c.rotates {
            self.heading
                .advance(c, self.last, self.practice_start, elapsed);
        }
    }

    // Trace inputs may be world-space endpoints. Keep them intact and place
    // the simulated chart in the same space using the observed head transform.
    fn advance(
        &mut self,
        c: &Chart,
        t: f32,
        head: V,
        blades: [Option<Blade>; 2],
        energy_dt: f32,
        advanced: bool,
        measured: [Option<f32>; 2],
        world_head: Option<Pose>,
    ) {
        // When both coordinate systems coincide, subtracting the head
        // then adding it back introduces a second rounding of the center.
        let world_head = world_head.filter(|pose| pose.p != head || pose.q[..3] != [0.; 3]);
        let point = |p: V| world_head.map_or(p, |pose| pose.point(p - head));
        let axis = |v: V| world_head.map_or(v, |pose| pose.dir(v));
        // The sweep and cut offset can be in the recording's world space.
        // Feedback is drawn alongside the chart, in playfield coordinates.
        let in_playfield = |v: V| world_head.map_or(v, |pose| pose.inverse().dir(v));
        let previous_head = self.head;
        let previous_time = self.last;
        self.head = head;
        let m = self.m;
        let now = if t.is_finite() {
            t.max(self.last)
        } else {
            self.last
        };
        self.last = now;
        let mut sweeps = [None; 2];
        for i in 0..2 {
            if advanced || blades[i].is_none() {
                sweeps[i] = self.hands[i].sample(blades[i]);
                if let (Some(sweep), Some(speed)) = (&mut sweeps[i], measured[i]) {
                    sweep.speed = speed;
                }
            }
        }
        // The cut keeps the multiplier it earned even if a later cut breaks combo.
        self.follow.retain_mut(|f| {
            if !advanced && blades[f.hand].is_some() {
                return true;
            }
            let h = &mut self.feedback[f.feedback];
            let crossed = f.rating.crossed();
            if blades[f.hand].is_none()
                || !f.rating.step(
                    &self.hands[f.hand],
                    blades[f.hand].unwrap().time,
                    1.,
                    sweeps[f.hand],
                )
            {
                self.fc_cut[0] += u64::from(h.total) * f.possible / u64::from(h.kind.max().max(1));
                self.fc_cut[1] += f.possible;
                self.hud_possible += f.possible;
                self.score.raw += u64::from(h.total * f.mult);
                if let Some(journal) = &mut self.journal {
                    journal.finalize(h, f.rating.beatleader());
                    journal.sampled(f.hand, h.event, None, true);
                }
                return false;
            }
            if let Some(journal) = &mut self.journal {
                if f.rating.crossed() && !crossed {
                    journal.sampled(f.hand, h.event, f.rating.before_sum(), false);
                }
            }
            let (before, after, _) = rated_components(h.kind, f.rating.before, f.rating.after, 0.);
            h.before = before;
            h.after = after;
            h.ratings = [f.rating.before, f.rating.after];
            h.total = before + after + h.accuracy;
            self.score.last = h.total;
            true
        });
        if let Some(journal) = &mut self.journal {
            journal.finish_samples();
        }

        // Look rotation depends on the entire jump, including previous up
        // vectors well before a collision is possible.
        let high = c.notes.partition_point(|n| n.t <= now + c.lead);
        let pace = self.speed;
        let last_pace = std::mem::replace(&mut self.pace, pace);
        if let Some(links) = &mut self.links {
            links.moved(
                c,
                now,
                head,
                pace,
                (previous_time, previous_head, last_pace),
                self.speed_changed,
                &self.done,
                &mut self.link_depth,
            );
        }
        self.pending.clear();
        let mut overlaps = [0usize; 2];
        for idx in self.cursor..high {
            if self.done[idx] {
                continue;
            }
            let n = &c.notes[idx];
            // The fade limits are fixed at spawn even if NJS or head position changes.
            if !self.fade_depth.is_empty()
                && self.fade_depth[idx].is_none()
                && n.t - now <= n.spawn_ahead
            {
                self.fade_depth[idx] = Some(
                    crate::map::HIT_DEPTH + c.note_speed(n, now) * c.half_at(n, now)
                        - c.depth(head, n.turn),
                );
            }
            let bomb = n.kind == Kind::Bomb;
            if n.fake || bomb && m.no_bombs {
                self.done[idx] = true;
                continue;
            }
            if self.recording.is_some() {
                if now > n.t + 1. {
                    self.done[idx] = true;
                }
                continue;
            }
            let (fault, hand) = if m.auto {
                if n.t > now {
                    // Autoplay never sweeps a controller, but its rendered
                    // notes still carry their previous up vector through the jump.
                    if !self.visual_facing.is_empty() && n.turns() {
                        let half = n.half_at_speed(pace);
                        if n.t - now <= half {
                            let sample = n.sample_at(now, head, pace);
                            self.visual_facing[idx] = Some(n.viewer_turn(
                                &sample,
                                now,
                                half,
                                head,
                                self.visual_facing[idx],
                            ));
                        }
                    }
                    continue;
                }
                self.done[idx] = true;
                if bomb {
                    continue;
                }
                (0, n.hand)
            } else if if bomb {
                // A bomb stops being cuttable halfway through its jump.
                let half = n.half_at_speed(pace);
                n.elapsed(now, half) / (2. * half) >= 0.5
            } else {
                now >= n.t + 0.15
            } {
                self.done[idx] = true;
                if bomb {
                    continue;
                }
                (4, n.hand)
            } else {
                let half = n.half_at_speed(pace);
                if n.t - now > half {
                    continue;
                }
                let mut sample = n.sample_at(now, head, pace);
                // The last orientation before the beat stays fixed for late cuts.
                if !bomb && n.turns() {
                    if now < n.t {
                        if let Some(prev) = self.visual_facing.get_mut(idx) {
                            *prev = Some(n.viewer_turn(&sample, now, half, head, *prev));
                        }
                        // Noodle evaluates look rotation before applying the new
                        // position. Collisions still use the current position.
                        let p = if c.noodle && self.facing[idx].is_some() {
                            n.sample_at(previous_time, previous_head, last_pace).p
                        } else {
                            sample.p
                        };
                        let origin = Sample { p, ..sample };
                        // Seeking into a jump skips the earlier updates. In
                        // that case the tile already has its animated roll.
                        let axes = if self.facing[idx].is_none() && previous_time > n.t - half {
                            sample.facing()
                        } else {
                            n.turn(&origin, now, half, head, self.facing[idx])
                        };
                        self.facing[idx] = Some(axes);
                    }
                    if let Some(axes) = self.facing[idx] {
                        sample.face(axes);
                    }
                }
                if !sample.interactive {
                    continue;
                }
                // Repeated replay timestamps can change the view after
                // resuming, but do not generate a new swept blade.
                if !advanced || sweeps.iter().all(Option::is_none) {
                    continue;
                }
                let shape = if n.kind == Kind::Link {
                    Collider::Link(self.link_depth[idx])
                } else if m.pro && !bomb && !n.burst_head {
                    let depth = |p: V| turned(p, -n.turn).2;
                    let z = depth(sample.p);
                    let prev = if previous_time >= n.t - n.half_at_speed(last_pace) {
                        depth(n.sample_at(previous_time, previous_head, last_pace).p)
                    } else {
                        z
                    };
                    Collider::Pro(z - prev)
                } else {
                    Collider::Standard
                };
                // A left-hand contact can take the note before the right hand.
                let Some(hit) = [0, 1].into_iter().find_map(|hand| {
                    let sweep = sweeps[hand]?;
                    let result = sweep.object_contact(
                        point(sample.p),
                        sample.axes.map(axis),
                        n.kind,
                        n.any,
                        hand == n.hand,
                        m,
                        shape,
                        &mut overlaps[hand],
                        sample.size,
                        n.ignore_bad,
                    )?;
                    Some((result, hand))
                }) else {
                    continue;
                };
                self.done[idx] = true;
                hit
            };
            self.pending.push((idx, fault, hand));
            if !m.auto && fault < 3 {
                if let Some(group) = n.link {
                    for j in self.cursor..high {
                        let other = &c.notes[j];
                        if !self.done[j]
                            && !other.fake
                            && other.link == Some(group)
                            && other.kind != Kind::Bomb
                            && other.t - now <= other.spawn_ahead
                        {
                            self.done[j] = true;
                            self.pending.push((j, fault, hand));
                        }
                    }
                }
            }
        }
        let check_walls = !m.no_walls && !m.auto;
        let mut inside = false;
        let mut touched = Vec::new();
        if check_walls {
            // Head interaction tests the last obstacle transform against
            // this frame's head. At spawn only the initial transform exists.
            let (time, before, speed) = self
                .wall_transform
                .replace((now, head, pace))
                .unwrap_or((now, head, pace));
            let at_head = time - (WALL_DEPTH + head.2 - c.depth(before, 0)) / speed;
            let span = time - at_head;
            // A wall that appeared at a higher speed can outlast its end time.
            let late = if c.changes_speed() { 0.15 } else { 0. };
            for index in c.nearby_walls(time, span.max(late), (-span).max(0.)) {
                let wall = &c.walls[index];
                // The prefix maximum in wall_range also spans shorter walls
                // that ended while a longer one is still active.
                if wall.fake || wall.t < self.practice_start {
                    continue;
                }
                let overlaps = if wall.animated() {
                    (wall.turn == 0 || time <= wall.end + 0.15)
                        && wall
                            .sample(time, c.depth(before, wall.turn), speed, c.wall_jump(speed))
                            .is_some_and(|s| s.contains(head))
                } else {
                    let end = match self.wall_speeds.get(index) {
                        Some(&own) if own != speed => wall.t + (wall.end - wall.t) * own / speed,
                        _ => wall.end,
                    };
                    // Obstacles stop counting 0.15 s after their end time.
                    time <= wall.end + 0.15
                        && wall.t <= at_head
                        && at_head <= end
                        && (head.0 - wall.center.0).abs() <= wall.ext.0
                        && (head.1 - wall.center.1).abs() <= wall.ext.1
                };
                if overlaps {
                    inside = true;
                    if self.journal.is_none() {
                        break;
                    }
                    touched.push(index);
                }
            }
        }
        // The multiplier changes on entry into the union of obstacle volumes.
        if self.recording.is_some() {
            self.recorded_hits(c, now);
        } else if inside && !self.inside_wall {
            self.combo_break.get_or_insert(now);
            self.score.wall();
            if let Some(journal) = &mut self.journal {
                journal.combo_changed(now, self.score.combo);
            }
        }
        if let Some(journal) = &mut self.journal {
            let mut penalty = inside && !self.inside_wall;
            for &index in touched.iter().filter(|i| !self.touching.contains(i)) {
                let wall = &c.walls[index];
                journal.walls.push(crate::replay::export::Wall {
                    index,
                    penalty: std::mem::take(&mut penalty),
                    exit_time: None,
                    id: wall.replay_id,
                    energy: self.score.energy,
                    exit_energy: 0.,
                    time: now,
                    spawn_time: wall.t,
                });
            }
        }
        self.touching = touched;

        // Misses are reported by note movement before saber updates.
        // The left sweep runs first. NoteCutter orders colliders by squared
        // distance from the previous tip minus the cached radius squared.
        if !m.auto && self.pending.len() > 1 {
            let order = |hand, fault| if fault == 4 { 0 } else { hand + 1 };
            self.pending.sort_by(|&(i, f, h), &(j, g, k)| {
                order(h, f).cmp(&order(k, g)).then_with(|| {
                    if f == 4 {
                        return std::cmp::Ordering::Equal;
                    }
                    let sweep = sweeps[h].unwrap();
                    let contact = |idx: usize, fault| {
                        let n = &c.notes[idx];
                        let p = point(n.sample_at(now, head, pace).p);
                        // The game reads a box's radius once, when it creates
                        // the note one meter above the floor and before it
                        // scales small notes.
                        let resized = self.links.as_ref().filter(|_| fault == 0);
                        let r: f32 = if n.kind == Kind::Bomb {
                            0.18
                        } else if let (Kind::Link, Some(links)) = (n.kind, resized) {
                            links.radius(idx)
                        } else if n.kind == Kind::Link {
                            if fault == 0 {
                                links::RADIUS
                            } else {
                                1.05
                            }
                        } else if fault == 0 || (m.pro && !n.burst_head) {
                            1.25
                        } else {
                            1.175
                        };
                        (
                            (sweep.distance_sq(p) as f64 - r as f64 * r as f64) as f32,
                            p,
                        )
                    };
                    let (da, a) = contact(i, f);
                    let (db, b) = contact(j, g);
                    // The two-collider fast path visits the greater key
                    // first. Larger overlap sets use ascending Array.Sort.
                    let cmp = compare_contacts((da, a), (db, b));
                    if overlaps[h] == 2 {
                        cmp.reverse()
                    } else {
                        cmp
                    }
                })
            });
        }
        for &(idx, fault, _) in &self.pending {
            self.score.contact(c.notes[idx].kind, fault);
            if let Some(journal) = &mut self.journal {
                journal.combo_changed(now, self.score.combo);
            }
        }
        if let Some(links) = &mut self.links {
            for &(idx, fault, _) in &self.pending {
                if fault != 4 {
                    links.cut(idx, &self.link_depth);
                }
            }
        }
        // The game works out the next jump speed after the sabers moved, then
        // reads new speed changes and creates new objects.
        if now > previous_time || self.previous_speed == 0. {
            let target = c.speed_known(now, self.speed_known);
            self.speed_known = now;
            self.speed_changed = (target - self.previous_speed).abs()
                >= 1e-6
                    * self
                        .previous_speed
                        .abs()
                        .max(target.abs())
                        .max(f32::MIN_POSITIVE);
            if self.speed_changed {
                self.previous_speed = self.speed;
                self.speed = target;
            }
        }
        if let Some(links) = &mut self.links {
            links.spawn(
                c,
                now,
                head,
                self.speed,
                self.speed_changed,
                &mut self.link_depth,
            );
        }
        if c.changes_speed() {
            while let Some(wall) = c.walls.get(self.wall_speeds.len()) {
                if wall.t - now > wall.spawn_ahead() {
                    break;
                }
                self.wall_speeds.push(self.speed);
            }
        }
        // The recording also needs the order in which the sabers met the notes.
        let contacts: Vec<_> = if self.journal.is_some() {
            self.pending.iter().map(|p| p.0).collect()
        } else {
            Vec::new()
        };
        let mut started = Vec::new();
        // Equal scoring elements are inserted before earlier ties.
        if !m.auto {
            self.pending.reverse();
        }
        self.pending.sort_by(|a, b| {
            let na = &c.notes[a.0];
            let nb = &c.notes[b.0];
            let priority = |fault: u8, k: Kind| if fault == 0 { k.max() } else { 100000 };
            na.t.total_cmp(&nb.t)
                .then_with(|| priority(a.1, na.kind).cmp(&priority(b.1, nb.kind)))
        });
        for i in 0..self.pending.len() {
            let (idx, fault, hand) = self.pending[i];
            let n = &c.notes[idx];
            let sample = self.sample(c, idx, if m.auto { n.t } else { now });
            let p = sample.p;
            let mut possible = 0;
            if n.kind != Kind::Bomb {
                self.judged += 1;
                let max_mult = match self.judged {
                    1 => 1,
                    2..=5 => 2,
                    6..=13 => 4,
                    _ => 8,
                };
                possible = u64::from(n.kind.max()) * max_mult;
            }
            if fault != 0 {
                self.combo_break.get_or_insert(now);
                self.hud_possible += possible;
                self.score.fault(n.kind, fault != 4);
                let index = self.feedback(idx, now, p, n.kind, fault, now - n.t, (0, 0, 0));
                if fault != 4 {
                    self.feedback[index].pos =
                        sweeps[hand].map_or(p, |sweep| p - in_playfield(sweep.offset(point(p))));
                }
                self.feedback[index].hand = hand;
                self.record_contact(c, idx, index, sweeps[hand], false);
                continue;
            }
            let mut swing = None;
            let mut ratings = [1.; 2];
            let mut cut_offset = V::ZERO;
            let components = if m.auto {
                cut_components(n.kind, 100., 60., 0.)
            } else {
                let sweep = sweeps[hand].unwrap();
                cut_offset = sweep.offset(point(p));
                let r = Rating::start(
                    &self.hands[hand],
                    sweep,
                    point(p),
                    axis(sample.axes[2]),
                    n.kind,
                    blades[hand].unwrap().time,
                    1.,
                );
                let parts = rated_components(n.kind, r.before, r.after, cut_offset.len());
                ratings = [r.before, r.after];
                if r.needs_follow_up() {
                    swing = Some(r);
                }
                parts
            };
            let value = if n.kind == Kind::Link {
                20
            } else {
                components.0 + components.1 + components.2
            };
            // HSV can show a provisional value immediately. The score counter
            // receives the integer award only when the rating is complete.
            self.score.hit(if swing.is_some() { 0 } else { value });
            self.score.last = value;
            let feedback = self.feedback(idx, now, p, n.kind, 0, now - n.t, components);
            self.feedback[feedback].pos = p - in_playfield(cut_offset);
            self.feedback[feedback].hand = hand;
            self.feedback[feedback].turn = n.turn;
            self.feedback[feedback].cut_offset = cut_offset;
            self.feedback[feedback].ratings = ratings;
            self.record_contact(c, idx, feedback, sweeps[hand], swing.is_some());
            if let Some(rating) = swing {
                if self.journal.is_some() {
                    let event = self.feedback[feedback].event;
                    let order = contacts.iter().position(|&i| i == idx);
                    started.push((order, hand, event, rating.before_sum()));
                }
                self.follow.push(Follow {
                    hand,
                    rating,
                    mult: self.score.mult,
                    feedback,
                    possible,
                });
            } else {
                self.fc_cut[0] += u64::from(value) * possible / u64::from(n.kind.max().max(1));
                self.fc_cut[1] += possible;
                self.hud_possible += possible;
            }
        }
        while self.cursor < high && self.done[self.cursor] {
            self.cursor += 1;
        }
        if let Some(journal) = &mut self.journal {
            started.sort_by_key(|s| s.0);
            for (_, hand, event, before) in started {
                journal.started(hand, event, before);
            }
            journal.settle(now, || {
                (self.cursor..high)
                    .find(|&i| {
                        let n = &c.notes[i];
                        !self.done[i]
                            && !n.fake
                            && n.kind != Kind::Bomb
                            && n.appears_for() - now <= n.spawn_ahead
                    })
                    .map(|i| c.notes[i].t)
            });
        }

        let left_walls = self.inside_wall && !inside;
        self.inside_wall = inside;
        self.score.finish_energy(m, inside, energy_dt);
        if left_walls {
            let energy = self.score.energy;
            for wall in self.journal.iter_mut().flat_map(|j| j.open_walls()) {
                wall.exit_time = Some(now);
                wall.exit_energy = energy;
            }
        }
        if self.score.depleted {
            self.energy_empty.get_or_insert(now);
        }
        if inside {
            let energy = self.score.energy;
            for wall in self.journal.iter_mut().flat_map(|j| j.open_walls()) {
                wall.energy = energy;
            }
        }
        if let Some(journal) = &mut self.journal {
            journal.telemetry(now, &self.score, self.hud_possible);
        }
        self.expire_feedback(now);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    static TEMP_ID: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn chart_from_json(beatmap: &str) -> Chart {
        chart_needing(beatmap, "")
    }
    pub(crate) fn chart_needing(beatmap: &str, requirement: &str) -> Chart {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pulsecut-game-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temporary test chart directory");
        fs::write(
            dir.join("Info.dat"),
            r#"{"_songName":"test","_songAuthorName":"test","_songFilename":"song.ogg","_beatsPerMinute":120,"_difficultyBeatmapSets":[{"_beatmapCharacteristicName":"Standard","_difficultyBeatmaps":[{"_difficulty":"Expert","_beatmapFilename":"Expert.dat","_noteJumpMovementSpeed":10,"_customData":{"_requirements":["NEED"]}}]}]}"#
                .replace("NEED", requirement),
        )
        .expect("write temporary song info");
        fs::write(dir.join("Expert.dat"), beatmap).expect("write temporary beatmap");
        let song = crate::map::song(&dir).expect("parse temporary song");
        let chart = crate::map::load(&song, 0).expect("load temporary beatmap");
        fs::remove_dir_all(&dir).expect("remove temporary test chart directory");
        chart
    }

    pub(super) fn note_chart() -> Chart {
        chart_from_json(
            r#"{"_notes":[{"_time":1,"_lineIndex":1,"_lineLayer":1,"_type":0,"_cutDirection":0}],"_obstacles":[]}"#,
        )
    }

    pub(super) fn pose(x: f32, y: f32, z: f32, roll: f32) -> Pose {
        let half = roll.to_radians() * 0.5;
        Pose {
            q: [half.sin(), 0., 0., half.cos()],
            p: V(x, y, z),
        }
    }

    // One upward swing through the note, seen from the lane of the note.
    fn swing(c: &Chart, hand: usize, turn: f32, lean: f32) -> Game {
        let mut g = Game::new(c, Mods::default(), 0.);
        let n = &c.notes[0];
        let spot = n.p;
        for i in 0..200 {
            let t = n.t - 0.5 + i as f32 * 0.01;
            let roll = -100. + 200. * ((t - n.t + 0.1) / 0.2).clamp(0., 1.);
            let blade = pose(spot.0, spot.1, 0., roll);
            let mut hands = [None; 2];
            hands[hand] = Some(crate::camera::turned(blade, turn));
            let head = crate::camera::turned(pose(0., 1.6, lean, 0.), turn);
            g.tick(c, t, hands, head.p);
        }
        g
    }
    #[test]
    fn one_saber_charts_ignore_the_left_hand() {
        let mut c = note_chart();
        assert!(swing(&c, 0, 0., 0.).score.raw > 0);
        c.one_saber = true;
        let left = swing(&c, 0, 0., 0.);
        assert_eq!((left.score.raw, left.score.combo), (0, 0));
        c.notes[0].hand = 1;
        assert!(swing(&c, 1, 0., 0.).score.raw > 0);
    }
    #[test]
    fn turned_charts_score_like_straight_ones() {
        let straight = swing(&note_chart(), 0, 0., 0.);
        assert!(straight.score.raw > 0);
        for (value, turn) in [(7, 60.), (0, -60.)] {
            let mut c = chart_from_json(&format!(
                r#"{{"_notes":[{{"_time":1,"_lineIndex":1,"_lineLayer":1,"_type":0,"_cutDirection":0}}],"_obstacles":[],"_events":[{{"_time":0.5,"_type":14,"_value":{value}}}]}}"#
            ));
            c.rotates = true;
            c.still = true;
            c.notes[0].still = true;
            // Leaning does not move the lanes of these charts.
            for lean in [0., 0.3] {
                let g = swing(&c, 0, turn, lean);
                assert!(
                    g.score.raw.abs_diff(straight.score.raw) <= 1,
                    "{turn} {lean} {} {}",
                    g.score.raw,
                    straight.score.raw
                );
                assert!((g.heading.angle - turn).abs() < 1.);
            }
        }
    }
    #[test]
    fn cut_components_match_chroviewer_scoring_types_and_rounding() {
        assert_eq!(cut_components(Kind::Tap, 50., 30., 0.15), (35, 15, 8));
        assert_eq!(points(Kind::Head, 100., 0., 0.), 115);
        assert_eq!(points(Kind::Tail, 0., 60., 0.), 115);
        assert_eq!(points(Kind::Both, 0., 0., 0.), 115);
        assert_eq!(points(Kind::Chain, 100., 60., 0.), 85);
        assert_eq!(points(Kind::Link, 0., 0., 0.), 20);
        assert_eq!(points(Kind::Bomb, 100., 60., 0.), 0);
    }

    #[test]
    fn tracked_pre_swing_angle_contributes_to_cut_score() {
        let half = 15_f32.to_radians();
        let mut hand = Hand::default();
        hand.sample(Some(Blade::from_pose(Pose::default(), 0.)));
        let sweep = hand
            .sample(Some(Blade::from_pose(
                Pose {
                    q: [half.sin(), 0., 0., half.cos()],
                    p: V::ZERO,
                },
                0.1,
            )))
            .unwrap();
        let before = 100.
            * Rating::start(
                &hand,
                sweep,
                V(0., 0.9, -0.65),
                V::FRONT,
                Kind::Tap,
                0.1,
                1.,
            )
            .before;
        assert!((before - 30.).abs() < 0.001);
        assert_eq!(cut_components(Kind::Tap, before, 0., 0.), (21, 0, 15));
    }

    #[test]
    fn modified_scores_floor_and_zero_energy_is_sticky() {
        let mut score = Score {
            raw: 112,
            ..Score::default()
        };
        let fast = Mods {
            speed: 1,
            ..Mods::default()
        };
        assert_eq!(score.adjusted(fast), 120);
        let nf = Mods {
            life: 1,
            ..Mods::default()
        };
        assert_eq!(score.adjusted(nf), 112);
        score.energy(nf, -0.5);
        score.energy(nf, 0.5);
        assert_eq!(score.energy, 0.);
        assert_eq!(score.adjusted(nf), 56);
    }

    #[test]
    fn damage_and_simultaneous_hits_are_combined_before_life_loss() {
        let m = Mods::default();
        let mut s = Score::default();
        s.contact(Kind::Tap, 1);
        assert_eq!(s.pending_energy, -0.1);
        s.contact(Kind::Tap, 4);
        assert_eq!(s.pending_energy, -0.25);
        let chart = chart_from_json(r#"{"colorNotes":[{"b":1,"x":0},{"b":1,"x":2,"c":1}]}"#);
        let mut game = Game::new(&chart, Mods { life: 3, ..m }, 0.);
        game.tick(&chart, 0.65, [None; 2], V::ZERO);
        assert_eq!(game.score.missed, 2);
        assert_eq!(game.score.energy, 0.75);
    }

    #[test]
    fn same_hand_combo_follows_contact_order_while_points_follow_priority() {
        let mut chart = note_chart();
        let mut bad = chart.notes[0].clone();
        bad.hand = 1;
        chart.notes.push(bad);
        let x = chart.notes[0].p.0;
        let y = chart.notes[0].p.1;
        for (direction, expected) in [(1., 1), (-1., 0)] {
            let mut game = Game::new(&chart, Mods::default(), 0.);
            game.record_replay();
            game.score.mult = 8;
            game.score.combo = 5;
            game.score.best = 5;
            game.journal.as_mut().unwrap().combo_changed(0.4, 5);
            // Place two notes along the sweep. Swap the closer one,
            // holding beat time, hitbox sizes and scoring priority fixed.
            chart.notes[0].p.0 = x + direction * 0.4;
            chart.notes[1].p.0 = x - direction * 0.4;
            chart.notes[0].any = true;
            let head = V(x, y, 0.);
            game.tick(&chart, 0.49, [Some(pose(x - 1.2, y, 0., 0.)), None], head);
            game.tick(&chart, 0.5, [Some(pose(x + 0.4, y, 0., 0.)), None], head);
            assert_eq!(game.feedback.len(), 2);
            assert_eq!(game.score.combo, expected);
            let changes = &game.journal.as_ref().unwrap().combos[1..];
            assert_eq!(
                changes,
                if expected == 1 {
                    [(0.5, 0), (0.5, 1)]
                } else {
                    [(0.5, 6), (0.5, 0)]
                }
            );
            assert_eq!(game.score.best, 6 - expected);
            assert_eq!(game.feedback[0].multiplier, 8);
            assert_eq!(game.score.mult, 4);
        }
    }

    #[test]
    fn score_multiplier_modifier_and_energy_are_bounded() {
        let mut score = Score::default();
        let mods = Mods {
            speed: 2,
            vision: 1,
            no_bombs: true,
            no_walls: true,
            ..Mods::default()
        };
        score.hit(100);
        score.hit(100);
        assert_eq!(score.raw, 300);
        assert_eq!(score.mult, 2);
        assert_eq!(mods.factor(false), 102);
        assert_eq!(score.adjusted(mods), 306);

        score.energy(Mods::default(), -100.);
        assert_eq!(score.energy, 0.);
        assert!(score.depleted);
        score.energy(Mods::default(), 1.);
        assert_eq!(score.energy, 0.);
    }

    #[test]
    fn measured_replay_speed_cannot_supply_contacts_or_change_live_filter() {
        let c = note_chart();
        let p = c.notes[0].p;
        let head = V(p.0, p.1, 0.);
        let first = [Some(pose(p.0, p.1 - 0.02, 0., 0.)), None];
        let last = [Some(pose(p.0, p.1 + 0.02, 0., 0.)), None];
        let run = |hands, speeds| {
            let mut g = Game::new(&c, Mods::default(), 0.);
            g.tick_frame(&c, 0.49, first, head, 0.01);
            g.evaluate_frame(&c, 0.5, hands, head, 0.01, speeds);
            g
        };
        let live = run(last, [None; 2]);
        let replay = run(last, [Some(2.01), None]);
        assert_eq!(live.score.combo, 0);
        assert_eq!(replay.score.combo, 1);
        assert_eq!(live.hands[0].speed(), replay.hands[0].speed());
        assert_eq!(run(last, [Some(2.), None]).score.combo, 0);
        assert_eq!(run(last, [None, Some(4.)]).score.combo, 0);
        assert!(run([None; 2], [Some(99.), None]).feedback.is_empty());
    }
    #[test]
    fn cut_feedback_tracks_post_swing_score_and_multiplier_award() {
        let chart = note_chart();
        let mut game = Game::new(&chart, Mods::default(), 0.);
        let x = chart.notes[0].p.0;
        let y = chart.notes[0].p.1;
        // Cross the center exactly halfway through the first sweep. An
        // off-axis face would split the segment at a different point.
        let head = V(x, y, 0.);
        game.tick(&chart, 0.49, [Some(pose(x, y - 0.1, 0., 0.)), None], head);
        game.tick(&chart, 0.5, [Some(pose(x, y + 0.1, 0., 0.)), None], head);
        assert_eq!(game.score.combo, 1);
        assert_eq!(game.feedback.len(), 1);
        assert_eq!(game.feedback[0].fault, 0);

        game.tick(
            &chart,
            0.53,
            [Some(pose(x, y + 0.1, 0., 20.)), None],
            V::ZERO,
        );
        let feedback = game.feedback[0];
        assert_eq!(feedback.before, 0);
        assert_eq!(feedback.after, 10);
        assert_eq!(feedback.accuracy, 15);
        assert_eq!(feedback.total, 25);
        assert_eq!(game.score.raw, 0);
        assert_eq!(game.hud_possible, 0);
        assert_eq!(game.score.last, 25);
        assert_eq!(feedback.timing, 0.);
        game.score.mult = 4;
        game.tick(
            &chart,
            0.93,
            [Some(pose(x, y + 0.1, 0., 20.)), None],
            V::ZERO,
        );
        assert_eq!(game.score.raw, 25);
        assert_eq!(game.hud_possible, 115);
        game.resume(2.);
        assert_eq!(game.score.raw, 25);
    }

    #[test]
    fn blade_speed_uses_real_frame_time_and_excludes_menu_motion() {
        let chart = note_chart();
        let V(x, y, _) = chart.notes[0].p;
        let head = V(x, y, 0.);
        let play = |pause: f32| {
            let mut g = Game::new(&chart, Mods::default(), 0.);
            g.tick_frame(
                &chart,
                0.4,
                [Some(pose(x, y - 0.1, 0., 0.)), None],
                head,
                0.01,
            );
            g.resume(pause);
            g.tick_frame(
                &chart,
                0.5,
                [Some(pose(x, y + 0.05, 0., 0.)), None],
                head,
                0.01,
            );
            g.feedback[0].fault
        };
        assert_eq!(play(0.), 0);
        assert_eq!(play(2.), 1);
    }

    #[test]
    fn stopped_controller_cannot_cut_and_miss_feedback_is_timed() {
        let chart = note_chart();
        let mut game = Game::new(&chart, Mods::default(), 0.);
        let x = chart.notes[0].p.0;
        let y = chart.notes[0].p.1;
        game.tick(
            &chart,
            0.49,
            [Some(pose(x, y - 0.1, 0., 0.)), None],
            V::ZERO,
        );
        game.tick(&chart, 0.51, [None, None], V::ZERO);
        game.tick(&chart, 0.71, [None, None], V::ZERO);
        game.tick(&chart, 0.72, [None, None], V::ZERO);
        assert_eq!(game.score.raw, 0);
        assert_eq!(game.score.missed, 1);
        assert_eq!(game.feedback.len(), 1);
        assert_eq!(game.feedback[0].fault, 4);
        assert!((game.feedback[0].timing - 0.21).abs() < 0.0001);
    }

    #[test]
    fn autoplay_feedback_expires_after_its_speed_adjusted_visual_lifetime() {
        let chart = note_chart();
        let mut game = Game::new(
            &chart,
            Mods {
                auto: true,
                ..Mods::default()
            },
            0.,
        );
        game.tick(&chart, 0.51, [None, None], V::ZERO);
        assert_eq!(game.score.raw, 115);
        assert_eq!(game.feedback.len(), 1);
        assert_eq!(game.feedback[0].total, 115);
        game.tick(&chart, 1.20, [None, None], V::ZERO);
        assert_eq!(game.feedback.len(), 1);
        game.tick(&chart, 1.22, [None, None], V::ZERO);
        assert!(game.feedback.is_empty());

        let mut fast = Game::new(
            &chart,
            Mods {
                speed: 2,
                auto: true,
                ..Mods::default()
            },
            0.,
        );
        fast.tick(&chart, 0.51, [None, None], V::ZERO);
        fast.tick(&chart, 1.55, [None, None], V::ZERO);
        assert_eq!(fast.feedback.len(), 1);
        fast.tick(&chart, 1.57, [None, None], V::ZERO);
        assert!(fast.feedback.is_empty());
    }

    #[test]
    fn wall_depth_uses_previous_transform_and_current_head() {
        let c = chart_from_json(r#"{"obstacles":[{"b":1,"d":2,"x":1,"y":0,"w":2,"h":5}]}"#);
        let mut g = Game::new(&c, Mods::default(), 0.);
        // At 10 m/s the wall reaches a stationary head at 0.565 s.
        for t in [0.56, 0.57] {
            g.tick(&c, t, [None; 2], V(0., 1.6, 0.));
            assert_eq!(g.score.walls, 0);
        }
        g.tick(&c, 0.58, [None; 2], V(0., 1.6, 0.));
        assert_eq!(g.score.walls, 1);
        g.tick(&c, 0.59, [None; 2], V(1., 1.6, 0.));
        assert!(!g.inside_wall);
        g.tick(&c, 0.60, [None; 2], V(0., 1.6, 0.));
        assert_eq!(g.score.walls, 2);
    }

    #[test]
    fn overlapping_walls_are_all_recorded_but_cost_one_penalty() {
        let c = chart_from_json(
            r#"{"obstacles":[
            {"b":1,"d":4,"x":1,"y":0,"w":2,"h":5},
            {"b":2,"d":2,"x":1,"y":0,"w":2,"h":5}
        ]}"#,
        );
        let mut g = Game::new(&c, Mods::default(), 0.);
        g.record_replay();
        for i in 1..=40 {
            g.tick(&c, i as f32 * 0.1, [None; 2], V(0., 1.6, 0.));
        }
        assert_eq!(g.score.walls, 1);
        let walls = &g.journal.as_ref().unwrap().walls;
        assert_eq!(walls.len(), 2);
        assert_eq!((walls[0].penalty, walls[1].penalty), (true, false));
        assert!(walls[0].time < walls[1].time);
        assert!(walls[0].exit_time.is_some());
        assert_eq!(walls[0].exit_time, walls[1].exit_time);
    }

    #[test]
    fn a_wall_stops_counting_shortly_after_its_end_time() {
        let c = chart_from_json(r#"{"obstacles":[{"b":1,"d":1,"x":1,"y":0,"w":2,"h":5}]}"#);
        let end = c.walls[0].end;
        // Walls follow the head, so only a jump forward between two frames
        // can put it back inside a wall that has already ended.
        let start = V(0., 1.6, 0.);
        let head = V(0., 1.6, c.speed * 0.4);
        for (offset, hits) in [(0.1, 1), (0.2, 0)] {
            let mut g = Game::new(&c, Mods::default(), 0.);
            g.tick(&c, end + offset, [None; 2], start);
            g.tick(&c, end + offset + 0.01, [None; 2], head);
            assert_eq!(g.score.walls, hits, "{offset}");
        }
    }

    #[test]
    fn a_wall_keeps_the_length_it_appeared_with() {
        let exit = |change: &str| {
            let mut c = chart_from_json(&format!(
                r#"{{"version":"3.3.0","obstacles":[{{"b":4,"d":2,"x":1,"y":0,"w":2,"h":5}}],
                "njsEvents":[{{"b":3.5,"i":0}}],"njsEventData":[{{"d":{change},"e":-1}}]}}"#
            ));
            c.place(None, |_| 1.6);
            let mut g = Game::new(&c, Mods::default(), 0.);
            g.record_replay();
            for i in 1..=400 {
                g.tick(&c, i as f32 * 0.01, [None; 2], V(0., 1.6, 0.));
            }
            let walls = &g.journal.as_ref().unwrap().walls;
            assert_eq!(walls.len(), 1);
            walls[0].exit_time.unwrap() - c.walls[0].end
        };
        // Slower walls take longer to pass, up to the 0.15 s limit.
        let (same, slower, faster) = (exit("0"), exit("-5"), exit("10"));
        // The head leaves 0.65 m behind the wall, seen one frame later.
        assert!((same - 0.075).abs() < 0.015, "{same}");
        assert!((slower - 0.15).abs() < 0.03, "{slower}");
        assert!((faster + 0.5).abs() < 0.05, "{faster}");
    }

    #[test]
    fn wall_height_follows_the_player_within_the_games_limits() {
        let mut c = chart_from_json(
            r#"{"obstacles":[
            {"b":1,"d":1,"x":1,"y":0,"w":2,"h":5},
            {"b":2,"d":1,"x":1,"y":2,"w":2,"h":3}
        ]}"#,
        );
        for (height, full, crouch) in [
            (1.8, (0.1, 3.1), (1.3, 3.1)),
            (1.6, (0.1, 3.1), (1.2, 3.)),
            (2., (0.2, 3.1), (1.4, 3.1)),
        ] {
            c.place(Some(0.6), |_| height);
            for (w, (low, high)) in c.walls.iter().zip([full, crouch]) {
                assert!((w.center.1 - w.ext.1 - low).abs() < 1e-5, "{height}");
                assert!((w.center.1 + w.ext.1 - high).abs() < 1e-5, "{height}");
            }
        }
    }

    #[test]
    fn a_short_wall_expires_even_if_an_earlier_long_wall_remains() {
        let c = chart_from_json(
            r#"{"obstacles":[
            {"b":0,"d":8,"x":0,"y":0,"w":1,"h":5},
            {"b":1,"d":1,"x":1,"y":0,"w":2,"h":5}
        ]}"#,
        );
        let mut g = Game::new(&c, Mods::default(), 0.);
        g.tick(&c, 1.2, [None; 2], V(0., 1.6, 0.));
        assert_eq!(g.score.walls, 0);
        g.tick(&c, 1.3, [None; 2], V(-0.9, 1.6, 0.));
        assert_eq!(g.score.walls, 1);
    }

    #[test]
    fn practice_lead_in_skips_earlier_objects_and_keeps_the_opening_chord() {
        let chart = chart_from_json(
            r#"{
            "colorNotes":[{"b":3,"x":1,"y":1,"c":0,"d":8},
                          {"b":4,"x":0,"y":1,"c":0,"d":8},
                          {"b":4,"x":3,"y":1,"c":1,"d":8},
                          {"b":5,"x":1,"y":1,"c":0,"d":8}],
            "obstacles":[{"b":2,"d":4,"x":1,"y":0,"w":2,"h":2}]
        }"#,
        );
        let mods = Mods {
            auto: true,
            vision: 2,
            ..Mods::default()
        };
        assert_eq!(Game::practice(&chart, mods, 0.25).song_time(), 0.);
        let mut game = Game::practice(&chart, mods, 2.).with_visuals();
        assert_eq!(game.song_time(), 1.);
        assert_eq!(game.first_note_time, Some(2.));
        assert_eq!(game.done, [true, false, false, false]);
        for t in [1.2, 1.5, 1.9] {
            game.tick(&chart, t, [None; 2], V(0., 0.7, -0.65));
        }
        assert_eq!(game.judged, 0);
        assert_eq!(game.score.walls, 0);
        game.tick(&chart, 2., [None; 2], V::ZERO);
        assert_eq!(game.judged, 2);
    }

    #[test]
    fn bomb_contact_expires_at_the_beat() {
        let c = chart_from_json(r#"{"bombNotes":[{"b":1,"x":1,"y":1}]}"#);
        let note = &c.notes[0];
        for (contact, expected) in [(0.499, 1), (0.5, 0), (0.501, 0)] {
            let mut g = Game::new(&c, Mods::default(), 0.);
            for (time, dy) in [(contact - 0.01, -0.4), (contact, 0.)] {
                let p = pose(note.p.0, note.p.1 + dy, 0., 0.);
                g.tick(&c, time, [Some(p), None], V::ZERO);
            }
            assert_eq!(g.score.hazards, expected, "contact {contact}");
        }
    }

    #[test]
    fn same_frame_right_cut_gets_the_first_multiplier() {
        let c = chart_from_json(
            r#"{"colorNotes":[{"b":1,"x":0,"y":1,"c":0,"d":8},{"b":1,"x":3,"y":1,"c":1,"d":8}]}"#,
        );
        let mut g = Game::new(&c, Mods::default(), 0.);
        for (time, dy) in [(0.49, -0.25), (0.5, 0.25)] {
            let hands = [0, 1].map(|i| {
                let p = c.notes[i].p;
                Some(pose(p.0 + i as f32 * 0.1, p.1 + dy, 0., 0.))
            });
            g.tick(&c, time, hands, V(0., c.notes[0].p.1, 0.));
        }
        assert_eq!(g.feedback.len(), 2);
        assert_eq!(g.feedback[0].note_index, 1);
        assert_eq!(g.feedback[0].total, 10);
        assert_eq!(g.feedback[1].total, 15);
        g.tick(&c, 0.6, [None; 2], V::ZERO);
        assert_eq!(g.score.raw, 10 + 2 * 15);
    }

    #[test]
    fn wall_contact_is_separate_from_bombs_and_cannot_make_energy_negative() {
        let chart = chart_from_json(r#"{"obstacles":[{"b":0,"d":0.4,"x":1,"y":0,"w":2,"h":2}]}"#);
        let mut game = Game::new(&chart, Mods::default(), 0.);
        game.score.combo = 7;
        game.score.progress = 3;
        game.score.mult = 4;
        game.tick(&chart, 0.1, [None, None], V(0., 0.7, -0.65));
        game.tick(&chart, 0.2, [None, None], V(0., 0.7, -0.65));
        assert_eq!(game.score.walls, 1);
        assert_eq!(game.score.hazards, 0);
        assert_eq!(game.score.combo, 0);
        assert_eq!(game.score.progress, 0);
        assert_eq!(game.score.mult, 2);
        assert!(game.score.energy >= 0.);

        let mut four_lives = Game::new(
            &chart,
            Mods {
                life: 3,
                ..Mods::default()
            },
            0.,
        );
        // The wall crosses the head at 65 ms. The first overlapping
        // transform is sampled on frame six and tested on frame seven.
        for frame in 1..=10 {
            four_lives.tick(&chart, frame as f32 / 90., [None; 2], V(0., 0.7, 0.));
            let contacts = (frame - 6).max(0);
            assert_eq!(four_lives.score.energy, 1. - contacts as f32 / 4.);
            assert_eq!(four_lives.failed(), contacts == 4);
        }
        assert_eq!(four_lives.score.walls, 1);

        let mut one_life = Game::new(
            &chart,
            Mods {
                life: 2,
                ..Mods::default()
            },
            0.,
        );
        one_life.tick(&chart, 0.1, [None, None], V(0., 0.7, -0.65));
        assert_eq!(one_life.score.walls, 1);
        assert_eq!(one_life.score.energy, 0.);
        assert!(one_life.failed());
    }

    #[test]
    fn no_fail_records_when_energy_ran_out_and_keeps_playing() {
        let chart = chart_from_json(r#"{"obstacles":[{"b":0,"d":4,"x":1,"y":0,"w":2,"h":2}]}"#);
        let mods = Mods {
            life: 1,
            ..Mods::default()
        };
        let mut game = Game::new(&chart, mods, 0.);
        assert_eq!(game.score.energy, 0.5);
        let mut first = None;
        for frame in 1..=90 {
            let now = frame as f32 / 90.;
            game.tick(&chart, now, [None; 2], V(0., 0.7, 0.));
            if game.score.depleted {
                first.get_or_insert(now);
            }
            assert_eq!(game.energy_empty, first);
            assert!(!game.failed());
        }
        assert!(first.is_some());
        assert_eq!(game.score.energy, 0.);
    }

    #[test]
    fn hit_fault_codes_separate_bombs_color_and_direction() {
        assert_eq!(hit_fault(false, true, true), 0);
        assert_eq!(hit_fault(false, true, false), 1);
        assert_eq!(hit_fault(false, false, true), 2);
        assert_eq!(hit_fault(true, true, true), 3);
    }
}
