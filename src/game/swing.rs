//! Score the actual blade angles, splitting the segment that crosses the note.
//! All vectors here use Pulsecut's world space, with the player facing -Z.
use super::{Kind, Mods, Pose, V};
use std::collections::VecDeque;

// Mono in this player builds expressions with wide intermediates. Values
// returned by Unity's float methods (including Dot) still round to f32.
fn inner(a: V, b: V) -> f64 {
    a.0 as f64 * b.0 as f64 + a.1 as f64 * b.1 as f64 + a.2 as f64 * b.2 as f64
}
fn dot(a: V, b: V) -> f32 {
    inner(a, b) as f32
}
fn cross(a: V, b: V) -> V {
    let det = |a: f32, b: f32, c: f32, d: f32| (a as f64 * b as f64 - c as f64 * d as f64) as f32;
    V(
        det(a.1, b.2, a.2, b.1),
        det(a.2, b.0, a.0, b.2),
        det(a.0, b.1, a.1, b.0),
    )
}

fn angle(a: V, b: V) -> f32 {
    let length = (f64::from(dot(a, a)) * f64::from(dot(b, b))).sqrt() as f32;
    if length < 1e-15 {
        0.
    } else {
        (f64::from((dot(a, b) / length).clamp(-1., 1.)).acos() as f32).to_degrees()
    }
}

fn normalized(v: V) -> V {
    let length = inner(v, v).sqrt() as f32;
    if length > 1e-5 {
        V(v.0 / length, v.1 / length, v.2 / length)
    } else {
        V::ZERO
    }
}

#[derive(Clone, Copy)]
pub(super) struct Blade {
    pub base: V,
    pub tip: V,
    pub time: f32,
}
impl Blade {
    pub(super) fn from_pose(p: Pose, time: f32) -> Self {
        // Saber.ManualUpdate reads the world position of a child transform.
        // Its forward column rounds each product AND the x²+y² sum to f32.
        // Managed Quaternion * Vector3 rounds that sum later on this player.
        let [x, y, z, w] = p.q;
        let forward = V(
            -2. * (x * z + w * y),
            -2. * (y * z - w * x),
            2. * (x * x + y * y) - 1.,
        );
        Self {
            base: p.p,
            tip: p.p + forward,
            time,
        }
    }
}

fn step_points(angle: f32, degrees: f32, scale: f64) -> f32 {
    let weight = 1. - (((degrees as f64 - 75.) / 15.) as f32).clamp(0., 1.);
    (angle as f64 * weight as f64 / scale) as f32
}

#[derive(Clone, Copy)]
struct Segment {
    time: f32,
    normal: V,
    angle: f32,
}
#[derive(Default)]
pub(super) struct Hand {
    last: Option<Blade>,
    segments: VecDeque<Segment>,
    pub speed: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Sweep {
    base: V,
    previous_base: V,
    tip: V,
    previous_tip: V,
    center: V,
    blade: V,
    normal: V,
    box_normal: V,
    across: V,
    half_width: f32,
    half_length: f32,
    pub(super) speed: f32,
}
impl Hand {
    pub(super) fn sample(&mut self, sample: Option<Blade>) -> Option<Sweep> {
        // A stationary segment can update motion history, but has no
        // sweep plane to use for live contact detection.
        self.movement(sample).filter(|s| s.box_normal != V::ZERO)
    }
    pub(super) fn movement(&mut self, sample: Option<Blade>) -> Option<Sweep> {
        let Some(p) = sample else {
            self.segments.clear();
            self.last = None;
            self.speed = 0.;
            return None;
        };
        let prev = self.last.replace(p)?;
        let tip = p.tip;
        let previous_tip = prev.tip;
        let blade = tip - p.base;
        let mid = (prev.base + previous_tip) * 0.5;
        let dt = p.time - prev.time;
        if dt > 0.0001 {
            let d = tip - previous_tip;
            let vel = V(d.0 / dt, d.1 / dt, d.2 / dt);
            let speed = (inner(vel, vel).sqrt() as f32).min(100.);
            let rate = if speed < self.speed { 2. } else { 24. };
            self.speed = (self.speed as f64
                + (speed as f64 - self.speed as f64) * (rate * dt).min(1.) as f64)
                as f32;
        }
        let normal = normalized(cross(blade, mid - p.base));
        let segment = Segment {
            time: p.time,
            normal,
            angle: angle(previous_tip - prev.base, blade),
        };
        if self.segments.len() >= 499 {
            self.segments.pop_front();
        }
        self.segments.push_back(segment);
        // GeometryTools constructs the cutting rectangle relative to the old
        // midpoint. Motion history uses the base as its origin instead.
        let box_normal = normalized(cross(p.base - mid, tip - mid));
        let half_length = (inner(blade, blade).sqrt() as f32) * 0.5;
        let blade = normalized(blade);
        let across = cross(blade, box_normal);
        let plane = normalized(across);
        let half_width = (dot(plane, mid) - dot(plane, tip)).abs() * 0.5;
        let center = (p.base + tip) * 0.5 - across * half_width;
        Some(Sweep {
            base: p.base,
            previous_base: prev.base,
            tip,
            previous_tip,
            center,
            blade,
            normal,
            box_normal,
            across,
            half_width,
            half_length,
            speed: self.speed,
        })
    }

    pub(super) fn before_uncapped(&self, split: Option<f32>) -> f32 {
        let mut iter = self.segments.iter().rev();
        let Some(first) = iter.next() else { return 0. };
        let mut rating = split.unwrap_or(first.angle) / 100.;
        let mut time = first.time;
        for seg in iter {
            if first.time - time >= 0.4 {
                break;
            }
            let diff = angle(first.normal, seg.normal);
            if diff > 90. {
                break;
            }
            rating += step_points(seg.angle, diff, 100.);
            time = seg.time;
        }
        rating
    }
}
impl Sweep {
    pub(super) fn export_cut(
        &self,
        p: V,
        axes: [V; 3],
        any: bool,
        kind: Kind,
        correct_hand: bool,
        m: Mods,
    ) -> crate::replay::export::Note {
        let delta = self.tip - self.previous_tip;
        let dir = V(delta.dot(axes[0]), delta.dot(axes[1]), delta.dot(axes[2]));
        let raw_angle = ((dir.1 as f64).atan2(dir.0 as f64) as f32).to_degrees();
        let deviation = raw_angle + 90.;
        let axial = (dir.2.abs() as f64) > 10. * dir.0.abs() as f64
            && (dir.2.abs() as f64) > 10. * dir.1.abs() as f64;
        let mut cut = crate::replay::export::Note::default();
        cut.flags = [
            self.speed > 2.,
            any || m.vision == 3 || (!axial && deviation.abs() < tolerance(kind, m)),
            correct_hand,
            false,
        ];
        cut.speed = self.speed;
        cut.saber_dir = normalized(delta);
        cut.direction_deviation = if axial {
            90.
        } else if deviation > 180. {
            deviation - 360.
        } else {
            deviation
        };
        cut.point = p - self.offset(p);
        // Mirroring Z for Unity reverses a cross product. Flip it here so
        // replay files store the direction Beat Saber records.
        cut.normal = self.normal * -1.;
        cut.distance = self.offset(p).len();
        cut.angle = raw_angle;
        cut
    }
    pub(super) fn distance_sq(&self, p: V) -> f32 {
        let d = self.previous_tip - p;
        dot(d, d)
    }
    // Test the three axes of each box and all nine edge cross products.
    // Work in the query's local basis. PhysX cushions each absolute
    // rotation term, so the distance allowance depends on both extents.
    fn overlaps(&self, target: V, axes: [V; 3], half: V) -> bool {
        let basis = [self.across, self.box_normal, self.blade];
        let a = [self.half_width, 0., self.half_length];
        let b = [half.0, half.1, half.2];
        let t = basis.map(|v| v.dot(target - self.center));
        let r = basis.map(|v| axes.map(|u| v.dot(u)));
        let m = r.map(|row| row.map(|x| x.abs() + 1e-6));
        for i in 0..3 {
            let radius = b[0] * m[i][0] + b[1] * m[i][1] + b[2] * m[i][2];
            if t[i].abs() > radius + a[i] {
                return false;
            }
        }
        for j in 0..3 {
            let distance = t[0] * r[0][j] + t[1] * r[1][j] + t[2] * r[2][j];
            let radius = a[0] * m[0][j] + a[1] * m[1][j] + a[2] * m[2][j];
            if distance.abs() > radius + b[j] {
                return false;
            }
        }
        for (i, k) in [(1, 2), (2, 0), (0, 1)] {
            for (j, l, h) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
                let distance = t[i] * r[k][j] - t[k] * r[i][j];
                let ra = a[i] * m[k][j] + a[k] * m[i][j];
                let rb = b[l] * m[(k + 1) % 3][h] + b[h] * m[(k + 1) % 3][l];
                if distance.abs() > ra + rb {
                    return false;
                }
            }
        }
        true
    }
    pub(super) fn object_contact(
        &self,
        p: V,
        axes: [V; 3],
        kind: Kind,
        any: bool,
        correct_hand: bool,
        m: Mods,
        shape: Collider,
        overlaps: &mut usize,
        size: V,
        ignore: [bool; 3],
    ) -> Option<u8> {
        // A note's clock does not bound the player's physical reach.
        let d = p - self.center;
        let size = V(size.0.abs(), size.1.abs(), size.2.abs());
        let max_axis = size.0.max(size.1).max(size.2);
        if max_axis < 0.0001 {
            return None;
        }
        let range = self.half_length + self.half_width + (1.1 + shape.extra()) * max_axis;
        if d.dot(d) > range * range {
            return None;
        }
        if kind == Kind::Bomb {
            let near = self.across * d.dot(self.across).clamp(-self.half_width, self.half_width)
                + self.blade * d.dot(self.blade).clamp(-self.half_length, self.half_length);
            let offset = d - near;
            let hit = offset.dot(offset) <= 0.18f32 * 0.18 * max_axis * max_axis;
            *overlaps += hit as usize;
            return hit.then_some(3);
        }
        let delta = self.tip - self.previous_tip;
        let dir = V(delta.dot(axes[0]), delta.dot(axes[1]), delta.dot(axes[2]));
        let dot = any || m.vision == 3;
        let tol = tolerance(kind, m);
        let fault = classify(dir, self.speed, dot, correct_hand, tol);
        if fault != 0
            && ((ignore[0] && classify(dir, 3., dot, true, tol) != 0)
                || (ignore[1] && !correct_hand)
                || (ignore[2] && self.speed <= 2.))
        {
            return None;
        }
        let scaled = |v: V| V(v.0 * size.0, v.1 * size.1, v.2 * size.2);
        let scale = if m.small { 0.75 } else { 1. };
        let link = kind == Kind::Link;
        if let Collider::Pro(travel) = shape {
            let half = size * (0.25 * scale);
            let parent = size.2 * if m.small { 0.5 } else { 1. };
            let heading = self.overlaps(p + axes[2] * (0.5 * parent), axes, half);
            let mut count = self.overlaps(p, axes, half) as usize;
            // The four trailing transforms are relative to the note cube.
            let gap = travel - 0.5;
            if gap >= 0. {
                for i in 1..=4 {
                    let offset = gap * (i as f32 * 0.25) * parent;
                    count += self.overlaps(p - axes[2] * offset, axes, half) as usize;
                }
            }
            *overlaps += count + heading as usize;
            return (count != 0 || (heading && fault == 0)).then_some(fault);
        }
        // Only the tight box may produce a bad cut. The extended box faces the player.
        let height = if link {
            0.1
        } else if dot {
            0.4
        } else {
            0.25
        };
        let extra = shape.extra() * 0.5;
        let extended = self.overlaps(
            p + axes[2] * ((0.25 + extra) * scale * size.2),
            axes,
            scaled(V(0.4, height, 0.5 + extra)) * scale,
        );
        // The link controller compensates only the extended child scale.
        let tight_scale = if link && m.small { 0.5 } else { scale };
        let tight = self.overlaps(
            p,
            axes,
            scaled(V(0.175, if link { 0.05 } else { 0.175 }, 0.175)) * tight_scale,
        );
        // NoteCutter chooses its ordering before calling either collider.
        // Count even an extended box that cannot accept this hand.
        *overlaps += extended as usize + tight as usize;
        (tight || (extended && fault == 0)).then_some(fault)
    }
    pub(super) fn offset(&self, p: V) -> V {
        self.normal * (p - self.center).dot(self.normal)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Collider {
    Standard,
    Pro(f32),
    Link(f32),
}
impl Collider {
    fn extra(self) -> f32 {
        match self {
            Self::Standard => 0.,
            Self::Pro(z) | Self::Link(z) => z.max(0.),
        }
    }
}

/// Degrees a cut may turn away from the arrow.
fn tolerance(kind: Kind, m: Mods) -> f32 {
    if kind == Kind::Link {
        360.
    } else if m.strict {
        40.
    } else {
        60.
    }
}

/// 0 is a good cut, 1 is too slow or in the wrong direction, 2 is the wrong hand.
fn classify(dir: V, speed: f32, any: bool, hand: bool, tolerance: f32) -> u8 {
    let axial = (dir.2.abs() as f64) > 10. * dir.0.abs() as f64
        && (dir.2.abs() as f64) > 10. * dir.1.abs() as f64;
    let degrees = ((dir.1 as f64).atan2(dir.0 as f64) as f32).to_degrees();
    let ok = any || (!axial && degrees > -90. - tolerance && degrees < -90. + tolerance);
    if !hand {
        2
    } else if ok && speed > 2. {
        0
    } else {
        1
    }
}

pub(super) struct Rating {
    forward: V,
    center: V,
    normal: V,
    time: f32,
    pub crossed: bool,
    pub before: f32,
    pub after: f32,
    // Scoring caps both ratings at 1. BeatLeader also records the excess.
    uncapped: [f32; 2],
    rate_before: bool,
    rate_after: bool,
}
impl Rating {
    pub(super) fn start(
        hand: &Hand,
        s: Sweep,
        center: V,
        forward: V,
        kind: Kind,
        time: f32,
    ) -> Self {
        let uncapped = hand.before_uncapped(None);
        let mut rating = Self {
            forward,
            center,
            normal: s.normal,
            time,
            crossed: false,
            before: uncapped.min(1.),
            after: 0.,
            uncapped: [uncapped, 0.],
            rate_before: matches!(kind, Kind::Tap | Kind::Head | Kind::Chain),
            rate_after: matches!(kind, Kind::Tap | Kind::Tail),
        };
        rating.step(hand, time, Some(s));
        rating
    }
    // Only fully fixed awards are immediate. Even if a variable award is
    // already saturated on the initial sample, it ends on a later sample.
    pub(super) fn needs_follow_up(&self) -> bool {
        self.rate_before || self.rate_after
    }
    /// The uncapped sum from the last time the game rated the swing's start.
    pub(super) fn before_sum(&self) -> Option<f32> {
        self.rate_before.then_some(self.uncapped[0])
    }
    // Match BeatLeader's SwingRatingEnhancer. Sides with a fixed award have a
    // full rating, and only a full rating can be replaced by a larger one. The
    // journal replaces the first side, because swings of one saber share it.
    pub(super) fn beatleader(&self) -> [f32; 2] {
        let side = |rated: bool, value: f32, uncapped: f32| {
            if !rated {
                1.
            } else if value < 1. {
                value
            } else {
                value.max(uncapped)
            }
        };
        [
            side(self.rate_before, self.before, 0.),
            side(self.rate_after, self.after, self.uncapped[1]),
        ]
    }
    /// The note's plane and the old tip's distance to it, if the tip crossed.
    fn crossing(&self, s: Sweep) -> Option<(V, f32)> {
        let plane = normalized(cross(self.normal, self.forward));
        let offset = -dot(plane, self.center);
        let a = dot(plane, s.previous_tip) + offset;
        let b = dot(plane, s.tip) + offset;
        ((a > 0.) != (b > 0.)).then_some((plane, a))
    }
    pub(super) fn step(&mut self, hand: &Hand, now: f32, s: Option<Sweep>) -> bool {
        if (self.crossed && (!self.rate_after || self.after >= 1.)) || now - self.time > 0.4 {
            // The BeatLeader recorder still counts the sample that ends it.
            // If that sample is also the first to cross the note, the recorder
            // starts its sum again, and the capped rating is what gets saved.
            if !self.crossed && s.is_some_and(|s| self.crossing(s).is_some()) {
                self.uncapped[1] = 0.;
            } else if let Some(seg) = hand.segments.back() {
                let diff = angle(seg.normal, self.normal);
                self.uncapped[1] += step_points(seg.angle, diff, 60.);
            }
            return false;
        }
        if !self.crossed {
            if let Some(s) = s {
                if let Some((plane, a)) = self.crossing(s) {
                    let ray = normalized(s.tip - s.previous_tip);
                    let dot = dot(ray, plane);
                    let distance = if dot.abs() < f32::MIN_POSITIVE * 8. {
                        0.
                    } else {
                        -a / dot
                    };
                    let crossing =
                        (s.previous_tip + ray * distance) - (s.previous_base + s.base) * 0.5;
                    if self.rate_before {
                        let split = angle(crossing, s.previous_tip - s.previous_base);
                        self.uncapped[0] = hand.before_uncapped(Some(split));
                        self.before = self.uncapped[0].min(1.);
                    }
                    if self.rate_after {
                        self.uncapped[1] = angle(crossing, s.tip - s.base) / 60.;
                        self.after = self.uncapped[1].min(1.);
                    }
                    self.time = now;
                    self.crossed = true;
                    return true;
                }
            }
        }
        let Some(seg) = hand.segments.back() else {
            return false;
        };
        let diff = angle(seg.normal, self.normal);
        if diff > 90. {
            return false;
        }
        if self.rate_after {
            let step = step_points(seg.angle, diff, 60.);
            self.uncapped[1] += step;
            self.after = (self.after + step).min(1.)
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exported_cut_angle_and_direction_deviation_follow_distinct_conventions() {
        for (delta, raw, deviation) in [
            (V(1., -1., 0.), -45., 45.),
            (V(-1., 1., 0.), 135., -135.),
            (V(0.001, 0.001, 1.), 45., 90.),
        ] {
            let mut hand = Hand::default();
            hand.sample(Some(Blade::from_pose(Pose::default(), 0.)));
            let sweep = hand
                .sample(Some(Blade::from_pose(
                    Pose {
                        p: delta,
                        ..Pose::default()
                    },
                    0.01,
                )))
                .unwrap();
            let cut = sweep.export_cut(
                V::ZERO,
                [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)],
                false,
                Kind::Tap,
                true,
                Mods::default(),
            );
            assert!((cut.angle - raw).abs() < 0.001);
            assert!((cut.direction_deviation - deviation).abs() < 0.001);
            assert!((cut.saber_dir - normalized(delta)).len() < 0.00001);
            // The exported normal is the cross product in Unity coordinates.
            let unity = |v: V| V(v.0, v.1, -v.2);
            let expected = normalized(cross(unity(sweep.tip - sweep.base), unity(delta) * -1.));
            assert!((unity(cut.normal) - expected).len() < 0.0001);
        }
    }
    fn pose(deg: f32) -> Pose {
        let (s, c) = (deg.to_radians() * 0.5).sin_cos();
        Pose {
            p: V::ZERO,
            q: [s, 0., 0., c],
        }
    }
    #[test]
    fn tip_uses_child_transform_rounding() {
        // A one-ulp difference here moves a 29.50 follow-through below 29.5.
        let p = Pose {
            p: V(-0.18302977, 1.20014, -0.44638062),
            q: [-0.117792346, -0.40153557, -0.26490468, 0.86874604],
        };
        assert_eq!(
            Blade::from_pose(p, 1.).tip,
            V(0.4522276, 0.7827394, -1.0961689)
        );
    }

    #[test]
    fn crossing_uses_float_cosine_and_boxes_still_separate() {
        let tiny = angle(V::FRONT, V(0., 0.0001, -1.));
        assert_eq!(tiny, 0.);
        assert_eq!(angle(V::ZERO, V::FRONT), 0.);
        let mut hand = Hand::default();
        hand.sample(Some(Blade::from_pose(pose(-5.), 0.)));
        let s = hand.sample(Some(Blade::from_pose(pose(0.), 0.01))).unwrap();
        let axes = crate::map::axes(0., V(0., 0., 1.));
        let half = V(0.4, 0.25, 0.5);
        // Checked against the installed native box predicate for this sweep.
        assert!(s.overlaps(s.center + V(0.4000005, 0., 0.), axes, half));
        assert!(!s.overlaps(s.center + V(0.400001, 0., 0.), axes, half));
        assert!(!s.overlaps(s.center + V(0.400003, 0., 0.), axes, half));
        assert!(!s.overlaps(s.center + V(0.40001, 0., 0.), axes, half));
    }
    #[test]
    fn stationary_history_is_available_for_probes_but_cannot_cut() {
        let mut hand = Hand::default();
        let blade = Some(Blade::from_pose(Pose::default(), 0.));
        assert!(hand.sample(blade).is_none());
        assert!(hand.sample(blade).is_none());
        assert_eq!(hand.movement(blade).unwrap().normal, V::ZERO);
        assert_eq!(hand.before_uncapped(None), 0.);
    }

    #[test]
    fn crossing_splits_the_measured_segment() {
        let mut hand = Hand::default();
        hand.sample(Some(Blade::from_pose(pose(-35.), 0.)));
        hand.sample(Some(Blade::from_pose(pose(-15.), 0.01)));
        let sweep = hand
            .sample(Some(Blade::from_pose(pose(15.), 0.02)))
            .unwrap();
        let note = V(0., 0., -0.65);
        let r = Rating::start(&hand, sweep, note, V::FRONT, Kind::Tap, 0.02);
        assert!(r.crossed);
        let mut arc = Rating::start(&hand, sweep, note, V::FRONT, Kind::Head, 0.02);
        assert!(arc.crossed && arc.needs_follow_up());
        assert!(!arc.step(&hand, 0.03, None));
        assert!((r.before - 0.35).abs() < 0.0001);
        assert!((r.after - 0.25).abs() < 0.0001);
    }
    #[test]
    fn a_swing_that_runs_out_while_crossing_keeps_the_capped_rating() {
        let ending = |last: f32| {
            let mut hand = Hand::default();
            hand.sample(Some(Blade::from_pose(pose(-35.), 0.)));
            let first = hand
                .sample(Some(Blade::from_pose(pose(-15.), 0.01)))
                .unwrap();
            let note = V(0., 0., -0.65);
            let mut r = Rating::start(&hand, first, note, V::FRONT, Kind::Tap, 0.01);
            for _ in 0..4 {
                assert!(r.step(&hand, 0.02, None));
            }
            assert!(!r.crossed && r.after == 1.);
            let sweep = hand.sample(Some(Blade::from_pose(pose(last), 0.5)));
            assert!(!r.step(&hand, 0.5, sweep));
            r.beatleader()[1]
        };
        assert!(ending(-5.) > 1.5);
        assert_eq!(ending(5.), 1.);
    }
    #[test]
    fn plane_weight_and_strict_angle_boundaries() {
        assert_eq!(step_points(100., 75., 100.), 1.);
        assert_eq!(step_points(100., 82.5, 100.), 0.5);
        assert_eq!(step_points(100., 90., 100.), 0.);
        let mut hand = Hand::default();
        hand.sample(Some(Blade::from_pose(pose(-5.), 0.)));
        let mut s = hand.sample(Some(Blade::from_pose(pose(5.), 0.01))).unwrap();
        let contact = |s: Sweep, strict| {
            s.object_contact(
                V(0., 0., -0.65),
                crate::map::axes(137f32.to_radians(), V(0., 0., 1.)),
                Kind::Tap,
                false,
                true,
                Mods {
                    strict,
                    ..Mods::default()
                },
                Collider::Standard,
                &mut 0,
                V(1., 1., 1.),
                [false; 3],
            )
        };
        assert_eq!(contact(s, false), Some(0));
        assert_eq!(contact(s, true), Some(1));
        s.speed = 2.;
        assert_eq!(contact(s, false), Some(1));
        assert_eq!(
            s.object_contact(
                V(0.31, 0., -0.65),
                crate::map::axes(0., V(0., 0., 1.)),
                Kind::Tap,
                true,
                false,
                Mods::default(),
                Collider::Standard,
                &mut 0,
                V(1., 1., 1.),
                [false; 3],
            ),
            None
        );
    }

    /// A blade that moves 10 cm sideways within 10 ms.
    fn sweep() -> Sweep {
        let mut hand = Hand::default();
        let [_, sweep] = [(-0.1, 0.), (0., 0.01)].map(|(x, time)| {
            let base = V(x, 0., 0.);
            let tip = base + V::FRONT;
            hand.sample(Some(Blade { base, tip, time }))
        });
        sweep.unwrap()
    }
    fn hit(p: V, shape: Collider, kind: Kind, small: bool, ok: bool) -> Option<u8> {
        sweep().object_contact(
            p,
            crate::map::axes(0., V(0., 0., 1.)),
            kind,
            true,
            ok,
            Mods {
                small,
                pro: matches!(shape, Collider::Pro(_)),
                ..Mods::default()
            },
            shape,
            &mut 0,
            V(1., 1., 1.),
            [false; 3],
        )
    }
    #[test]
    fn pro_heading_is_good_only_and_trailing_colliders_follow_dropped_frames() {
        let pro = Collider::Pro(0.1);
        let head = V(0., 0., -1.6);
        assert_eq!(hit(head, pro, Kind::Tap, false, true), Some(0));
        assert_eq!(hit(head, pro, Kind::Tap, false, false), None);
        assert_eq!(
            hit(V(0., 0.24, -0.5), pro, Kind::Tap, false, false),
            Some(2)
        );
        assert_eq!(hit(V(0., 0.26, -0.5), pro, Kind::Tap, false, true), None);
        let late = V(0., 0., 0.44);
        assert_eq!(hit(late, Collider::Pro(0.49), Kind::Tap, false, true), None);
        assert_eq!(
            hit(late, Collider::Pro(0.9), Kind::Tap, false, false),
            Some(2)
        );
    }
    #[test]
    fn bomb_and_burst_boundaries() {
        let test = |y| hit(V(0., y, -0.5), Collider::Standard, Kind::Bomb, false, true);
        assert_eq!(test(0.18), Some(3));
        assert_eq!(test(0.18001), None);
        let small = |y| hit(V(0., y, -0.5), Collider::Link(0.), Kind::Link, true, false);
        assert_eq!(small(0.0249), Some(2));
        assert_eq!(small(0.0251), None);
        let p = V(0., 0., -1.9);
        assert_eq!(hit(p, Collider::Link(0.), Kind::Link, false, true), None);
        assert_eq!(
            hit(p, Collider::Link(0.2), Kind::Link, false, true),
            Some(0)
        );
        assert_eq!(hit(p, Collider::Link(0.2), Kind::Link, false, false), None);
    }
    #[test]
    fn exact_cut_angle_limits_are_exclusive() {
        for tol in [40f32, 60.] {
            for side in [-1., 1.] {
                for change in [-0.001, 0.001] {
                    let a = (-90. + side * (tol + change)).to_radians();
                    assert_eq!(
                        classify(V(a.cos(), a.sin(), 0.), 3., false, true, tol),
                        (change > 0.) as u8
                    );
                }
            }
        }
        assert_eq!(classify(V(0., -1., 10.), 3., false, true, 60.), 0);
        assert_eq!(classify(V(0., -1., 10.00001), 3., false, true, 60.), 1);
        assert_eq!(classify(V::FRONT, 2., true, true, 60.), 1);
    }
}
