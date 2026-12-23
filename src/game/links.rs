//! Chain links share a pool of note objects. When the jump speed changes, the
//! game resizes the hit box of every link in play. It never resets that size,
//! so a new link starts with the depth its object had before.
use crate::{
    map::{Chart, Kind, Note},
    math::V,
};

pub(super) struct Links {
    /// Links that have not spawned yet, last one first.
    ahead: Vec<usize>,
    live: Vec<usize>,
    /// Depth and radius of unused objects. The one returned last is taken first.
    free: Vec<(f32, f32)>,
    /// The game sorts the notes a saber touches by a radius it reads when it
    /// resizes a link. It takes that from the box's far corner in the world.
    radii: Vec<f32>,
}

/// Radius of a link that was never resized.
const RADIUS: f32 = 0.4;

impl Links {
    pub fn radius(&self, i: usize) -> f32 {
        self.radii[i]
    }

    fn corner(n: &Note, p: V, grown: f32) -> f32 {
        let (s, c) = n.angle.sin_cos();
        let (s, c) = (s.abs(), c.abs());
        let x = p.0 + 0.4 * c + 0.25 * s;
        let y = p.1 + 0.4 * s + 0.25 * c;
        x.max(y).max(0.25 - p.2 + grown * 0.5)
    }

    /// Charts with a constant jump speed never resize their links.
    pub fn new(chart: &Chart, done: &[bool]) -> Option<Self> {
        if !chart.changes_speed() {
            return None;
        }
        let mut ahead: Vec<_> = (0..chart.notes.len())
            .filter(|&i| chart.notes[i].kind == Kind::Link && !done[i])
            .collect();
        ahead.sort_by(|&a, &b| {
            let (a, b) = (chart.notes[a].chain, chart.notes[b].chain);
            b.0.total_cmp(&a.0).then(b.1.cmp(&a.1))
        });
        (!ahead.is_empty()).then_some(Self {
            ahead,
            live: Vec::new(),
            free: Vec::new(),
            radii: vec![RADIUS; chart.notes.len()],
        })
    }

    fn depth(chart: &Chart, i: usize, speed: f32) -> f32 {
        let n = &chart.notes[i];
        (n.own_speed(speed) * n.link_window).max(0.)
    }

    /// Resizes the links in play and returns those that finished their jump.
    pub fn moved(
        &mut self,
        chart: &Chart,
        now: f32,
        head: V,
        speed: f32,
        changed: bool,
        done: &[bool],
        depths: &mut [f32],
    ) {
        let radii = &mut self.radii;
        let free = &mut self.free;
        self.live.retain(|&i| {
            let n = &chart.notes[i];
            if changed {
                let before = std::mem::replace(&mut depths[i], Self::depth(chart, i, speed));
                // The box is switched off outside its jump and has no size.
                radii[i] = if done[i] || n.t - now > n.half_at_speed(speed) {
                    0.
                } else {
                    Self::corner(n, n.sample_at(now, head, speed).p, depths[i] - before)
                };
            }
            let flying = now - n.t < n.half_at_speed(speed);
            if !flying {
                free.push((depths[i], radii[i]));
            }
            flying
        });
    }

    /// A cut returns the object at once.
    pub fn cut(&mut self, i: usize, depths: &[f32]) {
        if let Some(at) = self.live.iter().position(|&x| x == i) {
            self.live.remove(at);
            self.free.push((depths[i], self.radii[i]));
        }
    }

    /// New links appear after the movement and the cuts of a frame.
    pub fn spawn(
        &mut self,
        chart: &Chart,
        now: f32,
        speed: f32,
        changed: bool,
        depths: &mut [f32],
    ) {
        while let Some(&i) = self.ahead.last() {
            let n = &chart.notes[i];
            if n.appears_for() - now > n.spawn_ahead {
                break;
            }
            self.ahead.pop();
            let kept = self.free.pop().unwrap_or((0., RADIUS));
            (depths[i], self.radii[i]) = if changed {
                (Self::depth(chart, i, speed), 0.)
            } else {
                kept
            };
            self.live.push(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_link_keeps_the_box_of_the_last_one_returned() {
        let c = super::super::tests::chart_from_json(
            r#"{"version":"3.3.0","colorNotes":[{"b":1,"x":1,"y":0,"c":0,"d":1},{"b":9,"x":1,"y":0,"c":0,"d":1}],
            "burstSliders":[{"b":1,"x":1,"y":0,"c":0,"d":1,"tb":2,"tx":1,"ty":0,"sc":3,"s":1},{"b":9,"x":1,"y":0,"c":0,"d":1,"tb":9.5,"tx":1,"ty":0,"sc":3,"s":1}],
            "njsEvents":[{"b":20,"i":0}],"njsEventData":[{"d":1,"e":-1}]}"#,
        );
        let mut done = vec![false; c.notes.len()];
        let mut depths = vec![0.; c.notes.len()];
        let mut links = Links::new(&c, &done).unwrap();
        let ids: Vec<_> = links.ahead.iter().rev().copied().collect();
        assert_eq!(ids.len(), 4);
        // Both links of a chain appear with its head. The speed changed here,
        // so they get their own depth.
        let start = c.notes[ids[0]].chain.0 - c.notes[ids[0]].spawn_ahead;
        links.spawn(&c, start - 0.01, c.speed, true, &mut depths);
        assert!(links.live.is_empty());
        links.spawn(&c, start, c.speed, true, &mut depths);
        assert_eq!(links.live, ids[..2]);
        let own = [depths[ids[0]], depths[ids[1]]];
        assert!(own[0] > 0.);
        // Resizing during the jump measures the box where it is.
        let head = V(0., 1.6, 0.);
        links.moved(
            &c,
            c.notes[ids[0]].t,
            head,
            c.speed,
            true,
            &done,
            &mut depths,
        );
        assert!(links.radius(ids[0]) > 0.);
        depths[ids[0]] = 0.7;
        depths[ids[1]] = 0.9;
        done[ids[0]] = true;
        links.cut(ids[0], &depths);
        links.cut(ids[1], &depths);
        let later = c.notes[ids[2]].chain.0 - c.notes[ids[2]].spawn_ahead;
        links.spawn(&c, later, c.speed, false, &mut depths);
        assert_eq!([depths[ids[2]], depths[ids[3]]], [0.9, 0.7]);
    }
}
