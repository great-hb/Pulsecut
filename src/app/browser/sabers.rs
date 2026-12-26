use super::*;
use crate::scene::hologram::Hologram;

/// Darker than the panels, so that a trail stands out.
const STAGE: C = [0.017, 0.028, 0.057, 1.];

#[derive(Clone, Copy)]
pub(in crate::app) enum Adjust {
    Page(bool),
    Value(usize, i32),
    Reset,
}

impl App {
    pub(in crate::app) fn adjust_saber(&mut self, change: Adjust) {
        let model = &mut self.prefs.model;
        let t = &mut model.trail;
        let s = &mut model.saber;
        match change {
            Adjust::Page(page) => {
                self.library.model_page = page;
                return;
            }
            Adjust::Reset => {
                *model = Default::default();
                self.prefs.trail_override = false;
                if let Some((length, width)) = self.draw.model_trail {
                    model.trail.length = length;
                    model.trail.width = width;
                }
                self.prefs.trails = true;
            }
            Adjust::Value(k, step) => {
                let v = step as f32;
                if self.library.model_page {
                    match k {
                        0 => s.scale[2] = (s.scale[2] + v * 0.05).clamp(0.25, 2.),
                        1 => {
                            s.scale[0] = (s.scale[0] + v * 0.1).clamp(0.1, 3.);
                            s.scale[1] = s.scale[0];
                        }
                        2 => s.position[2] = (s.position[2] + v * 0.005).clamp(-0.5, 0.5),
                        3 => s.rotation[2] = (s.rotation[2] + v * 5.).clamp(-180., 180.),
                        _ => s.tint = [[(s.tint[0][0] + v * 0.1).clamp(0.1, 2.); 3]; 2],
                    }
                } else {
                    if k <= 1 {
                        self.prefs.trail_override = true;
                    }
                    match k {
                        0 => t.length = (t.length + v).clamp(1., 100.),
                        1 => t.width = (t.width + 0.005 * v).clamp(0.005, 2.),
                        2 => t.opacity = (t.opacity + 0.05 * v).clamp(0., 2.),
                        3 => {
                            t.granularity = t
                                .granularity
                                .saturating_add_signed(step as isize * 5)
                                .clamp(16, 192)
                        }
                        5 => t.offset = (t.offset + 0.005 * v).clamp(-1., 1.),
                        _ => {
                            t.sampling_frequency = (t.sampling_frequency + 5. * v).clamp(15., 240.)
                        }
                    }
                }
            }
        }
        self.trails.clear();
        if self.library.model_page || matches!(change, Adjust::Reset) {
            if let Err(e) = self.draw.update_saber(&model.saber) {
                self.error = e.to_string();
            }
        }
        self.save_prefs();
    }
    pub(super) fn saber_wing(&mut self, b: &mut Button<'_>, x: f32, w: f32) {
        const CONTROLS: f32 = 440.;
        let d = &mut self.draw;
        let m = &self.prefs.model;
        let model = self.library.model_page;
        b(
            d,
            x,
            91.,
            CONTROLS,
            55.,
            "",
            false,
            Action::Equipment(Equipment::Saber),
        );
        line(d, x + 20., 105., 23., 80., MUTED, "Saber");
        mid(d, x + 100., 104., 25., 295., WHITE, self.saber.name());
        Icon::Right.draw(d, x + CONTROLS - 26., 118., 27., GREEN);
        b(
            d,
            x,
            155.,
            214.,
            54.,
            "Trail",
            !model,
            Action::Adjust(Adjust::Page(false)),
        );
        b(
            d,
            x + 226.,
            155.,
            214.,
            54.,
            "Model",
            model,
            Action::Adjust(Adjust::Page(true)),
        );
        let t = &m.trail;
        let s = &m.saber;
        let controls = if model {
            vec![
                ("Length", format!("{:.0}%", s.scale[2] * 100.)),
                ("Width", format!("{:.0}%", s.scale[0] * 100.)),
                ("Offset", format!("{:.1} cm", s.position[2] * 100.)),
                ("Rotation", format!("{:.0}°", s.rotation[2])),
                ("Brightness", format!("{:.0}%", s.tint[0][0] * 100.)),
            ]
        } else {
            vec![
                ("Length", format!("{:.0}", t.length)),
                ("Width", format!("{:.2} cm", 100. * t.width)),
                ("Opacity", format!("{:.0}%", 100. * t.opacity)),
                ("Granularity", t.granularity.to_string()),
                ("Sampling", format!("{:.0} Hz", t.sampling_frequency)),
                ("Trail offset", format!("{} cm", signed(t.offset * 100., 1))),
            ]
        };
        for (k, (name, text)) in controls.into_iter().enumerate() {
            let y = 217. + k as f32 * 54.;
            line(d, x + 10., y + 11., 24., 170., WHITE, name);
            b(
                d,
                x + 182.,
                y,
                68.,
                48.,
                "−",
                false,
                Action::Adjust(Adjust::Value(k, -1)),
            );
            mid(d, x + 250., y + 12., 23., 122., GREEN, &text);
            b(
                d,
                x + 372.,
                y,
                68.,
                48.,
                "+",
                false,
                Action::Adjust(Adjust::Value(k, 1)),
            );
        }
        if !model {
            toggle(
                d,
                b,
                [x, 549., CONTROLS, 52.],
                "Saber trails",
                self.prefs.trails,
                Action::Set(Setting::Trails),
            );
        }
        b(
            d,
            x,
            613.,
            CONTROLS,
            57.,
            "Reset to model defaults",
            false,
            Action::Adjust(Adjust::Reset),
        );
        let (left, w) = (x + CONTROLS + 20., w - CONTROLS - 20.);
        round(d, left, 91., w, 579., 16., 0., HAIRLINE);
        round(d, left + 2., 93., w - 4., 575., 14., 0.003, STAGE);
        d.hologram = Some(Hologram::new(d, m, [left + 25., 121., w - 50., 449.]));
    }
}
