//! View changes are measured in the current game space. Only explicit user
//! adjustments are saved. Runtime floor recovery stays local to the session.
use super::*;

// Keep each stroke in the plane of the guide, even when facing sideways.
fn stroke(d: &mut Draw, a: V, b: V, normal: V, width: f32, color: C) {
    let delta = (b - a).cross(normal).unit() * (width * 0.5);
    d.quad([a - delta, b - delta, b + delta, a + delta], color);
}
const UP: V = V(0., 1., 0.);

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct Calibration {
    pub(super) floor: f32,
    pub(super) yaw: f32,
    // Standing center in the original, unrotated play space.
    center: [f32; 2],
    // Measured floor contact point of each controller, in its grip space.
    pub(super) tips: [Option<V>; 2],
}

/// Poses recorded while one end of a controller pivots on the floor.
#[derive(Default)]
pub(super) struct TipCapture {
    samples: Vec<Pose>,
    note: &'static str,
}

struct Pivot {
    // The fixed point in grip space and in game space.
    tip: V,
    contact: V,
    // RMS distance between the fixed point and its average, in meters.
    error: f32,
    // Reaches 1 when the tilt covers enough directions to locate the point.
    coverage: f32,
}

impl TipCapture {
    // About 16 degrees of tilt in every direction.
    const COVERAGE: f64 = 0.015;
    const MAX_ERROR: f32 = 0.006;

    fn add(&mut self, pose: Pose) {
        // Record by rotation, so holding still does not outweigh the motion.
        let turned = self.samples.last().is_none_or(|last| {
            let dot: f32 = last.q.iter().zip(pose.q).map(|(a, b)| a * b).sum();
            2. * dot.abs().min(1.).acos() > 1f32.to_radians()
        });
        if turned && self.samples.len() < 3000 {
            self.samples.push(pose);
        }
    }

    /// Least squares for p + R * tip = contact over every sample.
    fn solve(&self) -> Option<Pivot> {
        if self.samples.len() < 12 {
            return None;
        }
        let n = self.samples.len() as f32;
        let average = |f: &dyn Fn(&Pose) -> V| {
            self.samples.iter().fold(V::ZERO, |sum, p| sum + f(p)) * (1. / n)
        };
        let axes = [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)];
        let origin = average(&|p| p.p);
        let mean = axes.map(|axis| average(&|p| p.dir(axis)));
        let mut m = [[0f64; 3]; 3];
        let mut rhs = [0f64; 3];
        for p in &self.samples {
            let column = [0, 1, 2].map(|i| p.dir(axes[i]) - mean[i]);
            for i in 0..3 {
                for j in 0..3 {
                    m[i][j] += (column[i].dot(column[j]) / n) as f64;
                }
                rhs[i] -= (column[i].dot(p.p - origin) / n) as f64;
            }
        }
        let cofactor = |r: usize, c: usize| {
            let (a, b, x, y) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
            m[a][x] * m[b][y] - m[a][y] * m[b][x]
        };
        let det: f64 = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum();
        // Tilting about a single axis leaves this near zero.
        if det < 1e-9 {
            return None;
        }
        let trace: f64 = (0..3).map(|i| cofactor(i, i)).sum::<f64>() / det;
        let [x, y, z] =
            [0, 1, 2].map(|i| ((0..3).map(|j| cofactor(j, i) * rhs[j]).sum::<f64>() / det) as f32);
        let tip = V(x, y, z);
        let contact = average(&|p| p.point(tip));
        let error = (self
            .samples
            .iter()
            .map(|p| {
                let d = p.point(tip) - contact;
                d.dot(d)
            })
            .sum::<f32>()
            / n)
            .sqrt();
        Some(Pivot {
            tip,
            contact,
            error,
            coverage: (1. / trace / Self::COVERAGE).min(1.) as f32,
        })
    }

    fn finish(&self) -> Result<Pivot, &'static str> {
        let pivot = self
            .solve()
            .filter(|p| p.coverage >= 1.)
            .ok_or("Tilt further, in a full circle, and try again")?;
        let height = self.samples.iter().map(|p| p.p.1).sum::<f32>() / self.samples.len() as f32;
        if !(pivot.error <= Self::MAX_ERROR) || pivot.tip.len() > 0.35 || pivot.contact.1 >= height
        {
            return Err("The end moved. Keep it on one spot and try again");
        }
        Ok(pivot)
    }
}

impl Calibration {
    pub(super) fn load(v: &Value) -> Self {
        let read = |key: &str, limit: f32| {
            v[key]
                .as_f64()
                .map(|n| n as f32)
                .filter(|n| n.abs() <= limit)
                .unwrap_or(0.)
        };
        Self {
            floor: read("floorMeters", 2.),
            yaw: read("yawDegrees", 180.).to_radians(),
            center: [read("centerX", 100.), read("centerZ", 100.)],
            tips: [0, 1].map(|hand| {
                let read = |i: usize| v["controllerTips"][hand][i].as_f64().map(|n| n as f32);
                Some(V(read(0)?, read(1)?, read(2)?)).filter(|tip| tip.len() <= 0.35)
            }),
        }
    }
    pub(super) fn value(self) -> Value {
        serde_json::json!({"floorMeters": self.floor, "yawDegrees": self.yaw.to_degrees(),
                           "centerX":self.center[0],"centerZ":self.center[1],
                           "controllerTips":self.tips.map(|tip| tip.map(|V(x, y, z)| [x, y, z]))})
    }
    fn transform(self) -> Pose {
        let (s, c) = (self.yaw * 0.5).sin_cos();
        let mut pose = Pose {
            q: [0., s, 0., c],
            p: V::ZERO,
        };
        pose.p = pose.dir(V(-self.center[0], -self.floor, -self.center[1]));
        pose
    }
    fn facing(self, head: Pose) -> Option<Self> {
        let V(x, _, z) = head.dir(V::FRONT);
        // Yaw alone keeps the room level. Looking straight up/down has no heading.
        if x * x + z * z < 0.04 {
            return None;
        }
        let angle = self.yaw + x.atan2(-z);
        let yaw = angle.sin().atan2(angle.cos());
        let V(cx, _, cz) = self.transform().inverse().point(head.p);
        (yaw.is_finite() && cx.abs() <= 100. && cz.abs() <= 100.).then_some(Self {
            yaw,
            center: [cx, cz],
            ..self
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Axis {
    Forward,
    Floor,
    Tip,
}

#[derive(Clone, Copy)]
pub(super) enum Reset {
    Panel,
    Preview {
        axis: Axis,
        hand: usize,
        armed: bool,
    },
}

impl App {
    pub(super) fn reset_view_menu(&mut self, b: &mut keyboard::Button<'_>) {
        use browser::{header, line, mid, Icon};
        let d = &mut self.draw;
        header(d, b, "Reset view", "Back");
        let view = self.prefs.view;
        let measured = match view.tips.map(|tip| tip.is_some()) {
            [true, true] => "Both controllers are calibrated.",
            [true, false] => "The left controller is calibrated.",
            [false, true] => "The right controller is calibrated.",
            _ => "Measure where its end is, so it can touch the real floor.",
        };
        for (y, icon, title, description, button, axis) in [
            (
                104.,
                Icon::Locate,
                "Standing position and direction",
                "Stand in your spot, face forward and press the trigger.",
                "Recenter",
                Axis::Forward,
            ),
            (
                228.,
                Icon::Floor,
                "Floor level",
                "Touch the floor with this controller, then press its trigger.",
                "Reset floor level",
                Axis::Floor,
            ),
            (
                352.,
                Icon::Controller,
                "Controller end",
                measured,
                "Calibrate controller",
                Axis::Tip,
            ),
        ] {
            icon.draw(d, 93., y + 24., 42., GREEN);
            line(d, 142., y + 2., 31., 613., WHITE, title);
            line(d, 142., y + 60., 22., 644., MUTED, description);
            b(
                d,
                805.,
                y + 6.,
                325.,
                78.,
                button,
                false,
                Action::Calibrate(axis),
            );
            rect(d, 72., y + 106., 1056., 2., 0., [0.125, 0.183, 0.269, 1.]);
        }
        line(d, 142., 494., 24., 450., WHITE, "Fine adjustment");
        let adjust = |step| Action::Set(Setting::Floor(step));
        b(d, 635., 476., 148., 66., "−1 cm", false, adjust(-1));
        mid(
            d,
            790.,
            490.,
            28.,
            184.,
            GREEN,
            &format!("{} cm", browser::signed(view.floor * 100., 1)),
        );
        b(d, 982., 476., 148., 66., "+1 cm", false, adjust(1));
        rect(d, 72., 560., 1056., 2., 0., [0.125, 0.183, 0.269, 1.]);
        line(
            d,
            75.,
            604.,
            24.,
            610.,
            MUTED,
            &format!(
                "Forward {}°     Floor {} cm",
                browser::signed(view.yaw.to_degrees(), 0),
                browser::signed(view.floor * 100., 1)
            ),
        );
        b(
            d,
            805.,
            584.,
            325.,
            76.,
            "Restore defaults",
            false,
            Action::RestoreView,
        );
    }
    pub fn view_transform(&self) -> Pose {
        self.prefs.view.transform()
    }
    pub(super) fn start_calibration(&mut self, axis: Axis) {
        self.reset_view = Some(Reset::Preview {
            axis,
            hand: self.pointer_hand,
            armed: false,
        });
        self.tip_capture = TipCapture::default();
        self.held_control = None;
        self.feedback.stop();
    }
    pub(super) fn apply_view(&mut self, view: Calibration) {
        self.prefs.view = view;
        self.cam.reset();
        self.last_blades = LastBlades::default();
        self.trails.clear();
        self.save_prefs();
    }
    pub(super) fn calibrating(&mut self, head: Pose, ctl: &Control) -> bool {
        let Some(Reset::Preview {
            axis,
            hand,
            mut armed,
        }) = self.reset_view
        else {
            return false;
        };
        let current = self.prefs.view;
        let grip = ctl.grips[hand].filter(|p| ctl.grip_tracked[hand] && p.p.1.is_finite());
        if axis == Axis::Tip {
            self.calibrate_tip(head, hand, grip, armed, ctl);
            return true;
        }
        // Use the measured end of the controller when there is one.
        let grip = grip.map(|p| Pose {
            p: current.tips[hand].map_or(p.p, |tip| p.point(tip)),
            ..p
        });
        let preview = match axis {
            Axis::Forward if ctl.head_tracked => current.facing(head),
            Axis::Forward | Axis::Tip => None,
            Axis::Floor => grip
                .map(|p| Calibration {
                    floor: current.floor + p.p.1,
                    ..current
                })
                .filter(|v| v.floor.abs() <= 2.),
        };
        // Require a fresh, tracked release before accepting the next squeeze.
        if preview.is_none() {
            armed = false;
        } else if !ctl.held[hand] && !ctl.select[hand] {
            armed = true;
        }
        self.reset_view = Some(Reset::Preview { axis, hand, armed });
        self.draw_calibration(head, axis, hand, grip, preview, armed);
        if ctl.back {
            self.reset_view = Some(Reset::Panel);
        } else if let Some(view) = preview.filter(|_| armed && ctl.select[hand]) {
            self.apply_view(view);
            self.reset_view = Some(Reset::Panel);
            if self.prefs.haptics {
                self.feedback.test();
            }
        }
        true
    }
    fn calibrate_tip(
        &mut self,
        head: Pose,
        hand: usize,
        grip: Option<Pose>,
        mut armed: bool,
        ctl: &Control,
    ) {
        use browser::{mid, round};
        let held = ctl.held[hand] || ctl.select[hand];
        let mut done = ctl.back;
        if let Some(grip) = grip {
            if !held {
                armed = true;
                if !self.tip_capture.samples.is_empty() {
                    let current = self.prefs.view;
                    let result = self.tip_capture.finish().and_then(|pivot| {
                        let mut view = current;
                        view.floor += pivot.contact.1;
                        view.tips[hand] = Some(pivot.tip);
                        (view.floor.abs() <= 2.)
                            .then_some(view)
                            .ok_or("The floor is outside the adjustment range")
                    });
                    self.tip_capture = TipCapture::default();
                    match result {
                        Ok(view) if !ctl.back => {
                            self.apply_view(view);
                            if self.prefs.haptics {
                                self.feedback.test();
                            }
                            done = true;
                        }
                        Ok(_) => {}
                        Err(note) => self.tip_capture.note = note,
                    }
                }
            } else if armed {
                self.tip_capture.note = "";
                self.tip_capture.add(grip);
            }
        } else {
            armed = false;
            if !self.tip_capture.samples.is_empty() {
                self.tip_capture = TipCapture {
                    note: "Tracking was lost. Try again",
                    ..Default::default()
                };
            }
        }
        self.reset_view = Some(if done {
            Reset::Panel
        } else {
            Reset::Preview {
                axis: Axis::Tip,
                hand,
                armed,
            }
        });
        let side = ["left", "right"][hand];
        let measuring = armed && held;
        let coverage = self.tip_capture.solve().map_or(0., |p| p.coverage);
        let note = self.tip_capture.note;
        let (label, instruction) = if grip.is_none() {
            (
                format!("Bring the {side} controller into view"),
                "Waiting for tracking".into(),
            )
        } else if !armed {
            (
                "Controller calibration".into(),
                format!("Release the {side} trigger"),
            )
        } else if measuring && coverage >= 1. {
            (
                "Measured".into(),
                format!("Release the {side} trigger to save"),
            )
        } else if measuring {
            (
                "Tilt it in a slow, wide circle".into(),
                "Keep the end on the same spot".into(),
            )
        } else {
            (
                if note.is_empty() {
                    format!("Stand the {side} controller on the floor")
                } else {
                    note.into()
                },
                format!("Rest its bottom end there and hold the {side} trigger"),
            )
        };
        self.draw.gaze_panel(head, |d| {
            round(d, 153., 248., 894., 204., 24., -0.02, DARK);
            let color = if note.is_empty() { GREEN } else { WHITE };
            mid(d, 174., 272., 36., 852., color, &label);
            mid(d, 174., 332., 29., 852., WHITE, &instruction);
            if measuring {
                round(d, 300., 378., 600., 8., 4., 0., [0.125, 0.183, 0.269, 1.]);
                if coverage > 0.02 {
                    round(d, 300., 378., 600. * coverage, 8., 4., 0.004, GREEN);
                }
            }
            mid(d, 174., 400., 25., 852., MUTED, "Menu or B to cancel");
        });
    }
    fn draw_calibration(
        &mut self,
        head: Pose,
        axis: Axis,
        hand: usize,
        grip: Option<Pose>,
        preview: Option<Calibration>,
        armed: bool,
    ) {
        use browser::{mid, round};
        let d = &mut self.draw;
        let color = d.scheme.unwrap_or(HANDS)[hand];
        let side = ["left", "right"][hand];
        let mut label = String::new();
        if let Some(candidate) = preview {
            let (floor, direction) = match axis {
                Axis::Floor => {
                    let center = grip.unwrap().p;
                    for i in 0..48 {
                        let ring = |j: i32| {
                            let (s, c) = (j as f32 * std::f32::consts::TAU / 48.).sin_cos();
                            center + V(s * 0.085, 0.003, c * 0.085)
                        };
                        stroke(d, ring(i), ring(i + 1), UP, 0.009, color);
                    }
                    d.bar(center, center + V(0., 0.065, 0.), 0.012, WHITE);
                    label = format!(
                        "{} controller    {} cm",
                        ["Left", "Right"][hand],
                        browser::signed(candidate.floor * 100., 1)
                    );
                    (center.1, V::FRONT)
                }
                Axis::Forward => {
                    let V(x, _, z) = head.dir(V::FRONT);
                    let degrees = browser::signed(candidate.yaw.to_degrees(), 0);
                    label = format!("Forward direction    {degrees}°");
                    (0., V(x, 0., z).unit())
                }
                Axis::Tip => return,
            };
            // The preview moves in world space. Neither eye moves until saved.
            let origin = if axis == Axis::Forward {
                V(head.p.0, 0., head.p.2)
            } else {
                V(0., floor, 0.)
            };
            let right = direction.cross(UP);
            for i in -8..=8 {
                let step = i as f32 * 0.25;
                for (a, b) in [(direction, right), (right, direction)] {
                    let p = origin + a * step - V(0., 0.004, 0.);
                    stroke(
                        d,
                        p - b * 2.,
                        p + b * 2.,
                        UP,
                        0.004,
                        [0.085, 0.21, 0.28, 1.],
                    );
                }
            }
            feet_at(d, origin, direction);
            for side in [-1., 1.] {
                stroke(
                    d,
                    origin + direction * 0.6,
                    origin + direction * 0.41 + right * (0.19 * side),
                    UP,
                    0.026,
                    GREEN,
                );
            }
            if axis == Axis::Forward {
                let p = head.p + direction * 2.;
                // The ticks stay fixed in the room while the reticle follows the headset.
                for n in 0..72 {
                    let (s, c) = (n as f32 * std::f32::consts::TAU / 72.).sin_cos();
                    let normal = V(s, 0., -c);
                    let tick = head.p + normal * 2.2 - UP * 0.24;
                    let h = if n % 9 == 0 {
                        0.095
                    } else if n % 3 == 0 {
                        0.06
                    } else {
                        0.03
                    };
                    stroke(
                        d,
                        tick,
                        tick - UP * h,
                        normal,
                        0.01,
                        if n == 0 { GREEN } else { MUTED },
                    );
                }
                for side in [-1., 1.] {
                    for v in [right, UP] {
                        stroke(
                            d,
                            p + v * (side * 0.025),
                            p + v * (side * 0.10),
                            direction,
                            0.009,
                            GREEN,
                        );
                    }
                }
            }
        }
        let instruction = if axis == Axis::Floor && grip.is_some() && preview.is_none() {
            label = "Floor outside the adjustment range".into();
            "Move the controller closer to the ground".into()
        } else if preview.is_none() {
            label = if axis == Axis::Floor {
                format!("Bring the {side} controller into view")
            } else {
                "Face straight ahead".into()
            };
            "Waiting for tracking".into()
        } else if !armed {
            format!("Release the {side} trigger")
        } else if axis == Axis::Floor {
            format!("Touch the floor and press the {side} trigger to save")
        } else {
            format!("Face forward and press the {side} trigger to save")
        };
        d.gaze_panel(head, |d| {
            round(d, 153., 248., 894., 204., 24., -0.02, DARK);
            mid(
                d,
                174.,
                274.,
                39.,
                852.,
                if preview.is_some() { GREEN } else { WHITE },
                &label,
            );
            mid(d, 174., 336., 31., 852., WHITE, &instruction);
            mid(d, 174., 394., 25., 852., MUTED, "Menu or B to cancel");
        });
    }
}

#[test]
fn forward_uses_horizontal_heading_even_after_a_previous_calibration() {
    let current = Calibration {
        floor: -0.19,
        yaw: 130f32.to_radians(),
        center: [0.8, -0.7],
        tips: [None; 2],
    };
    let head = camera::aim(V(0.2, 1.67, -0.1), V(-1., -0.8, 0.1));
    let calibrated = current
        .facing(crate::controllers::compose(current.transform(), head))
        .unwrap();
    let loaded = Calibration::load(&calibrated.value());
    let transformed = crate::controllers::compose(loaded.transform(), head);
    let V(x, y, z) = transformed.dir(V::FRONT);
    assert!(x.abs() < 1e-5 && z < 0. && (y - head.dir(V::FRONT).1).abs() < 1e-5);
    assert!((transformed.p.1 - 1.86).abs() < 1e-5);
    assert!(transformed.p.0.abs() < 1e-5 && transformed.p.2.abs() < 1e-5);
    assert!(loaded.facing(camera::aim(head.p, V(0., -1., 0.))).is_none());
}

#[test]
fn pivot_finds_the_controller_end_and_rejects_bad_motion() {
    let tip = V(0.012, -0.031, 0.094);
    let contact = V(0.3, -0.07, -0.4);
    // The controller stands on its end and leans by "tilt" toward each heading.
    let pose = |heading: f32, tilt: f32, slip: V| {
        let (s, c) = heading.sin_cos();
        let up = V(tilt.sin() * c, tilt.cos(), tilt.sin() * s);
        let mut pose = camera::aim(V::ZERO, up);
        pose.p = contact + slip - pose.dir(tip);
        pose
    };
    let capture = |tilt: f32, line: bool, slip: f32| {
        let mut capture = TipCapture::default();
        for i in 0..240 {
            let turn = i as f32 / 240. * std::f32::consts::TAU;
            let noise = V((i * 7 % 5) as f32 - 2., (i * 3 % 5) as f32 - 2., 0.) * 0.0005;
            let slip = noise + V(slip * i as f32 / 240., 0., 0.);
            capture.add(if line {
                pose(0., tilt * turn.sin(), slip)
            } else {
                pose(turn, tilt * (0.8 + 0.2 * (turn * 3.).sin()), slip)
            });
        }
        capture
    };
    let found = capture(0.5, false, 0.).finish().ok().unwrap();
    assert!((found.tip - tip).len() < 0.002, "{:?}", found.tip);
    assert!((found.contact - contact).len() < 0.002);
    assert!(capture(0.08, false, 0.).finish().is_err());
    assert!(capture(0.5, true, 0.).finish().is_err());
    assert!(capture(0.5, false, 0.1).finish().is_err());
    let view = Calibration {
        tips: [None, Some(found.tip)],
        ..Default::default()
    };
    let loaded = Calibration::load(&view.value());
    assert!(loaded.tips[0].is_none() && (loaded.tips[1].unwrap() - found.tip).len() < 1e-6);
}
