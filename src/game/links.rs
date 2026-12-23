//! Chain links share a pool of note objects. When the jump speed changes, the
//! game resizes the hit box of every link in play. It never resets that size,
//! so a new link starts with the depth its object had before.
use crate::{
    map::{Chart, Kind, Sample},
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

/// Radius of a link that was never resized. The game reads it when it creates
/// the link one meter above the floor.
pub(super) const RADIUS: f32 = 1.1;

impl Links {
    pub fn radius(&self, i: usize) -> f32 {
        self.radii[i]
    }

    /// The far corner of the box as the link stands now. A link rolls into its
    /// direction during the first eighth of its jump.
    fn corner(s: &Sample, grown: f32) -> f32 {
        let [right, up, _] = s.axes;
        let x = s.p.0 + 0.4 * right.0.abs() + 0.1 * up.0.abs();
        let y = s.p.1 + 0.4 * right.1.abs() + 0.1 * up.1.abs();
        x.max(y).max(0.25 - s.p.2 + grown * 0.5)
    }

    /// A box that is switched off has no size, so only its position counts.
    fn empty(p: V) -> f32 {
        p.0.max(p.1).max(-p.2)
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
    /// The game reads a box's place before physics learns about this frame's
    /// movement, so the radius comes from `last`, the time, head and speed of
    /// the frame before.
    pub fn moved(
        &mut self,
        chart: &Chart,
        now: f32,
        head: V,
        speed: f32,
        last: (f32, V, f32),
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
                // The box is switched off outside its jump.
                radii[i] = if done[i] || n.t - now > n.half_at_speed(speed) {
                    Self::empty(n.sample_at(now, head, speed).p)
                } else {
                    Self::corner(&n.sample_at(last.0, last.1, last.2), depths[i] - before)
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
        head: V,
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
                // A new link stands at the far end of its lane until it moves
                // for the first time.
                let start = n.t - n.half_at_speed(speed) - 0.5;
                (
                    Self::depth(chart, i, speed),
                    Self::empty(n.sample_at(start, head, speed).p),
                )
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
        let head = V(0., 1.6, 0.);
        // Both links of a chain appear with its head. The speed changed here,
        // so they get their own depth.
        let start = c.notes[ids[0]].chain.0 - c.notes[ids[0]].spawn_ahead;
        links.spawn(&c, start - 0.01, head, c.speed, true, &mut depths);
        assert!(links.live.is_empty());
        links.spawn(&c, start, head, c.speed, true, &mut depths);
        assert_eq!(links.live, ids[..2]);
        let own = [depths[ids[0]], depths[ids[1]]];
        assert!(own[0] > 0.);
        // The box is still switched off, so its radius is the distance ahead.
        // It waits at the far end of its lane, half a second before its jump.
        let n = &c.notes[ids[0]];
        let far = n.t - n.half_at_speed(c.speed) - 0.5;
        let waiting = n.sample_at(far, head, c.speed).p;
        assert_eq!(links.radius(ids[0]), -waiting.2);
        assert!(links.radius(ids[0]) > 1.);
        // Resizing during the jump measures the box where it was a frame ago.
        links.moved(
            &c,
            c.notes[ids[0]].t + 0.01,
            head,
            c.speed,
            (c.notes[ids[0]].t, head, c.speed),
            true,
            &done,
            &mut depths,
        );
        let n = &c.notes[ids[0]];
        let p = n.sample_at(n.t, head, c.speed).p;
        let (s, k) = n.angle.sin_cos();
        let (s, k) = (s.abs(), k.abs());
        // A link's box is 0.8 m wide and 0.2 m high.
        let far = (p.0 + 0.4 * k + 0.1 * s).max(p.1 + 0.4 * s + 0.1 * k);
        assert_eq!(links.radius(ids[0]), far.max(0.25 - p.2));
        depths[ids[0]] = 0.7;
        depths[ids[1]] = 0.9;
        done[ids[0]] = true;
        links.cut(ids[0], &depths);
        links.cut(ids[1], &depths);
        let later = c.notes[ids[2]].chain.0 - c.notes[ids[2]].spawn_ahead;
        links.spawn(&c, later, head, c.speed, false, &mut depths);
        assert_eq!([depths[ids[2]], depths[ids[3]]], [0.9, 0.7]);
    }
}
