use super::*;

impl App {
    pub(in crate::app) fn pause_menu(&mut self, b: &mut Button<'_>) {
        let song = &self.songs[self.filter[self.sel]];
        let diff = &song.diffs[self.diff];
        let back = self.replay_return_label();
        // Changed practice settings continue here as a new run.
        let changed = self.practice_changed();
        let d = &mut self.draw;
        if let Some(path) = song.cover.as_deref() {
            self.covers.update(d, &[path]);
        }
        let movie = self.movie.as_ref();
        let duration = movie.map_or(self.duration, Movie::end).max(0.1);
        let t = self.time.clamp(0., duration);
        let y = if movie.is_some() { 19. } else { 68. };
        // Keep the primary controls in one row, within reach of either pointer.
        round(d, 108., y, 984., 490., 32., -0.033, DARK);
        gradient(d, [144., y + 95., 912., 2.], 1., -0.016, ACCENT, SURFACE);
        for x in [158., 177.] {
            round(d, x, y + 35., 10., 32., 4., 0.002, GREEN);
        }
        label(
            d,
            210.,
            y + 24.,
            42.,
            540.,
            WHITE,
            if movie.is_some() {
                "Replay paused"
            } else {
                "Paused"
            },
        );
        if self.vr {
            mirror(d, b, 824., y + 21., 223., 57., self.prefs.mirror);
        }
        cover(d, &self.covers, song, 153., y + 124., 178.);
        line(d, 365., y + 119., 39., 679., WHITE, &song.title);
        line(d, 365., y + 173., 25., 675., MUTED, &song.artist);
        let w = (d.measure(mode_name(mode(&diff.label)), 22.) + 39.).clamp(133., 312.);
        pill(
            d,
            365.,
            y + 212.,
            w,
            41.,
            MUTED,
            mode_name(mode(&diff.label)),
        );
        pill(
            d,
            378. + w,
            y + 212.,
            198.,
            41.,
            GREEN,
            difficulty(&diff.label),
        );
        let bar = 504.;
        mid(d, 349., y + 267., 22., 85., WHITE, &clock(t));
        if movie.is_some() {
            b(
                d,
                444.,
                y + 257.,
                bar,
                53.,
                "",
                false,
                Action::Track(Track::Replay, t / duration),
            );
        } else {
            round(d, 444., y + 279., bar, 9., 4., 0.002, SURFACE);
            round(d, 444., y + 279., bar * t / duration, 9., 4., 0.006, GREEN);
        }
        mid(d, 960., y + 267., 22., 85., MUTED, &clock(duration));
        b(
            d,
            153.,
            y + 361.,
            256.,
            88.,
            if movie.is_some() { back } else { "Menu" },
            false,
            Action::Back,
        );
        b(
            d,
            427.,
            y + 361.,
            256.,
            88.,
            "Restart",
            false,
            Action::Start,
        );
        let resume = if changed {
            "Apply and resume"
        } else {
            "Resume"
        };
        b(d, 701., y + 361., 346., 88., resume, true, Action::Pause);
        if let Some(m) = movie {
            let extra = if m.profile.is_some() { 0. } else { 63. };
            b(
                d,
                112.,
                529.,
                145. + extra,
                60.,
                "−10 sec",
                false,
                Action::Scrub(-10),
            );
            b(
                d,
                269. + extra,
                529.,
                145. + extra,
                60.,
                "+10 sec",
                false,
                Action::Scrub(10),
            );
            b(
                d,
                426. + 2. * extra,
                529.,
                168. + extra,
                60.,
                &format!("Speed {}×", m.speed),
                false,
                Action::Rate,
            );
            b(
                d,
                606. + 3. * extra,
                529.,
                230. + extra,
                60.,
                if m.fixed {
                    "Fixed camera"
                } else {
                    "Head camera"
                },
                m.fixed,
                Action::View,
            );
            if m.profile.is_some() {
                b(
                    d,
                    848.,
                    529.,
                    240.,
                    60.,
                    if self.embedded {
                        "Replay HSV"
                    } else {
                        "My HSV"
                    },
                    self.embedded,
                    Action::Style,
                );
            }
        }
        // Both extra controls share one centered row during a run.
        let practice = movie.is_none();
        if practice {
            b(
                d,
                if self.vr { 245. } else { 427. },
                570.,
                346.,
                58.,
                if self.training {
                    "Practice settings"
                } else {
                    "Practice from here"
                },
                false,
                if self.training {
                    Action::Options(Section::Practice)
                } else {
                    Action::PracticeHere
                },
            );
        }
        if self.vr {
            b(
                d,
                if practice { 609. } else { 427. },
                if movie.is_some() { 600. } else { 570. },
                346.,
                58.,
                "Reset view",
                false,
                Action::ResetView,
            );
        }
        mid(d, 90., 665., 19., 1020., HANDS[0], &self.error);
    }
}
