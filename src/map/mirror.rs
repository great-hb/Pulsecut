//! Left-handed mode. Beat Saber flips the finished chart, so this does too.
use super::*;

pub(super) fn flip(v: V) -> V {
    V(-v.0, v.1, v.2)
}
fn cut(direction: i32) -> i32 {
    match direction {
        2..=7 => direction ^ 1,
        1000..=1360 => 2360 - direction,
        2000..=2360 => 4360 - direction,
        _ => direction,
    }
}
// Mapping Extensions stores precise positions as thousandths, with the
// range around zero left out.
fn line(x: i32) -> i32 {
    match x {
        ..=-1000 => 3000 - x,
        1000..=3999 => 5000 - x,
        4000.. => 3000 - x,
        _ => 3 - x,
    }
}
fn wall_line(x: i32, width: i32) -> i32 {
    let precise = |v: i32| v.abs() >= 1000;
    if !precise(x) && !precise(width) {
        return 4 - width - x;
    }
    let thousandths = |v: i32| match v {
        ..=-1000 => v + 1000,
        1000.. => v - 1000,
        _ => v * 1000,
    };
    let x = 4000 - thousandths(x) - thousandths(width);
    if x < 0 {
        x - 1000
    } else {
        x + 1000
    }
}
fn angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    // Keep upward cuts at -180 degrees, as the chart loader writes them.
    if -a >= PI {
        -a - TAU
    } else {
        -a
    }
}

impl Chart {
    pub(super) fn mirror(&mut self) {
        self.left = true;
        let mut shared = None;
        for note in &mut self.notes {
            note.p = flip(note.p);
            note.start = flip(note.start);
            note.grid[0] = line(note.grid[0]);
            note.direction = cut(note.direction);
            note.angle = angle(note.angle);
            note.turn = -note.turn;
            if note.kind != Kind::Bomb {
                note.hand = 1 - note.hand;
            }
            if let Some(anim) = &mut note.anim {
                anim.mirror(&mut shared);
            }
        }
        for wall in &mut self.walls {
            let [x, _, width, _] = wall.replay_grid;
            let flipped = wall_line(x, width);
            wall.replay_grid[0] = flipped;
            wall.replay_id += (flipped - x) * 100;
            wall.center = flip(wall.center);
            wall.turn = -wall.turn;
            if let Some(anim) = wall.motion.as_mut().and_then(|m| m.anim.as_mut()) {
                anim.mirror(&mut shared);
            }
        }
        for arc in &mut self.arcs {
            arc.hand = 1 - arc.hand;
            arc.turn = -arc.turn;
            if let Some(anim) = &mut arc.anim {
                anim.mirror(&mut shared);
            }
            for point in arc.path.iter_mut() {
                *point = flip(*point);
            }
        }
    }
}
