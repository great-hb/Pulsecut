//! Optional replay journal. It observes contacts and finalized awards.
use super::{Feedback, Game};
use crate::{
    map::{Chart, Kind, Note},
    math::V,
    replay::export,
};
use std::collections::HashMap;

/// The set of open swing counters of one saber. The game walks it by slot and
/// reuses the slot that was freed last.
#[derive(Default)]
struct Counters {
    slots: Vec<Option<usize>>,
    free: Vec<usize>,
}
impl Counters {
    fn add(&mut self, event: usize) {
        match self.free.pop() {
            Some(slot) => self.slots[slot] = Some(event),
            None => self.slots.push(Some(event)),
        }
    }
    fn remove(&mut self, slot: usize) {
        self.slots[slot] = None;
        self.free.push(slot);
        if self.free.len() == self.slots.len() {
            self.slots.clear();
            self.free.clear();
        }
    }
}

struct Sampled {
    hand: usize,
    slot: usize,
    before: Option<f32>,
    done: bool,
}

#[derive(Default)]
pub struct Journal {
    pub notes: Vec<export::Note>,
    pub walls: Vec<export::Wall>,
    pub heights: Vec<(f32, f32)>,
    pub scores: Vec<(f32, u64, u64)>,
    pub combos: Vec<(f32, u32)>,
    pub multipliers: Vec<(f32, u32, f32)>,
    pub energies: Vec<(f32, f32)>,
    pending: HashMap<usize, export::Note>,
    // BeatLeader's recorder keeps one uncapped value per saber. Every swing
    // that saber has open writes it, and the next one to finish takes it.
    shared: [Option<f32>; 2],
    counters: [Counters; 2],
    sampled: Vec<Sampled>,
    // Note times and events of contacts that have no multiplier yet.
    fresh: Vec<(f32, usize)>,
    waiting: Vec<(f32, usize)>,
    // Good cuts with final ratings that the score has not received yet.
    finished: Vec<(usize, usize)>,
    awards: usize,
}
impl Journal {
    pub(super) fn open_walls(&mut self) -> impl Iterator<Item = &mut export::Wall> {
        self.walls
            .iter_mut()
            .rev()
            .take_while(|w| w.exit_time.is_none())
    }

    // Combo callbacks follow contact order. Two cuts in one tick can have
    // the same song time, including a break followed by a new streak.
    pub(super) fn combo_changed(&mut self, t: f32, combo: u32) {
        if self.combos.last().map_or(0, |p| p.1) != combo {
            self.combos.push((t, combo));
        }
    }

    pub(super) fn telemetry(&mut self, t: f32, score: &super::Score, max_possible: u64) {
        if self
            .scores
            .last()
            .is_none_or(|p| p.1 != score.raw || p.2 != max_possible)
        {
            self.scores.push((t, score.raw, max_possible));
        }
        let progress = if score.mult >= 8 {
            0.
        } else {
            score.progress as f32 / (score.mult * 2) as f32
        };
        if self
            .multipliers
            .last()
            .is_none_or(|p| p.1 != score.mult || p.2 != progress)
        {
            self.multipliers.push((t, score.mult, progress));
        }
        if self.energies.last().is_none_or(|p| p.1 != score.energy) {
            self.energies.push((t, score.energy));
        }
    }

    pub(super) fn contact(
        &mut self,
        note: &Note,
        hit: &Feedback,
        mut cut: export::Note,
        follows: bool,
        no_arrows: bool,
    ) {
        let scoring = match note.kind {
            Kind::Tap => 3,
            Kind::Head if note.burst_head => 11,
            Kind::Head => 4,
            Kind::Tail => 5,
            Kind::Chain => 6,
            Kind::Link => 7,
            Kind::Both if note.burst_head && note.arc_head => 12,
            Kind::Both if note.burst_head => 9,
            Kind::Both => 8,
            Kind::Bomb => 2,
        };
        // BeatLeader's web player matches a compact map ID and beat time.
        // The server also reads wide IDs, but the viewer cannot pair those.
        let color = if note.kind == Kind::Bomb {
            3
        } else {
            note.hand as i32
        };
        let direction = if no_arrows || matches!(note.kind, Kind::Link | Kind::Bomb) {
            8
        } else {
            note.direction
        };
        cut.id =
            scoring * 10_000 + note.grid[0] * 1000 + note.grid[1] * 100 + color * 10 + direction;
        cut.scoring_order = hit.event;
        cut.award = (hit.event, hit.t);
        self.fresh.push((note.t, hit.event));
        cut.time = hit.t;
        cut.beat_time = note.t;
        cut.event = match hit.fault {
            0 => 0,
            3 => 3,
            4 => 2,
            _ => 1,
        };
        cut.hand = hit.hand;
        cut.time_deviation = note.t - hit.t;
        if hit.fault == 0 {
            cut.distance = hit.cut_offset.len();
        }
        cut.before = hit.ratings[0];
        cut.after = hit.ratings[1];
        // Awards without follow-through have two fixed, full sides.
        cut.beatleader_ratings = if hit.fault == 0 { [1.; 2] } else { [0.; 2] };
        if follows {
            self.pending.insert(hit.event, cut);
        } else {
            if hit.fault == 0 {
                self.finished.push((hit.hand, self.notes.len()));
            }
            self.notes.push(cut);
        }
    }
    /// An open swing started a new rating or ended on this sample.
    pub(super) fn sampled(&mut self, hand: usize, event: usize, before: Option<f32>, done: bool) {
        let slots = &self.counters[hand].slots;
        if let Some(slot) = slots.iter().position(|s| *s == Some(event)) {
            self.sampled.push(Sampled {
                hand,
                slot,
                before,
                done,
            });
        }
    }
    pub(super) fn finish_samples(&mut self) {
        self.sampled.sort_by_key(|s| s.slot);
        for s in self.sampled.drain(..) {
            if s.before.is_some() {
                self.shared[s.hand] = s.before;
            }
            if s.done {
                self.counters[s.hand].remove(s.slot);
            }
        }
    }
    /// Swings must arrive in the order their notes were cut.
    pub(super) fn started(&mut self, hand: usize, event: usize, before: Option<f32>) {
        self.counters[hand].add(event);
        if before.is_some() {
            self.shared[hand] = before;
        }
    }
    /// Follow the end of the game's frame. Contacts get their multiplier in
    /// note order, then finished cuts reach the score in that same order. A cut
    /// more than 150 ms early waits unless an earlier note is still uncut.
    pub(super) fn settle(&mut self, now: f32, uncut: impl FnOnce() -> Option<f32>) {
        if !self.fresh.is_empty() || !self.waiting.is_empty() {
            let mut queue = std::mem::take(&mut self.fresh);
            queue.append(&mut self.waiting);
            queue.sort_by(|a, b| a.0.total_cmp(&b.0));
            let early = |t: f32| t >= now + 0.15;
            let ready = if queue.last().is_some_and(|n| early(n.0)) {
                let uncut = uncut().unwrap_or(f32::MAX);
                queue
                    .iter()
                    .take_while(|n| !early(n.0) || n.0 > uncut)
                    .count()
            } else {
                queue.len()
            };
            for &(_, event) in &queue[..ready] {
                let award = (self.awards, now);
                self.awards += 1;
                let cut = match self.pending.get_mut(&event) {
                    Some(cut) => Some(cut),
                    None => self
                        .notes
                        .iter_mut()
                        .rev()
                        .find(|n| n.scoring_order == event),
                };
                if let Some(cut) = cut {
                    cut.award = award;
                }
            }
            self.waiting = queue.split_off(ready);
        }
        if self.finished.is_empty() {
            return;
        }
        let mut finished = std::mem::take(&mut self.finished);
        finished.sort_by_key(|&(_, i)| self.notes[i].award.0);
        for (hand, i) in finished {
            let event = self.notes[i].scoring_order;
            if self.waiting.iter().any(|w| w.1 == event) {
                self.finished.push((hand, i));
                continue;
            }
            let shared = self.shared[hand].take();
            let before = &mut self.notes[i].beatleader_ratings[0];
            if let Some(sum) = shared.filter(|_| *before >= 1.) {
                *before = before.max(sum);
            }
        }
    }
    pub(super) fn finalize(&mut self, hit: &Feedback, beatleader: [f32; 2]) {
        if let Some(mut cut) = self.pending.remove(&hit.event) {
            cut.before = hit.ratings[0];
            cut.after = hit.ratings[1];
            cut.beatleader_ratings = beatleader;
            self.finished.push((hit.hand, self.notes.len()));
            self.notes.push(cut);
        }
    }
    pub fn pending_cuts(&self) -> usize {
        self.pending.len()
    }
    pub fn height(&mut self, time: f32, height: f32) {
        if self.heights.last().is_none_or(|p| p.1 != height) {
            self.heights.push((time, height));
        }
    }
}
pub(super) fn empty_cut() -> export::Note {
    export::Note {
        scoring_order: 0,
        award: (0, 0.),
        id: 0,
        position: V::ZERO,
        axes: [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)],
        angle_offset: 0.,
        gameplay: 0,
        turn: 0,
        time: 0.,
        beat_time: 0.,
        event: 0,
        flags: [false; 4],
        speed: 0.,
        saber_dir: V::ZERO,
        hand: 0,
        time_deviation: 0.,
        direction_deviation: 0.,
        point: V::ZERO,
        normal: V::ZERO,
        distance: 0.,
        angle: 0.,
        before: 0.,
        after: 0.,
        beatleader_ratings: [0.; 2],
    }
}
impl Game {
    pub fn record_replay(&mut self) {
        self.journal = Some(Journal::default());
    }
    pub(super) fn record_contact(
        &mut self,
        c: &Chart,
        idx: usize,
        hit: usize,
        sweep: Option<super::swing::Sweep>,
        follows: bool,
    ) {
        if self.journal.is_none() {
            return;
        }
        let h = self.feedback[hit];
        let n = &c.notes[idx];
        let sample = self.sample(c, idx, h.t);
        let mut cut = sweep
            .map(|s| {
                s.export_cut(
                    sample.p,
                    sample.axes,
                    n.any,
                    n.kind,
                    h.hand == n.hand,
                    self.m,
                )
            })
            .unwrap_or_else(empty_cut);
        cut.position = sample.p;
        cut.axes = sample.axes;
        cut.turn = n.turn;
        cut.angle_offset = n.angle.to_degrees() - crate::map::direction(n.direction);
        cut.gameplay = if n.kind == Kind::Bomb {
            1
        } else if n.kind == Kind::Link {
            3
        } else if n.burst_head {
            2
        } else {
            0
        };
        self.journal
            .as_mut()
            .unwrap()
            .contact(n, &h, cut, follows, self.m.vision == 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        game::{Mods, Score},
        math::Pose,
    };
    #[test]
    fn live_recording_observes_followthrough_and_leaves_scoring_identical() {
        let mut c = super::super::tests::note_chart();
        c.notes[0].any = true;
        let p = c.notes[0].p;
        let head = V(p.0, p.1, 0.);
        let mut a = Game::new(&c, Mods::default(), 0.);
        let mut b = Game::new(&c, Mods::default(), 0.);
        b.record_replay();
        let mut frames = Vec::new();
        let mut previous = 0.;
        for (time, y) in [
            (0.48, p.1 + 0.7),
            (0.5, p.1 - 0.7),
            (0.6, p.1 - 1.),
            (1., p.1 - 1.),
            (1.6, p.1 - 1.),
        ] {
            let hands = [
                Some(Pose {
                    p: V(p.0, y, 0.),
                    ..Pose::default()
                }),
                None,
            ];
            a.tick(&c, time, hands, head);
            b.tick(&c, time, hands, head);
            let mut frame = crate::replay::Frame::default();
            frame.t = time;
            frame.dt = time - previous;
            frame.hands = hands;
            frame.head = Pose {
                p: head,
                ..Pose::default()
            };
            frames.push(frame);
            previous = time;
            assert_eq!(a.score.raw, b.score.raw);
            assert_eq!(a.score.combo, b.score.combo);
            assert_eq!(a.score.energy, b.score.energy);
        }
        let j = b.journal.as_ref().unwrap();
        assert_eq!(j.notes.len(), 1);
        assert!(j.pending.is_empty());
        let n = j.notes[0];
        assert_eq!(n.event, 0);
        assert!(n.speed > 2.);
        assert_eq!(n.time, 0.5);
        assert_eq!(n.beat_time, c.notes[0].t);
        assert!(n.flags[0] && n.flags[1] && n.flags[2]);
        let components = super::super::rated_components(Kind::Tap, n.before, n.after, n.distance);
        assert_eq!(
            b.score.raw,
            u64::from(components.0 + components.1 + components.2)
        );
        assert!(b.score.raw > 0);
        let meta = serde_json::json!({"title":"Recorded swing","hash":"0123456789012345678901234567890123456789",
            "label":"Standard Expert","mods":"","mode":"VR","height":1.7,"start":0.,"score":b.score.raw,
            "failed":false,"failTime":0.,"practiceSpeed":0.,"offset":0.,"half":c.notes[0].half,
            "jumpDistance":2.*c.notes[0].half*c.speed,"end":"clear","endSongTime":1.6,"exportComplete":true});
        let bytes = export::encode(&meta, &frames, &j.notes, &j.walls, &j.heights).unwrap();
        let mut movie = crate::replay::Movie::bl(&bytes).unwrap();
        let mut replayed = Game::new(&c, Mods::default(), 0.);
        movie.step(&mut c, &mut replayed, f32::INFINITY);
        assert_eq!(movie.cursor, frames.len());
        assert_eq!(replayed.score.raw, b.score.raw);
        assert_eq!(replayed.score.combo, b.score.combo);
        assert_eq!(replayed.score.energy, b.score.energy);
    }
    fn cut(j: &mut Journal, event: usize, rated: f32) {
        let mut n = empty_cut();
        n.scoring_order = event;
        n.award = (event, 0.);
        n.beatleader_ratings = [rated, 1.];
        j.finished.push((0, j.notes.len()));
        j.notes.push(n);
    }

    #[test]
    fn the_next_finished_cut_takes_the_sabers_shared_value() {
        let mut j = Journal::default();
        j.started(0, 0, Some(1.8));
        j.started(0, 1, Some(2.4));
        cut(&mut j, 1, 1.1);
        cut(&mut j, 0, 1.);
        j.settle(1., || None);
        // The earlier note takes the newest value, which is then used up.
        assert_eq!(j.notes[1].beatleader_ratings[0], 2.4);
        assert_eq!(j.notes[0].beatleader_ratings[0], 1.1);
        // An unfinished swing uses the value up without showing it.
        j.started(0, 2, Some(3.));
        cut(&mut j, 2, 0.6);
        j.settle(1.1, || None);
        assert_eq!(j.notes[2].beatleader_ratings[0], 0.6);
        assert!(j.shared[0].is_none());
    }

    #[test]
    fn open_swings_are_read_by_slot_and_freed_slots_are_reused() {
        let mut j = Journal::default();
        for event in 0..3 {
            j.started(0, event, None);
        }
        j.sampled(0, 0, None, true);
        j.finish_samples();
        j.started(0, 3, None);
        assert_eq!(j.counters[0].slots, [Some(3), Some(1), Some(2)]);
        // The last slot wins, whatever order the values arrive in.
        j.sampled(0, 2, Some(1.2), true);
        j.sampled(0, 3, Some(1.7), true);
        j.sampled(0, 1, None, true);
        j.finish_samples();
        assert_eq!(j.shared[0], Some(1.2));
        assert!(j.counters[0].slots.is_empty());
    }

    #[test]
    fn early_cuts_wait_for_their_multiplier() {
        let mut j = Journal::default();
        cut(&mut j, 0, 1.);
        j.fresh.push((1., 0));
        j.settle(0.8, || None);
        assert_eq!((j.awards, j.finished.len()), (0, 1));
        j.settle(0.86, || None);
        assert_eq!(j.notes[0].award, (0, 0.86));
        assert!(j.finished.is_empty());
        // An earlier note that is still uncut ends the wait.
        cut(&mut j, 1, 1.);
        j.fresh.push((2., 1));
        j.settle(1.8, || Some(1.9));
        assert_eq!(j.notes[1].award, (1, 1.8));
    }

    #[test]
    fn simultaneous_cuts_keep_each_combo_step() {
        let c = super::super::tests::chart_from_json(
            r#"{"colorNotes":[{"b":1,"x":0,"c":0},{"b":1,"x":2,"c":1}]}"#,
        );
        let mut g = Game::new(
            &c,
            Mods {
                auto: true,
                ..Mods::default()
            },
            0.,
        );
        g.record_replay();
        g.tick(&c, 0.1, [None; 2], V::ZERO);
        g.tick(&c, 0.5, [None; 2], V::ZERO);
        g.tick(&c, 0.6, [None; 2], V::ZERO);
        let j = g.journal.as_ref().unwrap();
        assert_eq!(j.combos, [(0.5, 1), (0.5, 2)]);
        assert_eq!(g.score.best, 2);
        assert_eq!(g.score.raw, 345);
    }

    #[test]
    fn journal_covers_all_note_types_without_dropped_or_reordered_awards() {
        let c = super::super::tests::chart_from_json(
            r#"{"version":"3.3.0","colorNotes":[{"b":1,"x":0,"y":1,"c":0,"d":0},{"b":2,"x":2,"y":1,"c":0,"d":1},{"b":3,"x":1,"y":1,"c":0,"d":0}],"burstSliders":[{"b":3,"x":1,"y":1,"c":0,"d":0,"tb":4,"tx":2,"ty":1,"sc":4,"s":1}],"sliders":[{"b":1,"x":0,"y":1,"c":0,"d":0,"tb":2,"tx":2,"ty":1,"tc":1,"m":1}]}"#,
        );
        let mut g = Game::new(
            &c,
            Mods {
                auto: true,
                ..Mods::default()
            },
            0.,
        );
        g.record_replay();
        for i in 0..=360 {
            g.tick(&c, i as f32 / 90., [None; 2], V::ZERO);
        }
        let j = g.journal.as_ref().unwrap();
        assert_eq!(
            j.notes.len(),
            c.notes.iter().filter(|n| n.kind != Kind::Bomb).count()
        );
        assert_eq!(g.score.raw, c.max_score);
        assert_eq!(
            j.notes.iter().map(|n| n.id).collect::<Vec<_>>(),
            [40100, 52101, 61100, 71108, 71108, 72108]
        );
        let mut tally = Score::default();
        for n in &j.notes {
            let k = match n.id / 10_000 {
                4 => Kind::Head,
                5 => Kind::Tail,
                6 => Kind::Chain,
                7 => Kind::Link,
                8 => Kind::Both,
                _ => Kind::Tap,
            };
            let (a, b, d) = super::super::rated_components(k, n.before, n.after, n.distance);
            tally.hit(if k == Kind::Link { 20 } else { a + b + d });
        }
        assert_eq!(tally.raw, g.score.raw);
    }
}
