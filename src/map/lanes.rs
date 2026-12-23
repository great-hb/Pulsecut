//! Lane directions of 90 and 360 degree charts.
use super::*;

const STEPS: [i32; 8] = [-60, -45, -30, -15, 15, 30, 45, 60];

/// The game version new runs follow.
pub(crate) const BASE: &str = "1.44.1";
/// Recordings from before the version was saved followed this one.
const UNMARKED: u32 = 40;
/// The optional newer rules. Built-in charts missing from the base version always use them.
pub(crate) const NEWER: &str = "1.47.0";

/// Chart rules that differ between game versions.
#[derive(Clone, Copy)]
pub(crate) struct Rules {
    /// Early events also turn objects on their own beat before 1.38 and
    /// again in 1.47.
    pub early: bool,
    /// The lanes followed a leaning player before 1.40.
    pub lean: bool,
    /// A chain head that starts an arc always keeps its full follow-through.
    pub heads: bool,
    /// Version 4 walls may start on the two layers above the notes.
    pub tall: bool,
    /// The chart was mirrored for left-handed play.
    pub left: bool,
}
impl Default for Rules {
    fn default() -> Self {
        Self::of(BASE)
    }
}
impl Rules {
    pub(crate) fn of(version: &str) -> Self {
        let mut parts = version.split('.').map(|v| v.parse::<u32>());
        let minor = match (parts.next(), parts.next()) {
            (Some(Ok(1)), Some(Ok(minor))) => minor,
            _ => UNMARKED,
        };
        Self {
            early: !(38..47).contains(&minor),
            lean: minor < 40,
            // Compared in 1.40.8, 1.44.1 and 1.47.0.
            heads: minor > 40,
            tall: minor > 40,
            left: false,
        }
    }
    pub(crate) fn handed(self, left: bool) -> Self {
        Self { left, ..self }
    }
}

/// Turns a point or direction around the player. Positive angles go to the right.
pub(crate) fn turned(v: V, degrees: i32) -> V {
    if degrees == 0 {
        return v;
    }
    let (sin, cos) = (degrees as f32).to_radians().sin_cos();
    V(v.0 * cos - v.2 * sin, v.1, v.0 * sin + v.2 * cos)
}

impl Sample {
    /// The object as it would be in the front lane.
    pub(crate) fn level(mut self, turn: i32) -> Self {
        self.p = turned(self.p, -turn);
        self.axes = self.axes.map(|axis| turned(axis, -turn));
        self
    }
}

pub(super) struct Turns {
    // Beat, whether it also turns objects on that beat, and running total.
    changes: Vec<(f32, bool, i32)>,
    stored: bool,
}
impl Turns {
    /// Before 1.38, early events also turned the objects on their own beat.
    pub(super) fn new(m: &J, early: bool) -> Self {
        let mut events: Vec<(f32, bool, i32)> = if m["rotationEvents"].is_array() {
            list(&m["rotationEvents"])
                .iter()
                .map(|e| (n(e, "b"), early && n(e, "e") == 0., n(e, "r") as i32))
                .collect()
        } else {
            list(&m["_events"])
                .iter()
                .filter(|e| matches!(n(e, "_type") as i32, 14 | 15))
                .map(|e| {
                    let step = usize::try_from(n(e, "_value") as i32).ok();
                    let turn = step.and_then(|i| STEPS.get(i)).copied().unwrap_or(0);
                    (n(e, "_time"), early && n(e, "_type") == 14., turn)
                })
                .collect()
        };
        events.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut total = 0;
        let changes = events
            .iter()
            .enumerate()
            .map(|(i, &(beat, same, turn))| {
                total += turn;
                // A clockwise turn at the very start also covers objects on beat zero.
                let first = i == 0 && beat == 0. && turn > 0;
                (if first { f32::NEG_INFINITY } else { beat }, same, total)
            })
            .collect();
        Self {
            changes,
            stored: m["colorNotesData"].is_array(),
        }
    }
    // A custom rotation replaces the one from the chart.
    pub(super) fn of(&self, object: &J, custom: &J) -> i32 {
        if get(custom, "worldRotation|_rotation").is_null() {
            self.at(object)
        } else {
            0
        }
    }
    // Version 4 stores the direction with each object. Older versions use the
    // events before the object. An event on the same beat applies after it.
    pub(super) fn at(&self, object: &J) -> i32 {
        if self.stored {
            return n(object, "r|hr") as i32;
        }
        let beat = n(object, "b|_time|_headTime");
        let next = self
            .changes
            .partition_point(|c| c.0 < beat || c.1 && c.0 == beat);
        next.checked_sub(1).map_or(0, |i| self.changes[i].2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_positive_turn_goes_to_the_right() {
        let right = turned(V(0., 1., -2.), 90);
        assert!((right - V(2., 1., 0.)).len() < 1e-5);
        assert!((turned(right, -90) - V(0., 1., -2.)).len() < 1e-5);
    }

    fn at(chart: &str, beats: &[f32]) -> Vec<i32> {
        lanes(chart, beats, false)
    }
    fn lanes(chart: &str, beats: &[f32], early: bool) -> Vec<i32> {
        let turns = Turns::new(&serde_json::from_str(chart).unwrap(), early);
        beats
            .iter()
            .map(|b| turns.at(&serde_json::json!({ "b": b })))
            .collect()
    }
    #[test]
    fn events_turn_later_objects_only() {
        let old = r#"{"_events":[{"_time":4,"_type":15,"_value":4},{"_time":2,"_type":14,"_value":0},{"_time":3,"_type":1,"_value":3}]}"#;
        assert_eq!(at(old, &[2., 2.5, 4., 5.]), [0, -60, -60, -45]);
        let new = r#"{"rotationEvents":[{"b":0,"e":0,"r":30},{"b":1,"e":1,"r":-45}]}"#;
        assert_eq!(at(new, &[0., 1., 2.]), [30, 30, -15]);
        let left = r#"{"rotationEvents":[{"b":0,"e":0,"r":-30}]}"#;
        assert_eq!(at(left, &[0., 1.]), [0, -30]);
    }
    #[test]
    fn early_events_turned_their_own_beat_before_1_38() {
        let v2 =
            r#"{"_events":[{"_time":2,"_type":15,"_value":4},{"_time":2,"_type":14,"_value":7}]}"#;
        assert_eq!(lanes(v2, &[1., 2., 3.], true), [0, 60, 75]);
        assert_eq!(lanes(v2, &[1., 2., 3.], false), [0, 0, 75]);
        let v3 = r#"{"rotationEvents":[{"b":2,"e":0,"r":30},{"b":4,"e":1,"r":30}]}"#;
        assert_eq!(lanes(v3, &[2., 4., 5.], true), [30, 30, 60]);
    }
    #[test]
    fn rules_follow_their_game_version() {
        let traits = |v: &str| {
            let r = Rules::of(v);
            (r.early, r.lean, r.heads, r.tall)
        };
        assert_eq!(traits("1.29.1"), (true, true, false, false));
        assert_eq!(traits("1.39.0"), (false, true, false, false));
        assert_eq!(traits("1.40.8_7379"), (false, false, false, false));
        assert_eq!(traits(BASE), (false, false, true, true));
        assert_eq!(traits(NEWER), (true, false, true, true));
        // Older Pulsecut recordings carry their own version here.
        assert_eq!(traits("Pulsecut/0.1"), traits("1.40.8"));
    }
    #[test]
    fn version_four_objects_carry_their_direction() {
        let m = serde_json::json!({ "colorNotesData": [] });
        assert_eq!(
            Turns::new(&m, false).at(&serde_json::json!({"b": 1, "r": 90})),
            90
        );
        assert_eq!(
            Turns::new(&m, false).at(&serde_json::json!({"hb": 1, "hr": -15})),
            -15
        );
    }
}
