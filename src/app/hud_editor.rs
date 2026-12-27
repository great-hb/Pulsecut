use super::*;
use crate::counters::{defaults, Item, Profiles, N, NAMES};

const EYE: V = V(0., 1.55, 1.45);
const CENTER_Y: f32 = -0.65;
const WIDTH: f32 = 9.3;
const HEIGHT: f32 = 5.4;

/// A setting with its name on the left and its value on the right.
fn field(d: &mut Draw, [x, y, w, h]: [f32; 4], title: &str, value: &str) {
    let size = 20.;
    let top = y + h * 0.5 - size * 0.54;
    browser::line(d, x + 16., top, size, w * 0.5, MUTED, title);
    let wide = d.measure(value, size) + 2.;
    browser::line(d, x + w - 16. - wide, top, size, wide, WHITE, value);
}

fn scale(w: &Window) -> f32 {
    (w.w as f32 / (WIDTH * 2.)).min(w.h as f32 / (HEIGHT * 2.))
}

pub(super) fn desktop(d: &Draw, w: &Window) {
    let px = scale(w) * 14.;
    let x = (w.w as f32 / px).atan();
    let y = w.h as f32 / px;
    d.spectator(
        Pose {
            p: EYE,
            ..Default::default()
        },
        [
            -x,
            x,
            (CENTER_Y / 7. - y).atan(),
            (CENTER_Y / 7. + y).atan(),
        ],
        w.w,
        w.h,
    );
}

#[derive(Clone, Copy)]
struct Ray {
    p: V,
    v: V,
}
impl Ray {
    fn plane(self, center: V, normal: V) -> Option<V> {
        let dot = self.v.dot(normal);
        if dot >= -0.0001 {
            return None;
        }
        let t = (center - self.p).dot(normal) / dot;
        (t > 0.).then(|| self.p + self.v * t)
    }
}

#[derive(Clone, Copy)]
struct Panel {
    center: V,
    right: V,
    up: V,
    unit: f32,
}
impl Panel {
    fn new(side: f32, vr: bool) -> Self {
        if vr {
            let center = V(side * 1.5, 1.25, -0.9);
            let right = V(0.9, 0., side * 1.5).unit();
            let (s, c) = 10f32.to_radians().sin_cos();
            let up = V(0., c, 0.) + V(side * 1.5, 0., -0.9).unit() * s;
            Self {
                center,
                right,
                up,
                unit: 1.35 / 480.,
            }
        } else {
            Self {
                center: V(side * 6.78, EYE.1 + CENTER_Y, EYE.2 - 7.),
                right: V(1., 0., 0.),
                up: V(0., 1., 0.),
                unit: 4.64 / 480.,
            }
        }
    }
    fn point(self, x: f32, y: f32, z: f32) -> V {
        self.center
            + self.right * ((x - 240.) * self.unit)
            + self.up * ((204. - y) * self.unit)
            + self.right.cross(self.up) * z
    }
    fn coords(self, ray: Ray) -> Option<(f32, f32)> {
        let p = ray.plane(self.center, self.right.cross(self.up))? - self.center;
        let x = 240. + p.dot(self.right) / self.unit;
        let y = 204. - p.dot(self.up) / self.unit;
        Some((x, y))
    }
    fn hit(self, ray: Ray) -> Option<(f32, f32)> {
        let (x, y) = self.coords(ray)?;
        ((0.0..480.).contains(&x) && (0.0..408.).contains(&y)).then_some((x, y))
    }
}

#[derive(Clone, Copy)]
struct Frame {
    p: V,
    u: V,
    v: V,
    w: f32,
    h: f32,
}
impl Frame {
    fn new(i: usize, a: Item, circular: bool) -> Self {
        let (w, h) = match i {
            0 => (1.35, 0.84),
            1 => (1.25, 0.28),
            2 => (0.99, 0.24),
            3 => (0.72, 0.48),
            6 if circular => (0.71, 0.71),
            6 => (2.04, 0.43),
            7 => (2.62, 0.5),
            8 => (1.25, 0.25),
            9 => (2.54, 0.2),
            10 => (2.1, 1.3),
            11 => (0.84, 0.5),
            20 => (0.74, 0.2),
            _ => (1.36, 0.6),
        };
        let tilt = if i == 10 { 35f32.to_radians() } else { 0. };
        let angle = a.angle.to_radians();
        Self {
            p: V(a.x, a.y, -a.depth),
            u: V(1., 0., 0.).rz(angle),
            v: V(0., tilt.cos(), -tilt.sin()).rz(angle),
            w: w * a.scale,
            h: h * a.scale,
        }
    }
    fn hit(self, ray: Ray) -> Option<V> {
        let p = ray.plane(self.p, self.u.cross(self.v))?;
        (((p - self.p).dot(self.u)).abs() < self.w * 0.5
            && ((p - self.p).dot(self.v)).abs() < self.h * 0.5)
            .then_some(p)
    }
    fn draw(self, d: &mut Draw, i: usize, selected: bool, hover: bool, grabbed: bool) {
        let mut c = if selected || hover || grabbed {
            GREEN
        } else {
            MUTED
        };
        let p = self.p - self.u.cross(self.v) * 0.009;
        let x = self.u * (self.w * 0.5);
        let y = self.v * (self.h * 0.5);
        let corners = [p - x - y, p + x - y, p + x + y, p - x + y];
        let (fill, edge) = if grabbed {
            (0.22, 1.)
        } else if hover {
            (0.16, 0.7)
        } else if selected {
            (0.12, 1.)
        } else {
            (0.08, 0.35)
        };
        c[3] = fill;
        d.quad(corners, c);
        c[3] = edge;
        let thickness =
            (self.w.min(self.h) * 0.02).clamp(0.005, 0.03) * if selected { 2. } else { 1. };
        for j in 0..4 {
            d.bar(corners[j], corners[(j + 1) % 4], thickness, c);
        }
        if selected || hover {
            let h = (self.h * 0.2).clamp(0.08, 0.16);
            let top = p - x + y + self.v * (h + thickness);
            d.text_transform(top, [1.; 2], self.u.1.atan2(self.u.0), 0., |d| {
                d.text(top, h, c, NAMES[i], 4.)
            });
        }
    }
}

#[derive(Clone)]
struct Draft {
    hud: Profiles,
    skip: [bool; 2],
}
struct Drag {
    hand: usize,
    offset: V,
    last: Instant,
}
const ROWS: usize = 9;
const TOP: f32 = 58.;
const STEP: f32 = 37.;
const HEIGHT_LIST: f32 = ROWS as f32 * STEP;
const END: f32 = TOP + HEIGHT_LIST;
const MAX_TOP: f32 = (N - ROWS) as f32;
const THUMB: f32 = HEIGHT_LIST * ROWS as f32 / N as f32;
const TRAVEL: f32 = HEIGHT_LIST - THUMB;
pub(super) struct Session {
    draft: Draft,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
    drag: Option<Drag>,
    top: f32,
    rail: Option<(usize, f32)>,
    last_scroll: Instant,
    settings: bool,
    tab: usize,
    snap: usize,
    notes: bool,
    vr: bool,
    chart: Chart,
    game: Game,
}
#[derive(Clone, Copy)]
enum Cmd {
    Pick(usize),
    Rail,
    Settings(bool),
    Tab(usize),
    Show,
    Reset,
    Step(usize, i32),
    Color,
    Circle,
    Remaining,
    Warning,
    Background,
    Decimals,
    Skip(usize),
    Profile(usize),
    ResetAll,
    Snap,
    Notes,
    Undo,
    Redo,
    Save,
    Discard,
}
impl Session {
    fn new(prefs: &Preferences, vr: bool) -> Self {
        let mut chart = Chart::default();
        let mut t = 0.;
        let times: Vec<_> = (0..968)
            .map(|j| {
                t += 0.055 + 0.12 * (j as f32 * 0.031).sin().abs();
                t
            })
            .collect();
        chart.graph = map::DensityGraph::new(&times);
        chart.density = vec![7; 151];
        let mut game = Game::new(&chart, Mods::default(), 0.);
        game.score.raw = 362450;
        game.hud_possible = 371000;
        game.score.mult = 8;
        game.score.missed = 1;
        game.score.combo = 128;
        game.score.best = 206;
        game.score.energy = 0.78;
        game.fc_cut = [112, 115];
        Self {
            draft: Draft {
                hud: prefs.hud.clone(),
                skip: prefs.skip,
            },
            undo: vec![],
            redo: vec![],
            drag: None,
            top: prefs.hud.selected.saturating_sub(ROWS - 1) as f32,
            rail: None,
            last_scroll: Instant::now(),
            settings: false,
            tab: 0,
            snap: 0,
            notes: true,
            vr,
            chart,
            game,
        }
    }
    fn reveal(&mut self) {
        let i = self.draft.hud.selected;
        self.top = self.top.clamp(i.saturating_sub(ROWS - 1) as f32, i as f32);
    }
    fn thumb_y(&self) -> f32 {
        TOP + TRAVEL * self.top / MAX_TOP
    }
    fn drag_to(&mut self, y: f32, offset: f32) {
        self.top = ((y - offset - TOP) / TRAVEL).clamp(0., 1.) * MAX_TOP;
    }
    fn checkpoint(&mut self) {
        if self.undo.len() >= 64 {
            self.undo.remove(0);
        }
        self.undo.push(self.draft.clone());
        self.redo.clear();
    }
    fn command(&mut self, cmd: Cmd) {
        use Cmd::*;
        match cmd {
            Pick(i) => {
                self.draft.hud.selected = i;
                self.reveal();
                self.settings = true;
            }
            Settings(s) => self.settings = s,
            Tab(i) => self.tab = i,
            Notes => self.notes ^= true,
            Snap => self.snap = (self.snap + 1) % 3,
            Undo | Redo => {
                let (from, to) = if matches!(cmd, Undo) {
                    (&mut self.undo, &mut self.redo)
                } else {
                    (&mut self.redo, &mut self.undo)
                };
                if let Some(old) = from.pop() {
                    to.push(std::mem::replace(&mut self.draft, old));
                    self.reveal();
                }
            }
            Save | Discard | Rail => {}
            _ => {
                self.checkpoint();
                let h = &mut self.draft.hud;
                let a = &mut h.layouts[h.active][h.selected];
                match cmd {
                    Show => a.on ^= true,
                    Reset => *a = defaults()[h.selected],
                    Step(i, v) => {
                        let v = v as f32;
                        let step = [0.01, 0.05, 0.1][self.snap] * v;
                        match i {
                            0 => a.x = (a.x + step).clamp(-5., 5.),
                            1 => a.y = (a.y + step).clamp(-3., 6.),
                            2 => a.depth = (a.depth + v * 0.05).clamp(1., 12.),
                            3 => a.scale = (a.scale + v * 0.05).clamp(0.3, 2.5),
                            _ => a.angle = (a.angle + v * 5.).clamp(-180., 180.),
                        }
                    }
                    Color => a.color = (a.color + 1) % 6,
                    Circle => h.circular ^= true,
                    Remaining => h.remaining ^= true,
                    Warning => h.warning ^= true,
                    Background => h.background ^= true,
                    Decimals => h.decimals = (h.decimals + 1) % 5,
                    Skip(i) => self.draft.skip[i] ^= true,
                    Profile(i) => h.active = i,
                    ResetAll => h.layouts[h.active] = defaults(),
                    _ => unreachable!(),
                }
            }
        }
    }
}

impl Session {
    fn panel(
        &self,
        d: &mut Draw,
        side: usize,
        at: [Option<(f32, f32)>; 2],
        hits: &mut [Option<Cmd>; 2],
        targets: &mut [Option<[f32; 4]>; 2],
    ) {
        use Cmd::*;
        let h = &self.draft.hud;
        let i = h.selected;
        let a = h.current()[i];
        browser::round(d, 0., 0., 480., 408., 17., -0.012, browser::HAIRLINE);
        browser::round(d, 2., 2., 476., 404., 15., -0.006, browser::BG);
        let mut b = |d: &mut Draw,
                     x: f32,
                     y: f32,
                     w: f32,
                     height: f32,
                     text: &str,
                     active: bool,
                     cmd: Cmd| {
            let mut hover = false;
            for j in 0..2 {
                if at[j]
                    .is_some_and(|(u, v)| (x..x + w).contains(&u) && (y..y + height).contains(&v))
                {
                    hits[j] = Some(cmd);
                    targets[j] = Some([x + side as f32 * 500., y, w, height]);
                    hover = true;
                }
            }
            let cy = y + height * 0.5;
            if matches!(cmd, Rail) {
                browser::round(d, x + 16., y, 6., height, 3., 0., browser::HAIRLINE);
                return;
            }
            const OVER: C = [0.135, 0.254, 0.359, 1.];
            if matches!(cmd, Pick(_)) {
                if hover || active {
                    let bg = if hover { OVER } else { browser::SELECT };
                    browser::round(d, x, y, w, height, 7., 0.002, bg);
                }
                if active && height > 24. {
                    browser::round(d, x + 5., y + 8., 5., height - 16., 2.5, 0.006, GREEN);
                }
                return;
            }
            let primary = matches!(cmd, Save);
            let tab = matches!(cmd, Settings(_) | Tab(_));
            let bg = match (primary, hover, active) {
                (true, true, _) => WHITE,
                (true, ..) => GREEN,
                (_, true, _) => OVER,
                (_, _, true) => browser::SELECT,
                _ => browser::SURFACE,
            };
            let inset = if primary || tab {
                0.
            } else if hover {
                2.
            } else if active {
                1.6
            } else {
                0.
            };
            if inset > 0. {
                let edge = if hover { WHITE } else { [0.11, 0.56, 0.62, 1.] };
                browser::round(d, x, y, w, height, 9., 0., edge);
            }
            if !tab || hover || active {
                browser::round(
                    d,
                    x + inset,
                    y + inset,
                    w - 2. * inset,
                    height - 2. * inset,
                    9. - inset,
                    0.002,
                    bg,
                );
            }
            if tab {
                let (thick, tint) = if active {
                    (3., GREEN)
                } else {
                    (2., browser::HAIRLINE)
                };
                let top = y + height - 4. - thick * 0.5;
                browser::round(d, x + 13., top, w - 26., thick, thick * 0.5, 0.005, tint);
            }
            let color = if primary {
                browser::INK
            } else if active {
                GREEN
            } else if tab && !hover {
                MUTED
            } else {
                WHITE
            };
            let font = (height * 0.6).min(22.);
            if let Some(symbol) = browser::symbol(text) {
                symbol.draw(d, x + w * 0.5, cy, font * 1.2, color);
                return;
            }
            browser::mid(d, x + 3., cy - font * 0.54, font, w - 6., color, text);
        };
        if side == 0 {
            b(
                d,
                12.,
                10.,
                226.,
                40.,
                "Elements",
                !self.settings,
                Settings(false),
            );
            b(
                d,
                242.,
                10.,
                226.,
                40.,
                "Settings",
                self.settings,
                Settings(true),
            );
            if !self.settings {
                for (j, name) in NAMES
                    .iter()
                    .enumerate()
                    .skip(self.top.floor() as usize)
                    .take(ROWS + 1)
                {
                    let y = TOP + (j as f32 - self.top) * STEP;
                    let hi = y.max(TOP);
                    let lo = (y + 34.).min(END);
                    if lo - hi < 6. {
                        continue;
                    }
                    b(d, 14., hi, 411., lo - hi, "", i == j, Pick(j));
                    let on = h.current()[j].on;
                    d.text_band(TOP, END, |d| {
                        browser::line(
                            d,
                            32.,
                            y + 5.,
                            22.,
                            300.,
                            if on { WHITE } else { MUTED },
                            name,
                        );
                        browser::line(
                            d,
                            339.,
                            y + 6.,
                            18.,
                            82.,
                            if on { GREEN } else { MUTED },
                            if on { "Shown" } else { "Hidden" },
                        );
                    });
                }
                b(d, 430., TOP, 38., HEIGHT_LIST, "", false, Rail);
                let hover = self.rail.is_some() || hits.iter().any(|h| matches!(h, Some(Rail)));
                let width = if hover { 12. } else { 7. };
                browser::round(
                    d,
                    449. - width / 2.,
                    self.thumb_y(),
                    width,
                    THUMB,
                    width / 2.,
                    0.01,
                    if hover { GREEN } else { MUTED },
                );
            } else {
                browser::line(d, 18., 63., 24., 253., WHITE, NAMES[i]);
                b(
                    d,
                    275.,
                    57.,
                    92.,
                    36.,
                    if a.on { "Hide" } else { "Show" },
                    false,
                    Show,
                );
                b(d, 374., 57., 93., 36., "Reset", false, Reset);
                for (j, (title, value)) in [
                    ("X", format!("{:.2} m", a.x)),
                    ("Y", format!("{:.2} m", a.y)),
                    ("Depth", format!("{:.2} m", a.depth)),
                    ("Size", format!("{:.0}%", a.scale * 100.)),
                    ("Rotation", format!("{:.0}°", a.angle)),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 101. + 42. * j as f32;
                    browser::line(d, 18., y + 4., 22., 137., MUTED, title);
                    b(d, 156., y, 58., 37., "−", false, Step(j, -1));
                    browser::mid(d, 216., y + 4., 23., 191., WHITE, &value);
                    b(d, 409., y, 58., 37., "+", false, Step(j, 1));
                }
                b(d, 14., 314., 452., 37., "", false, Color);
                field(
                    d,
                    [14., 314., 452., 37.],
                    "Color",
                    ["Default", "White", "Cyan", "Mint", "Gold", "Rose"][a.color],
                );
                match i {
                    6 => {
                        b(
                            d,
                            14.,
                            357.,
                            222.,
                            38.,
                            if h.circular { "Circular" } else { "Bar" },
                            h.circular,
                            Circle,
                        );
                        b(
                            d,
                            242.,
                            357.,
                            224.,
                            38.,
                            if h.remaining { "Remaining" } else { "Elapsed" },
                            h.remaining,
                            Remaining,
                        );
                    }
                    10 => {
                        b(d, 14., 357., 222., 38., "Peak warning", h.warning, Warning);
                        b(
                            d,
                            242.,
                            357.,
                            224.,
                            38.,
                            "Background",
                            h.background,
                            Background,
                        );
                    }
                    2 | 5 | 14..=16 => {
                        b(d, 14., 357., 452., 38., "", false, Decimals);
                        let value = h.decimals.to_string();
                        field(d, [14., 357., 452., 38.], "Decimals", &value);
                    }
                    _ => browser::mid(
                        d,
                        14.,
                        365.,
                        19.,
                        452.,
                        MUTED,
                        "Drag the frame to move this element.",
                    ),
                }
            }
        } else {
            for (j, name) in ["Session", "Profiles", "Options"].iter().enumerate() {
                b(
                    d,
                    12. + 153. * j as f32,
                    10.,
                    149.,
                    40.,
                    name,
                    self.tab == j,
                    Tab(j),
                );
            }
            match self.tab {
                0 => {
                    browser::line(d, 20., 69., 20., 430., MUTED, "Selected element");
                    browser::line(d, 20., 95., 31., 435., WHITE, NAMES[i]);
                    b(
                        d,
                        14.,
                        142.,
                        222.,
                        40.,
                        if a.on { "Hide element" } else { "Show element" },
                        false,
                        Show,
                    );
                    b(d, 242., 142., 224., 40., "Sample notes", self.notes, Notes);
                    browser::line(
                        d,
                        20.,
                        201.,
                        21.,
                        442.,
                        WHITE,
                        "Drag a frame to position it in the lanes.",
                    );
                    browser::line(
                        d,
                        20.,
                        232.,
                        20.,
                        442.,
                        MUTED,
                        if self.draft.hud.selected == 6 {
                            "Choose Bar or Circular in Settings."
                        } else {
                            if self.vr {
                                "Move vertically for depth, horizontally for size."
                            } else {
                                "Wheel for depth, Shift + wheel for size."
                            }
                        },
                    );
                }
                1 => {
                    browser::line(d, 20., 70., 22., 440., WHITE, "Active profile");
                    for j in 0..3 {
                        b(
                            d,
                            12. + 153. * j as f32,
                            111.,
                            149.,
                            43.,
                            &format!("Profile {}", j + 1),
                            j == h.active,
                            Profile(j),
                        );
                    }
                    b(
                        d,
                        14.,
                        193.,
                        452.,
                        44.,
                        "Reset profile to defaults",
                        false,
                        ResetAll,
                    );
                }
                _ => {
                    b(
                        d,
                        14.,
                        68.,
                        222.,
                        43.,
                        "Skip intro",
                        self.draft.skip[0],
                        Skip(0),
                    );
                    b(
                        d,
                        242.,
                        68.,
                        224.,
                        43.,
                        "Skip outro",
                        self.draft.skip[1],
                        Skip(1),
                    );
                    b(d, 14., 122., 222., 43., "Peak warning", h.warning, Warning);
                    b(
                        d,
                        242.,
                        122.,
                        224.,
                        43.,
                        "Background",
                        h.background,
                        Background,
                    );
                    b(d, 14., 176., 222., 43., "", false, Circle);
                    let value = if h.circular { "Circular" } else { "Bar" };
                    field(d, [14., 176., 222., 43.], "Timer", value);
                    b(
                        d,
                        242.,
                        176.,
                        224.,
                        43.,
                        "Time left",
                        h.remaining,
                        Remaining,
                    );
                    b(d, 14., 230., 452., 40., "", false, Decimals);
                    let value = h.decimals.to_string();
                    field(d, [14., 230., 452., 40.], "Decimals", &value);
                }
            }
            rect(d, 14., 284., 452., 2., 0., browser::HAIRLINE);
            b(d, 14., 300., 129., 40., "Undo", false, Undo);
            b(d, 150., 300., 129., 40., "Redo", false, Redo);
            b(
                d,
                286.,
                300.,
                180.,
                40.,
                ["Snap: Off", "Snap: 5 cm", "Snap: 10 cm"][self.snap],
                self.snap != 0,
                Snap,
            );
            b(d, 14., 350., 222., 44., "Save & Exit", true, Save);
            b(d, 242., 350., 224., 44., "Discard & Exit", false, Discard);
        }
        for (j, p) in at.iter().enumerate() {
            if let Some((x, y)) = p {
                let color = d.scheme.unwrap_or(HANDS)[j];
                browser::round(d, x - 5., y - 5., 10., 10., 5., 0.025, color);
            }
        }
    }
}

impl App {
    pub(super) fn edit_hud(
        &mut self,
        w: &Window,
        hands: [Option<Pose>; 2],
        ctl: &Control,
        back: bool,
    ) {
        let vr = self.vr;
        let session = self
            .hud_editor
            .get_or_insert_with(|| Box::new(Session::new(&self.prefs, vr)));
        let h = &session.draft.hud;
        let d = &mut self.draw;
        d.hud.apply(h);
        let rays = if vr {
            hands.map(|p| {
                p.map(|p| Ray {
                    p: p.p,
                    v: p.dir(V::FRONT),
                })
            })
        } else {
            let k = (w.w as f32 / 1200.).min(w.h as f32 / 700.) / scale(w);
            [
                Some(Ray {
                    p: EYE,
                    v: V(
                        (w.mouse.0 - 600.) * k,
                        (350. - w.mouse.1) * k + CENTER_Y,
                        -7.,
                    )
                    .unit(),
                }),
                None,
            ]
        };
        let mut targets = [None; 2];
        let mut hits = [None; 2];
        // A line shows where a hand points. While that hand moves something,
        // the line also stays away from the panels and elements.
        let mut ends: [Option<V>; 2] = std::array::from_fn(|j| {
            let busy = session.drag.as_ref().is_some_and(|drag| drag.hand == j)
                || session.rail.is_some_and(|(hand, _)| hand == j);
            rays[j].filter(|_| busy).map(|ray| ray.p + ray.v * 2.)
        });
        let mut blocked = [false; 2];
        for side in 0..2 {
            let panel = Panel::new(side as f32 * 2. - 1., vr);
            let at = rays.map(|r| r.and_then(|ray| panel.hit(ray)));
            for j in 0..2 {
                if let Some((x, y)) = at[j] {
                    blocked[j] = true;
                    ends[j] = Some(panel.point(x, y, 0.025));
                }
            }
            d.world_panel(
                |p| panel.point(600. + p.0 / UNIT, 350. - (p.1 - 1.5) / UNIT, p.2 + 2.35),
                |d| session.panel(d, side, at, &mut hits, &mut targets),
            );
        }
        let mut closest = [f32::INFINITY; 2];
        for (i, a) in h.current().into_iter().enumerate().filter(|(_, a)| a.on) {
            let frame = Frame::new(i, a, h.circular);
            for j in 0..2 {
                let Some(ray) = rays[j] else { continue };
                if blocked[j] {
                    continue;
                }
                if let Some(p) = frame.hit(ray) {
                    let distance = (p - ray.p).len();
                    if distance < closest[j] {
                        closest[j] = distance;
                        hits[j] = Some(Cmd::Pick(i));
                        ends[j] = Some(p);
                        targets[j] = Some([i as f32, -1., 0., 0.]);
                    }
                }
            }
        }
        for (i, a) in h.current().into_iter().enumerate().filter(|(_, a)| a.on) {
            Frame::new(i, a, h.circular).draw(
                d,
                i,
                h.selected == i,
                hits.iter()
                    .any(|cmd| matches!(cmd,Some(Cmd::Pick(index)) if *index==i)),
                session.drag.is_some() && h.selected == i,
            );
        }
        if session.notes {
            for x in [-1.2, -0.6, 0., 0.6, 1.2] {
                d.bar(
                    V(x, 0., -2.),
                    V(x, 0., -16.),
                    0.012,
                    [0.12, 0.26, 0.37, 0.7],
                );
            }
            notes::editor_notes(d);
        }
        hud::display(d, &session.chart, &session.game, 63., 150., false, true);
        if vr {
            feet(d);
            d.blades(hands);
            self.feedback.hover(targets, self.prefs.haptics);
            for j in 0..2 {
                if let (Some(r), Some(end)) = (rays[j], ends[j]) {
                    let color = d.scheme.unwrap_or(HANDS)[j];
                    d.bar(r.p + r.v * 0.96, end, 0.005, color);
                }
            }
        }
        let clicked = if vr { ctl.select } else { [w.click, false] };
        let held = if vr {
            ctl.held
        } else {
            [
                unsafe { GetForegroundWindow() == w.hwnd && GetAsyncKeyState(VK_LBUTTON) < 0 },
                false,
            ]
        };
        let mut exit = back.then_some(true);
        let dt = session.last_scroll.elapsed().as_secs_f32().min(0.06);
        session.last_scroll = Instant::now();
        let rail_y = |j: usize| Panel::new(-1., vr).coords(rays[j]?).map(|(_, y)| y);
        if let Some((j, offset)) = session.rail {
            if let Some(y) = rail_y(j).filter(|_| held[j]) {
                session.drag_to(y, offset);
            } else {
                session.rail = None;
                session.top = session.top.round();
            }
        } else if let Some(drag) = &mut session.drag {
            let j = drag.hand;
            if !held[j] || rays[j].is_none() {
                session.drag = None;
            } else {
                let h = &mut session.draft.hud;
                let a = &mut h.layouts[h.active][h.selected];
                let dt = drag.last.elapsed().as_secs_f32().min(0.05);
                drag.last = Instant::now();
                let pos = if let Some(hand) = hands[j].filter(|_| vr) {
                    if ctl.stick_hand == j {
                        let axis = |x: f32| x.signum() * (x.abs() - 0.2).max(0.) / 0.8;
                        drag.offset.2 =
                            (drag.offset.2 - axis(ctl.stick[1]) * dt * 3.).clamp(-14., -0.2);
                        a.scale = (a.scale * (axis(ctl.stick[0]) * dt).exp()).clamp(0.3, 2.5);
                    }
                    hand.point(drag.offset)
                } else {
                    if unsafe { GetAsyncKeyState(VK_SHIFT) < 0 } {
                        a.scale = (a.scale * 1.05f32.powi(w.wheel)).clamp(0.3, 2.5);
                    } else {
                        a.depth = (a.depth + 0.1 * w.wheel as f32).clamp(1., 12.);
                    }
                    rays[j]
                        .unwrap()
                        .plane(V(0., 0., -a.depth), V(0., 0., 1.))
                        .unwrap()
                        + drag.offset
                };
                let step = [0., 0.05, 0.1][session.snap];
                let snap = |x: f32| {
                    if step > 0. {
                        (x / step).round() * step
                    } else {
                        x
                    }
                };
                a.x = snap(pos.0).clamp(-5., 5.);
                a.y = snap(pos.1).clamp(-3., 6.);
                a.depth = snap(-pos.2).clamp(1., 12.);
            }
        } else if let Some(j) = (0..2).find(|&j| clicked[j] && hits[j].is_some()) {
            match hits[j].unwrap() {
                Cmd::Rail => {
                    if let Some(y) = rail_y(j) {
                        let grab = y - session.thumb_y();
                        let offset = if (0.0..=THUMB).contains(&grab) {
                            grab
                        } else {
                            THUMB / 2.
                        };
                        session.rail = Some((j, offset));
                        session.drag_to(y, offset);
                    }
                }
                Cmd::Save => exit = Some(true),
                Cmd::Discard => exit = Some(false),
                cmd => {
                    session.command(cmd);
                    if let Cmd::Pick(i) = cmd {
                        if !blocked[j] {
                            let a = session.draft.hud.current()[i];
                            let center = V(a.x, a.y, -a.depth);
                            if let Some(p) = rays[j].unwrap().plane(center, V(0., 0., 1.)) {
                                session.checkpoint();
                                session.drag = Some(Drag {
                                    hand: j,
                                    offset: hands[j]
                                        .filter(|_| vr)
                                        .map_or(center - p, |hand| hand.inverse().point(center)),
                                    last: Instant::now(),
                                });
                            }
                        }
                    }
                }
            }
        } else if !session.settings {
            let axis = if vr { ctl.scroll } else { 0. };
            let strength = ((axis.abs() - 0.22) / 0.78).clamp(0., 1.);
            if strength > 0. {
                session.top -= axis.signum() * (1.5 + 8.5 * strength * strength) * dt;
            } else if !vr && w.wheel != 0 {
                session.top = session.top.round() - w.wheel as f32;
            } else {
                let gap = session.top.round() - session.top;
                session.top += if gap.abs() < 0.004 {
                    gap
                } else {
                    gap * (1. - (-22. * dt).exp())
                };
            }
            session.top = session.top.clamp(0., MAX_TOP);
        }
        if let Some(save) = exit {
            let draft = self.hud_editor.take().unwrap().draft;
            if save {
                self.prefs.hud = draft.hud;
                self.prefs.skip = draft.skip;
                self.save_prefs();
            }
            self.draw.hud.apply(&self.prefs.hud);
            // The editor opens from the left panel, so return there.
            self.section = Section::Audio;
            self.page = Page::Library;
        }
    }
}

#[cfg(test)]
pub(super) fn walkthrough(
    a: &mut App,
    w: &Window,
    capture: &impl Fn(&str) -> Result<()>,
) -> Result<()> {
    let before = a.prefs.hud.value();
    let timer = a.prefs.hud.current()[6];
    let update = |a: &mut App, p: V, down: bool, held: bool| {
        let origin = V(0.1, 1.2, -0.25);
        a.draw.clear();
        a.edit_hud(
            w,
            [Some(camera::aim(origin, p - origin)), None],
            &Control {
                select: [down, false],
                held: [held, false],
                ..Default::default()
            },
            false,
        );
    };
    let preview = |a: &mut App, name: &str| -> Result<()> {
        a.vr = false;
        a.hud_editor.as_mut().unwrap().vr = false;
        a.draw.clear();
        a.edit_hud(w, [None; 2], &Control::default(), false);
        desktop(&a.draw, w);
        a.vr = true;
        a.hud_editor.as_mut().unwrap().vr = true;
        capture(name)
    };
    preview(a, "hud-desktop")?;
    let left = Panel::new(-1., true);
    update(a, left.point(449., 100., 0.), true, true);
    update(a, left.point(449., 470., 0.), false, true);
    update(a, left.point(449., 383., 0.), false, false);
    assert_eq!(a.hud_editor.as_ref().unwrap().top, MAX_TOP);
    update(a, left.point(120., 371., 0.), true, false);
    assert_eq!(a.hud_editor.as_ref().unwrap().draft.hud.selected, N - 1);
    update(a, left.point(120., 30., 0.), true, false);
    assert_eq!(a.hud_editor.as_ref().unwrap().top, MAX_TOP);
    update(a, left.point(449., 60., 0.), true, true);
    update(a, left.point(449., 60., 0.), false, false);
    assert_eq!(a.hud_editor.as_ref().unwrap().top, 0.);
    update(a, left.point(120., 295., 0.), true, false);
    assert_eq!(a.hud_editor.as_ref().unwrap().draft.hud.selected, 6);
    update(a, left.point(120., 375., 0.), true, false);
    assert_ne!(
        a.hud_editor.as_ref().unwrap().draft.hud.circular,
        a.prefs.hud.circular
    );
    let p = V(timer.x, timer.y, -timer.depth);
    update(a, p, true, true);
    let origin = V(0.1, 1.2, -0.25);
    let mut moved = camera::aim(origin, p - origin);
    moved.p = moved.p + V(0.4, 0., -0.25);
    a.draw.clear();
    a.edit_hud(
        w,
        [Some(moved), None],
        &Control {
            held: [true, false],
            ..Default::default()
        },
        false,
    );
    assert!(
        (a.hud_editor.as_ref().unwrap().draft.hud.current()[6].depth - timer.depth - 0.25).abs()
            < 0.001
    );
    assert!(
        (a.hud_editor.as_ref().unwrap().draft.hud.current()[6].x - timer.x - 0.4).abs() < 0.001
    );
    preview(a, "hud-timer")?;
    let saved = a.hud_editor.as_ref().unwrap().draft.hud.clone();
    for (tab, name) in [(1, "hud-profiles"), (2, "hud-options")] {
        let session = a.hud_editor.as_mut().unwrap();
        session.tab = tab;
        session.settings = false;
        let h = &mut session.draft.hud;
        h.layouts[h.active][4].on = false;
        preview(a, name)?;
    }
    let session = a.hud_editor.as_mut().unwrap();
    session.draft.hud = saved;
    session.tab = 0;
    session.settings = true;
    let right = Panel::new(1., true);
    update(a, right.point(74., 320., 0.), true, false);
    assert_eq!(
        a.hud_editor.as_ref().unwrap().draft.hud.current()[6].x,
        timer.x
    );
    update(a, right.point(386., 370., 0.), true, false);
    assert_eq!(before, a.prefs.hud.value());
    Ok(())
}
