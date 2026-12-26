use super::*;
use serde_json::json;

type Rgb = [u8; 3];
type Palette = [Rgb; 3];

const PRESETS: [(&str, Palette); 4] = [
    ("Classic", [[192, 12, 24], [0, 100, 203], [255, 48, 48]]),
    ("Sunset", [[255, 105, 32], [146, 80, 255], [255, 186, 125]]),
    ("Lagoon", [[246, 59, 131], [0, 207, 186], [150, 231, 255]]),
    ("Aurora", [[156, 101, 255], [114, 222, 63], [195, 176, 255]]),
];
const SWATCHES: [Rgb; 12] = [
    [228, 28, 48],
    [255, 99, 27],
    [255, 191, 35],
    [142, 219, 50],
    [0, 200, 128],
    [0, 209, 215],
    [14, 155, 255],
    [53, 91, 229],
    [151, 83, 255],
    [239, 65, 160],
    [130, 136, 150],
    [255; 3],
];

fn color([r, g, b]: Rgb) -> C {
    [r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.]
}

pub(in crate::app) struct Colors {
    profile: Option<[C; 2]>,
    custom: [Option<Rgb>; 3],
    fill: bool,
    glow: bool,
    acc_on: bool,
    /// Accuracy points covered by the dot, from 10 to 15. Kept while the dot is off.
    acc_dot: u8,
    acc_outline: bool,
    pub(super) target: usize,
}

impl Colors {
    pub(super) fn load(v: &Value) -> Self {
        let points = |key: &str| {
            v[key]
                .as_u64()
                .filter(|v| (10..=15).contains(v))
                .map(|v| v as u8)
        };
        Self {
            profile: crate::library::hand_colors(),
            custom: std::array::from_fn(|i| serde_json::from_value(v["rgb"][i].clone()).ok()),
            fill: v["fillWalls"] == true,
            glow: v["arrowGlow"] != false,
            acc_on: points("accDot").is_some(),
            acc_dot: points("accDot").or(points("accDotScore")).unwrap_or(15),
            acc_outline: v["accDotOutline"] == true,
            target: 0,
        }
    }
    pub(super) fn value(&self) -> Value {
        let dot = if self.acc_on { self.acc_dot } else { 0 };
        json!({"rgb": self.custom, "fillWalls": self.fill, "arrowGlow": self.glow, "accDot": dot, "accDotScore": self.acc_dot, "accDotOutline": self.acc_outline})
    }
    fn defaults(&self) -> Palette {
        let hands = self
            .profile
            .map(|c| c.map(|[r, g, b, _]| [r, g, b]))
            .unwrap_or(crate::scene::notes::NOTE_COLORS);
        let [left, right] = hands.map(|c| c.map(|v| (v * 255.).round() as u8));
        [left, right, [255; 3]]
    }
    fn palette(&self) -> Palette {
        let default = self.defaults();
        std::array::from_fn(|i| self.custom[i].unwrap_or(default[i]))
    }
    pub(in crate::app) fn apply(&self, d: &mut Draw) {
        let [left, right, wall] = self.palette().map(color);
        d.scheme = if self.custom[..2] == [None, None] {
            self.profile
        } else {
            Some([left, right])
        };
        d.wall_color = wall;
        d.fill_walls = self.fill;
        d.arrow_glow = self.glow;
        d.accuracy_outline = self.acc_outline;
        d.accuracy_dot = self
            .acc_on
            .then(|| crate::game::accuracy_radius(self.acc_dot));
    }
    pub(super) fn change(&mut self, change: Setting) {
        use Setting::*;
        match change {
            Preset(0) => self.custom = [None; 3],
            Preset(i) => self.custom = PRESETS[i - 1].1.map(Some),
            Swatch(rgb) => self.custom[self.target] = Some(rgb),
            Channel(i, value) => {
                let mut rgb = self.palette()[self.target];
                rgb[i] = value;
                self.custom[self.target] = Some(rgb);
            }
            SwapHands => {
                let [left, right, _] = self.palette();
                self.custom[0] = Some(right);
                self.custom[1] = Some(left);
            }
            FillWalls => self.fill ^= true,
            ArrowGlow => self.glow ^= true,
            AccDotOn => self.acc_on ^= true,
            AccDot(points) => {
                self.acc_on = true;
                self.acc_dot = points;
            }
            AccDotOutline => self.acc_outline ^= true,
            _ => unreachable!(),
        }
    }

    pub(in crate::app) fn menu(&self, d: &mut Draw, b: &mut Button<'_>, left: f32) {
        use Action::Set;
        use Setting::*;
        let palette = self.palette();
        let default = self.defaults();
        let presets = std::iter::once(("Default", default)).chain(PRESETS);
        for (i, (name, colors)) in presets.enumerate() {
            let x = left + i as f32 * 192.;
            let active = if i == 0 {
                palette == default
            } else {
                palette != default && colors == palette
            };
            b(d, x, 96., 182., 58., "", active, Set(Preset(i)));
            for (j, rgb) in colors.into_iter().enumerate() {
                round(
                    d,
                    x + 12. + j as f32 * 20.,
                    114.,
                    17.,
                    22.,
                    5.,
                    0.009,
                    color(rgb),
                );
            }
            mid(
                d,
                x + 74.,
                113.,
                22.,
                102.,
                if active { GREEN } else { WHITE },
                name,
            );
        }
        for (i, name) in ["Left note", "Right note", "Walls"].into_iter().enumerate() {
            let x = left + i as f32 * 320.;
            let active = self.target == i;
            let [r, g, blue] = palette[i];
            b(d, x, 166., 310., 70., "", active, Set(ColorTarget(i)));
            let tint = color(palette[i]);
            round(d, x + 14., 178., 46., 46., 8., 0.008, tint);
            if i == 2 {
                round(
                    d,
                    x + 18.,
                    182.,
                    38.,
                    38.,
                    5.,
                    0.010,
                    if self.fill { shade(tint, 0.38) } else { DARK },
                );
            } else {
                let ink = if r as u32 * 3 + g as u32 * 6 + blue as u32 > 1550 {
                    INK
                } else {
                    WHITE
                };
                Icon::Up.draw(d, x + 37., 200., 28., ink);
            }
            line(
                d,
                x + 74.,
                188.,
                24.,
                125.,
                if active { GREEN } else { WHITE },
                name,
            );
            mid(
                d,
                x + 200.,
                190.,
                20.,
                100.,
                MUTED,
                &format!("#{r:02X}{g:02X}{blue:02X}"),
            );
        }
        let rgb = palette[self.target];
        for (i, swatch) in SWATCHES.into_iter().enumerate() {
            let x = left + i as f32 * 80.;
            b(d, x, 248., 70., 52., "", swatch == rgb, Set(Swatch(swatch)));
            round(d, x + 6., 254., 58., 40., 8., 0.008, color(swatch));
            if swatch == rgb {
                round(d, x + 20., 259., 30., 30., 15., 0.010, DARK);
                Icon::Check.draw(d, x + 35., 274., 21., WHITE);
            }
        }
        for (i, label) in ["Red", "Green", "Blue"].into_iter().enumerate() {
            let y = 312. + i as f32 * 56.;
            line(d, left + 6., y + 12., 23., 76., MUTED, label);
            mid(d, left + 84., y + 12., 23., 58., WHITE, &rgb[i].to_string());
            let pos = rgb[i] as f32 / 255.;
            let slide = Action::Track(Track::Color(i), pos);
            b(d, left + 150., y, 800., 50., "", false, slide);
        }
        let right = left + 481.;
        toggle(
            d,
            b,
            [left, 490., 469., 48.],
            "Fill wall faces",
            self.fill,
            Set(FillWalls),
        );
        toggle(
            d,
            b,
            [right, 490., 469., 48.],
            "Arrow and dot glow",
            self.glow,
            Set(ArrowGlow),
        );
        toggle(
            d,
            b,
            [left, 546., 252., 48.],
            "Acc dot",
            self.acc_on,
            Set(AccDotOn),
        );
        // The dot shrinks as the score goes up.
        for points in 10..=15 {
            b(
                d,
                left + 266. + (points - 10) as f32 * 70.,
                546.,
                64.,
                48.,
                &(100 + points as u32).to_string(),
                self.acc_on && points == self.acc_dot,
                Set(AccDot(points)),
            );
        }
        toggle(
            d,
            b,
            [left + 694., 546., 256., 48.],
            "Dot outline",
            self.acc_outline,
            Set(AccDotOutline),
        );
        b(
            d,
            left,
            610.,
            950.,
            56.,
            "Swap note colors",
            false,
            Set(SwapHands),
        );
    }
}

#[test]
fn acc_dot_defaults_off_and_keeps_its_score_while_off() {
    let shown = |c: &Colors| (c.acc_on, c.acc_dot);
    let mut colors = Colors::load(&json!({}));
    assert_eq!(shown(&colors), (false, 15));
    assert!(!colors.acc_outline);
    colors.change(Setting::AccDotOutline);
    colors.change(Setting::AccDot(14));
    let mut colors = Colors::load(&colors.value());
    assert!(colors.acc_outline);
    assert_eq!(shown(&colors), (true, 14));
    colors.change(Setting::AccDotOn);
    assert_eq!(colors.value()["accDot"], 0);
    let mut colors = Colors::load(&colors.value());
    assert_eq!(shown(&colors), (false, 14));
    colors.change(Setting::AccDotOn);
    assert_eq!(shown(&colors), (true, 14));
    assert_eq!(shown(&Colors::load(&json!({"accDot": 900}))), (false, 15));
}
#[test]
fn arrow_glow_defaults_on_and_survives_restart() {
    let mut colors = Colors::load(&json!({}));
    assert!(colors.glow);
    colors.change(Setting::ArrowGlow);
    assert!(!Colors::load(&colors.value()).glow);
}
