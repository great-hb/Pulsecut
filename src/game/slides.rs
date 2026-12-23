//! How arcs react to their notes and sabers.
use super::Feedback;
use crate::{
    map::{Chart, NoteArc},
    math::{Pose, V},
};

const FADE_OUT: f32 = 0.3;
const DARK: f32 = 1.;
// Arcs follow a point on the blade, eased by a quarter each physics step.
const BLADE_POINT: f32 = 0.7;
const STEPS_PER_SECOND: f32 = 90.;

struct Head {
    note: usize,
    time: f32,
    good: bool,
    until: f32,
}
#[derive(Default)]
pub(crate) struct Slides {
    pub(crate) sabers: [Option<V>; 2],
    heads: Vec<Head>,
    seen: usize,
}
impl Slides {
    pub(super) fn advance(
        &mut self,
        c: &Chart,
        now: f32,
        hands: [Option<Pose>; 2],
        elapsed: f32,
        feedback: &[Feedback],
    ) {
        let keep = 0.75_f32.powf(elapsed.max(0.) * STEPS_PER_SECOND);
        for (saber, hand) in self.sabers.iter_mut().zip(hands) {
            *saber = hand.map(|pose| {
                let point = pose.p + pose.dir(V::FRONT) * BLADE_POINT;
                saber.map_or(point, |old| point.mix(old, keep))
            });
        }
        let new = feedback.partition_point(|h| h.event < self.seen);
        for hit in &feedback[new..] {
            self.seen = hit.event + 1;
            let until = c
                .active_arcs(hit.t)
                .iter()
                .filter(|arc| arc.head == Some(hit.note_index))
                .map(|arc| arc.end)
                .fold(f32::NEG_INFINITY, f32::max);
            if until > now {
                self.heads.push(Head {
                    note: hit.note_index,
                    time: hit.t,
                    good: hit.fault == 0,
                    until,
                });
            }
        }
        self.heads.retain(|h| h.until > now);
    }

    /// Brightness of the arc, and whether the saber pulls it in.
    pub(crate) fn state(&self, arc: &NoteArc, now: f32, half: f32) -> (f32, bool) {
        let span = (arc.end - arc.start).max(0.001);
        let rise = (span - FADE_OUT - DARK).max(0.1);
        let (effect, pull) = if arc.held {
            let head = self.heads.iter().find(|h| arc.head == Some(h.note));
            match head {
                None => (1., false),
                Some(h) if h.good => (1., true),
                Some(h) => {
                    let since = now - h.time;
                    let back = since - FADE_OUT - DARK;
                    if since < FADE_OUT {
                        ((1. - since / FADE_OUT).powi(2), false)
                    } else {
                        ((back / rise).clamp(0., 1.), back >= 0.)
                    }
                }
            }
        } else {
            (((now - arc.start) / rise).clamp(0., 1.), now > arc.start)
        };
        let from = if span >= half { 0.5 } else { 1. };
        let core = from + (1.5 - from) * ((now - arc.start) / span).clamp(0., 1.);
        (core * effect, pull && arc.live && now < arc.end)
    }

    /// Whether the controller should vibrate along an arc.
    pub(crate) fn rumbles(&self, c: &Chart, hand: usize, now: f32, start: f32) -> bool {
        c.active_arcs(now).iter().any(|arc| {
            arc.hand == hand && arc.start >= start && {
                let half = c.arc_half(arc, now);
                let (light, pull) = self.state(arc, now, half);
                pull && light > 0.2
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::tests::chart_needing;

    // The arc lasts from 2 to 5 seconds.
    fn chart(head: &str, custom: &str) -> Chart {
        let text = format!(
            r#"{{"version":"3.2.0","colorNotes":[{head}],"sliders":[{{"b":4,"x":1,"y":1,"c":0,"tb":10,"tx":1,"ty":1,"customData":{{{custom}}}}}]}}"#
        );
        chart_needing(
            &text,
            if custom.is_empty() {
                ""
            } else {
                "Noodle Extensions"
            },
        )
    }
    const NOTE: &str = r#"{"b":4,"x":1,"y":1,"c":0,"d":0}"#;

    fn after_head(good: bool) -> Slides {
        Slides {
            heads: vec![Head {
                note: 0,
                time: 2.,
                good,
                until: 5.,
            }],
            ..Default::default()
        }
    }
    fn near(a: (f32, bool), light: f32, pull: bool) {
        assert!((a.0 - light).abs() < 1e-4 && a.1 == pull, "{a:?} {light}");
    }

    #[test]
    fn a_missed_head_darkens_its_arc_and_it_fades_back() {
        let c = chart(NOTE, "");
        let arc = &c.arcs[0];
        let core = |t: f32| 0.5 + (t - 2.) / 3.;
        near(Slides::default().state(arc, 1.9, 0.6), 0.5, false);
        let s = after_head(false);
        near(s.state(arc, 2.15, 0.6), core(2.15) * 0.25, false);
        near(s.state(arc, 2.3, 0.6), 0., false);
        near(s.state(arc, 3.2, 0.6), 0., false);
        near(s.state(arc, 4.15, 0.6), core(4.15) * 0.5, true);
    }
    #[test]
    fn a_saber_pulls_only_after_a_good_cut_and_only_live_arcs() {
        let c = chart(NOTE, "");
        near(Slides::default().state(&c.arcs[0], 3.5, 0.6), 1., false);
        near(after_head(true).state(&c.arcs[0], 3.5, 0.6), 1., true);
        near(after_head(true).state(&c.arcs[0], 5., 0.6), 1.5, false);
        let c = chart(NOTE, r#""uninteractable":true"#);
        near(after_head(true).state(&c.arcs[0], 3.5, 0.6), 1., false);
    }
    #[test]
    fn an_arc_without_a_head_note_fades_in_at_its_start() {
        let c = chart(r#"{"b":1,"x":3,"y":0,"c":1,"d":0}"#, "");
        let arc = &c.arcs[0];
        assert!(!arc.held);
        let s = Slides::default();
        near(s.state(arc, 1.9, 0.6), 0., false);
        near(s.state(arc, 2.85, 0.6), (0.5 + 0.85 / 3.) * 0.5, true);
        near(s.state(arc, 4., 0.6), 0.5 + 2. / 3., true);
    }
}
