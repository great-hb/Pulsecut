//! Jump rotation in player space. Keep the native quaternion operations
//! in f32, with a separate rounding step for the managed look direction.
use super::{Note, Sample, ROTATIONS, V};
use crate::controllers::rotate;
type Q = [f32; 4];
const ID: Q = [0., 0., 0., 1.];
const BASIS: [V; 3] = [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)];

/// Unity rotates Z, X, then Y. Each pair is the sine and cosine of a half angle.
pub(crate) fn euler_zxy((sx, cx): (f32, f32), (sy, cy): (f32, f32), (sz, cz): (f32, f32)) -> Q {
    [
        cy * sx * cz + sy * cx * sz,
        sy * cx * cz - cy * sx * sz,
        cy * cx * sz - sy * sx * cz,
        cy * cx * cz + sy * sx * sz,
    ]
}

fn unit(q: Q) -> Q {
    let len = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len < 1e-6 {
        return ID;
    }
    q.map(|v| v / len)
}

fn interpolate(a: Q, mut b: Q, t: f32, spherical_below: f32) -> Q {
    let dot = a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    if dot < 0. {
        b = b.map(|v| -v);
    }
    // The installed player uses normalized lerp for small rotations.
    if dot.abs() < spherical_below {
        let angle = dot.abs().acos();
        let k = angle.sin().recip();
        let s = ((1. - t) * angle).sin() * k;
        let e = (t * angle).sin() * k;
        std::array::from_fn(|i| a[i] * s + b[i] * e)
    } else {
        unit(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
    }
}

fn normalized(v: V) -> Option<V> {
    let k = v.len();
    (k > 1e-5).then(|| V(v.0 / k, v.1 / k, v.2 / k))
}

fn look(dir: V, up: V) -> Option<Q> {
    let len =
        ((dir.0 as f64).powi(2) + (dir.1 as f64).powi(2) + (dir.2 as f64).powi(2)).sqrt() as f32;
    if len < 1e-5 {
        return None;
    }
    let z = normalized(V(dir.0 / len, dir.1 / len, dir.2 / len))?;
    let x = normalized(up.cross(z))?;
    let y = z.cross(x);
    let trace = x.0 + y.1 + z.2;
    // Use the largest diagonal near half turns to avoid dividing by
    // a vanishing scalar component.
    let q = if trace > 0. {
        let r = (trace + 1.).sqrt();
        let k = 0.5 / r;
        [(y.2 - z.1) * k, (z.0 - x.2) * k, (x.1 - y.0) * k, 0.5 * r]
    } else {
        let m = [[x.0, x.1, x.2], [y.0, y.1, y.2], [z.0, z.1, z.2]];
        let i = if z.2 > x.0.max(y.1) {
            2
        } else if y.1 > x.0 {
            1
        } else {
            0
        };
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        let r = (m[i][i] - m[j][j] - m[k][k] + 1.).sqrt();
        let mut q = ID;
        q[i] = 0.5 * r;
        let inv = 0.5 / r;
        q[j] = (m[i][j] + m[j][i]) * inv;
        q[k] = (m[i][k] + m[k][i]) * inv;
        q[3] = (m[j][k] - m[k][j]) * inv;
        q
    };
    Some(unit(q))
}

impl Note {
    fn jump_rotation(&self, u: f32, viewer: bool) -> Q {
        // The viewer seeds its visual tilt from the destination. Collision
        // poses use the initial stack height and the native f32 rounding.
        let y = if viewer { self.p.1 } else { self.start.1 };
        let seed = self.t as f64 * 10. + self.p.0 as f64 * 2. + y as f64 * 2.;
        let index = if viewer { seed } else { seed as f32 as f64 };
        let threshold = if viewer { 1. } else { 0.95 };
        let V(x, y, z) = ROTATIONS[index.round_ties_even().abs() as usize % ROTATIONS.len()] * 20.;
        let x = (-x.to_radians() * 0.5).sin_cos();
        let y = (-y.to_radians() * 0.5).sin_cos();
        let degrees = self.angle.to_degrees().rem_euclid(360.);
        let z = ((degrees + z).to_radians() * 0.5).sin_cos();
        let mid = euler_zxy(x, y, z);
        let phase = (u as f64 - if u < 0.25 { 0. } else { 0.25 }) * std::f32::consts::PI as f64;
        let sin = |t: f64| ((t as f32 as f64).sin() as f32).clamp(0., 1.);
        if u < 0.25 {
            interpolate(ID, mid, sin(phase * 2.), threshold)
        } else {
            let (s, c) = (self.angle * 0.5).sin_cos();
            interpolate(mid, [0., 0., s, c], sin(phase), threshold)
        }
    }
    pub fn turn(&self, s: &Sample, t: f32, half: f32, head: V, previous: Option<[V; 3]>) -> [V; 3] {
        self.turned_axes(s, t, half, head, previous, false)
    }
    pub fn viewer_turn(
        &self,
        s: &Sample,
        t: f32,
        half: f32,
        head: V,
        previous: Option<[V; 3]>,
    ) -> [V; 3] {
        self.turned_axes(s, t, half, head, previous, true)
    }
    fn turned_axes(
        &self,
        s: &Sample,
        t: f32,
        half: f32,
        head: V,
        previous: Option<[V; 3]>,
        viewer: bool,
    ) -> [V; 3] {
        let u = (self.jump_time(t, half) / half).clamp(0., 1.);
        let base = self.jump_rotation(u, viewer);
        let way = if s.lane.is_some() {
            let way = s.way(head);
            V(way.0, way.1 * 0.2, way.2)
        } else {
            // Round the lowered target before subtracting the note center.
            let y = (head.1 as f64 + (s.p.1 as f64 - head.1 as f64) * 0.8f32 as f64) as f32;
            V(head.0, y, head.2) - s.p
        };
        let up = previous.map_or(BASIS[1], |p| p[1]);
        let q = look(way, up).map_or(base, |aim| interpolate(base, aim, u, 0.));
        // Transform.localRotation normalizes again, summing the squared
        // components in two different pair orders in the SIMD lanes.
        let [x, y, z, w] = q.map(|v| v * v);
        let even = ((x + y) + (z + w)).sqrt();
        let odd = ((y + z) + (w + x)).sqrt();
        let q = [q[0] / even, q[1] / odd, q[2] / even, q[3] / odd];
        BASIS.map(|v| rotate(q, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_preserves_roll_and_handles_half_turns() {
        for degrees in [0f32, 45., 90., 135., 180., -135., -90., -45.] {
            let up = BASIS[1].rz(degrees.to_radians());
            let q = look(BASIS[2] * 3., up).unwrap();
            assert!((rotate(q, BASIS[1]) - up).len() < 1e-6);
            assert!((rotate(q, BASIS[2]) - BASIS[2]).len() < 1e-6);
        }
        assert!(look(V::ZERO, BASIS[1]).is_none());
        assert!(look(BASIS[2], BASIS[2]).is_none());
    }

    #[test]
    fn jump_blends_nearby_orientations_along_the_shorter_arc() {
        let near = [0., 0., 0.28, 0.96];
        let linear = unit([0., 0., 0.07, 0.99]);
        assert_eq!(interpolate(ID, near, 0.25, 0.95), linear);
        assert_eq!(interpolate(ID, near.map(|x| -x), 0.25, 0.95), linear);
        let far = [0., 0., 1., 0.];
        let q = interpolate(ID, far, 0.25, 0.95);
        assert!((q[2] - std::f32::consts::FRAC_PI_8.sin()).abs() < 1e-6);
        assert!((q[3] - std::f32::consts::FRAC_PI_8.cos()).abs() < 1e-6);
    }
}
