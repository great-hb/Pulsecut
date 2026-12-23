//! Map ratings and performance points for the HUD.
//!
//! The formulas are ported from NotCounters, Copyright (c) 2026 NotNic, under
//! the MIT license in assets/NotCounters-LICENSE.txt.
use crate::{game::Mods, http};
use serde_json::Value;

mod beatleader;

pub const BEATLEADER: usize = 0;
pub const SCORESABER: usize = 1;
pub const ACCSABER: usize = 2;
const STEPS: usize = 1000;

/// Points at 1001 accuracies, denser near 100%. The second row applies after
/// No Fail ran out of energy.
pub struct Rating {
    pub title: String,
    samples: [Vec<Option<f64>>; 2],
}
impl Rating {
    fn new(title: String, points: impl Fn(f64, bool) -> Option<f64>) -> Self {
        let row = |failed| {
            (0..=STEPS)
                .map(|i| points(1. - (1. - i as f64 / STEPS as f64).powi(2), failed))
                .collect()
        };
        Self {
            title,
            samples: [row(false), row(true)],
        }
    }
    pub fn points(&self, accuracy: f32, failed: bool) -> Option<f64> {
        let row = &self.samples[failed as usize];
        let t = STEPS as f64 * (1. - (1. - accuracy.clamp(0., 1.) as f64).sqrt());
        let i = t.floor() as usize;
        let low = row[i]?;
        Some(low + (row[(i + 1).min(STEPS)]? - low) * t.fract())
    }
}

/// Load one provider's rating. None when the map is not ranked there.
pub fn load(provider: usize, hash: &str, mode: &str, difficulty: &str, m: Mods) -> Option<Rating> {
    let difficulty = difficulty.replace('+', "Plus");
    let rank = ["Easy", "Normal", "Hard", "Expert", "ExpertPlus"]
        .iter()
        .position(|name| *name == difficulty)?;
    if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if !mode.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let hash = hash.to_ascii_uppercase();
    match provider {
        BEATLEADER => {
            let board = http::json(
                "api.beatleader.com",
                &format!("/leaderboard/{hash}/{difficulty}/{mode}"),
            )?;
            beatleader::rating(&board["difficulty"], m)
        }
        SCORESABER => {
            let host = "scoresaber.com";
            let board = http::json(
                host,
                &format!(
                    "/api/v2/leaderboards/hash/{hash}/Solo{mode}/{}?realmId=2",
                    rank * 2 + 1
                ),
            )?;
            if !ranked(&board["realm"]["leaderboardStatus"], 1) {
                return None;
            }
            let id = number(&board["id"])? as i64;
            let curve = http::json(
                host,
                &format!("/api/v2/realms/2/pp-curve?leaderboardId={id}"),
            )?;
            scoresaber(&board, &curve, m)
        }
        ACCSABER => {
            let host = "api.accsaber.com";
            let name = ["EASY", "NORMAL", "HARD", "EXPERT", "EXPERT_PLUS"][rank];
            let map = http::json(host, &format!("/v1/maps/hash/{hash}?difficulty={name}"))?;
            let entry = map["difficulties"].as_array()?.iter().find(|d| {
                d["difficulty"] == name
                    && d["characteristic"]
                        .as_str()
                        .is_some_and(|c| c.eq_ignore_ascii_case(mode))
                    && d["status"] == "RANKED"
                    && d["deactivatedAt"].is_null()
                    && d["active"] != false
            })?;
            // Every category uses this curve.
            let curve = http::json(host, "/v1/curves/acc00000-0000-0000-0000-000000000001")?;
            accsaber(entry, &curve, m)
        }
        _ => None,
    }
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}

fn ranked(status: &Value, code: i64) -> bool {
    status.as_i64() == Some(code)
        || status
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("ranked"))
}

/// Read curve points, given as pairs or as objects, by falling accuracy.
fn curve(v: &Value) -> Option<Vec<(f64, f64)>> {
    let mut points = v
        .as_array()?
        .iter()
        .map(|p| {
            let (x, y) = if p.is_array() {
                (&p[0], &p[1])
            } else {
                (&p["x"], &p["y"])
            };
            Some((number(x)?, number(y)?))
        })
        .collect::<Option<Vec<_>>>()?;
    points.sort_by(|a, b| b.0.total_cmp(&a.0));
    (points.len() > 1).then_some(points)
}

fn lookup(curve: &[(f64, f64)], x: f64) -> f64 {
    let last = curve.len() - 1;
    if x <= 0. || x < curve[last].0 {
        return 0.;
    }
    if x >= curve[0].0 {
        return curve[0].1;
    }
    let i = curve.partition_point(|p| p.0 > x).clamp(1, last);
    let (high, low) = (curve[i - 1], curve[i]);
    low.1 + (x - low.0) / (high.0 - low.0) * (high.1 - low.1)
}

/// ScoreSaber gives each ranked map its own curve over the raw accuracy.
/// Modifiers that make a map easier earn nothing.
fn scoresaber(board: &Value, answer: &Value, m: Mods) -> Option<Rating> {
    let realm = &board["realm"];
    let max = number(&answer["maxPP"]).filter(|pp| *pp > 0.)?;
    if number(&answer["maxScore"]) != number(&board["maxScore"]) {
        return None;
    }
    let positive = realm["positiveModifiers"] == true;
    let points = curve(
        &answer[if positive {
            "positiveModifierCurve"
        } else {
            "curve"
        }],
    )?;
    let stars = number(&realm["stars"]).unwrap_or(0.);
    let easier = m.no_walls || m.no_bombs || m.vision == 3 || slower(m);
    Some(Rating::new(
        format!("SS {stars:.2}★"),
        |accuracy, failed| {
            Some(if easier || failed && no_fail(m) {
                0.
            } else {
                max * lookup(&points, accuracy)
            })
        },
    ))
}

fn accsaber(entry: &Value, answer: &Value, m: Mods) -> Option<Rating> {
    let category = match entry["categoryId"].as_str()? {
        "b0000000-0000-0000-0000-000000000001" => "True Acc",
        "b0000000-0000-0000-0000-000000000002" => "Standard Acc",
        "b0000000-0000-0000-0000-000000000003" => "Tech Acc",
        _ => return None,
    };
    let complexity = number(&entry["complexity"]).filter(|c| *c > 0.)?;
    let max = number(&entry["maxScore"]).filter(|s| *s > 0.)?;
    if answer["type"] != "POINT_LOOKUP" {
        return None;
    }
    let scale = number(&answer["scale"]).filter(|s| *s > 0.)?;
    let shift = number(&answer["shift"])?;
    let points = curve(&answer["points"])?;
    let banned = m.no_walls || m.no_bombs || m.small || slower(m);
    let round = |v: f64, unit: f64| (v * unit + 0.5).floor() / unit;
    Some(Rating::new(
        format!("{category}  {complexity:.2}"),
        |mut accuracy, failed| {
            if banned {
                return None;
            }
            if failed && no_fail(m) {
                // No Fail halves the whole score and rounds odd scores up.
                let raw = (accuracy * max + 0.5).floor();
                accuracy = (raw * 0.5 + 0.5).floor() / max;
            }
            let ap = lookup(&points, round(accuracy, 1e10)) * (complexity - shift) * scale;
            (ap >= 0.).then(|| round(ap, 1e6))
        },
    ))
}

fn no_fail(m: Mods) -> bool {
    m.life == 1
}
fn slower(m: Mods) -> bool {
    m.speed == 3
}

#[cfg(test)]
mod tests {
    use super::*;

    // Values from the NotCounters calculators for real ranked maps.
    #[test]
    fn ratings_match_notcounters() {
        let data: Value = serde_json::from_str(include_str!("ratings/reference.json")).unwrap();
        let n = Mods::default();
        let sets = [
            ("none", n),
            ("faster", Mods { speed: 1, ..n }),
            (
                "super fast ghost",
                Mods {
                    speed: 2,
                    vision: 2,
                    ..n
                },
            ),
            ("slower", Mods { speed: 3, ..n }),
            (
                "no fail disappearing",
                Mods {
                    life: 1,
                    vision: 1,
                    ..n
                },
            ),
            ("no arrows", Mods { vision: 3, ..n }),
            ("small", Mods { small: true, ..n }),
        ];
        let steps = data["steps"].as_array().unwrap();
        for provider in ["beatleader", "scoresaber", "accsaber"] {
            for case in data[provider].as_array().unwrap() {
                for (name, m) in sets {
                    let (map, curve) = (&case["map"], &case["curve"]);
                    let rating = match provider {
                        "beatleader" => beatleader::rating(map, m),
                        "scoresaber" => scoresaber(map, curve, m),
                        _ => accsaber(map, curve, m),
                    }
                    .unwrap();
                    let expected = &case["expected"][name];
                    assert_eq!(expected["title"], rating.title);
                    for failed in 0..2 {
                        for (i, step) in steps.iter().enumerate() {
                            let step = step.as_u64().unwrap() as usize;
                            let (want, got) = (
                                expected["values"][failed][i].as_f64(),
                                rating.samples[failed][step],
                            );
                            assert_eq!(want.is_some(), got.is_some(), "{provider} {name}");
                            let gap = want.unwrap_or(0.) - got.unwrap_or(0.);
                            assert!(gap.abs() < 1e-6, "{provider} {name} {step}: {gap}");
                        }
                    }
                }
            }
        }
    }
}
