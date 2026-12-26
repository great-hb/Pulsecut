//! The saber standing still in the menu, with the trail of an even swing.
use super::{panel, trails::Still, MenuSurface, UNIT};
use crate::{
    draw::{Draw, C, HANDS},
    math::{bounds, corners, Pose, V},
    saber_settings::Settings,
};
use std::f32::consts::TAU;

#[derive(Clone, Copy)]
pub struct Hologram {
    pub saber: Pose,
    pub size: f32,
    ring: Pose,
}

impl Hologram {
    /// How far the saber leans to the right, the way it swings.
    const LEAN: f32 = 0.6;
    /// Distance in front of the menu. The menu curves towards the player, so
    /// next to the saber it comes closer.
    const DEPTH: f32 = 0.16;

    /// Fill an area of the canvas with the right saber and its trail. The ring
    /// goes below it.
    pub fn new(d: &Draw, model: &Settings, [x, y, w, h]: [f32; 4]) -> Self {
        let (sin, cos) = (Self::LEAN * 0.5).sin_cos();
        let (a, b) = ((cos - sin) * 0.5, (cos + sin) * 0.5);
        let upright = Pose {
            p: V::ZERO,
            q: [a, -b, a, b],
        };
        // Up to the usual length, the trail does not move the saber.
        let trails = [Still::new(&Settings::default()), Still::new(model)];
        let points = trails.iter().flat_map(Still::points);
        let points = points.chain(corners(d.saber_box()));
        let [low, high] = bounds(points.map(|p| upright.point(p)));
        let size = (w * UNIT / (high.0 - low.0)).min(h * UNIT / (high.1 - low.1));
        let size = size.clamp(0.2, 1.3);
        let middle = (low + high) * (0.5 * size);
        let center = panel(x + w * 0.5, y + h * 0.5, Self::DEPTH);
        Self {
            saber: Pose {
                p: center - V(middle.0, middle.1, 0.),
                ..upright
            },
            size,
            ring: Pose {
                p: panel(x + w * 0.5, y + h + 50., Self::DEPTH),
                ..Pose::default()
            },
        }
    }

    /// Move it from the flat canvas into the room.
    pub fn place(&mut self, menu: MenuSurface) {
        self.saber = menu.place(self.saber);
        self.ring = menu.place(self.ring);
    }

    pub fn draw(self, d: &mut Draw, model: &Settings, trail: bool) {
        self.light(d);
        if trail {
            Still::new(model).draw(d, 1, self.saber, self.size, &model.trail);
        }
        d.default_saber(1, self.saber, self.size);
    }

    /// A ring of light with a faint beam above it.
    fn light(self, d: &mut Draw) {
        let color = d.scheme.unwrap_or(HANDS)[1];
        let glow = |k: f32| -> C { [color[0] * k, color[1] * k, color[2] * k, k] };
        // Radius and brightness from the inside to the outside.
        const RING: [(f32, f32); 4] = [(0.24, 0.), (0.295, 0.35), (0.305, 0.9), (0.35, 0.)];
        const SIDES: usize = 48;
        let at = |i: usize, r: f32| {
            let (sin, cos) = (i as f32 * TAU / SIDES as f32).sin_cos();
            // The flat desktop page has no perspective, so tilt it a little.
            self.ring.point(V(cos, -0.17 * sin, 0.4 * sin) * r)
        };
        for i in 0..SIDES {
            for pair in RING.windows(2) {
                let [(r, a), (s, b)] = [pair[0], pair[1]];
                d.glow_quad(
                    [at(i, r), at(i + 1, r), at(i + 1, s), at(i, s)],
                    [glow(a), glow(a), glow(b), glow(b)],
                    true,
                );
            }
        }
        for i in 0..8 {
            let [u, v] = [i, i + 1].map(|i| i as f32 / 4. - 1.);
            let low = |u: f32| self.ring.point(V(0.3 * u, 0., -0.1));
            let high = |u: f32| self.ring.point(V(0.5 * u, 0.9, -0.1));
            let faint = |u: f32| glow(0.14 * (1. - u * u));
            d.glow_quad(
                [low(u), low(v), high(v), high(u)],
                [faint(u), faint(v), glow(0.), glow(0.)],
                true,
            );
        }
    }
}

#[test]
fn hologram_fills_its_area_and_leans_to_the_right() {
    let window = crate::draw::Window::new(true).unwrap();
    let mut d = Draw::new().unwrap();
    let area = [100., 121., 440., 449.];
    let [x, y, w, h] = area;
    let mut model = Settings::default();
    let usual = Hologram::new(&d, &model, area);
    // The blade leans to the right and its left side shows the trail.
    let blade = usual.saber.dir(V::FRONT);
    let lean = Hologram::LEAN;
    assert!(
        (blade - V(lean.sin(), lean.cos(), 0.)).len() < 1e-5,
        "{blade:?}"
    );
    for length in [1., 10., 30., 60., 100.] {
        model.trail.length = length;
        let hologram = Hologram::new(&d, &model, area);
        let still = Still::new(&model);
        let place = |p: V| hologram.saber.point(p * hologram.size);
        let points = still.points().chain(corners(d.saber_box())).map(place);
        let [low, high] = bounds(points);
        let [a, b] = [panel(x, y + h, 0.), panel(x + w, y, 0.)];
        assert!(low.0 > a.0 - 1e-4 && high.0 < b.0 + 1e-4, "{length}");
        assert!(low.1 > a.1 - 1e-4 && high.1 < b.1 + 1e-4, "{length}");
        // Editing a short trail does not move the saber.
        let moved = (hologram.saber.p - usual.saber.p).len();
        assert_eq!(moved < 1e-5, length <= 30., "{length} {moved}");
        assert!(hologram.size > 0.6 && hologram.size <= usual.size);
    }
    // In the room it stands in front of the menu and still faces the player.
    for scale in [100, 130] {
        let menu = MenuSurface::new(1.275, scale, true);
        let mut hologram = Hologram::new(&d, &model, [-615., 121., 440., 449.]);
        hologram.place(menu);
        for (x, y) in [(-615., 121.), (-175., 121.), (-395., 340.), (-615., 570.)] {
            let eye = V(0., 1.6, 0.);
            let wall = menu.curved(panel(x, y, 0.));
            let normal = hologram.saber.dir(V(1., 0., 0.));
            let ray = wall - eye;
            let reach = (hologram.saber.p - eye).dot(normal) / ray.dot(normal);
            assert!((0.8..1.).contains(&reach), "{scale} {x} {y} {reach}");
        }
    }
    d.default_saber(1, usual.saber, usual.size);
    usual.draw(&mut d, &model, true);
    assert!(d.vertex_counts()[3] > 1000);
    drop(window);
}
