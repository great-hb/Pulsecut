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
            b(d, x, 96., 182., 56., "", active, Set(Preset(i)));
            for (j, rgb) in colors.into_iter().enumerate() {
                round(
                    d,
                    x + 12. + j as f32 * 20.,
                    113.,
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
                112.,
                22.,
                102.,
                if active { GREEN } else { WHITE },
                name,
            );
        }
        self.mixer(d, b, left, palette);
        self.surfaces(d, b, left + 582.);
    }

    /// The color of each hand and the walls, from a swatch or mixed by hand.
    fn mixer(&self, d: &mut Draw, b: &mut Button<'_>, left: f32, palette: Palette) {
        use Action::Set;
        use Setting::*;
        const W: f32 = 518.;
        group(d, [left, 166., W + 48., 506.], "");
        let x = left + 24.;
        for (i, name) in ["Left", "Right", "Walls"].into_iter().enumerate() {
            let pitch = (W + 8.) / 3.;
            let x = x + i as f32 * pitch;
            let active = self.target == i;
            let [r, g, blue] = palette[i];
            b(d, x, 186., pitch - 8., 64., "", active, Set(ColorTarget(i)));
            let tint = color(palette[i]);
            // Center the swatch and label as a pair in each tab.
            let x = x + (pitch - 8. - 48. - d.measure(name, 22.)) * 0.5;
            round(d, x, 200., 36., 36., 7., 0.008, tint);
            if i == 2 {
                let face = if self.fill { shade(tint, 0.38) } else { DARK };
                round(d, x + 3., 203., 30., 30., 4., 0.010, face);
            } else {
                let ink = if r as u32 * 3 + g as u32 * 6 + blue as u32 > 1550 {
                    INK
                } else {
                    WHITE
                };
                Icon::Up.draw(d, x + 18., 218., 23., ink);
            }
            let ink = if active { GREEN } else { WHITE };
            line(d, x + 48., 206., 22., pitch - 56., ink, name);
        }
        let rgb = palette[self.target];
        for (i, swatch) in SWATCHES.into_iter().enumerate() {
            let pitch = (W + 8.) / 6.;
            let x = x + (i % 6) as f32 * pitch;
            let y = 266. + (i / 6) as f32 * 52.;
            let w = pitch - 8.;
            b(d, x, y, w, 44., "", swatch == rgb, Set(Swatch(swatch)));
            round(d, x + 5., y + 5., w - 10., 34., 6., 0.008, color(swatch));
            if swatch == rgb {
                let (x, y) = (x + w * 0.5, y + 22.);
                round(d, x - 13., y - 13., 26., 26., 13., 0.010, DARK);
                Icon::Check.draw(d, x, y, 19., WHITE);
            }
        }
        for (i, label) in ["Red", "Green", "Blue"].into_iter().enumerate() {
            let y = 384. + i as f32 * 58.;
            line(d, x, y + 13., 22., 70., MUTED, label);
            let slide = Action::Track(Track::Color(i), rgb[i] as f32 / 255.);
            b(d, x + 76., y, W - 138., 50., "", false, slide);
            mid(
                d,
                x + W - 54.,
                y + 13.,
                22.,
                54.,
                WHITE,
                &rgb[i].to_string(),
            );
        }
        let [r, g, blue] = rgb;
        round(d, x, 592., 44., 44., 9., 0.008, color(rgb));
        let hex = format!("#{r:02X}{g:02X}{blue:02X}");
        line(d, x + 58., 601.5, 23., 130., WHITE, &hex);
        let swap = Set(SwapHands);
        b(
            d,
            x + W - 300.,
            584.,
            300.,
            60.,
            "Swap note colors",
            false,
            swap,
        );
    }

    /// How notes and walls show their colors.
    fn surfaces(&self, d: &mut Draw, b: &mut Button<'_>, left: f32) {
        use Action::Set;
        use Setting::*;
        const W: f32 = 320.;
        group(d, [left, 166., W + 48., 506.], "");
        let x = left + 24.;
        for (y, name, on, setting) in [
            (186., "Fill wall faces", self.fill, FillWalls),
            (258., "Arrow and dot glow", self.glow, ArrowGlow),
            (384., "Acc dot", self.acc_on, AccDotOn),
            (584., "Dot outline", self.acc_outline, AccDotOutline),
        ] {
            let h = if y == 584. { 60. } else { 64. };
            toggle(d, b, [x, y, W, h], name, on, Set(setting));
        }
        rect(d, x, 352., W, 2., 0., HAIRLINE);
        line(
            d,
            x,
            465.,
            19.,
            W,
            MUTED,
            "Points for a cut through the dot",
        );
        // The dot shrinks as the score goes up.
        let pitch = (W + 6.) / 6.;
        for points in 10..=15 {
            b(
                d,
                x + (points - 10) as f32 * pitch,
                496.,
                pitch - 6.,
                56.,
                &(100 + points as u32).to_string(),
                self.acc_on && points == self.acc_dot,
                Set(AccDot(points)),
            );
        }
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
