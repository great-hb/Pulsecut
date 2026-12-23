use super::*;
use scores::digits;
use serde_json::json;

impl App {
    pub(in crate::app) fn controllers_menu(&mut self, b: &mut Button<'_>) {
        let d = &mut self.draw;
        let e = &self.controllers;
        let cfg = &e.draft;
        brand(d);
        mid(d, 267., 20., 30., 660., WHITE, "Controller offsets");
        pill(
            d,
            935.,
            20.,
            232.,
            44.,
            GREEN,
            if cfg.model.is_empty() {
                "Custom"
            } else {
                &cfg.model
            },
        );
        toggle(
            d,
            b,
            [36., 95., 681., 58.],
            "Grip offsets",
            cfg.enabled,
            Action::Tweak(Edit::Toggle),
        );
        b(
            d,
            729.,
            95.,
            155.,
            58.,
            "",
            false,
            Action::Tweak(Edit::Step),
        );
        line(d, 745., 111., 21., 59., MUTED, "Step");
        mid(
            d,
            803.,
            109.,
            23.,
            77.,
            GREEN,
            &controllers::STEPS[e.step].to_string(),
        );
        b(
            d,
            896.,
            95.,
            270.,
            58.,
            "Import EasyOffset",
            false,
            Action::Tweak(Edit::Import),
        );
        for (i, side) in ["Left hand", "Right hand"].into_iter().enumerate() {
            let x = 36. + i as f32 * 579.;
            let accent = if i == 0 { [1., 0.48, 0.58, 1.] } else { ACCENT };
            round(d, x, 173., 551., 416., 15., -0.01, SLAB);
            line(d, x + 18., 186., 26., 350., accent, side);
            b(
                d,
                x + 404.,
                179.,
                132.,
                43.,
                "Reset",
                false,
                Action::Tweak(Edit::Zero(i)),
            );
            for (j, field) in controllers::LABELS.iter().enumerate() {
                let y = 231. + j as f32 * 49. + (j / 3) as f32 * 5.;
                if j == 3 || j == 6 {
                    rect(d, x + 18., y - 5., 515., 1., 0., HAIRLINE);
                }
                line(d, x + 18., y + 9., 21., 166., WHITE, field);
                for (dx, step, title) in [(181., -1, "−"), (462., 1, "+")] {
                    b(
                        d,
                        x + dx,
                        y,
                        74.,
                        44.,
                        title,
                        false,
                        Action::Tweak(Edit::Adjust(i, j, step)),
                    );
                }
                let value = cfg.hands[i][j];
                let formatted = format!("{value:+.5}");
                let value = if value == 0. {
                    "0"
                } else {
                    formatted.trim_end_matches('0').trim_end_matches('.')
                };
                mid(d, x + 260., y + 9., 21., 143., WHITE, value);
                mid(
                    d,
                    x + 401.,
                    y + 10.,
                    19.,
                    54.,
                    MUTED,
                    if (3..6).contains(&j) { "°" } else { "cm" },
                );
            }
        }
        let dirty = e.changed();
        let message = if e.message.is_empty() && dirty {
            "Unsaved changes"
        } else {
            &e.message
        };
        label_lines(
            d,
            46.,
            617.,
            19.,
            680.,
            if e.failed { HANDS[0] } else { MUTED },
            message,
            2,
        );
        b(
            d,
            757.,
            608.,
            188.,
            61.,
            if dirty { "Discard" } else { "Back" },
            false,
            Action::Back,
        );
        b(
            d,
            958.,
            608.,
            208.,
            61.,
            "Save",
            dirty,
            if dirty {
                Action::Tweak(Edit::Save)
            } else {
                Action::None
            },
        );
    }
    pub(in crate::app) fn exit_menu(&mut self, b: &mut Button<'_>) {
        let d = &mut self.draw;
        header(d, b, "Exit Pulsecut", "Cancel");
        b(d, 237., 301., 726., 83., "Quit", false, Action::Quit);
        b(
            d,
            237.,
            404.,
            726.,
            83.,
            "Exit and launch Beat Saber",
            false,
            Action::Launch,
        );
        label_lines(d, 98., 551., 22., 1004., HANDS[0], &self.error, 3);
    }
    pub(super) fn replay_return_label(&self) -> &'static str {
        match self.replay_origin {
            Some(Page::Hub) if self.hub.tab == hub::REPLAYS => "Replays",
            Some(Page::Hub) if self.boards.in_detail() => "Score details",
            Some(Page::Results) => "Results",
            _ => "Song library",
        }
    }
    pub(in crate::app) fn opening_menu(&mut self, b: &mut Button<'_>) {
        let busy = self.hub.busy() || self.pending_movie.is_some();
        let d = &mut self.draw;
        header(d, b, "Replay", if busy { "Cancel" } else { "Back" });
        Icon::Replay.draw(d, 600., 231., 80., if busy { GREEN } else { MUTED });
        if busy {
            mid(d, 80., 320., 31., 1040., WHITE, &self.hub.status);
        } else {
            mid(d, 98., 307., 32., 1004., WHITE, "Couldn’t open replay");
            label_lines(d, 124., 384., 23., 952., MUTED, &self.hub.status, 4);
        }
    }
    pub(in crate::app) fn results_menu(&mut self, b: &mut Button<'_>) {
        let back = self.replay_return_label();
        let g = self.game.as_ref().unwrap();
        let s = &g.score;
        let song = &self.songs[self.filter[self.sel]];
        let m = self.movie.as_ref();
        let title = if m.is_some() {
            "Replay complete"
        } else if g.failed() {
            "Run failed"
        } else if g.m.auto {
            "Autoplay complete"
        } else if self.start != 0 {
            "Practice complete"
        } else {
            "Level clear"
        };
        let d = &mut self.draw;
        let accent = if g.failed() && m.is_none() {
            [1., 0.49, 0.46, 1.]
        } else {
            GREEN
        };
        brand(d);
        mid(d, 271., 14., 39., 658., accent, title);
        if let Some(art) = song.cover.as_deref() {
            self.covers.update(d, &[art]);
        }
        cover(d, &self.covers, song, 49., 107., 146.);
        line(d, 223., 113., 30., 608., WHITE, &song.title);
        line(d, 223., 159., 22., 617., MUTED, &song.artist);
        let diff = &song.diffs[self.diff].label;
        pill(d, 220., 201., 212., 45., WHITE, mode_name(mode(diff)));
        pill(d, 443., 201., 195., 45., GREEN, difficulty(diff));
        let max = self.chart.as_ref().unwrap().max_score;
        let raw = s.raw;
        let best = digits(&json!(if m.is_some() { raw } else { s.adjusted(g.m) }));
        mid(
            d,
            835.,
            105.,
            21.,
            316.,
            MUTED,
            if m.is_some() {
                if m.is_some_and(|m| m.source == "Pulsecut") {
                    "Simulated base"
                } else {
                    "Recorded base"
                }
            } else {
                "Score"
            },
        );
        mid(d, 824., 130., 53., 338., WHITE, &best);
        mid(
            d,
            830.,
            199.,
            33.,
            326.,
            GREEN,
            &format!("{:.2}%", 100. * raw as f64 / max.max(1) as f64),
        );
        // With nothing to show below them, the cards and totals fill the page.
        let roomy = self.error.is_empty();
        let (h, name_y, name_size, value_y, value_size) = if roomy {
            (136., 301., 24., 337., 46.)
        } else {
            (97., 288., 21., 318., 36.)
        };
        for (i, (name, value)) in [
            ("Best combo", s.best),
            ("Misses", s.missed),
            ("Bad cuts", s.bad),
            ("Bombs", s.hazards),
            ("Walls", s.walls),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 48. + i as f32 * 223.;
            round(d, x, 279., 211., h, 14., 0., SLAB);
            mid(d, x, name_y, name_size, 211., MUTED, name);
            mid(
                d,
                x,
                value_y,
                value_size,
                211.,
                if i == 0 {
                    GREEN
                } else if value == 0 {
                    WHITE
                } else {
                    GOLD
                },
                &value.to_string(),
            );
        }
        let mut stats = [
            ("Base", digits(&json!(raw))),
            ("Multiplier", format!("{}%", g.m.factor(s.depleted))),
            ("Maximum", digits(&json!(max))),
            ("Energy", format!("{:.0}%", s.energy * 100.)),
        ];
        if let Some(movie) = m {
            stats[0] = if movie.source == "Pulsecut" {
                ("Recorded", digits(&json!(movie.saved(self.time))))
            } else {
                (
                    "Duration",
                    format!("{}:{:02}", movie.end() as u32 / 60, movie.end() as u32 % 60),
                )
            };
            stats[1] = ("Source", movie.source.to_owned());
        }
        // One strip under the cards with the same outer edges.
        let (y, h, name_y, name_size, value_y, value_size) = if roomy {
            (429., 136., 459., 23., 493., 34.)
        } else {
            (388., 80., 398., 20., 423., 26.)
        };
        round(d, 48., y, 1103., h, 14., 0., SLAB);
        for (i, (k, v)) in stats.into_iter().enumerate() {
            let w = 1103. / 4.;
            let x = 48. + i as f32 * w;
            if i > 0 {
                round(d, x - 0.75, y + 16., 1.5, h - 32., 0.75, 0.002, HAIRLINE);
            }
            mid(d, x + 4., name_y, name_size, w - 8., MUTED, k);
            mid(d, x + 4., value_y, value_size, w - 8., WHITE, &v);
        }
        if !self.error.is_empty() {
            label_lines(d, 56., 492., 20., 1088., HANDS[0], &self.error, 2);
        }
        let watch = m.is_none() && self.last_recording.is_some();
        b(
            d,
            48.,
            589.,
            if watch { 305. } else { 514. },
            76.,
            back,
            false,
            Action::Back,
        );
        if watch {
            b(
                d,
                366.,
                589.,
                375.,
                76.,
                "Watch replay",
                false,
                Action::WatchLast,
            );
        }
        let x = if watch { 755. } else { 577. };
        b(
            d,
            x,
            589.,
            1151. - x,
            76.,
            if m.is_some() {
                "Watch again"
            } else {
                "Play again"
            },
            true,
            Action::Start,
        );
    }
}

impl App {
    pub(in crate::app) fn score_menu(&mut self, b: &mut Button<'_>, mouse: (f32, f32)) {
        if self.boards.in_detail() {
            brand(&mut self.draw);
            self.boards.draw_detail(&mut self.draw, &self.hub, b, mouse);
        } else {
            self.opening_menu(b);
        }
    }
}
