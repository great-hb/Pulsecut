//! Positions, Teko sizes and first combo break from ChroViewer gameplay-hud.ts.
use crate::{
    draw::{Draw, C},
    game::Game,
    math::V,
};

const INK: C = [1.; 4];
const FAINT: C = [1., 1., 1., 0.25];

pub(super) fn render(
    d: &mut Draw,
    chart: &crate::map::Chart,
    game: &Game,
    time: f32,
    duration: f32,
    replay: bool,
) {
    d.hud.poll();
    display(d, chart, game, time, duration, replay, false);
}

pub(crate) fn display(
    d: &mut Draw,
    chart: &crate::map::Chart,
    game: &Game,
    time: f32,
    duration: f32,
    replay: bool,
    editing: bool,
) {
    let s = &game.score;
    let accuracy = if game.hud_possible == 0 {
        1.
    } else {
        (s.raw as f32 / game.hud_possible as f32).min(1.)
    };
    let fc = if game.fc_cut[1] == 0 {
        accuracy
    } else {
        game.fc_cut[0] as f32 / game.fc_cut[1] as f32
    };
    let progress = (time / duration.max(0.01)).clamp(0., 1.);
    let anim = combo_animation(game.combo_break.map(|t| time - t).filter(|&t| t >= 0.));
    let decimals = d.hud.decimals;
    let percent = |a: f32| format!("{:.*}%", decimals, 100. * a);
    d.score_text(|d, ascent, middle| {
        for (i, it) in d.hud.layout.into_iter().enumerate() {
            if !it.on {
                continue;
            }
            let center = V(it.x, it.y, -it.depth);
            let k = it.scale;
            let color = match it.color {
                1..=5 => tint(it.color),
                _ if i == 3 => match rank_label(accuracy) {
                    "SS" => [0., 1., 1., 1.],
                    "S" => INK,
                    "A" => [0., 1., 0., 1.],
                    "B" => [1., 1., 0., 1.],
                    "C" => [1., 0.5, 0., 1.],
                    _ => [1., 0., 0., 1.],
                },
                _ => INK,
            };
            let angle = it.angle.to_radians();
            let (sn, cs) = angle.sin_cos();
            let at = |x: f32, y: f32| center + V(cs * x - sn * y, sn * x + cs * y, 0.) * k;
            let write = |d: &mut Draw, y: f32, h: f32, value: &str| {
                let h = h * k;
                let width = d.measure(value, h);
                let pos = at(0., y);
                // The rank letter would be magnified and blurry in a headset
                // with the normal glyphs.
                d.large_text(h > 0.05 * it.depth.abs(), |d| {
                    d.text_transform(pos, [1.; 2], angle, 0., |d| {
                        d.text(
                            pos + V(-width / 2., h * (ascent - middle), 0.),
                            h,
                            color,
                            value,
                            width + 0.01,
                        );
                    });
                });
            };
            let pair = |d: &mut Draw, name: &str, value: String| {
                write(d, 0.16, 0.23, name);
                write(d, -0.13, 0.38, &value)
            };
            let rating = |j: usize| {
                d.hud.ratings[j]
                    .as_ref()
                    .map_or("", |r| &r.title)
                    .to_string()
            };
            match i {
                0 => {
                    if anim.alpha > 0. {
                        for sign in [-1., 1.] {
                            let x = sign * anim.slide;
                            d.bar(
                                at(x - anim.width / 2., sign * 0.385),
                                at(x + anim.width / 2., sign * 0.385),
                                0.035 * k,
                                [color[0], color[1], color[2], anim.alpha],
                            );
                        }
                    }
                    d.text_transform(
                        center + V(0., 0., -anim.depth),
                        anim.scale,
                        anim.angle,
                        0.,
                        |d| pair(d, "COMBO", s.combo.to_string()),
                    );
                }
                1 => write(
                    d,
                    0.,
                    0.33,
                    &grouped(if replay { s.raw } else { s.adjusted(game.m) }),
                ),
                2 => write(d, 0., 0.28, &percent(accuracy)),
                3 => write(d, 0., 0.55, rank_label(accuracy)),
                4 => pair(d, "MISSES", (s.missed + s.bad).to_string()),
                5 => pair(d, "FC ACC", percent(fc)),
                6 if d.hud.circular => {
                    let clock = |turn: f32, r: f32| {
                        let (x, y) = (std::f32::consts::TAU * turn).sin_cos();
                        at(x * r, y * r)
                    };
                    let arc = |d: &mut Draw, from: f32, to: f32, c: C| {
                        for j in 0..72 {
                            let a = (j as f32 / 72.).max(from);
                            let b = ((j + 1) as f32 / 72.).min(to);
                            if b > a {
                                d.quad(
                                    [
                                        clock(a, 0.276),
                                        clock(b, 0.276),
                                        clock(b, 0.309),
                                        clock(a, 0.309),
                                    ],
                                    c,
                                );
                            }
                        }
                    };
                    arc(d, 0., progress, color);
                    arc(d, progress, 1., FAINT);
                    write(
                        d,
                        0.,
                        0.2,
                        &format_time(if d.hud.remaining {
                            duration - time
                        } else {
                            time
                        }),
                    );
                }
                6 => {
                    d.bar(at(-0.95, 0.15), at(0.95, 0.15), 0.024 * k, FAINT);
                    if progress > 0. {
                        d.bar(
                            at(-0.95, 0.15),
                            at(-0.95 + 1.9 * progress, 0.15),
                            0.026 * k,
                            color,
                        );
                    }
                    write(
                        d,
                        -0.065,
                        0.25,
                        &format!(
                            "{} of {}",
                            format_time(if d.hud.remaining {
                                duration - time
                            } else {
                                time
                            }),
                            format_time(duration)
                        ),
                    );
                }
                7 => {
                    let title = if editing {
                        "Midnight Drive     Expert+".into()
                    } else {
                        d.hud.title.clone()
                    };
                    let stars = if editing {
                        "BL  8.64    SS  7.52".into()
                    } else {
                        format!("{}   {}", rating(0), rating(1))
                    };
                    write(d, 0.12, 0.25, &title);
                    write(d, -0.13, 0.22, &stars);
                }
                8 => {
                    let category = if editing {
                        "True Acc".into()
                    } else {
                        rating(2)
                    };
                    write(d, 0., 0.24, &category);
                }
                9 => {
                    let life = if editing { 0 } else { game.m.life };
                    let empty = game
                        .energy_empty
                        .filter(|_| !editing)
                        .map(|t| ((time - t) / game.rate).max(0.));
                    energy(d, at, color, s.energy, life, empty);
                }
                10 => graph(d, &chart.graph, time, it, color, !editing),
                11 => write(d, 0., 0.48, &format!("x{}", s.mult)),
                12 => pair(
                    d,
                    "PERSONAL BEST",
                    (if editing { Some(97.48) } else { d.hud.pb })
                        .map_or("–".into(), |x| format!("{x:.2}%")),
                ),
                13 => pair(
                    d,
                    "NOTES LEFT",
                    chart
                        .notes
                        .iter()
                        .zip(&game.done)
                        .filter(|(n, done)| !**done && !n.fake && n.kind != crate::map::Kind::Bomb)
                        .count()
                        .to_string(),
                ),
                14..=16 => {
                    if let Some(value) = if editing {
                        Some([452.1, 397.2, 314.6][i - 14])
                    } else {
                        d.hud.points(i - 14, accuracy, s.depleted)
                    } {
                        pair(
                            d,
                            ["BL PP", "SS PP", "AP"][i - 14],
                            format!("{:.*}", decimals, value),
                        )
                    }
                }
                17 => pair(
                    d,
                    "MISTAKES",
                    (s.bad + s.missed + s.walls + s.hazards).to_string(),
                ),
                18 => pair(
                    d,
                    "NPS",
                    format!(
                        "{:.1}",
                        chart.density.get(time as usize).copied().unwrap_or(0) as f32 * game.rate
                    ),
                ),
                20 => clock(d, it, ascent - middle),
                19 => pair(d, "BEST COMBO", s.best.to_string()),
                _ => {}
            }
        }
    });
}

pub(crate) fn grouped(n: u64) -> String {
    let mut out = n.to_string();
    for i in (1..out.len()).rev().skip(2).step_by(3) {
        out.insert(i, ',');
    }
    out
}

struct Combo {
    alpha: f32,
    slide: f32,
    width: f32,
    angle: f32,
    scale: [f32; 2],
    depth: f32,
}

fn combo_animation(elapsed: Option<f32>) -> Combo {
    let mut state = Combo {
        alpha: 1.,
        slide: 0.,
        width: 1.,
        angle: 0.,
        scale: [1.; 2],
        depth: 0.,
    };
    let Some(t) = elapsed else { return state };
    if t >= 1.05 {
        state.alpha = 0.;
        return state;
    }
    // Cubic Hermite keys (seconds, value, slope) from combo-break-animation.ts.
    let curve = |keys: &[(f32, f32, f32)]| {
        for pair in keys.windows(2) {
            let (start, a, da) = pair[0];
            let (end, b, db) = pair[1];
            if t <= end {
                let dt = end - start;
                let u = ((t - start) / dt).clamp(0., 1.);
                return a
                    + (b - a) * u * u * (3. - 2. * u)
                    + dt * u * (1. - u) * ((1. - u) * da - u * db);
            }
        }
        keys.last().unwrap().1
    };
    let end = 2. / 3.;
    state.alpha = curve(&[(7. / 12., 1., 0.), (end, 0., 0.)]);
    state.slide = curve(&[(0., 0., 0.), (end, 20., 30.)]);
    state.width = curve(&[(0., 0.8, 0.), (end, 10., 13.8)]) / 0.8;
    let scale = |v, m| {
        curve(&[
            (0., 1., 0.),
            (0.1, 2., 0.),
            (13. / 30., 2., 0.),
            (end, v, m),
            (1.05, 1., 0.),
        ])
    };
    state.scale = [scale(1.3173884, -2.2885125), scale(1.3392339, -1.7910095)];
    state.angle = curve(&[
        (0.1, 0., 0.),
        (11. / 60., 8., 0.),
        (0.25, -8., 0.),
        (19. / 60., 8., 0.),
        (13. / 30., 0., 0.),
    ])
    .to_radians();
    state.depth = curve(&[
        (0., 0., 0.),
        (0.1, -2., 0.),
        (13. / 30., -2., 0.),
        (0.65, -0.5336836, 4.4348807),
        (1.05, 0., 0.),
    ]);
    state
}

/// Sample a Unity clip curve stored as (start, [cubic, square, linear, value]).
fn clip(keys: &[(f32, [f32; 4])], t: f32) -> f32 {
    let (start, [a, b, c, value]) = keys[keys.partition_point(|k| k.0 <= t).max(1) - 1];
    let s = t - start;
    ((a * s + b) * s + c) * s + value
}

// GameEnergyUIPanel shows the bar in No Fail too. The game always passes
// noFail = false to GameEnergyCounter and only skips the level failure.
// `empty` is seconds since energy hit zero, when EnergyPanelReached0 plays.
fn energy(
    d: &mut Draw,
    at: impl Fn(f32, f32) -> V,
    color: C,
    amount: f32,
    life: usize,
    empty: Option<f32>,
) {
    // BasicGameHUD canvas units are 2 cm. Keep the track fixed as the fill shrinks.
    let strip = |d: &mut Draw, l: f32, r: f32, h: f32, radius: f32, z: f32, c: C| {
        let rad = radius.min((r - l) * 0.5);
        let p = |x, y| at(x, y) + V(0., 0., z);
        let mut edge = [p(l + rad, h), p(r - rad, h)];
        for (dx, y) in [
            (0.707 * rad, h - 0.293 * rad),
            (rad, h - rad),
            (rad, rad - h),
            (0.707 * rad, 0.293 * rad - h),
            (0., -h),
        ] {
            let next = [p(l + rad - dx, y), p(r - rad + dx, y)];
            d.quad([edge[0], edge[1], next[1], next[0]], c);
            edge = next;
        }
    };
    // Track half width, half height and opacity, then the icons' outward
    // offsets and opacity. Curves come from the clip in Beat Saber 1.40.8.
    let (mut track, mut slide, mut icon) = ([0.97, 0.045, 192. / 255.], [0.; 2], 64. / 255.);
    if let Some(t) = empty {
        track = [
            (187. + clip(&[(0., [-433.42, -358.79, 4236.1, -90.])], t)) * 0.01,
            clip(&[(0., [-2608.7, 178.56, 90.984, 4.5])], t.min(0.15)) * 0.01,
            clip(
                &[(0., [32.336, 5.7909, -6.1967, 0.74902]), (0.2, [0.; 4])],
                t,
            ),
        ];
        slide = [
            (clip(&[(0., [9359.5, 3636.6, -1722.7, -55.])], t.min(0.15)) - 34.5) * 0.02,
            (clip(&[(0., [-13001., -2588.5, 1654.1, 54.])], t.min(0.15)) + 36.5) * 0.02,
        ];
        icon = clip(&[(0., [443.86, -99.869, 0., 0.74902]), (0.15, [0.; 4])], t);
    }
    if track[2] > 0. {
        let [half, h, alpha] = track;
        strip(d, -half, half, h, 0.026, 0., [0., 0., 0., alpha]);
    }
    if empty.is_some() {
        // The fill is hidden for good at zero.
    } else if life >= 2 {
        let n = if life == 3 { 4 } else { 1 };
        let step = 1.908 / n as f32;
        for i in 0..(amount * n as f32).round() as usize {
            let left = -0.954 + i as f32 * step + 0.02;
            strip(d, left, left + step - 0.04, 0.03, 0.015, 0.002, color);
        }
    } else if amount > 0.00001 {
        strip(
            d,
            -0.954,
            -0.954 + 1.908 * amount,
            0.03,
            0.015,
            0.002,
            color,
        );
    }
    // Tile the X without overlapping its translucent arms.
    let cross = |d: &mut Draw, cx: f32, cy: f32, k: f32, c: C| {
        let x = |a: f32, b: f32| at(cx + (a - b) * k, cy + (a + b) * k);
        for (l, r, b, t) in [
            (-0.043, 0.043, -0.014, 0.014),
            (-0.014, 0.014, 0.014, 0.043),
            (-0.014, 0.014, -0.043, -0.014),
        ] {
            d.quad([x(l, b), x(r, b), x(r, t), x(l, t)], c);
        }
    };
    if let Some(t) = empty.filter(|&t| t >= 1. / 15.) {
        // FailIcon is 12 canvas units wide, the bar's X is 8. It stays visible.
        cross(d, 0., -0.01, 1.5, [1., 1., 1., 64. / 255.]);
        if t < 0.55 {
            fail_laser(d, &at, t);
        }
    }
    if icon <= 0. {
        return;
    }
    let c = [1., 1., 1., icon];
    cross(d, -1.18 + slide[0], 0., 1., c);
    let bolt = |a: f32, b: f32| at(1.14 + slide[1] + a, b);
    d.quad(
        [
            bolt(-0.057, -0.011),
            bolt(0.026, 0.08),
            bolt(0.008, 0.011),
            bolt(-0.008, -0.011),
        ],
        c,
    );
    d.quad(
        [
            bolt(-0.008, -0.011),
            bolt(0.008, 0.011),
            bolt(0.057, 0.011),
            bolt(-0.026, -0.08),
        ],
        c,
    );
}

/// Red horizontal beam 0.8 m in front of the panel as energy runs out.
fn fail_laser(d: &mut Draw, at: &impl Fn(f32, f32) -> V, t: f32) {
    let half = clip(&[(1. / 15., [-26.595, 66.381, -54.693, 15.])], t) * 0.01;
    let reach = (9677.3 * t + 0.1) * 0.01;
    let alpha = clip(
        &[
            (0., [0., 0., 0., 1.]),
            (0.15, [-12.786, 16.479, -7.0457, 1.]),
        ],
        t,
    );
    let p = |x, y| at(x, y) + V(0., 0., 0.8);
    let core = [alpha, 0.1254902 * alpha, 0.1254902 * alpha, 1.];
    let edge = [0., 0., 0., 1.];
    for h in [half, -half] {
        d.glow_quad(
            [p(-reach, 0.), p(reach, 0.), p(reach, h), p(-reach, h)],
            [core, core, edge, edge],
            true,
        );
    }
}

fn rank_label(accuracy: f32) -> &'static str {
    match accuracy {
        a if a >= 0.9 => "SS",
        a if a >= 0.8 => "S",
        a if a >= 0.65 => "A",
        a if a >= 0.5 => "B",
        a if a >= 0.35 => "C",
        a if a >= 0.2 => "D",
        _ => "E",
    }
}

fn tint(i: usize) -> C {
    [
        INK,
        INK,
        [0.18, 0.94, 1., 1.],
        [0.32, 1., 0.54, 1.],
        [1., 0.72, 0.17, 1.],
        [1., 0.31, 0.43, 1.],
    ][i]
}

pub(crate) fn local_time() -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetTimeFormatEx(
            locale: *const u16,
            flags: u32,
            time: *const u16,
            format: *const u16,
            out: *mut u16,
            len: i32,
        ) -> i32;
    }
    use std::{cell::RefCell, ptr::null, time::Instant};
    thread_local! {static CACHE: RefCell<Option<(Instant,String)>>=const {RefCell::new(None)};}
    CACHE.with_borrow_mut(|slot| {
        if let Some((then, text)) = slot {
            if then.elapsed().as_secs() == 0 {
                return text.clone();
            }
        }
        let mut buf = [0u16; 80];
        // LOCALE_NAME_USER_DEFAULT, TIME_NOSECONDS
        let n = unsafe { GetTimeFormatEx(null(), 2, null(), null(), buf.as_mut_ptr(), 80) };
        let text =
            String::from_utf16_lossy(&buf[..(n - 1).max(0) as usize]).replace([' ', ' '], " ");
        *slot = Some((Instant::now(), text.clone()));
        text
    })
}
fn clock(d: &mut Draw, it: crate::counters::Item, baseline: f32) {
    let p = V(it.x, it.y, -it.depth);
    let h = 0.16 * it.scale;
    d.text_transform(p, [1.; 2], it.angle.to_radians(), 0., |d| {
        super::centered(
            d,
            p + V(0., h * baseline, 0.),
            h,
            tint(it.color),
            &local_time(),
        )
    });
}
/// Menus raise the clock above the given height, where their panels end.
/// Songs keep the position from the HUD editor.
pub(crate) fn menu_clock(d: &mut Draw, top: f32) {
    let mut it = d.hud.layout[20];
    if !it.on {
        return;
    }
    it.y = it.y.max(top + 0.05 + 0.08 * it.scale);
    d.score_text(|d, a, m| clock(d, it, a - m));
}

pub(crate) fn skip_prompt(d: &mut Draw) {
    d.score_text(|d, a, m| {
        super::centered(
            d,
            V(-2.5, 2.45 + 0.375 * (a - m), -7.),
            0.375,
            INK,
            "Press Trigger To Skip",
        )
    });
}

fn graph(
    d: &mut Draw,
    g: &crate::map::DensityGraph,
    time: f32,
    it: crate::counters::Item,
    color: C,
    gameplay: bool,
) {
    let n = g.points.len();
    if n < 3 {
        return;
    }
    let center = V(it.x, it.y, -it.depth);
    let k = it.scale;
    let (s, c) = it.angle.to_radians().sin_cos();
    let (pitch, up) = 35f32.to_radians().sin_cos();
    let right = V(c, s, 0.) * k;
    let vertical = V(-s * up, c * up, -pitch) * k;
    let normal = V(-s * pitch, c * pitch, up) * k;
    // 970 x 500 prefab container, scaled by 0.1 on a 0.02 m BSML screen.
    let pos = |i: usize| {
        center
            + right * (1.94 * ((i + 1) as f32 / (n + 1) as f32 - 0.5))
            + vertical * (g.points[i].1 - 0.5)
    };
    let key = [
        it.x.to_bits(),
        it.y.to_bits(),
        it.depth.to_bits(),
        k.to_bits(),
        it.angle.to_bits(),
        it.color as u32,
        d.hud.background as u32,
        n as u32,
        g.key,
        gameplay as u32,
    ];
    d.cached_solids(crate::draw::DENSITY_CACHE, &key, |d| {
        if d.hud.background {
            let corner = |x: f32, y: f32| center + right * x + vertical * y - normal * 0.003;
            d.quad(
                [
                    corner(-1.05, -0.65),
                    corner(1.05, -0.65),
                    corner(1.05, 0.65),
                    corner(-1.05, 0.65),
                ],
                [0., 0., 1., 0.05],
            );
        }
        for i in 1..n {
            let (a, b) = (pos(i - 1), pos(i));
            // Retain a legible stroke in the zoomed-out editor.
            let edge = normal.cross(b - a).unit() * (if gameplay { 0.002 } else { 0.005 } * k);
            d.quad(
                [a - edge, b - edge, b + edge, a + edge],
                [color[0], color[1], color[2], 0.5],
            );
        }
    });
    let i = g.points.partition_point(|p| p.0 < time).min(n - 1);
    let start = if i == 0 { 0. } else { g.points[i - 1].0 };
    let end = g.points[i].0;
    let f = ((time - start) / (end - start).max(0.0001)).clamp(0., 1.);
    let dot = pos(i).mix(pos((i + 1).min(n - 1)), f) + normal * 0.001;
    let rim = |j: usize| {
        let (y, x) = (std::f32::consts::TAU * j as f32 / 24.).sin_cos();
        dot + (right * x + vertical * y) * 0.011
    };
    for j in 0..24 {
        d.tri([dot, rim(j), rim(j + 1)], [0., 1., 0., 1.]);
    }
    if gameplay && d.hud.warning && i + 1 == g.peak {
        let countdown = format!("{:.1}", end - time);
        let alpha = (5. * f).min(1.);
        let h = 0.16;
        let parts = [
            "You're about to reach the peak difficulty in ",
            &countdown,
            " seconds!",
        ];
        let widths = parts.map(|p| d.measure(p, h));
        let mut x = -0.5 * widths.iter().sum::<f32>();
        for (j, part) in parts.iter().enumerate() {
            let col = if j == 1 {
                [1., 0.647, 0., alpha]
            } else {
                [1., 1., 1., alpha]
            };
            d.text(V(x, 2.33, -3.5), h, col, part, widths[j] + 0.01);
            x += widths[j];
        }
    }
}

fn format_time(time: f32) -> String {
    let seconds = time.max(0.).floor() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
