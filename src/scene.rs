use crate::{
    draw::*,
    game::{visible, wall_z, Game},
    hsv::Profile,
    map::{lanes::turned, Chart, Kind, Sample},
    math::{Pose, V},
};

mod hits;
pub mod hologram;
pub(crate) mod hud;
pub(crate) mod notes;
pub mod trails;
// The library occupies 400 x 80 canvas units, 8.75 layout pixels per unit.
// At .03 m per unit the cylindrical canvas is 12 m across its arc. Its
// centerline is 15 cm in front of the tracking origin.
pub const UNIT: f32 = 0.03 / 8.75;
const RADIUS: f32 = 4.2;
const Z_CENTER: f32 = -0.15;
pub fn panel(x: f32, y: f32, z: f32) -> V {
    V((x - 600.) * UNIT, 1.5 + (350. - y) * UNIT, -2.35 + z)
}
#[derive(Clone, Copy, PartialEq)]
pub struct MenuSurface {
    height: f32,
    radius: f32,
    turn: f32,
    flat: Option<(V, f32)>,
}
// The keyboard has its own tilted plane. Both rendering and picking use
// this basis, independent of the curved menu's scale.
#[derive(Clone, Copy, PartialEq)]
pub struct KeyboardPlane(pub f32);
impl KeyboardPlane {
    const UP: V = V(0., 0.8, -0.6);
    const NORMAL: V = V(0., 0.6, 0.8);
    const PITCH: f32 = 0.00065;
    fn center(self) -> V {
        V(0., self.0 - 0.24, -0.70)
    }
    pub fn world(self, p: V) -> V {
        self.center()
            + (V(p.0, 0., 0.) + Self::UP * (p.1 - 1.5) + Self::NORMAL * (p.2 + 2.35))
                * (Self::PITCH / UNIT)
    }
    pub fn pointer(self, p: Pose) -> Option<(f32, f32)> {
        let dir = p.dir(V::FRONT);
        let denom = dir.dot(Self::NORMAL);
        if denom >= -0.0001 {
            return None;
        }
        let origin = p.p - self.center();
        let dist = -origin.dot(Self::NORMAL) / denom;
        if dist <= 0. {
            return None;
        }
        let v = origin + dir * dist;
        Some((
            600. + v.0 / Self::PITCH,
            350. - v.dot(Self::UP) / Self::PITCH,
        ))
    }
}
#[test]
fn keyboard_rays_match_tilted_keys() {
    for height in [1.24, 1.58] {
        let plane = KeyboardPlane(height);
        for hand in [-0.24, 0.24] {
            let p = V(hand, height - 0.12, -0.26);
            for (x, y) in [(90., 277.), (1110., 277.), (378., 572.), (1040., 578.)] {
                let ray = crate::camera::aim(p, plane.world(panel(x, y, 0.)) - p);
                let (u, v) = plane.pointer(ray).unwrap();
                assert!((u - x).abs() < 0.01 && (v - y).abs() < 0.01);
            }
        }
    }
}
impl MenuSurface {
    pub fn new(height: f32, scale: u8, library: bool) -> Self {
        // The single-panel pages use the same field of view as the middle panel.
        let width = if library { 1. } else { 1400. / 1200. };
        Self {
            height,
            radius: RADIUS / (width * scale as f32 * 0.01),
            turn: 0.,
            flat: None,
        }
    }
    /// A smaller panel turned to the left, leaving the lanes ahead clear.
    pub fn beside_lanes(height: f32) -> Self {
        Self {
            turn: -0.76,
            ..Self::new(height, 80, false)
        }
    }
    /// An upright flat panel for a desktop camera.
    pub fn upright(center: V, size: f32) -> Self {
        Self {
            flat: Some((center, size)),
            ..Self::new(center.1, 100, false)
        }
    }
    pub fn curved(self, p: V) -> V {
        if let Some((center, size)) = self.flat {
            // Seen from the side, layers slide apart unless they are thin.
            let V(x, y, z) = p - V(0., 1.5, -2.35);
            return center + V(x, y, z * 0.1) * size;
        }
        let (s, c) = (p.0 / self.radius + self.turn).sin_cos();
        let r = self.radius - (p.2 + 2.35);
        V(
            r * s,
            self.height + (p.1 - 1.5) * r / self.radius,
            Z_CENTER - r * c,
        )
    }
    /// Move something from the flat canvas to its place in the room.
    pub fn place(self, pose: Pose) -> Pose {
        let turn = (pose.p.0 / self.radius + self.turn).to_degrees();
        Pose {
            p: self.curved(pose.p),
            ..crate::camera::turned(pose, turn)
        }
    }
    /// How high something at this distance has to be to line up with canvas
    /// row y when seen from the eye height.
    pub fn level(self, y: f32, eye: f32, distance: f32) -> f32 {
        let p = self.curved(panel(600., y, 0.));
        eye + (p.1 - eye) * distance / -p.2
    }
    pub fn pointer(self, p: Pose) -> Option<(f32, f32)> {
        let d = p.dir(V::FRONT);
        let a = d.0 * d.0 + d.2 * d.2;
        let origin = p.p - V(0., 0., Z_CENTER);
        let b = origin.0 * d.0 + origin.2 * d.2;
        let c = origin.0 * origin.0 + origin.2 * origin.2 - self.radius * self.radius;
        if a < 1e-6 || c >= 0. {
            return None;
        }
        let v = origin + d * ((-b + (b * b - a * c).sqrt()) / a);
        Some((
            600. + (v.0.atan2(-v.2) - self.turn) * self.radius / UNIT,
            350. - (v.1 - self.height) / UNIT,
        ))
    }
}
#[test]
fn level_keeps_the_same_line_of_sight() {
    for scale in [100, 130] {
        let menu = MenuSurface::new(1.275, scale, true);
        let edge = menu.curved(panel(600., -140., 0.));
        for eye in [1.1, 1.62] {
            let slope = (edge.1 - eye) / -edge.2;
            for distance in [1.5, -edge.2, 8.] {
                let y = menu.level(-140., eye, distance);
                assert!(((y - eye) / distance - slope).abs() < 1e-4);
            }
        }
    }
}
#[test]
fn rays_land_on_the_turned_practice_panel() {
    let menu = MenuSurface::beside_lanes(1.275);
    for (x, y) in [(20., 30.), (360., 300.), (1180., 680.)] {
        let hand = V(-0.2, 1.1, -0.3);
        let aim = crate::camera::aim(hand, menu.curved(panel(x, y, 0.)) - hand);
        let (u, v) = menu.pointer(aim).unwrap();
        assert!((x - u).abs() < 0.01 && (y - v).abs() < 0.01);
    }
}
#[test]
fn rays_land_on_outer_controls_at_all_sizes() {
    for scale in [100, 115, 130] {
        let menu = MenuSurface::new(1.275, scale, true);
        for x in [-1092., -620., -80., 600., 1170., 1825., 2290.] {
            for y in [-54., 19., 350., 668.] {
                for hand in [V(-0.37, 1.08, -0.4), V(0.28, 1.23, -0.2)] {
                    let aim = crate::camera::aim(hand, menu.curved(panel(x, y, 0.)) - hand);
                    let (u, v) = menu.pointer(aim).unwrap();
                    assert!((x - u).abs() < 0.01 && (y - v).abs() < 0.01);
                }
            }
        }
    }
}
pub fn rect(d: &mut Draw, x: f32, y: f32, w: f32, h: f32, z: f32, c: C) {
    d.quad(
        [
            panel(x, y, z),
            panel(x + w, y, z),
            panel(x + w, y + h, z),
            panel(x, y + h, z),
        ],
        c,
    )
}
pub fn label(d: &mut Draw, x: f32, y: f32, h: f32, width: f32, c: C, text: &str) {
    d.text(panel(x, y, 0.016), h * UNIT, c, text, width * UNIT)
}
pub fn label_lines(
    d: &mut Draw,
    x: f32,
    y: f32,
    h: f32,
    width: f32,
    c: C,
    text: &str,
    lines: usize,
) {
    let mut line = String::new();
    let mut row = 0;
    for word in text.split_whitespace() {
        let next = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && d.measure(&next, h * UNIT) > width * UNIT {
            label(d, x, y + row as f32 * (h + 4.), h, width, c, &line);
            row += 1;
            if row >= lines {
                return;
            }
            line = word.to_owned();
        } else {
            line = next;
        }
    }
    if row < lines {
        label(d, x, y + row as f32 * (h + 4.), h, width, c, &line);
    }
}
pub fn centered(d: &mut Draw, p: V, h: f32, color: C, text: &str) {
    let w = d.measure(text, h);
    d.text(p - V(w * 0.5, 0., 0.), h, color, text, w + 0.01);
}
pub fn feet(d: &mut Draw) {
    // Constant geometry, drawn every frame in songs and menus.
    d.cached_solids(crate::draw::FEET_CACHE, &[], |d| {
        feet_at(d, V::ZERO, V::FRONT)
    });
}
pub fn feet_at(d: &mut Draw, origin: V, forward: V) {
    let right = forward.cross(V(0., 1., 0.));
    // Tessellate the entire print in floor space. Adjacent color bands share
    // edges so neither depth bias nor raised geometry is needed.
    let outline = [0.46, 0.72, 0.77, 1.];
    let sole = [0.075, 0.14, 0.18, 1.];
    let lace = [0.65, 0.84, 0.86, 1.];
    // Longitudinal position, inner edge and outer edge of the right shoe.
    let sections = [
        (-0.198, -0.018, 0.004),
        (-0.190, -0.041, 0.033),
        (-0.176, -0.055, 0.050),
        (-0.148, -0.062, 0.064),
        (-0.105, -0.062, 0.067),
        (-0.085, -0.058, 0.065),
        (-0.077, -0.056, 0.064),
        (-0.060, -0.051, 0.061),
        (-0.052, -0.049, 0.060),
        (-0.035, -0.044, 0.057),
        (-0.027, -0.042, 0.056),
        (-0.010, -0.038, 0.054),
        (-0.002, -0.037, 0.053),
        (0.031, -0.039, 0.050),
        (0.073, -0.044, 0.048),
        (0.104, -0.041, 0.041),
        (0.119, -0.031, 0.030),
        (0.127, -0.014, 0.013),
    ];
    for side in [-1., 1.] {
        let row = |(z, l, r): (f32, f32, f32)| {
            let mid = (l + r) * 0.5;
            let span = (r - l) * 0.29;
            [l, l + 0.007, mid - span, mid + span, r - 0.007, r]
                .map(|x| origin + right * (side * (0.145 + x - z * 0.09)) - forward * z)
        };
        for (i, pair) in sections.windows(2).enumerate() {
            let (a, b) = (row(pair[0]), row(pair[1]));
            for j in 0..5 {
                let color = if j == 0 || j == 4 || i == 0 || i + 2 == sections.len() {
                    outline
                } else if j == 2 && matches!(i, 5 | 7 | 9 | 11) {
                    lace
                } else {
                    sole
                };
                d.quad([a[j], a[j + 1], b[j + 1], b[j]], color);
            }
        }
    }
}

/// Beat Saber eases arcs back toward the playfield at its edges.
fn ease_inside(v: f32, low: f32, size: f32) -> f32 {
    let u = ((v - low) / size * (2. / 3.) + 1. / 6.).clamp(0., 1.);
    u * u * (3. - 2. * u) * size + low
}

/// One arc at one moment. Points are measured in its lane.
struct Strand {
    offset: f32,
    span: f32,
    speed: f32,
    half: f32,
    hit_plane: f32,
    lift: f32,
    ends: [(V, f32); 2],
    length: f32,
    fades: [f32; 2],
    saber: Option<(V, bool)>,
}
impl Strand {
    // The practice preview has no saber and shows every lane straight ahead.
    fn new(
        c: &Chart,
        g: &Game,
        arc: &crate::map::NoteArc,
        time: f32,
        (speed, half): (f32, f32),
        pull: Option<bool>,
        motion: Option<&crate::map::ArcMotion>,
    ) -> Self {
        let span = arc.end - arc.start;
        let depth = pull.map_or(g.head.2, |_| c.depth(g.head, arc.turn));
        Self {
            offset: arc.start - time,
            span,
            speed,
            half,
            hit_plane: depth - crate::map::HIT_DEPTH,
            lift: c.arc_lift(arc),
            ends: c.arc_ends(arc, time, g.head, speed),
            length: arc
                .path
                .windows(2)
                .map(|w| {
                    let step = w[1] - w[0];
                    V(step.0, step.1, step.2 * span * speed).len()
                })
                .sum(),
            fades: [arc.held, arc.tail.is_some()].map(|note| if note { 0.4 } else { 1. }),
            saber: pull.and_then(|pull| {
                let saber = g.slides.sabers[arc.hand]?;
                let saber = motion.map_or_else(|| turned(saber, -arc.turn), |m| m.lane(saber));
                Some((saber, pull))
            }),
        }
    }
    /// Place and brightness of a path point, `along` metres into the arc.
    fn at(&self, v: V, along: f32) -> (V, f32) {
        let f = v.2;
        let left = self.offset + self.span * f;
        let jump = (1. - left / self.half).max(0.);
        let [head, tail] = self.ends;
        // Each part rises with the same jump as a note at its place.
        let climb = (head.1 + (tail.1 - head.1) * f) * (1. - jump) * (1. - jump);
        let mut p = V(
            ease_inside(v.0, -2.5, 5.),
            ease_inside(v.1 + self.lift - climb, 0.15, 2.85),
            self.hit_plane - left * self.speed,
        ) + head.0.mix(tail.0, f);
        let away = left * self.speed;
        let mut light = (jump * 2.).min(1.) * (away * 4.).clamp(0., 1.);
        light *= (along / self.fades[0]).clamp(0., 1.).powi(2);
        light *= ((self.length - along) / self.fades[1])
            .clamp(0., 1.)
            .powi(2);
        if let Some((saber, pull)) = self.saber {
            if pull {
                // Distance the head has travelled past the saber.
                let passed = self.hit_plane - self.offset * self.speed - saber.2;
                let rest = (self.span * self.speed - passed).max(1.);
                let gap = (saber.2 - p.2).max(0.);
                let reach = self.half * self.speed;
                let w = (1. - gap / rest)
                    * (1. - gap.min(reach) / reach)
                    * (passed / self.speed * 4.).clamp(0., 1.);
                p = p.mix(saber, (w * w).min(1.));
            }
            let gap = p - saber;
            light *= (gap.dot(gap) * 4.).min(1.).powi(2);
        }
        (p, light)
    }
}

// Two crossed strips as in Beat Saber, shared by the eyes, in the existing
// additive batch. The point buffer is reused, so arcs allocate nothing per frame.
fn draw_arcs(d: &mut Draw, c: &Chart, g: &Game, time: f32) {
    // Our glow falls off evenly. This width gives it as much light as Beat
    // Saber's 0.15 m strips, which fall off with the square.
    const WIDTH: f32 = 0.1;
    let flat = d.near_limit.is_finite();
    let mut points = std::mem::take(&mut d.arc_points);
    for arc in c.active_arcs(time) {
        let speed = c.arc_speed(arc, time);
        let half = c.arc_half(arc, time);
        let now = time;
        let motion = if flat {
            None
        } else {
            c.arc_motion(arc, now, (speed, half), g.head)
        };
        let time = motion.as_ref().map_or(now, |m| m.time);
        let offset = arc.start - time;
        if arc.start < g.practice_start || arc.end <= time || offset >= half {
            continue;
        }
        let (light, pull) = if flat {
            (0.7, false)
        } else {
            g.slides.state(arc, now, half)
        };
        if light <= 0. {
            continue;
        }
        let place = |v: V| match &motion {
            _ if flat => v,
            Some(motion) => motion.place(v),
            None => turned(v, arc.turn),
        };
        let span = arc.end - arc.start;
        let path = &arc.path;
        let strand = Strand::new(
            c,
            g,
            arc,
            time,
            (speed, half),
            (!flat).then_some(pull),
            motion.as_ref(),
        );
        points.clear();
        let mut walked = 0.;
        for w in path.windows(2) {
            let [from, to] = [w[0].2, w[1].2].map(|f| offset + span * f);
            let step = w[1] - w[0];
            let size = V(step.0, step.1, step.2 * span * speed).len();
            let before = walked;
            walked += size;
            if to < 0. {
                continue;
            }
            if from > half {
                break;
            }
            // Near a note the path can run sideways at almost one depth.
            let deep = (to - from).max(1e-6);
            let first = (-from / deep).clamp(0., 1.);
            let stop = ((half - from) / deep).clamp(first, 1.);
            let part = |u: f32| strand.at(w[0].mix(w[1], u), before + size * u);
            if points.is_empty() {
                points.push(part(first));
            }
            // Close to the player and at the faded ends the shape changes
            // quickly. Distant parts need fewer points.
            let mut u = first;
            while u < stop {
                let along = before + size * u;
                let near_end =
                    along < strand.fades[0] || strand.length - along < strand.fades[1] + 0.2;
                let step = if near_end {
                    0.2
                } else {
                    0.25 + 0.08 * (from + deep * u).max(0.) * speed
                } / size.max(1e-6);
                // Avoid a sliver at the end of a path segment.
                u = if u + 1.3 * step >= stop {
                    stop
                } else {
                    u + step
                };
                points.push(part(u));
            }
        }
        let color = d.scheme.unwrap_or(HANDS)[arc.hand];
        // Beat Saber multiplies color and opacity by the same intensity, then
        // adds bloom. The gain keeps dim arcs readable without bloom.
        let light = (light * light * 1.1).min(0.6) * motion.as_ref().map_or(1., |m| m.opacity);
        let mut prev: Option<(V, [V; 2], f32)> = None;
        let mut normal = V(0., 1., 0.);
        for i in 0..points.len() {
            let (pos, glow) = points[i];
            let tangent = points[(i + 1).min(points.len() - 1)].0 - points[i.saturating_sub(1)].0;
            if tangent.dot(tangent) > 1e-12 {
                // Carry the strips along the curve without twisting them.
                let tangent = tangent.unit();
                let next = normal - tangent * normal.dot(tangent);
                normal = if next.dot(next) > 1e-6 {
                    next.unit()
                } else {
                    tangent.cross(V(1., 0., 0.)).unit()
                };
                let edges = [normal * WIDTH, normal.cross(tangent) * WIDTH];
                let glow = glow * light;
                let shown = |v: V| v.2 <= d.near_limit && v.0 >= d.left_limit;
                if let Some((p, old_edges, old)) =
                    prev.filter(|&(p, _, old)| old.max(glow) > 0.002 && shown(p) && shown(pos))
                {
                    let [a, b] = [old, glow].map(|v| shade(color, v));
                    let dark = [0.; 4];
                    for (w, e) in old_edges.into_iter().zip(edges) {
                        for sign in [-1., 1.] {
                            d.glow_quad(
                                [p, p + w * sign, pos + e * sign, pos].map(place),
                                [a, dark, dark, b],
                                true,
                            );
                        }
                    }
                }
                prev = Some((pos, edges, glow));
            }
        }
    }
    d.arc_points = points;
}

// ObstacleController.GetPosForTime uses the same 100 m approach as notes.
// Keep the existing wall contact plane during the jump.
pub(crate) fn wall_front(delta: f32, half: f32, speed: f32) -> f32 {
    let approach = (delta - half).max(0.);
    wall_z(delta.min(half), speed, 0.) - approach * 200.
}

pub fn play(
    d: &mut Draw,
    c: &Chart,
    g: &Game,
    t: f32,
    duration: f32,
    poses: [Option<Pose>; 2],
    hsv: &Profile,
    replay: bool,
) {
    feet(d);
    for (turn, light) in g.heading.arrows(t) {
        // An arrow on the floor points to each lane in use.
        let tip = turned(V(0., 0.02, -2.9), turn);
        for x in [-0.42, 0.42] {
            let end = turned(V(x, 0.02, -2.5), turn);
            d.bar(tip, end, 0.07, [0.35, 0.8, 1., 0.85 * light]);
        }
    }
    objects(d, c, g, t);
    d.idle_hand = c.idle_hand();
    d.blades(c.blades(poses));
    hits::render(d, &g.feedback, t, g.rate, hsv);
    if c.rotates {
        let (sin, cos) = g.heading.angle.to_radians().sin_cos();
        d.world_panel(
            |v| V(v.0 * cos - v.2 * sin, v.1, v.0 * sin + v.2 * cos),
            |d| hud::render(d, c, g, t, duration, replay),
        );
    } else {
        hud::render(d, c, g, t, duration, replay);
    }
}

/// Walls, arcs and notes at one moment of the song.
pub fn objects(d: &mut Draw, c: &Chart, g: &Game, t: f32) {
    // The practice preview shows every lane straight ahead.
    let flat = d.near_limit.is_finite();
    if !g.m.no_walls {
        let speed = c.speed_at(t);
        let half = c.wall_jump(speed);
        let mut walls = std::mem::take(&mut d.visible_walls);
        walls.clear();
        let mut decorations = 0;
        for i in c.nearby_walls(t, 1.7 / speed, half + 0.5) {
            let w = &c.walls[i];
            if w.t < g.practice_start || (w.fake && decorations >= 192) {
                continue;
            }
            let Some(sample) = w.sample(t, c.depth(g.head, w.turn), speed, half) else {
                continue;
            };
            let e = sample.size;
            // Depth along the lane of the wall.
            let ahead = |v: V| turned(v, -w.turn).2;
            let depth = ahead(sample.p);
            if sample.opacity <= 0.001
                || depth
                    - e.2 * ahead(sample.axes[2]).abs()
                    - e.0 * ahead(sample.axes[0]).abs()
                    - e.1 * ahead(sample.axes[1]).abs()
                    > 1.
            {
                continue;
            }
            if w.fake {
                let distance = (sample.p - g.head).len();
                if distance - e.len() > 55. || e.len() < 0.001 {
                    continue;
                }
                decorations += 1;
            }
            // Projected depth, not beat order: parent tracks can cross or reverse.
            let sample = if flat {
                let mut sample = sample.level(w.turn);
                sample.p.2 += g.head.2 - c.depth(g.head, w.turn);
                sample
            } else {
                sample
            };
            walls.push((depth, i, sample));
        }
        walls.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (_, i, sample) in &walls {
            let w = &c.walls[*i];
            let e = sample.size;
            let x = sample.axes[0] * e.0;
            let y = sample.axes[1] * e.1;
            let z = sample.axes[2] * e.2;
            let mut corners: [V; 8] = std::array::from_fn(|i| {
                sample.p
                    + if i & 1 == 0 { x * -1. } else { x }
                    + if i & 2 == 0 { y * -1. } else { y }
                    + if i & 4 == 0 { z * -1. } else { z }
            });
            if corners.iter().all(|v| v.2 >= d.near_limit)
                || corners.iter().all(|v| v.0 <= d.left_limit)
            {
                continue;
            }
            for v in &mut corners {
                v.2 = v.2.min(d.near_limit);
                v.0 = v.0.max(d.left_limit);
            }
            let p = |i: usize| corners[i];
            let mut color = sample.tint.unwrap_or(d.wall_color);
            // Chroma maps can use overbright RGB with zero face alpha for outlines.
            let brightness = color[0].max(color[1]).max(color[2]);
            let face_alpha = color[3].clamp(0., 1.) * sample.opacity;
            color[3] = if brightness > 1. {
                sample.opacity
            } else {
                face_alpha
            };
            if color[3] <= 0.001 {
                continue;
            }
            if d.fill_walls && face_alpha > 0.001 {
                // Outward winding lets each eye see just the near surface.
                for face in [
                    [0, 2, 3, 1],
                    [4, 5, 7, 6],
                    [0, 4, 6, 2],
                    [1, 3, 7, 5],
                    [0, 1, 5, 4],
                    [2, 6, 7, 3],
                ] {
                    d.wall_face(face.map(p), color, face_alpha);
                }
            }
            for i in 0..8 {
                for j in [1, 2, 4] {
                    if i & j == 0 {
                        if w.fake || color[3] < 1. {
                            d.wall_edge(p(i), p(i | j), g.head, 0.027, color);
                        } else {
                            d.bar(p(i), p(i | j), 0.027, color);
                        }
                    }
                }
            }
        }
        d.visible_walls = walls;
    }
    draw_arcs(d, c, g, t);
    notes::render(d, c, g, t);
}

#[test]
fn wall_approach_meets_jump_without_a_position_step() {
    for (half, speed) in [(0.4, 18.), (1.25, 8.)] {
        let join = wall_z(half, speed, 0.);
        assert!((wall_front(half + 0.5, half, speed) - join + 100.).abs() < 0.0001);
        assert!((wall_front(half + 0.25, half, speed) - join + 50.).abs() < 0.0001);
        assert_eq!(wall_front(half, half, speed), join);
        assert_eq!(wall_front(0., half, speed), wall_z(0., speed, 0.));
    }
}

#[cfg(test)]
mod arc_tests {
    use super::*;
    use crate::game::{tests::chart_from_json, Mods};

    #[test]
    fn arc_ends_rise_with_their_notes() {
        for height in [1.7, 1.5] {
            let mut c = chart_from_json(
                r#"{"version":"3.2.0","colorNotes":[{"b":4,"x":1,"y":0,"c":0,"d":0},{"b":5,"x":2,"y":2,"c":0,"d":1}],
                "sliders":[{"b":4,"x":1,"y":0,"c":0,"d":0,"tb":5,"tx":2,"ty":2,"tc":1}]}"#,
            );
            c.place(Some(0.6), |_| height);
            let g = Game::new(&c, Mods::default(), 0.);
            let arc = &c.arcs[0];
            for (note, path) in [(0, arc.path[0]), (1, arc.path[arc.path.len() - 1])] {
                let n = &c.notes[note];
                for left in [0.55, 0.4, 0.2, 0.05] {
                    let time = n.t - left;
                    let speed = c.note_speed(n, time);
                    let strand = Strand::new(&c, &g, arc, time, (speed, 0.6), Some(false), None);
                    let (p, _) = strand.at(path, 0.);
                    let block = c.sample(n, time, g.head).p;
                    let gap = p.1 - block.1 - (path.1 - n.p.1 + c.arc_lift(arc));
                    assert!(gap.abs() < 0.1, "{height} {note} {left} {gap}");
                }
            }
        }
    }

    #[test]
    fn arcs_show_only_between_the_jump_and_the_hit_plane() {
        let c = chart_from_json(
            r#"{"version":"3.2.0","colorNotes":[{"b":1,"x":3,"y":0,"c":1,"d":0}],"sliders":[{"b":4,"x":1,"y":1,"c":0,"tb":16,"tx":1,"ty":1}]}"#,
        );
        let mut g = Game::new(&c, Mods::default(), 0.);
        let arc = &c.arcs[0];
        let at = |g: &Game, left: f32, pull| {
            let time = 5.;
            let strand = Strand::new(&c, g, arc, time, (10., 0.6), Some(pull), None);
            let f = (time + left - arc.start) / (arc.end - arc.start);
            let w = arc.path.windows(2).find(|w| w[1].2 >= f).unwrap();
            strand.at(
                w[0].mix(w[1], (f - w[0].2) / (w[1].2 - w[0].2)),
                strand.length / 2.,
            )
        };
        assert!(at(&g, 0.6, false).1 < 1e-5);
        assert!(at(&g, 0., false).1 < 1e-5);
        assert!(at(&g, 0.2, false).1 > 0.99);
        // A saber pulls the nearest part in and leaves the far part alone.
        let free = at(&g, 0.05, false).0;
        let saber = free + V(0.6, 0.3, 0.);
        g.slides.sabers[0] = Some(saber);
        assert!((at(&g, 0.05, true).0 - saber).len() < 0.05);
        assert!((at(&g, 0.05, false).0 - free).len() < 1e-5);
        let far = at(&g, 0.59, false).0;
        assert!((at(&g, 0.59, true).0 - far).len() < 0.05);
    }
}
