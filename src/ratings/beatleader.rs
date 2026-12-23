//! BeatLeader performance points, ported from NotCounters (MIT).
use super::{no_fail, number, ranked, Rating};
use crate::game::Mods;
use serde_json::Value;

const TABLE: [(f64, f64); 32] = [
    (1.0, 7.2),
    (0.999, 6.241),
    (0.9975, 5.158),
    (0.995, 4.010),
    (0.9925, 3.241),
    (0.99, 2.700),
    (0.9875, 2.303),
    (0.985, 2.007),
    (0.9825, 1.786),
    (0.98, 1.618),
    (0.9775, 1.490),
    (0.975, 1.392),
    (0.9725, 1.315),
    (0.97, 1.256),
    (0.965, 1.167),
    (0.96, 1.094),
    (0.955, 1.039),
    (0.95, 1.000),
    (0.94, 0.926),
    (0.93, 0.861),
    (0.92, 0.804),
    (0.91, 0.760),
    (0.9, 0.727),
    (0.875, 0.675),
    (0.85, 0.627),
    (0.825, 0.584),
    (0.8, 0.549),
    (0.75, 0.469),
    (0.7, 0.400),
    (0.65, 0.343),
    (0.6, 0.297),
    (0.0, 0.0),
];
// Predicted accuracy, then the shape parameters a, c, k, w, k2 and p2.
const ROWS: [[f64; 7]; 9] = [
    [0.955, 1.0, -5.30, 4.86, 0.60, 2.88, 2.46],
    [0.960, 0.99, -3.00, 4.30, 0.66, 4.80, 1.85],
    [0.965, 0.988, -2.40, 4.50, 0.64, 4.50, 1.95],
    [0.970, 0.986, -2.20, 4.70, 0.62, 4.20, 2.05],
    [0.975, 0.983, 0., 4.86, 0.60, 3.80, 2.15],
    [0.980, 0.983, 0., 4.86, 0.60, 3.35, 2.30],
    [0.985, 0.985, -0.60, 4.86, 0.60, 2.88, 2.46],
    [0.990, 0.99, 0., 4.86, 0.60, 2.88, 2.46],
    [0.995, 0.99, 0., 4.86, 0.60, 2.88, 2.46],
];
const STANDARD: [f64; 6] = [1., 1., 4.86, 0.6, 2.88, 2.46];
const MAX_PREDICTED: f64 = 0.9995;

pub fn rating(map: &Value, m: Mods) -> Option<Rating> {
    if !ranked(&map["status"], 3) {
        return None;
    }
    let stars = number(&map["stars"]).map_or(String::new(), |s| format!("{s:.2}"));
    let model = Model::new(map, m)?;
    // Running out of energy with No Fail leaves no points.
    Some(Rating::new(format!("BL {stars}★"), |accuracy, failed| {
        Some(if failed && no_fail(m) {
            0.
        } else {
            model.points(accuracy)
        })
    }))
}

fn codes(m: Mods) -> Vec<&'static str> {
    let speed = ["", "FS", "SF", "SS"][m.speed];
    [
        ("DA", m.vision == 1),
        (speed, m.speed != 0),
        ("GN", m.vision == 2),
        ("NA", m.vision == 3),
        ("NB", m.no_bombs),
        ("NO", m.no_walls),
        ("SC", m.small),
        ("PM", m.pro),
        ("SA", m.strict),
    ]
    .into_iter()
    .filter_map(|(code, on)| on.then_some(code))
    .collect()
}

/// Everything about a map and its modifiers that does not depend on accuracy.
struct Model {
    // Accuracy and tech ratings with the modifier multiplier applied.
    acc: f64,
    tech: f64,
    pass_points: f64,
    predicted: f64,
    stars: f64,
    points: Vec<(f64, f64)>,
    at_96: f64,
    power: f64,
}

impl Model {
    fn new(map: &Value, m: Mods) -> Option<Self> {
        let read = |v: &Value| number(v).unwrap_or(0.);
        let values = &map["modifierValues"];
        let sets = &map["modifiersRating"];
        let codes = codes(m);
        // Speeds with their own ratings are not multiplied as well.
        let multiplier = 1.
            + codes
                .iter()
                .filter(|code| sets.is_null() || !matches!(**code, "FS" | "SF" | "SS"))
                .map(|code| read(&values[code.to_ascii_lowercase()]))
                .sum::<f64>();
        let mut ratings = ["passRating", "accRating", "techRating"].map(|key| read(&map[key]));
        let mut predicted = read(&map["predictedAcc"]);
        let mut slider = read(&map["sliderPercentage"]);
        let mut span = number(&map["noteSpan"])?;
        for code in codes {
            let set = |key: &str| sets.get(format!("{}{key}", code.to_ascii_lowercase()));
            if set("AccRating").is_none() {
                continue;
            }
            let get = |key: &str| set(key).and_then(number);
            let rate = match code {
                "SS" => 0.85,
                "FS" => 1.2,
                "SF" => 1.5,
                _ => 0.,
            };
            if rate > 0. {
                predicted = get("PredictedAcc").unwrap_or(0.);
                slider = get("SliderPercentage").unwrap_or(slider);
                span /= rate;
            }
            ratings = ["PassRating", "AccRating", "TechRating"].map(|key| get(key).unwrap_or(0.));
            break;
        }
        let [pass, acc, tech] = ratings;
        let points = accuracy_curve(predicted, slider, read(&map["notes"]), span);
        let at_96 = interpolate(&points, 0.96);
        let stars = stars(
            pass_points(pass) * pass_factor(0.96, predicted)
                + acc_points(at_96, acc)
                + tech_points(tech),
        );
        Some(Self {
            acc: acc * multiplier,
            tech: tech * multiplier,
            pass_points: pass_points(pass * multiplier),
            predicted,
            stars,
            points,
            at_96,
            power: curve_power(stars),
        })
    }

    fn points(&self, accuracy: f64) -> f64 {
        if accuracy <= 0. {
            return 0.;
        }
        let mut value = interpolate(&self.points, accuracy);
        if value > 0. && self.at_96 > 0. {
            value = self.at_96 * (value / self.at_96).powf(self.power);
        }
        let pass = self.pass_points * pass_factor(accuracy, self.predicted);
        let acc = acc_points(value, self.acc) * mid_star(self.stars, accuracy, self.predicted);
        positive(1.0128 * (pass + acc + tech_points(self.tech)) * low_star(self.stars))
    }
}

fn positive(v: f64) -> f64 {
    if v.is_finite() {
        v.max(0.)
    } else {
        0.
    }
}

/// Linear interpolation on points ordered by falling accuracy.
fn interpolate(points: &[(f64, f64)], x: f64) -> f64 {
    let i = points
        .partition_point(|p| p.0 > x)
        .clamp(1, points.len() - 1);
    let (a, b) = (points[i - 1], points[i]);
    a.1 + (x - a.0) / (b.0 - a.0) * (b.1 - a.1)
}

fn ease(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn pass_points(rating: f64) -> f64 {
    let p = if rating > 13. {
        13. + (rating - 13.) * 0.5
    } else {
        rating
    };
    positive(12.3 * (0.85966 * p.powf(1. / 2.62)).exp() - 30.)
}

fn pass_factor(accuracy: f64, predicted: f64) -> f64 {
    if predicted <= 0. {
        return 1.;
    }
    let gap = accuracy - (predicted - (1. - predicted));
    (6. * gap).exp().clamp(0.8, 3.)
}

fn acc_points(value: f64, rating: f64) -> f64 {
    if rating > 0. {
        value * 34.519 * rating
    } else {
        0.
    }
}

fn tech_points(rating: f64) -> f64 {
    let t = if rating > 6.2754 {
        6.2754 + (rating - 6.2754) * 0.7
    } else {
        rating
    };
    5.7887 * t.max(0.)
}

fn low_star(stars: f64) -> f64 {
    if stars >= 8.8584 {
        1.
    } else {
        1. + 0.007593 * (8.8584 - stars.max(0.)).powf(1.98)
    }
}

fn mid_star(stars: f64, accuracy: f64, predicted: f64) -> f64 {
    let from = predicted - 0.03;
    if predicted <= 0. || accuracy <= from {
        return 1.;
    }
    let bump = if stars <= 4.2508 || stars >= 10.5 {
        0.
    } else if stars < 6.3762 {
        ease((stars - 4.2508) / (6.3762 - 4.2508))
    } else if stars > 8. {
        ease((10.5 - stars) / 2.5)
    } else {
        1.
    };
    1. + 0.05 * bump * ease((accuracy - from) / 0.03)
}

fn curve_power(stars: f64) -> f64 {
    interpolate(
        &[(9.6894, 0.9), (7.1529, 1.), (5.3718, 1.), (3.478, 1.08)],
        stars.clamp(3.478, 9.6894),
    )
}

/// Stars include the bonus for low stars, which depends on the stars.
fn stars(points: f64) -> f64 {
    let raw = points / 52.;
    if points <= 0. || raw >= 8.8584 {
        return raw;
    }
    let (mut low, mut high) = (raw, 8.8584);
    while high - low > 1e-6 {
        let mid = (low + high) / 2.;
        if mid < raw * low_star(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    (low + high) / 2.
}

/// The accuracy curve of one map, shaped by its predicted accuracy, tilted by
/// its sliders and lowered for very few notes or a very short map.
fn accuracy_curve(predicted: f64, slider: f64, notes: f64, span: f64) -> Vec<(f64, f64)> {
    let factor = |value: f64, start: f64, reference: f64, floor: f64, cut: f64| {
        if value <= 0. || value >= start {
            1.
        } else {
            (1. - cut * (start / value).ln() / (start / reference).ln()).clamp(floor, 1.)
        }
    };
    let nerf = factor(notes, 115., 20., 0.8031, 1. - 0.8031) * factor(span, 75., 12., 0.9, 0.1);
    let in_range = predicted > 0.6 && predicted < MAX_PREDICTED;
    let shape = in_range
        .then(|| parameters(predicted))
        .filter(|p| p[0] < MAX_PREDICTED || p[2..] != STANDARD[2..])
        .map(|mut p| {
            p[0] = p[0].clamp(0.951, 1.);
            Shape::new(p)
        });
    let tilt = if in_range { 0.2 * slider } else { 0. };
    if shape.is_none() && tilt == 0. {
        return TABLE.map(|(x, y)| (x, y * nerf)).to_vec();
    }
    let smooth = Smooth::new();
    let standard = Shape::new(STANDARD);
    let table_factor = |x: f64| smooth.at(x) / standard.at(x);
    // Whole millionths, so equal accuracies from different steps match.
    let mut grid: Vec<i64> = TABLE
        .iter()
        .map(|p| p.0)
        .chain((0..71).map(|i| 0.6 + 0.005 * i as f64))
        .chain((0..101).map(|i| 0.95 + 0.0005 * i as f64))
        .chain([shape.as_ref().map_or(1., |s| s.a)])
        .map(|x| (x * 1e6).round() as i64)
        .collect();
    grid.sort_unstable_by(|a, b| b.cmp(a));
    grid.dedup();
    grid.into_iter()
        .map(|x| {
            let x = x as f64 / 1e6;
            let mut value = match &shape {
                Some(s) => {
                    let base = smooth.at(x);
                    let factor = if x <= 0. {
                        0.
                    } else if s.a < MAX_PREDICTED && x > s.a {
                        let top = table_factor(s.a);
                        top + (top - table_factor(s.a - 1e-5)) / 1e-5 * (x - s.a)
                    } else {
                        table_factor(x)
                    };
                    if factor > 0. {
                        base.min(s.at(x) * factor)
                    } else {
                        base
                    }
                }
                None => interpolate(&TABLE, x),
            };
            if tilt != 0. {
                value *= (tilt * 100. * (x - predicted).clamp(-0.015, 0.015)).exp();
            }
            (x, value * nerf)
        })
        .collect()
}

/// Shape parameters for a predicted accuracy, between the tabulated rows.
fn parameters(predicted: f64) -> [f64; 6] {
    let x = predicted.clamp(ROWS[0][0], ROWS[8][0]);
    let i = ROWS.partition_point(|r| r[0] < x).clamp(1, 8);
    let (a, b) = (&ROWS[i - 1], &ROWS[i]);
    let t = (x - a[0]) / (b[0] - a[0]);
    std::array::from_fn(|j| a[j + 1] + t * (b[j + 1] - a[j + 1]))
}

struct Shape {
    a: f64,
    c: f64,
    k: f64,
    w: f64,
    k2: f64,
    p2: f64,
    slope: f64,
    gain: f64,
}
impl Shape {
    const Y0: f64 = 0.256;

    fn new([a, c, k, w, k2, p2]: [f64; 6]) -> Self {
        let slope = (1. - Self::Y0) / 0.35 * ((1. - w) + w * k * k.exp() / (k.exp() - 1.));
        Self {
            a,
            c,
            k,
            w,
            k2,
            p2,
            slope,
            gain: 6.424 - 0.05 * slope,
        }
    }

    fn at(&self, x: f64) -> f64 {
        if x <= 0.6 {
            return Self::Y0 / 0.6 * x;
        }
        if x <= 0.95 {
            let u = (x - 0.6) / 0.35;
            let bend = ((self.k * u).exp() - 1.) / (self.k.exp() - 1.);
            return Self::Y0 + (1. - Self::Y0) * ((1. - self.w) * u + self.w * bend);
        }
        if x <= self.a {
            return self.top(x);
        }
        let u = (self.a - 0.95) / 0.05;
        let steep = self.slope
            + self.gain * (self.k2 * u.powf(self.p2)).exp() / (self.k2.exp() - 1.)
                * (self.k2 * self.p2 / 0.05)
                * u.powf(self.p2 - 1.);
        let straight = steep * (1. - self.c);
        let mut value = self.top(self.a) + straight * (x - self.a);
        let rest = 1. - self.a;
        if rest >= 1e-9 {
            value += (steep - straight) * rest * (1. - (-(x - self.a) / rest).exp());
        }
        value
    }

    fn top(&self, x: f64) -> f64 {
        let u = (x - 0.95) / 0.05;
        1. + self.slope * (x - 0.95)
            + self.gain * ((self.k2 * u.powf(self.p2)).exp() - 1.) / (self.k2.exp() - 1.)
    }
}

/// Monotone cubic interpolation through TABLE.
struct Smooth {
    slopes: Vec<f64>,
}
impl Smooth {
    fn point(i: usize) -> (f64, f64) {
        TABLE[TABLE.len() - 1 - i]
    }

    fn new() -> Self {
        let last = TABLE.len() - 1;
        let step = |i: usize| Self::point(i + 1).0 - Self::point(i).0;
        let rise = |i: usize| (Self::point(i + 1).1 - Self::point(i).1) / step(i);
        let slopes = (0..=last)
            .map(|i| {
                if i == 0 {
                    rise(0)
                } else if i == last {
                    rise(last - 1)
                } else {
                    // Every step of the table rises.
                    let a = 2. * step(i) + step(i - 1);
                    let b = step(i) + 2. * step(i - 1);
                    (a + b) / (a / rise(i - 1) + b / rise(i))
                }
            })
            .collect();
        Self { slopes }
    }

    fn at(&self, x: f64) -> f64 {
        let last = TABLE.len() - 1;
        let i = (0..last - 1)
            .find(|&i| Self::point(i + 1).0 >= x)
            .unwrap_or(last - 1);
        let (a, b) = (Self::point(i), Self::point(i + 1));
        let h = b.0 - a.0;
        let t = ((x - a.0) / h).clamp(0., 1.);
        let (t2, t3) = (t * t, t * t * t);
        (2. * t3 - 3. * t2 + 1.) * a.1
            + (t3 - 2. * t2 + t) * h * self.slopes[i]
            + (3. * t2 - 2. * t3) * b.1
            + (t3 - t2) * h * self.slopes[i + 1]
    }
}
