//! Which way the player should face in 90 and 360 degree charts.
use crate::map::Chart;

const FADE: f32 = 0.3;
const SMOOTH: f32 = 8.;

struct Arrow {
    turn: i32,
    lit: f32,
    fade: f32,
}
#[derive(Default)]
pub(crate) struct Heading {
    /// Direction of the counters in degrees.
    pub(crate) angle: f32,
    target: f32,
    notes: usize,
    walls: usize,
    arrows: Vec<Arrow>,
}

fn delta(from: f32, to: f32) -> f32 {
    (to - from + 180.).rem_euclid(360.) - 180.
}

impl Heading {
    pub(super) fn advance(&mut self, c: &Chart, now: f32, start: f32, elapsed: f32) {
        while let Some(n) = c.notes.get(self.notes) {
            if n.t - now > n.spawn_ahead {
                break;
            }
            self.notes += 1;
            if n.t >= start {
                self.add(n.turn, n.t, n.t, c.half_at(n, now), now);
            }
        }
        let half = c.wall_jump(c.speed_at(now));
        while let Some(w) = c.walls.get(self.walls) {
            if w.t - now > half + 0.5 {
                break;
            }
            self.walls += 1;
            if w.t >= start {
                self.add(w.turn, w.t, w.end, half, now);
            }
        }
        // A single direction stays lit until the last object.
        if let [only] = self.arrows.as_mut_slice() {
            if c.bounds.is_some_and(|(_, last)| now < last) {
                only.lit = only.lit.min(now);
                only.fade = only.fade.max(now + 2. * FADE);
            }
        }
        self.arrows.retain(|a| now < a.fade + FADE);

        // The counters follow the middle of all lanes with notes still to hit.
        let mut lanes = c.notes[..self.notes]
            .iter()
            .rev()
            .take_while(|n| n.t > now)
            .filter(|n| n.t >= start)
            .map(|n| n.turn as f32);
        let mut target = self.target;
        if let Some(base) = lanes.next() {
            let (low, high) = lanes.fold((0f32, 0f32), |(low, high), turn| {
                let d = delta(base, turn);
                (low.min(d), high.max(d))
            });
            let middle = base + (low + high) * 0.5;
            let side = (high - low) * 0.5;
            let d = delta(middle, target);
            target = middle + (d.min(-side) + d.max(side)) * 0.5;
        }
        self.angle += delta(self.angle, target) * (1. - (-SMOOTH * elapsed.max(0.)).exp());
    }
    fn add(&mut self, turn: i32, from: f32, to: f32, half: f32, now: f32) {
        self.target = turn as f32;
        if to < now {
            return;
        }
        let lit = from - half + FADE;
        let fade = to - FADE;
        match self.arrows.iter_mut().find(|a| a.turn == turn) {
            Some(arrow) => {
                if lit - FADE > arrow.fade + FADE {
                    arrow.lit = lit;
                }
                arrow.fade = arrow.fade.max(fade);
            }
            None => self.arrows.push(Arrow { turn, lit, fade }),
        }
    }
    /// Directions in use and how bright their arrows are.
    pub(crate) fn arrows(&self, now: f32) -> impl Iterator<Item = (i32, f32)> + '_ {
        self.arrows.iter().filter_map(move |a| {
            let light = if now < a.lit {
                1. - (a.lit - now) / FADE
            } else {
                1. - (now - a.fade) / FADE
            }
            .clamp(0., 1.);
            (light > 0.).then_some((a.turn, light))
        })
    }
}
