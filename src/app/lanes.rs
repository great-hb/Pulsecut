use super::*;

/// Distance ahead of the player, which keeps the lanes clear of the panel.
const AHEAD: f32 = 3.8;
/// Left edge of the lanes. Nothing in the preview is drawn beyond it.
const LEFT: f32 = -1.25;
/// How far objects may pass the start line before they are cut off.
const PAST: f32 = 0.3;

// Desktop view with the settings panel on the left and the lanes on the right.
// Lengths are tangents of the view angle, so they do not depend on distance.
const EYE: V = V(0., 1.7, 1.8);
const HALF_HEIGHT: f32 = 0.7;
const CENTER_Y: f32 = -0.2;
const LANES: f32 = 0.45;
const DISTANCE: f32 = 1.5;

#[derive(Clone, Copy)]
pub(super) struct Camera {
    aspect: f32,
}
impl Camera {
    pub fn new(aspect: f32) -> Self {
        Self { aspect }
    }
    fn left(self) -> f32 {
        LANES - 2. * HALF_HEIGHT * self.aspect
    }
    /// Center of the panel and the size of one layout pixel.
    fn panel(self) -> (f32, f32) {
        let width = -LANES - self.left();
        let pixel = (width * 0.98 / 1200.).min(2. * HALF_HEIGHT * 0.96 / 700.);
        (self.left() + width * 0.5, pixel)
    }
    pub fn surface(self) -> MenuSurface {
        let (x, pixel) = self.panel();
        MenuSurface::upright(
            EYE + V(x, CENTER_Y, -1.) * DISTANCE,
            pixel * DISTANCE / UNIT,
        )
    }
    pub fn pointer(self, mouse: (f32, f32)) -> (f32, f32) {
        // The mouse uses a 1200 by 700 canvas fitted inside the window.
        let k = HALF_HEIGHT / (600. / self.aspect).max(350.);
        let (center, pixel) = self.panel();
        let x = self.left() + HALF_HEIGHT * self.aspect + (mouse.0 - 600.) * k;
        (
            600. + (x - center) / pixel,
            350. + (mouse.1 - 350.) * k / pixel,
        )
    }
    pub fn render(self, d: &Draw, w: &Window) {
        d.spectator(
            Pose {
                p: EYE,
                ..Default::default()
            },
            [
                self.left().atan(),
                LANES.atan(),
                (CENTER_Y - HALF_HEIGHT).atan(),
                (CENTER_Y + HALF_HEIGHT).atan(),
            ],
            w.w,
            w.h,
        );
    }
}

/// Still view of the chart at the chosen practice position.
pub(super) struct Lanes {
    game: Game,
    placed: Option<(f32, Option<f32>)>,
    pub time: f32,
}

impl App {
    pub(super) fn practice_page(&self) -> bool {
        self.page == Page::Options
            && self.section == Section::Practice
            && self.reset_view.is_none()
            && self.keyboard.is_none()
    }
    pub(super) fn draw_lanes(&mut self, dt: f32) {
        let editing = self.editing_practice();
        let Some((target, rate, _)) = self.practice_plan() else {
            self.lanes = None;
            return;
        };
        let Some(c) = self.chart.as_mut() else {
            self.lanes = None;
            return;
        };
        let mods = Mods {
            vision: 0,
            ..self.prefs.mods
        };
        let lanes = self.lanes.get_or_insert_with(|| {
            let mut game = Game::new(c, mods, 0.).with_visuals();
            game.head = V(0., 1.62, -AHEAD);
            Lanes {
                game,
                placed: None,
                time: target,
            }
        });
        // A paused run keeps the placement it was started with.
        let jump = self.prefs.jump_half(rate, c.speed, self.placement.0);
        if !editing && lanes.placed != Some((c.speed, jump)) {
            c.place(jump, |_| self.placement.1);
            lanes.placed = Some((c.speed, jump));
        }
        let gap = target - lanes.time;
        lanes.time = if gap.abs() < 0.002 {
            target
        } else {
            lanes.time + gap * (1. - (-14. * dt.min(0.1)).exp())
        };
        let (c, t, game) = (&*c, lanes.time, &lanes.game);
        self.draw.beyond_menu(|d| {
            for x in [-1.2, -0.6, 0., 0.6, 1.2] {
                d.bar(
                    V(x, 0., -AHEAD),
                    V(x, 0., -24.),
                    0.012,
                    [0.12, 0.26, 0.37, 0.7],
                );
            }
            let start = -AHEAD - map::HIT_DEPTH;
            let line = |d: &mut Draw, z: f32, width: f32, color: C| {
                d.quad(
                    [
                        V(-1.2, 0.004, z + width),
                        V(1.2, 0.004, z + width),
                        V(1.2, 0.004, z - width),
                        V(-1.2, 0.004, z - width),
                    ],
                    color,
                );
            };
            // Beat lines keep the movement visible where the chart is empty.
            let speed = c.speed_at(t);
            for beat in c.beat_limit(t.max(0.)).. {
                let z = start - (c.beat_info(beat).0 - t) * speed;
                if z < -24. {
                    break;
                }
                if z <= start && (z - start).abs() > 0.05 {
                    line(d, z, 0.01 - z * 0.006, [0.16, 0.34, 0.48, 0.8]);
                }
            }
            line(d, start, 0.018, GREEN);
            d.near_limit = start + PAST;
            d.left_limit = LEFT;
            objects(d, c, game, t);
            d.near_limit = f32::INFINITY;
            d.left_limit = f32::NEG_INFINITY;
        });
    }
}

#[test]
fn preview_stays_right_of_the_practice_panel() {
    let near = -AHEAD - map::HIT_DEPTH + PAST;
    let edge = MenuSurface::beside_lanes(1.275).curved(panel(1194., 350., 0.));
    // The closest corner of the preview, seen from a head leaning either way.
    for lean in [-0.2, 0., 0.2] {
        assert!((LEFT - lean) / -near > (edge.0 - lean) / -edge.2);
    }
}

#[test]
fn desktop_mouse_matches_the_practice_panel() {
    for aspect in [1.333, 1.66, 1.778, 2.37] {
        let camera = Camera::new(aspect);
        let surface = camera.surface();
        for (x, y) in [(20., 30.), (360., 300.), (1180., 680.)] {
            let v = surface.curved(panel(x, y, 0.)) - EYE;
            let k = HALF_HEIGHT / (600. / aspect).max(350.);
            let middle = camera.left() + HALF_HEIGHT * aspect;
            let mouse = (
                600. + (v.0 / -v.2 - middle) / k,
                350. - (v.1 / -v.2 - CENTER_Y) / k,
            );
            let (u, w) = camera.pointer(mouse);
            assert!((u - x).abs() < 0.02 && (w - y).abs() < 0.02);
        }
    }
}
