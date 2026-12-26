use std::ops::{Add, Mul, Sub};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V(pub f32, pub f32, pub f32);
impl Add for V {
    type Output = V;
    fn add(self, b: V) -> V {
        V(self.0 + b.0, self.1 + b.1, self.2 + b.2)
    }
}
impl Sub for V {
    type Output = V;
    fn sub(self, b: V) -> V {
        V(self.0 - b.0, self.1 - b.1, self.2 - b.2)
    }
}
impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        V(self.0 * k, self.1 * k, self.2 * k)
    }
}
impl V {
    pub const ZERO: V = V(0., 0., 0.);
    pub const FRONT: V = V(0., 0., -1.);
    pub fn dot(self, b: V) -> f32 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    pub fn cross(self, b: V) -> V {
        V(
            self.1 * b.2 - self.2 * b.1,
            self.2 * b.0 - self.0 * b.2,
            self.0 * b.1 - self.1 * b.0,
        )
    }
    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn unit(self) -> V {
        self * (1. / self.len().max(1e-7))
    }
    pub fn mix(self, b: V, t: f32) -> V {
        self + (b - self) * t
    }
    pub fn rz(self, r: f32) -> V {
        let (s, c) = r.sin_cos();
        V(self.0 * c - self.1 * s, self.1 * c + self.0 * s, self.2)
    }
}
/// All corners of a box between two opposite ones.
pub fn corners([a, b]: [V; 2]) -> [V; 8] {
    std::array::from_fn(|i| {
        let pick = |bit: usize, a: f32, b: f32| if i & bit == 0 { a } else { b };
        V(pick(1, a.0, b.0), pick(2, a.1, b.1), pick(4, a.2, b.2))
    })
}
/// The smallest box around some points.
pub fn bounds(points: impl IntoIterator<Item = V>) -> [V; 2] {
    let far = f32::INFINITY;
    let empty = [V(far, far, far), V(-far, -far, -far)];
    points.into_iter().fold(empty, |[a, b], p| {
        [
            V(a.0.min(p.0), a.1.min(p.1), a.2.min(p.2)),
            V(b.0.max(p.0), b.1.max(p.1), b.2.max(p.2)),
        ]
    })
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub q: [f32; 4],
    pub p: V,
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            q: [0., 0., 0., 1.],
            p: V::ZERO,
        }
    }
}
impl Pose {
    pub fn dir(self, v: V) -> V {
        let [x, y, z, w] = self.q;
        let q = V(x, y, z);
        let t = q.cross(v) * 2.;
        v + t * w + q.cross(t)
    }
    pub fn point(self, v: V) -> V {
        self.p + self.dir(v)
    }
    pub fn inverse(self) -> Self {
        let [x, y, z, w] = self.q;
        let mut out = Pose {
            q: [-x, -y, -z, w],
            ..Self::default()
        };
        out.p = out.dir(self.p) * -1.;
        out
    }
    pub fn matrix(self) -> [f32; 16] {
        let V(a, b, c) = self.dir(V(1., 0., 0.));
        let V(d, e, f) = self.dir(V(0., 1., 0.));
        let V(g, h, i) = self.dir(V(0., 0., 1.));
        let V(x, y, z) = self.p;
        [a, b, c, 0., d, e, f, 0., g, h, i, 0., x, y, z, 1.]
    }
}
