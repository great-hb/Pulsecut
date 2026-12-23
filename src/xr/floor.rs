//! Recover changes in the runtime's floor, then apply the user's view calibration.
use super::*;

struct Change {
    time: i64,
    space: i32,
    delta: Option<f32>,
}

#[derive(Default)]
pub(super) struct Floor {
    pub(super) space: i32,
    // Height of the game's floor in the current, uncorrected reference space.
    y: f32,
    manual: Pose,
    pending: Vec<Change>,
    started: bool,
    local_y: Option<f32>,
    last_sample: Option<i64>,
    recover_until: i64,
    estimate: Option<(i64, f32)>,
}

impl Floor {
    pub(super) fn queue(&mut self, event: &XrEventDataReferenceSpaceChangePending) {
        let space = event.reference_space_type;
        if space != self.space && space != XR_REFERENCE_SPACE_TYPE_LOCAL {
            return;
        }
        let time = event.change_time;
        // poseInPreviousSpace is undefined when poseValid is false.
        let delta = (event.pose_valid != 0)
            .then(|| event.pose_in_previous_space.position.y)
            .filter(|y| y.is_finite());
        let i = self.pending.partition_point(|e| e.time <= time);
        self.pending.insert(i, Change { time, space, delta });
    }

    pub(super) fn interrupted(&mut self) {
        self.last_sample = None;
    }

    pub(super) fn frame(&mut self, time: i64, tracked: bool, local_y: Option<f32>) {
        // An event can arrive several frames before its new poses take effect.
        let due = self.pending.partition_point(|e| e.time <= time);
        for change in self.pending.drain(..due) {
            if !self.started {
                continue;
            }
            let delta = if change.space == self.space {
                let Some(delta) = change.delta else {
                    // Try the independent LOCAL origin once tracking is back.
                    self.last_sample = None;
                    continue;
                };
                delta
            } else {
                // A change to LOCAL alone invalidates the old comparison.
                0.
            };
            // We poll before xrWaitFrame. If an event arrived during that
            // wait, replace any estimate made from the already changed pose.
            if let Some((at, shift)) = self.estimate.take() {
                if change.time <= at {
                    self.y -= shift;
                }
            }
            // A new origin above the old one lowers every raw pose.
            self.y -= delta;
            self.local_y = None;
            self.recover_until = 0;
        }
        if !tracked {
            self.interrupted();
            return;
        }
        self.started = true;
        let Some(y) = local_y.filter(|y| y.is_finite()) else {
            self.interrupted();
            return;
        };
        // Some runtimes resume rendering before the floor has settled. Only
        // compare fixed origins across an interruption, never the user's head.
        if self.local_y.is_some()
            && self
                .last_sample
                .map_or(true, |last| time - last > 250_000_000)
        {
            self.recover_until = time.saturating_add(1_500_000_000);
            self.estimate = None;
        }
        self.last_sample = Some(time);
        if let Some(before) = self.local_y {
            if time <= self.recover_until {
                let shift = y - before;
                if !(0.02..=2.).contains(&shift.abs()) {
                    return;
                }
                self.y += shift;
                self.estimate = Some((time, self.estimate.map_or(shift, |(_, old)| old + shift)));
            }
        }
        self.local_y = Some(y);
    }

    pub(super) fn pose(&self, mut pose: Pose) -> Pose {
        pose.p.1 -= self.y;
        crate::controllers::compose(self.manual, pose)
    }

    fn reset_floor(&mut self) {
        self.y = 0.;
        self.local_y = None;
        self.estimate = None;
        self.recover_until = 0;
    }
}

impl Xr {
    pub fn floor_source(&self) -> &'static str {
        match self.floor.space {
            XR_REFERENCE_SPACE_TYPE_STAGE => "STAGE",
            XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT => "LOCAL_FLOOR",
            _ => "LOCAL (estimated)",
        }
    }

    pub fn set_view(&mut self, manual: Pose, restore: bool) {
        self.floor.manual = manual;
        if restore {
            self.floor.reset_floor();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const STAGE: i32 = XR_REFERENCE_SPACE_TYPE_STAGE;
    const LOCAL: i32 = XR_REFERENCE_SPACE_TYPE_LOCAL;
    const MS: i64 = 1_000_000;

    fn event(space: i32, ms: i64, delta: Option<f32>) -> XrEventDataReferenceSpaceChangePending {
        let mut pose = identity_pose();
        pose.position = XrVector3f {
            x: 2.,
            y: delta.unwrap_or(0.81),
            z: -3.,
        };
        XrEventDataReferenceSpaceChangePending {
            ty: XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING,
            next: null(),
            session: null_mut(),
            reference_space_type: space,
            change_time: ms * MS,
            pose_valid: u32::from(delta.is_some()),
            pose_in_previous_space: pose,
        }
    }

    fn stage() -> Floor {
        let mut f = Floor {
            space: STAGE,
            ..Default::default()
        };
        f.frame(10 * MS, true, Some(1.22));
        f
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn reference_change_matches_openxr_abi() {
        use std::mem::{offset_of, size_of};
        type Event = XrEventDataReferenceSpaceChangePending;
        assert_eq!(size_of::<Event>(), 72);
        assert_eq!(offset_of!(Event, reference_space_type), 24);
        assert_eq!(offset_of!(Event, change_time), 32);
        assert_eq!(offset_of!(Event, pose_valid), 40);
        assert_eq!(offset_of!(Event, pose_in_previous_space), 44);
    }

    #[test]
    fn floor_change_is_timed_once_and_preserves_vertical_spacing() {
        let mut f = stage();
        f.queue(&event(STAGE, 50, Some(-0.1)));
        f.queue(&event(STAGE, 30, Some(0.3)));
        f.queue(&event(
            XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT,
            20,
            Some(0.9),
        ));
        f.frame(29 * MS, true, Some(1.22));
        assert_eq!(f.y, 0.);
        f.frame(30 * MS, true, Some(0.92));
        for y in [1.35, 0.82, 0.77] {
            let raw = Pose {
                p: V(0.14, y, -0.7),
                ..Default::default()
            };
            let corrected = f.pose(raw);
            assert_eq!(corrected.p, V(0.14, y + 0.3, -0.7));
            assert_eq!(corrected.q, raw.q);
        }
        f.frame(51 * MS, true, Some(1.02));
        f.frame(60 * MS, true, Some(1.02));
        assert!((f.y + 0.2).abs() < 0.0001);
    }

    #[test]
    fn sleep_and_invalid_delta_wait_for_reliable_fixed_origins() {
        let mut f = stage();
        f.queue(&event(STAGE, 20, None));
        f.frame(20 * MS, false, Some(0.3));
        f.frame(1000 * MS, true, None);
        f.frame(1010 * MS, true, Some(1.221));
        assert_eq!(f.y, 0.);
        f.frame(1120 * MS, true, Some(1.52));
        assert!((f.y - 0.3).abs() < 0.0001);
        f.frame(5500 * MS, true, Some(1.22));
        assert!(f.y.abs() < 0.0001);
    }

    #[test]
    fn late_floor_event_replaces_estimate_and_local_recenter_does_not_move_floor() {
        for (space, expected) in [(STAGE, -0.31), (LOCAL, 0.)] {
            let mut f = stage();
            f.interrupted();
            f.frame(30 * MS, true, Some(0.92));
            assert!((f.y + 0.3).abs() < 0.0001);
            f.queue(&event(space, 25, Some(0.31)));
            f.frame(40 * MS, true, Some(0.92));
            assert!((f.y - expected).abs() < 0.0001);
        }
    }

    #[test]
    fn manual_adjustment_survives_wake_and_reset_uses_current_runtime_floor() {
        let mut f = stage();
        f.manual.p.1 = -0.01;
        f.queue(&event(LOCAL, 20, None));
        f.queue(&event(STAGE, 20, None));
        f.frame(20 * MS, false, None);
        f.frame(500 * MS, true, Some(1.7));
        assert_eq!(f.pose(Pose::default()).p.1, -0.01);
        f.frame(1500 * MS, true, Some(1.5));
        assert!((f.pose(Pose::default()).p.1 - 0.19).abs() < 0.0001);
        f.manual = Pose::default();
        f.reset_floor();
        f.frame(1510 * MS, true, Some(1.7));
        assert_eq!(f.y, 0.);
    }
}
