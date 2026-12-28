use super::*;

/// The left edge and the distance of equal buttons across the pause panel.
fn share(count: usize) -> (f32, f32) {
    // One button alone stays in the middle.
    let pitch = (906. / count as f32).min(453.);
    (606. - pitch * count as f32 * 0.5, pitch)
}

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
        // A replay has its own row of controls, and the headset adds another one.
        let (y, h) = if movie.is_some() && self.vr {
            (19., 637.)
        } else {
            (68., 565.)
        };
        library::surface(d, 108., y, 984., h, GREEN);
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
            let count = if m.profile.is_some() { 5 } else { 4 };
            let (left, pitch) = share(count);
            let speed = format!("Speed {}×", m.speed);
            let camera = if m.fixed { "Fixed view" } else { "Head view" };
            let style = if self.embedded {
                "Replay HSV"
            } else {
                "My HSV"
            };
            for (i, (title, active, a)) in [
                ("−10 sec", false, Action::Scrub(-10)),
                ("+10 sec", false, Action::Scrub(10)),
                (&speed, false, Action::Rate),
                (camera, m.fixed, Action::View),
                (style, self.embedded, Action::Style),
            ]
            .into_iter()
            .take(count)
            .enumerate()
            {
                let x = left + pitch * i as f32;
                b(d, x, y + 470., pitch - 12., 58., title, active, a);
            }
        }
        let run = movie.is_none();
        let top = y + if run { 469. } else { 541. };
        let (mut x, pitch) = share(usize::from(run) + 2 * usize::from(self.vr));
        if run {
            let (title, a) = if self.training {
                ("Practice settings", Action::Options(Section::Practice))
            } else {
                ("Practice from here", Action::PracticeHere)
            };
            b(d, x, top, pitch - 12., 60., title, false, a);
            x += pitch;
        }
        if self.vr {
            b(
                d,
                x,
                top,
                pitch - 12.,
                60.,
                "Reset view",
                false,
                Action::ResetView,
            );
            mirror(d, b, x + pitch, top, pitch - 12., 60., self.prefs.mirror);
        }
        mid(d, 90., 665., 19., 1020., HANDS[0], &self.error);
    }
}
