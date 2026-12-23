//! Deterministic offline collision probes. No game state or recorded hits.
use super::*;
use anyhow::Result;
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

pub(crate) struct Stream(u32);
impl Stream {
    pub(crate) fn seeded(default: u32, seed: u32) -> Self {
        let state = default ^ seed.wrapping_mul(0x9e3779b9);
        Self(if state == 0 { u32::MAX } else { state })
    }
    pub(crate) fn random(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 * (1. / 8388608.) - 1.
    }
    pub(crate) fn vector(&mut self) -> V {
        V(self.random(), self.random(), self.random())
    }
    fn motion(&mut self, i: u32) -> (Blade, Blade) {
        let hz = [72., 80., 90., 120., 144., 165., 240.][(i % 7) as usize];
        let time = [1., 2., 3., 6.][((i / 7) % 4) as usize] / hz;
        let base = self.vector() + V(0., 1.4, 0.);
        let axis = (self.vector() + V::FRONT).unit();
        let first = Blade {
            base,
            tip: base + axis,
            time: 0.,
        };
        let base = base + self.vector() * (time * 3.);
        let axis = (axis + self.vector() * (time * 6.)).unit();
        (
            first,
            Blade {
                base,
                tip: base + axis,
                time,
            },
        )
    }
}

// Clip the four corners in note space against each face. Unlike the live
// SAT, this test never projects the boxes onto cross-product axes.
fn clipped(s: &Sweep, p: V, axes: [V; 3], half: V, margin: f64) -> bool {
    let mut corners = [[0f64; 3]; 12];
    for (v, (a, b)) in corners
        .iter_mut()
        .zip([(-1., -1.), (-1., 1.), (1., 1.), (1., -1.)])
    {
        *v = axes.map(|x| {
            inner(s.center, x) - inner(p, x)
                + a * inner(s.across, x) * s.half_width as f64
                + b * inner(s.blade, x) * s.half_length as f64
        });
    }
    let mut count = 4;
    let mut buf = [[0f64; 3]; 12];
    for (axis, limit) in [half.0, half.1, half.2].into_iter().enumerate() {
        for sign in [-1., 1.] {
            let gap = |v: [f64; 3]| sign * v[axis] - (limit as f64 + margin);
            let mut prev = corners[count - 1];
            let mut n = 0;
            for &v in &corners[..count] {
                let (a, b) = (gap(prev), gap(v));
                if (a > 0.) != (b > 0.) {
                    let f = a / (a - b);
                    buf[n] = std::array::from_fn(|k| prev[k] + f * (v[k] - prev[k]));
                    n += 1;
                }
                if b <= 0. {
                    buf[n] = v;
                    n += 1;
                }
                prev = v;
            }
            if n == 0 {
                return false;
            }
            count = n;
            std::mem::swap(&mut corners, &mut buf);
        }
    }
    true
}

const SAMPLES: u32 = 65536;
const BOXES: u32 = 1 << 21;
const BAND: f64 = 0.00001;
const EDGES: u32 = 1 << 17;

fn box_case(
    out: &mut impl Write,
    s: &Sweep,
    p: V,
    basis: [V; 3],
    half: V,
    hit: bool,
) -> Result<()> {
    for v in [
        V(s.half_width, 0., s.half_length),
        s.center,
        s.across,
        s.box_normal,
        s.blade,
        half,
        p,
        basis[0],
        basis[1],
        basis[2],
    ] {
        for f in [v.0, v.1, v.2] {
            out.write_all(&f.to_le_bytes())?;
        }
    }
    out.write_all(&(hit as u32).to_le_bytes())?;
    Ok(())
}
fn ordering(out: &mut impl Write, seed: u32) -> Result<()> {
    let mut r = Stream::seeded(0x51ff7821, seed);
    for i in 0..SAMPLES {
        let mut a = r.vector();
        let da = r.random();
        let mut b = r.vector();
        let mut db = da;
        match i % 8 {
            0 => db = r.random(),
            1 => b.0 = a.0,
            2 => {
                b.0 = a.0;
                b.1 = a.1;
            }
            3 => b = a,
            4 => {
                a.0 = -0.;
                b.0 = 0.;
            }
            5 => {
                a.1 = 0.;
                b.1 = -0.;
                b.0 = a.0;
            }
            6 => {
                b = a;
                db = f32::from_bits(da.to_bits() + 1);
            }
            _ => {}
        }
        let cmp = super::super::compare_contacts((da, a), (db, b));
        for f in [da, a.0, a.1, -a.2, db, b.0, b.1, -b.2] {
            out.write_all(&f.to_le_bytes())?;
        }
        out.write_all(&(cmp as i32).to_le_bytes())?;
    }
    Ok(())
}
fn jumps(out: &mut impl Write) -> Result<()> {
    use crate::map::{base_jump, jump_gravity, jump_seconds, spawn_seconds};
    for bpm in [60., 90., 120., 143.73, 175., 208., 240., 300.] {
        for base in [5., 8.999, 9., 12., 15., 18., 20., 30.] {
            for (mode, value) in [
                (1u32, -1.),
                (1, 0.),
                (1, 0.5),
                (1, 2.),
                (2, 0.3),
                (2, 0.6),
                (2, 0.75),
                (2, 1.),
            ] {
                for min in [-0.75, -0.25, 0.] {
                    let slowest = base + min * base;
                    for u in [0., 0.25, 0.5, 0.75, 1., 1.25, 1.5, 2.] {
                        let delta = base * (min + u);
                        let speed = base + delta;
                        let chart_half = base_jump(base, value, bpm);
                        let jump = |s| {
                            if mode == 1 {
                                jump_seconds(chart_half, base, s)
                            } else {
                                value
                            }
                        };
                        let half = jump(speed);
                        out.write_all(&mode.to_le_bytes())?;
                        for v in [
                            value,
                            bpm,
                            base,
                            min * base,
                            delta,
                            half,
                            if mode == 1 {
                                spawn_seconds(chart_half, base, slowest)
                            } else {
                                0.5 + half
                            },
                            2. * half * speed,
                            jump_gravity(0.6, half),
                        ] {
                            out.write_all(&v.to_le_bytes())?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
pub fn generate(output: &Path, seed: u32) -> Result<()> {
    let mut out = BufWriter::new(File::create_new(output)?);
    out.write_all(b"PCCOLL03")?;
    out.write_all(&SAMPLES.to_le_bytes())?;
    let mut r = Stream::seeded(0x4718a3fb, seed);
    for i in 0..SAMPLES {
        let (a, mut b) = r.motion(i);
        if i % 64 == 0 {
            b = Blade { time: b.time, ..a };
        }
        if i % 64 == 1 {
            b.tip = b.base + (b.tip - b.base) * 0.65;
        }
        let mut h = Hand::default();
        h.sample(Some(a));
        let s = h.sample(Some(b));
        let mid = (a.base + a.tip) * 0.5;
        let tolerance = [40., 60., 360.][(i % 3) as usize];
        let mut dir = r.vector();
        if (i / 3) % 4 < 2 {
            let sign = if i % 2 == 0 { 1. } else { -1. };
            let theta = (-90f32 + sign * tolerance + r.random() * 0.00004).to_radians();
            dir = V(theta.cos(), theta.sin(), 0.);
        } else if (i / 3) % 4 == 2 {
            dir = V(0.0625, 0., 0.625 + r.random() * 0.0000002);
        }
        let speed = [
            f32::from_bits(2f32.to_bits() - 1),
            2.,
            f32::from_bits(2f32.to_bits() + 1),
            6.,
        ][((i / 12) % 4) as usize];
        let any = (i / 48) % 8 == 0;
        let correct = (i / 384) % 4 != 0;
        out.write_all(&[
            s.is_some() as u8,
            any as u8,
            correct as u8,
            classify(dir, speed, any, correct, tolerance),
        ])?;
        for v in [b.tip, b.base, mid, dir, V(speed, tolerance, 0.)] {
            for f in [v.0, v.1, v.2] {
                out.write_all(&f.to_le_bytes())?;
            }
        }
        if let Some(s) = s {
            for v in [
                s.center,
                V(s.half_width, 0., s.half_length),
                s.blade,
                s.box_normal,
            ] {
                for f in [v.0, v.1, v.2] {
                    out.write_all(&f.to_le_bytes())?;
                }
            }
        }
    }
    let (mut extra, mut lost, mut outside, mut inside) = (0u32, 0u32, 0u32, 0u32);
    let mut boxes =
        BufWriter::with_capacity(1 << 20, File::create_new(output.with_extension("boxes"))?);
    boxes.write_all(b"PCBOX002")?;
    boxes.write_all(&BOXES.to_le_bytes())?;
    boxes.write_all(&EDGES.to_le_bytes())?;
    let mut count = 0u32;
    let mut first = None;
    while count < BOXES {
        let (a, b) = r.motion(count);
        let mut h = Hand::default();
        h.sample(Some(a));
        let Some(s) = h.sample(Some(b)) else { continue };
        let face = (r.vector() + V(0., 0., 1.1)).unit();
        let basis = crate::map::axes(std::f32::consts::PI * r.random(), face);
        let half = [
            V(0.4, 0.25, 0.5),
            V(0.4, 0.4, 0.5),
            V(0.175, 0.175, 0.175),
            V(0.4, 0.1, 0.5),
            V(0.175, 0.05, 0.175),
            V(0.25, 0.25, 0.25),
        ][(count % 6) as usize]
            * if count % 12 < 6 { 1. } else { 0.75 };
        let p = s.center + r.vector() * 0.65;
        let reference = clipped(&s, p, basis, half, 0.);
        let hit = s.overlaps(p, basis, half);
        box_case(&mut boxes, &s, p, basis, half, hit)?;
        inside += reference as u32;
        if hit != reference {
            extra += hit as u32;
            lost += (!hit) as u32;
            // Count *all* disagreements. A second comparison isolates large
            // differences from ideal geometry. Native results are checked separately.
            if clipped(&s, p, basis, half, if hit { BAND } else { -BAND }) != hit {
                outside += 1;
            }
            first.get_or_insert(count);
        }
        count += 1;
    }
    for n in [
        count,
        inside,
        extra,
        lost,
        outside,
        first.unwrap_or(u32::MAX),
    ] {
        out.write_all(&n.to_le_bytes())?;
    }
    // Boundary pairs with a common support point on a box face or edge.
    // Displace along the separating axis by up to five micrometres.
    let mut emitted = 0;
    while emitted < EDGES {
        let (a, b) = r.motion(emitted);
        let mut h = Hand::default();
        h.sample(Some(a));
        let Some(s) = h.sample(Some(b)) else { continue };
        let basis = crate::map::axes(
            std::f32::consts::PI * r.random(),
            (r.vector() + V(0., 0., 1.1)).unit(),
        );
        let half = if seed == 0 {
            V(0.4, 0.25, 0.5)
        } else {
            let dimensions = [
                V(0.4, 0.25, 0.5),
                V(0.4, 0.4, 0.5),
                V(0.175, 0.175, 0.175),
                V(0.4, 0.1, 0.5),
                V(0.175, 0.05, 0.175),
                V(0.25, 0.25, 0.25),
            ];
            dimensions[((emitted / 15) % 6) as usize]
                * if emitted / 90 % 2 == 0 { 1. } else { 0.75 }
        };
        let sa = [s.across, s.box_normal, s.blade];
        let n = match emitted % 15 {
            i @ 0..=2 => sa[i as usize],
            i @ 3..=5 => basis[(i - 3) as usize],
            i => sa[((i - 6) / 3) as usize]
                .cross(basis[(i % 3) as usize])
                .unit(),
        };
        let mut p = s.center + n * (r.random() * 5e-6);
        for (axis, extent) in [
            (s.across, s.half_width),
            (s.blade, s.half_length),
            (basis[0], half.0),
            (basis[1], half.1),
            (basis[2], half.2),
        ] {
            let d = n.dot(axis);
            if d.abs() > 1e-6 {
                p = p + axis * (extent * d.signum());
            }
        }
        box_case(&mut boxes, &s, p, basis, half, s.overlaps(p, basis, half))?;
        emitted += 1;
    }
    // Face, edge and corner tangencies, and general distances.
    let mut emitted = 0;
    while emitted < EDGES {
        let (a, b) = r.motion(emitted);
        let mut h = Hand::default();
        h.sample(Some(a));
        let Some(s) = h.sample(Some(b)) else { continue };
        let x = r.random();
        let y = r.random();
        let normal = match emitted % 4 {
            0 => s.box_normal,
            1 => s.box_normal + s.blade * y,
            _ => s.box_normal + s.blade * y + s.across * x,
        };
        let distance = if emitted % 4 == 3 {
            0.18 + r.random() * 0.16
        } else {
            0.18 + r.random() * 1e-6
        };
        let p = s.center
            + s.across * (s.half_width * if emitted % 4 < 2 { x } else { x.signum() })
            + s.blade * (s.half_length * if emitted % 4 == 0 { y } else { y.signum() })
            + normal.unit() * distance;
        let hit = s
            .contact(
                p,
                [V::ZERO; 3],
                Kind::Bomb,
                false,
                true,
                Mods::default(),
                Collider::Standard,
                &mut 0,
            )
            .is_some();
        for v in [
            p,
            s.across,
            s.box_normal,
            s.blade,
            s.center,
            V(s.half_width, 0., s.half_length),
        ] {
            for f in [v.0, v.1, v.2] {
                boxes.write_all(&f.to_le_bytes())?;
            }
        }
        boxes.write_all(&(hit as u32).to_le_bytes())?;
        emitted += 1;
    }
    boxes.flush()?;
    jumps(&mut out)?;
    ordering(&mut out, seed)?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sweep() -> Sweep {
        let mut h = Hand::default();
        for (x, t) in [(-0.1, 0.), (0., 0.01)] {
            let base = V(x, 0., 0.);
            if let Some(s) = h.sample(Some(Blade {
                base,
                tip: base + V::FRONT,
                time: t,
            })) {
                return s;
            }
        }
        unreachable!()
    }
    fn hit(p: V, shape: Collider, kind: Kind, small: bool, ok: bool) -> Option<u8> {
        sweep().contact(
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
