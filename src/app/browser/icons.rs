//! Panel-space symbols. Keep the same stroke weight at every menu scale.
use super::*;
use std::sync::LazyLock;

#[derive(Clone, Copy)]
pub(in crate::app) enum Icon {
    Search,
    List,
    Folder,
    Shuffle,
    Locate,
    Sort(bool),
    Up,
    Down,
    Left,
    Right,
    Star(bool),
    Play,
    Stop,
    Restart,
    Practice,
    Check,
    Close,
    Monitor,
    User,
    Sabers,
    Sliders,
    Exit,
    Replay,
    Music,
    Edit,
    Trophy,
    Grid,
    Filter,
    Download,
    Reset,
    Minus,
    Plus,
    Floor,
    Controller,
}
type Point = (f32, f32);
/// Half the width of every stroke, on the grid of 24.
const PEN: f32 = 1.05;
/// Sine and cosine of the corners of a dot.
static CORNERS: LazyLock<[(f32, f32); 16]> =
    LazyLock::new(|| std::array::from_fn(|i| (i as f32 * std::f32::consts::TAU / 16.).sin_cos()));

impl Icon {
    pub(in crate::app) fn draw(self, d: &mut Draw, x: f32, y: f32, size: f32, c: C) {
        use Icon::*;
        let scale = size / 24.;
        let pt = |(a, b): Point| panel(x + (a - 12.) * scale, y + (b - 12.) * scale, 0.012);
        let corners = &*CORNERS;
        let dot = |d: &mut Draw, (a, b): Point, r: f32| {
            // Every second corner is enough for a small dot.
            let step = if r * scale > 2.5 { 1 } else { 2 };
            let p = |i: usize| pt((a + r * corners[i].1, b + r * corners[i].0));
            let (first, mut last) = (p(0), p(step));
            for i in (2 * step..16).step_by(step) {
                let next = p(i);
                d.tri([first, last, next], c);
                last = next;
            }
        };
        // Strokes with round joins and ends.
        let path = |d: &mut Draw, points: &[Point]| {
            for pair in points.windows(2) {
                let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
                let k = PEN / (bx - ax).hypot(by - ay).max(0.001);
                let (u, v) = ((ay - by) * k, (bx - ax) * k);
                let sides = [
                    (ax - u, ay - v),
                    (ax + u, ay + v),
                    (bx + u, by + v),
                    (bx - u, by - v),
                ];
                d.quad(sides.map(pt), c);
            }
            for &p in points {
                dot(d, p, PEN);
            }
        };
        let arc = |d: &mut Draw, x: f32, y: f32, r: f32, from: f32, to: f32| {
            let sweep = (to - from).to_radians();
            let pieces = (sweep.abs() * (1.25 * r * scale).sqrt()).ceil().max(4.) as usize;
            // Inner edge, center and outer edge of the stroke.
            let at = |i: usize| {
                let turn = from.to_radians() + sweep * i as f32 / pieces as f32;
                let (cos, sin) = (turn.cos(), turn.sin());
                [r - PEN, r, r + PEN].map(|r| (x + r * cos, y + r * sin))
            };
            let start = at(0);
            let mut last = start;
            for i in 1..=pieces {
                let next = at(i);
                d.quad([last[0], last[2], next[2], next[0]].map(pt), c);
                last = next;
            }
            if (to - from).abs() < 360. {
                dot(d, start[1], PEN);
                dot(d, last[1], PEN);
            }
        };
        // A filled triangle with the same round corners.
        let wedge = |d: &mut Draw, [p, q, r]: [Point; 3]| {
            d.tri([p, q, r].map(pt), c);
            path(d, &[p, q, r, p]);
        };
        let bar = |d: &mut Draw, l: f32, t: f32, w: f32, h: f32| {
            round(
                d,
                x + (l - 12.) * scale,
                y + (t - 12.) * scale,
                w * scale,
                h * scale,
                1.4 * scale,
                0.012,
                c,
            )
        };
        match self {
            Star(on) => {
                // The last point closes the outline.
                let points: [Point; 11] = std::array::from_fn(|i| {
                    let (s, t) = (i as f32 * std::f32::consts::PI / 5.).sin_cos();
                    let r = if i % 2 == 0 { 9.9 } else { 4.6 };
                    (12. + s * r, 12.9 - t * r)
                });
                if on {
                    for pair in points.windows(2) {
                        d.tri([pair[0], pair[1], (12., 12.9)].map(pt), c);
                    }
                }
                path(d, &points);
            }
            Search => {
                arc(d, 10., 10., 7., 0., 360.);
                path(d, &[(15., 15.), (21., 21.)]);
            }
            Locate => {
                arc(d, 12., 12., 7., 0., 360.);
                dot(d, (12., 12.), 2.2);
                for (a, b) in [(2., 4.), (20., 22.)] {
                    path(d, &[(a, 12.), (b, 12.)]);
                    path(d, &[(12., a), (12., b)]);
                }
            }
            List => {
                for y in [5., 12., 19.] {
                    dot(d, (3.5, y), 1.6);
                    path(d, &[(9., y), (21., y)]);
                }
            }
            Folder => {
                path(
                    d,
                    &[
                        (2., 6.),
                        (3.5, 4.5),
                        (9., 4.5),
                        (12., 7.5),
                        (20.5, 7.5),
                        (22., 9.),
                        (22., 18.5),
                        (20.5, 20.),
                        (3.5, 20.),
                        (2., 18.5),
                        (2., 6.),
                    ],
                );
                path(d, &[(2., 10.5), (22., 10.5)]);
            }
            Sort(desc) => {
                for i in 0..3 {
                    let y = 5. + i as f32 * 6.;
                    path(d, &[(3., y), (14. - i as f32 * 4., y)]);
                }
                let (y, t) = if desc { (20., 16.) } else { (4., 8.) };
                path(d, &[(18., 4.), (18., 20.)]);
                path(d, &[(14., t), (18., y), (22., t)]);
            }
            Shuffle => {
                path(d, &[(2., 6.), (6., 6.), (9., 9.)]);
                path(d, &[(15., 15.), (18., 18.), (22., 18.)]);
                path(d, &[(2., 18.), (6., 18.), (17., 6.), (22., 6.)]);
                for y in [6., 18.] {
                    path(d, &[(19., y - 3.), (22., y), (19., y + 3.)]);
                }
            }
            Up | Down | Left | Right => {
                let rotate = |(x, y)| match self {
                    Up => (y, 24. - x),
                    Down => (y, x),
                    Left => (24. - x, y),
                    _ => (x, y),
                };
                path(d, &[(9., 5.), (16., 12.), (9., 19.)].map(rotate));
            }
            Minus => path(d, &[(5., 12.), (19., 12.)]),
            Plus => {
                path(d, &[(5., 12.), (19., 12.)]);
                path(d, &[(12., 5.), (12., 19.)]);
            }
            Play => wedge(d, [(7., 4.4), (19.6, 12.), (7., 19.6)]),
            Stop => bar(d, 5., 5., 14., 14.),
            Check => path(d, &[(3., 12.), (9., 18.), (21., 5.)]),
            Close => {
                path(d, &[(5., 5.), (19., 19.)]);
                path(d, &[(5., 19.), (19., 5.)]);
            }
            Practice => {
                arc(d, 12., 13.5, 8., 0., 360.);
                path(d, &[(9., 2.), (15., 2.)]);
                path(d, &[(12., 13.5), (14.8, 9.3)]);
                path(d, &[(18.8, 6.2), (20.4, 4.6)]);
            }
            Restart | Reset | Replay => {
                arc(d, 12., 12.5, 8.8, -146., 176.);
                path(d, &[(4.5, 2.), (4.5, 7.5), (10., 7.5)]);
                if matches!(self, Replay) {
                    wedge(d, [(10.6, 9.6), (15., 12.5), (10.6, 15.4)]);
                }
            }
            Monitor => {
                path(d, &[(2., 4.), (22., 4.), (22., 17.), (2., 17.), (2., 4.)]);
                path(d, &[(12., 17.), (12., 21.)]);
                path(d, &[(7., 21.), (17., 21.)]);
            }
            User => {
                arc(d, 12., 7., 4.4, 0., 360.);
                arc(d, 12., 22., 8.3, 182., 358.);
            }
            Sabers => {
                for flip in [false, true] {
                    let p = |x: f32, y| (if flip { 24. - x } else { x }, y);
                    path(d, &[p(2., 2.), p(15., 15.)]);
                    path(d, &[p(17., 17.), p(21., 21.)]);
                    path(d, &[p(15., 19.), p(19., 15.)]);
                }
            }
            Sliders => {
                for (i, x) in [8., 16., 9.].into_iter().enumerate() {
                    let y = 5. + i as f32 * 7.;
                    path(d, &[(3., y), (21., y)]);
                    dot(d, (x, y), 2.7);
                }
            }
            Exit => {
                arc(d, 12., 13., 8.7, -57., 237.);
                path(d, &[(12., 2.), (12., 11.5)]);
            }
            Music => {
                path(d, &[(8., 18.), (8., 6.), (20., 3.), (20., 15.)]);
                dot(d, (5.95, 18.), 3.1);
                dot(d, (17.95, 15.), 3.1);
            }
            Edit => path(
                d,
                &[
                    (3., 21.),
                    (4., 16.),
                    (17., 3.),
                    (21., 7.),
                    (8., 20.),
                    (3., 21.),
                ],
            ),
            Trophy => {
                arc(d, 12., 10., 6., 0., 180.);
                path(d, &[(6., 10.), (6., 3.), (18., 3.), (18., 10.)]);
                path(d, &[(12., 16.), (12., 21.)]);
                path(d, &[(8., 21.), (16., 21.)]);
                path(d, &[(6., 5.), (2., 5.), (3., 10.), (6., 11.)]);
                path(d, &[(18., 5.), (22., 5.), (21., 10.), (18., 11.)]);
            }
            Grid => {
                for x in [3., 13.] {
                    for y in [3., 13.] {
                        bar(d, x, y, 8., 8.);
                    }
                }
            }
            // An arrow down to the ground.
            Floor => {
                path(d, &[(2., 17.), (22., 17.)]);
                path(d, &[(12., 3.), (12., 13.)]);
                path(d, &[(8., 9.), (12., 13.), (16., 9.)]);
                for x in [6., 12., 18.] {
                    path(d, &[(x + 1.5, 17.), (x - 1.5, 21.5)]);
                }
            }
            // A controller with its end above the ground.
            Controller => {
                arc(d, 12., 6.5, 4.5, 180., 360.);
                arc(d, 12., 13., 4.5, 0., 180.);
                for x in [7.5, 16.5] {
                    path(d, &[(x, 6.5), (x, 13.)]);
                }
                dot(d, (12., 7.), 1.7);
                path(d, &[(3., 22.), (21., 22.)]);
            }
            Filter => {
                for (y, half) in [(6., 9.), (12., 5.), (18., 1.)] {
                    path(d, &[(12. - half, y), (12. + half, y)]);
                }
            }
            Download => {
                path(d, &[(6., 10.), (12., 16.), (18., 10.)]);
                path(d, &[(12., 3.), (12., 16.)]);
                path(d, &[(3., 16.), (3., 21.), (21., 21.), (21., 16.)]);
            }
        }
    }
}
