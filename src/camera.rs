//! ChroViewer-style pose interpolation for the desktop only.
use crate::math::{Pose, V};

#[derive(Default)]
pub struct Camera {
    last: Option<(Pose, f32)>,
}
impl Camera {
    pub fn follow(&mut self, head: Pose, dt: f32, speed: f32) -> Pose {
        let time = self.last.map_or(0., |(_, t)| t + dt);
        self.sample(head, time, dt, speed)
    }
    pub fn reset(&mut self) {
        self.last = None;
    }
    pub fn sample(&mut self, target: Pose, time: f32, dt: f32, speed: f32) -> Pose {
        let mut p = target;
        if let Some((old, t)) = self.last {
            if speed > 0. && time >= t && time - t <= 0.25 && (target.p - old.p).len() <= 10. {
                let u = (speed * dt).clamp(0., 1.);
                p.p = old.p.mix(target.p, u);
                let dot = old.q.iter().zip(target.q).map(|(a, b)| a * b).sum::<f32>();
                let theta = dot.abs().min(1.).acos();
                let (a, b) = if theta < 0.001 {
                    (1. - u, u)
                } else {
                    (
                        ((1. - u) * theta).sin() / theta.sin(),
                        (u * theta).sin() / theta.sin(),
                    )
                };
                for i in 0..4 {
                    p.q[i] = old.q[i] * a + target.q[i] * b * if dot < 0. { -1. } else { 1. }
                }
            }
        }
        self.last = Some((p, time));
        p
    }
}
pub fn aim(p: V, d: V) -> Pose {
    let dir = d.unit();
    let axis = V::FRONT.cross(dir);
    let w = 1. - dir.2;
    let k = (2. * w).sqrt().recip();
    Pose {
        q: [axis.0 * k, axis.1 * k, axis.2 * k, w * k],
        p,
    }
}
/// Turns a pose around the player. Positive angles go to the right.
pub fn turned(pose: Pose, degrees: f32) -> Pose {
    if degrees == 0. {
        return pose;
    }
    let (sin, cos) = (degrees.to_radians() * -0.5).sin_cos();
    let turn = Pose {
        q: [0., sin, 0., cos],
        p: V::ZERO,
    };
    let [x, y, z, w] = pose.q;
    Pose {
        q: [
            cos * x + sin * z,
            cos * y + sin * w,
            cos * z - sin * x,
            cos * w - sin * y,
        ],
        p: turn.dir(pose.p),
    }
}
pub fn desktop(mouse: (f32, f32), buttons: [bool; 2]) -> (Pose, [Option<Pose>; 2]) {
    let x = (mouse.0 - 600.).clamp(-600., 600.) / 600.;
    let y = (350. - mouse.1).clamp(-350., 350.) / 350.;
    let head = aim(
        V(0.075 * x, 1.53 + 0.045 * y, 0.47),
        V(0.055 * x, 0.045 * y - 0.085, -1.),
    );
    let hands = std::array::from_fn(|i| {
        let side = if i == 0 { -1. } else { 1. };
        let base = V(side * 0.29, 1.18, -0.06);
        let target = V(1.33 * x, 1.36 + 0.92 * y, head.p.2 - crate::map::HIT_DEPTH);
        let p = base.mix(target, 0.34);
        buttons[i].then(|| aim(p, target - p))
    });
    (head, hands)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turned_poses_match_turned_lanes() {
        let pose = aim(V(0.3, 1.5, -0.2), V(0.4, -0.3, -1.));
        for degrees in [-135, 30, 90] {
            let out = turned(pose, degrees as f32);
            let same = |a: V, b: V| assert!((a - b).len() < 1e-5, "{a:?} {b:?}");
            same(out.p, crate::map::lanes::turned(pose.p, degrees));
            for v in [V::FRONT, V(1., 0., 0.), V(0., 1., 0.)] {
                same(out.dir(v), crate::map::lanes::turned(pose.dir(v), degrees));
            }
        }
    }
    #[test]
    fn smoothing_and_seek() {
        let mut cam = Camera::default();
        let a = Pose::default();
        let b = aim(V(1., 2., 3.), V(1., 0., -1.));
        cam.sample(a, 0., 0.01, 4.);
        let next = cam.sample(b, 0.1, 0.1, 4.);
        assert!((next.p.0 - 0.4).abs() < 1e-5);
        assert!((next.dir(V::FRONT).0 - 0.309017).abs() < 0.0001);
        assert_eq!(cam.sample(b, 1., 0.1, 4.).p, b.p);
        assert_eq!(cam.sample(a, 1.1, 0.1, 0.).p, a.p);
    }
}
