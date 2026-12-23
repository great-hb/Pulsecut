//! Panel-space symbols. Keep the same stroke weight at every menu scale.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::app) enum Icon {
    Search,
    List,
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
}
type Point = (f32, f32);

impl Icon {
    pub(in crate::app) fn draw(self, d: &mut Draw, x: f32, y: f32, size: f32, c: C) {
        use Icon::*;
        let scale = size / 24.;
        let pt = |(a, b): Point| panel(x + (a - 12.) * scale, y + (b - 12.) * scale, 0.012);
        let line = |d: &mut Draw, a: Point, b: Point| {
            let v = (b.0 - a.0, b.1 - a.1);
            let len = v.0.hypot(v.1).max(0.001);
            let (dx, dy) = (v.0 / len, v.1 / len);
            let corner =
                |(p, q): Point, s: f32, t: f32| pt((p + dx * s - dy * t, q + dy * s + dx * t));
            d.quad(
                [
                    corner(a, -0.51, -1.05),
                    corner(a, -0.51, 1.05),
                    corner(b, 0.51, 1.05),
                    corner(b, 0.51, -1.05),
                ],
                c,
            );
        };
        let path = |d: &mut Draw, p: &[Point]| {
            for pair in p.windows(2) {
                line(d, pair[0], pair[1]);
            }
        };
        let arc = |d: &mut Draw, x: f32, y: f32, r: f32, from: f32, to: f32| {
            let p = |i| {
                let a: f32 = from + (to - from) * i as f32 / 24.;
                let (s, c) = a.to_radians().sin_cos();
                (x + r * c, y + r * s)
            };
            for i in 0..24 {
                line(d, p(i), p(i + 1));
            }
        };
        let bar = |d: &mut Draw, l, t, w: f32, h: f32| {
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
                let points: [Point; 10] = std::array::from_fn(|i| {
                    let (s, t) = (i as f32 * std::f32::consts::PI / 5.).sin_cos();
                    let r = if i % 2 == 0 { 11. } else { 5.55 };
                    (12. + s * r, 12.9 - t * r)
                });
                for i in 0..10 {
                    let (a, b) = (points[i], points[(i + 1) % 10]);
                    if on {
                        d.tri([pt(a), pt(b), pt((12., 12.))], c);
                    } else {
                        let shrink =
                            |(x, y): Point| pt((12. + (x - 12.) * 0.73, 12.9 + (y - 12.9) * 0.73));
                        d.quad([pt(a), pt(b), shrink(b), shrink(a)], c);
                    }
                }
            }
            Search => {
                arc(d, 10., 10., 7., 0., 360.);
                line(d, (15., 15.), (22., 22.));
            }
            Locate => {
                arc(d, 12., 12., 7., 0., 360.);
                bar(d, 10., 10., 4., 4.);
                for i in [1., 19.] {
                    bar(d, i, 11., 4., 2.);
                    bar(d, 11., i, 2., 4.);
                }
            }
            List => {
                for i in [5., 12., 19.] {
                    bar(d, 2., i - 1.5, 3., 3.);
                    bar(d, 8., i - 1., 14., 2.);
                }
            }
            Sort(desc) => {
                for i in 0..3 {
                    bar(d, 2., 4. + i as f32 * 6., (13 - i * 4) as f32, 2.);
                }
                let (y, t) = if desc { (20., 16.) } else { (4., 8.) };
                line(d, (18., 4.), (18., 20.));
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
            Play => d.tri([(6., 3.), (21., 12.), (6., 21.)].map(pt), c),
            Stop => bar(d, 5., 5., 14., 14.),
            Check => path(d, &[(3., 12.), (9., 18.), (21., 5.)]),
            Close => {
                line(d, (5., 5.), (19., 19.));
                line(d, (5., 19.), (19., 5.));
            }
            Practice => {
                arc(d, 12., 13.5, 8., 0., 360.);
                bar(d, 8., 1., 8., 2.);
                line(d, (12., 14.), (15., 9.));
                line(d, (18., 7.), (21., 4.));
            }
            Restart | Reset | Replay => {
                arc(d, 12., 12.5, 8.8, 216., -171.);
                path(d, &[(4.5, 2.), (4.5, 7.5), (10., 7.5)]);
                if matches!(self, Replay) {
                    d.tri([(10., 8.5), (16., 12.5), (10., 16.5)].map(pt), c);
                }
            }
            Monitor => {
                path(d, &[(2., 4.), (22., 4.), (22., 17.), (2., 17.), (2., 4.)]);
                bar(d, 11., 17., 2., 4.);
                bar(d, 6., 20., 12., 2.);
            }
            User => {
                arc(d, 12., 7., 4.4, 0., 360.);
                arc(d, 12., 22., 8.3, 182., 358.);
            }
            Sabers => {
                for flip in [false, true] {
                    let p = |x: f32, y| (if flip { 24. - x } else { x }, y);
                    line(d, p(2., 2.), p(15., 15.));
                    line(d, p(17., 17.), p(21., 21.));
                    line(d, p(15., 19.), p(19., 15.));
                }
            }
            Sliders => {
                for (i, cx) in [8., 16., 9.].into_iter().enumerate() {
                    let y = 5. + i as f32 * 7.;
                    bar(d, 2., y - 1., 20., 2.);
                    bar(d, cx - 2., y - 3., 4., 6.);
                }
            }
            Exit => {
                arc(d, 12., 13., 8.7, -57., 237.);
                bar(d, 10.8, 1., 2.4, 11.);
            }
            Music => {
                path(d, &[(8., 18.), (8., 6.), (20., 3.), (20., 15.)]);
                bar(d, 2., 16., 7., 5.);
                bar(d, 14., 13., 7., 5.);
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
                bar(d, 11., 16., 2., 5.);
                bar(d, 7., 20., 10., 2.);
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
            Filter => {
                for i in 0..3 {
                    bar(
                        d,
                        2. + i as f32 * 4.,
                        5. + i as f32 * 6.,
                        20. - i as f32 * 8.,
                        2.,
                    );
                }
            }
            Download => {
                path(d, &[(6., 10.), (12., 16.), (18., 10.)]);
                bar(d, 11., 2., 2., 13.);
                path(d, &[(3., 16.), (3., 21.), (21., 21.), (21., 16.)]);
            }
        }
    }
}
