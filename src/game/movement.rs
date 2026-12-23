use super::collision_checks::Stream;
use super::{
    swing::{Blade, Hand, Rating},
    Kind, Pose, V,
};
use crate::controllers;
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
};

// One independent movement history per hand. The recorded and generated
// paths use the same swing code as live play, with a common tap orientation.
#[derive(Default)]
pub(super) struct Samples {
    hands: [Hand; 2],
    active: [Vec<(usize, Rating)>; 2],
    results: Vec<[f32; 2]>,
}

fn floats(out: &mut impl Write, values: impl IntoIterator<Item = f32>) -> Result<()> {
    for x in values {
        out.write_all(&x.to_le_bytes())?;
    }
    Ok(())
}

impl Samples {
    pub(super) fn hand(
        &mut self,
        out: &mut impl Write,
        i: usize,
        e: Blade,
        contacts: &[V],
    ) -> Result<()> {
        let h = &mut self.hands[i];
        let sweep = h.movement(Some(e));
        let V(x, y, z) = e.base;
        let V(a, b, c) = e.tip;
        floats(
            out,
            [
                x,
                y,
                -z,
                a,
                b,
                -c,
                e.time,
                h.speed(),
                h.last_angle().unwrap_or(0.),
                h.before(1., None),
            ],
        )?;
        self.active[i].retain_mut(|(id, r)| {
            let more = r.step(h, e.time, 1., sweep);
            self.results[*id] = [r.before, r.after];
            more
        });
        out.write_all(&(contacts.len() as u32).to_le_bytes())?;
        for &p in contacts {
            floats(out, [p.0, p.1, -p.2])?;
            let r = Rating::start(
                h,
                sweep.context("contact without sweep")?,
                p,
                V::FRONT,
                Kind::Tap,
                e.time,
                1.,
            );
            self.results.push([r.before, r.after]);
            self.active[i].push((self.results.len() - 1, r));
        }
        Ok(())
    }
    pub(super) fn finish(self, out: &mut impl Write) -> Result<()> {
        floats(out, self.results.into_iter().flatten())
    }
}

const RATES: [u32; 5] = [72, 80, 90, 120, 144];
const SECONDS: u32 = 40;

#[cfg(test)]
mod stress;

// Repeatable input poses in OpenXR space. Real aim/grip relationships are
// device-specific. Leave the unused input absent to catch switching the two.
fn motion(t: f32, i: usize) -> Pose {
    let side = if i == 0 { -1. } else { 1. };
    let u = t.rem_euclid(5.);
    let a = std::f32::consts::TAU * u;
    let phase = side * 0.32;
    let (x, y, z, pitch, yaw, roll) = match (t / 5.) as u32 {
        // Hold, then move in a straight line near the speed threshold.
        0 => {
            let d = (u - 0.8).max(0.);
            let path = 1. - ((d * 2.).rem_euclid(2.) - 1.).abs();
            (
                path * (if i == 0 { 0.995 } else { 1.005 }) - 0.5,
                0.,
                0.,
                0.,
                0.,
                0.,
            )
        }
        // Vertical arcs and horizontal reversals.
        1 => (0., 0.21 * a.sin(), 0., 1.4 * (a + phase).sin(), 0., 0.),
        2 => (
            0.35 * (a * 1.6).sin(),
            0.,
            0.,
            0.,
            side * 1.55 * (a * 1.6 + phase).sin(),
            0.,
        ),
        // Very small motions stress single-precision angle calculations.
        3 => (
            0.0004 * a.cos(),
            0.,
            0.,
            0.012 * (a * 1.2).sin(),
            0.002 * a.sin(),
            0.4,
        ),
        // Diagonal cuts, crossing hands, rolls and reach.
        4 => (
            0.69 * a.cos(),
            0.36 * a.sin(),
            0.18 * (2. * a).cos(),
            1.55 * a.sin(),
            1.3 * a.cos(),
            a,
        ),
        5 => (
            0.32 * a.cos(),
            0.18 * (2. * a).sin(),
            0.3 * a.cos(),
            1.22 * (2. * a).cos(),
            side * 1.4 * a.sin(),
            -a,
        ),
        // Fast direction changes and a period of irregular sample spacing.
        6 => (
            0.17 * (3. * a).sin(),
            0.27 * (3. * a).cos(),
            0.,
            1.71 * (3. * a).sin(),
            0.4 * (2. * a).cos(),
            0.7,
        ),
        _ => (
            0.39 * (1.7 * a).cos(),
            0.42 * a.sin(),
            0.21 * a.sin(),
            1.2 * (1.3 * a).sin(),
            0.87 * (a + phase).cos(),
            a * 0.34,
        ),
    };
    let (sx, cx) = (0.5 * pitch).sin_cos();
    let (sy, cy) = (0.5 * yaw).sin_cos();
    let (sz, cz) = (0.5 * roll).sin_cos();
    Pose {
        p: V(side * (0.32 + x), 1.26 + y, -0.29 + z),
        q: [
            cy * sx * cz + sy * cx * sz,
            sy * cx * cz - cy * sx * sz,
            cy * cx * sz - sy * sx * cz,
            cy * cx * cz + sy * sx * sz,
        ],
    }
}

// Input poses and time only. Hold song time for two seconds while the
// player changes height, then resume and test the retained momentum.
pub fn heights(output: &Path, seed: u32) -> Result<()> {
    use crate::map::{Chart, HeightTracker};
    let mut out = BufWriter::new(fs::File::create_new(output)?);
    out.write_all(b"PCHGT001")?;
    let mut rng = Stream::seeded(0x73b12cba, seed);
    for hz in RATES {
        out.write_all(&hz.to_le_bytes())?;
        let mut chart = Chart::default();
        let mut tracker = HeightTracker::new(&chart, 1.7);
        for frame in 0..hz * 12 {
            let time = frame as f32 / hz as f32;
            let song = time.min(4.) + (time - 6.).max(0.);
            let dt = if frame == hz * 8 {
                0.3
            } else if seed != 0 {
                (if frame % 149 == 0 {
                    5.
                } else {
                    1. + 0.4 * rng.random()
                }) / hz as f32
            } else {
                1. / hz as f32
            };
            let eye = if frame == 0 {
                0.
            } else if seed != 0 {
                1.56 + 0.09 * rng.random() - 0.42 * (time * 2.5).sin().max(0.)
            } else if (4.0..5.5).contains(&time) {
                1.15 + 0.08 * time.sin()
            } else {
                1.62 + 0.07 * (time * 3.).sin()
            };
            tracker.update(&mut chart, song, dt, eye, true);
            floats(
                &mut out,
                [song, dt, eye, tracker.current_height(), tracker.momentum()],
            )?;
        }
    }
    out.flush()?;
    Ok(())
}

pub fn generate(output: &Path, seed: u32) -> Result<()> {
    let mut editor = controllers::Editor::new(controllers::destination()?);
    ensure!(!editor.failed, "{}", editor.message);
    let variants = if editor.draft.enabled { 2u32 } else { 1 };
    let mut out = BufWriter::new(fs::File::create_new(output)?);
    // This is a diagnostic stream only. It cannot be played as a recording.
    out.write_all(b"PCSIM001")?;
    out.write_all(&(variants * RATES.len() as u32).to_le_bytes())?;
    for mode in 0..variants {
        editor.draft.enabled = mode == 1;
        for hz in RATES {
            // Both controller modes receive the same trajectory, clocks and
            // probe displacements. Seed zero retains the readiness fixtures.
            let mut rng = Stream::seeded(hz, seed);
            let scale = 1. + 0.16 * rng.random();
            let offset = rng.vector() * 0.12;
            let count = SECONDS * hz;
            for n in [hz, mode, count] {
                out.write_all(&n.to_le_bytes())?;
            }
            let mut samples = Samples::default();
            let mut old = [V::ZERO; 2];
            let mut clock = if hz == 144 { 810. } else { 0. };
            if seed != 0 {
                clock = [0., 63., 511., 2047., 4095.][(seed.wrapping_add(hz) % 5) as usize];
            }
            let mut elapsed = 0.;
            for frame in 0..count {
                let t = frame as f32 / hz as f32;
                let jitter = if seed != 0 {
                    if t > 5. && frame % 173 == 0 {
                        6.
                    } else {
                        1. + 0.35 * rng.random()
                    }
                } else if t >= 35. {
                    match frame % 4 {
                        0 => 0.5,
                        1 => 1.5,
                        _ => 1.,
                    }
                } else {
                    1.
                };
                clock += jitter / hz as f32;
                elapsed += jitter / hz as f32;
                let raw = [0, 1].map(|i| {
                    if seed == 0 {
                        return Some(motion(t, i));
                    }
                    let mut p = if t < 5. {
                        motion(elapsed.min(4.999), i)
                    } else {
                        motion(5. + ((elapsed - 5.) * scale).rem_euclid(35.), i)
                    };
                    p.p = p.p + offset;
                    if t >= 5. {
                        p.p = p.p + rng.vector() * 0.0005;
                    }
                    Some(p)
                });
                let poses = if mode == 1 {
                    editor.blades([None; 2], raw)
                } else {
                    editor.blades(raw, [None; 2])
                };
                out.write_all(&frame.to_le_bytes())?;
                for i in 0..2 {
                    let pose = raw[i].unwrap();
                    let V(x, y, z) = pose.p;
                    let [qx, qy, qz, qw] = pose.q;
                    floats(&mut out, [x, y, -z, -qx, -qy, qz, qw])?;
                    let blade = Blade::from_pose(poses[i].context("lost synthetic pose")?, clock);
                    let mid = (old[i] + blade.tip) * 0.5;
                    old[i] = blade.tip;
                    // Half of the probes cross immediately and the others
                    // exercise a later crossing, reversal or timeout.
                    let p = if seed != 0 {
                        mid + rng.vector() * if frame % 2 == 0 { 0.000001 } else { 0.18 }
                    } else if (frame / 7) % 2 == 0 {
                        mid
                    } else {
                        mid + V(0.12, -0.11, 0.04)
                    };
                    let stride = if seed != 0 { 3 } else { 7 };
                    let start = t >= 1. && t < (SECONDS - 1) as f32 && frame % stride == 0;
                    samples.hand(
                        &mut out,
                        i,
                        blade,
                        if start { std::slice::from_ref(&p) } else { &[] },
                    )?;
                }
            }
            samples.finish(&mut out)?;
        }
    }
    out.flush()?;
    Ok(())
}
