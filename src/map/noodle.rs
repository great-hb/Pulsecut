//! Seekable Noodle animation. Names, point references and easing are resolved at load.
//! Sampling visits only the object's tracks, with no per-frame heap allocation.
use super::mirror::flip;
use super::{get, list, n, num, s, Sample, Tempo, Wall, J, V};
use crate::math::Pose;
use std::{collections::HashMap, f32::consts::PI, sync::Arc};

const ONE: V = V(1., 1., 1.);
fn mul(a: V, b: V) -> V {
    V(a.0 * b.0, a.1 * b.1, a.2 * b.2)
}
fn offset(v: V) -> V {
    V(v.0, v.1, -v.2) * 0.6
}
// Version 3 parents and players are measured in metres.
fn meters(v: V) -> V {
    V(v.0, v.1, -v.2)
}
fn vector(v: &J, base: V) -> V {
    V(num(&v[0], base.0), num(&v[1], base.1), num(&v[2], base.2))
}

#[derive(Clone, Copy, PartialEq)]
struct Rotation([f32; 4]);
impl Default for Rotation {
    fn default() -> Self {
        Self([0., 0., 0., 1.])
    }
}
impl Rotation {
    fn mirror(self) -> Self {
        self.through(V(-1., 1., 1.))
    }
    // The same turn seen from a space that is flipped along some axes.
    fn through(self, signs: V) -> Self {
        let side = signs.0 * signs.1 * signs.2;
        let [x, y, z, w] = self.0;
        Self([
            x * signs.0 * side,
            y * signs.1 * side,
            z * signs.2 * side,
            w,
        ])
    }
    fn parse(v: &J) -> Self {
        if v.is_number() {
            Self::from_angles(V(0., num(v, 0.), 0.))
        } else {
            Self::from_angles(vector(v, V::ZERO))
        }
    }
    fn from_angles(v: V) -> Self {
        if v == V::ZERO {
            return Self::default();
        }
        // Mirror Unity's Z axis and compose Unity Euler angles in Z, X, Y order.
        let (x, a) = (-v.0.to_radians() * 0.5).sin_cos();
        let (y, b) = (-v.1.to_radians() * 0.5).sin_cos();
        let (z, c) = (v.2.to_radians() * 0.5).sin_cos();
        Self([
            b * x * c + y * a * z,
            y * a * c - b * x * z,
            b * a * z - y * x * c,
            b * a * c + y * x * z,
        ])
    }
    fn inv(self) -> Self {
        let [x, y, z, w] = self.0;
        Self([-x, -y, -z, w])
    }
    fn apply(self, p: V) -> V {
        Pose {
            q: self.0,
            p: V::ZERO,
        }
        .dir(p)
    }
    fn mix(self, other: Self, t: f32) -> Self {
        let mut d = 0.;
        for i in 0..4 {
            d += self.0[i] * other.0[i]
        }
        let sign = if d < 0. { -1. } else { 1. };
        let angle = d.abs().min(1.).acos();
        let (a, b) = if angle < 0.001 {
            (1. - t, t)
        } else {
            let inv = angle.sin().recip();
            (((1. - t) * angle).sin() * inv, (t * angle).sin() * inv)
        };
        Self(std::array::from_fn(|i| {
            self.0[i] * a + other.0[i] * sign * b
        }))
    }
}
impl std::ops::Mul for Rotation {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        let [x, y, z, w] = self.0;
        let [a, b, c, d] = r.0;
        Self([
            w * a + x * d + y * c - z * b,
            w * b + y * d + z * a - x * c,
            w * c + z * d + x * b - y * a,
            w * d - x * a - y * b - z * c,
        ])
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
struct Ease {
    mode: u8,
    kind: u8,
}
impl Ease {
    fn parse(v: &str) -> Self {
        let Some(v) = v.strip_prefix("ease") else {
            return Self::default();
        };
        if v == "Step" {
            return Self { mode: 0, kind: 1 };
        }
        let (mode, name) = if let Some(n) = v.strip_prefix("InOut") {
            (2, n)
        } else if let Some(n) = v.strip_prefix("Out") {
            (1, n)
        } else {
            (0, v.strip_prefix("In").unwrap_or(v))
        };
        let kind = match name {
            "Quad" => 2,
            "Cubic" => 3,
            "Quart" => 4,
            "Quint" => 5,
            "Sine" => 6,
            "Expo" => 7,
            "Circ" => 8,
            "Back" => 9,
            "Elastic" => 10,
            "Bounce" => 11,
            _ => 0,
        };
        Self { mode, kind }
    }
    fn at(self, t: f32) -> f32 {
        if self.kind == 0 || t <= 0. || t >= 1. {
            return t;
        }
        let inside = |x: f32| match self.kind {
            1 => 0.,
            2..=5 => x.powi(self.kind as i32),
            6 => 1. - (PI * 0.5 * x).cos(),
            7 => (10. * (x - 1.)).exp2(),
            8 => 1. - (1. - x * x).max(0.).sqrt(),
            9 => {
                let b = if self.mode == 2 { 2.59491 } else { 1.70158 };
                x * x * ((b + 1.) * x - b)
            }
            10 => {
                let period = if self.mode == 2 { 0.45 } else { 0.3 };
                (10. * (x - 1.)).exp2() * ((x - 1.) * 2. * PI / period).cos()
            }
            11 => {
                let u = (1. - x) * 2.75;
                let (delta, h) = if u < 1. {
                    (u, 1.)
                } else if u < 2. {
                    (u - 1.5, 0.25)
                } else if u < 2.5 {
                    (u - 2.25, 0.0625)
                } else {
                    (u - 2.625, 0.015625)
                };
                h - delta * delta
            }
            _ => x,
        };
        match self.mode {
            1 => 1. - inside(1. - t),
            2 if t < 0.5 => inside(2. * t) * 0.5,
            2 => 1. - inside(2. - 2. * t) * 0.5,
            _ => inside(t),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Value {
    alpha: f32,
    v: V,
    r: Rotation,
}
impl Value {
    fn mix(self, b: Self, t: f32, rotation: bool) -> Self {
        if rotation {
            Self {
                r: self.r.mix(b.r, t),
                ..self
            }
        } else {
            Self {
                v: self.v.mix(b.v, t),
                alpha: self.alpha + (b.alpha - self.alpha) * t,
                ..self
            }
        }
    }
}
// The numbers of a point, in the order the mod reads them. Values that follow
// the game while it runs, like the player's head, are not supported.
fn numbers(p: &J) -> Option<Vec<f32>> {
    if let Some(x) = p.as_f64() {
        return Some(vec![x as f32]);
    }
    let live = |v: &J| v.as_str().is_some_and(|v| v.starts_with("base"));
    (!list(p).iter().any(live)).then(|| {
        list(p)
            .iter()
            .filter_map(|v| v.as_f64().map(|x| x as f32))
            .collect()
    })
}
// A point's value after its nested operations.
fn modified(p: &J, dim: usize) -> Option<[f32; 4]> {
    let values = numbers(p)?;
    // A color may leave out its alpha.
    if values.len() < dim.min(3) {
        return None;
    }
    let mut out = [0., 0., 0., 1.];
    for (out, v) in out.iter_mut().zip(values).take(dim) {
        *out = v;
    }
    for part in list(p).iter().filter(|v| v.is_array()) {
        let by = modified(part, dim)?;
        let op = list(part)
            .iter()
            .filter_map(J::as_str)
            .find(|v| v.starts_with("op"))?;
        for (a, b) in out.iter_mut().zip(by).take(dim) {
            match op {
                "opAdd" => *a += b,
                "opSub" => *a -= b,
                "opMul" => *a *= b,
                "opDiv" => *a /= b,
                _ => return None,
            }
        }
    }
    Some(out)
}
#[derive(Clone, PartialEq)]
struct Point {
    at: f32,
    val: Value,
    ease: Ease,
    spline: bool,
}
#[derive(Clone, PartialEq)]
struct Curve {
    keys: Arc<[Point]>,
    rotation: bool,
}
impl Curve {
    fn mirror(&mut self, prop: Prop) {
        if !matches!(
            prop,
            Position | Absolute | World | Local | Place | Near | Spin
        ) {
            return;
        }
        self.keys = self
            .keys
            .iter()
            .map(|key| {
                let mut key = key.clone();
                key.val.v = flip(key.val.v);
                key.val.r = key.val.r.mirror();
                key
            })
            .collect();
    }
    fn parse(v: &J, prop: Prop, defs: &HashMap<&str, &J>) -> Option<Self> {
        let v = if let Some(name) = v.as_str() {
            *defs.get(name)?
        } else {
            v
        };
        let rotation = matches!(prop, World | Local | Spin);
        let dim = if prop == Tint {
            4
        } else if matches!(prop, Dissolve | Arrow | Interact | Time) {
            1
        } else {
            3
        };
        let mut keys = Vec::new();
        let points = if v[0].is_array() {
            list(v)
        } else {
            std::slice::from_ref(v)
        };
        for p in points {
            let Some(v) = modified(p, dim) else {
                continue;
            };
            let at = numbers(p).and_then(|v| v.get(dim).copied());
            let mut val = Value::default();
            if rotation {
                val.r = Rotation::from_angles(V(v[0], v[1], v[2]))
            } else {
                val.v = V(v[0], v[1], v[2]);
                val.alpha = v[3];
            }
            let mut ease = Ease::default();
            let mut spline = false;
            for flag in list(p).iter().filter_map(J::as_str) {
                if flag == "splineCatmullRom" {
                    spline = true
                } else if flag.starts_with("ease") {
                    ease = Ease::parse(flag)
                }
            }
            keys.push(Point {
                at: at.unwrap_or(0.),
                val,
                ease,
                spline,
            });
        }
        if keys.is_empty() {
            return None;
        }
        Some(Self {
            keys: keys.into(),
            rotation,
        })
    }
    fn at(&self, t: f32) -> Value {
        let p = &self.keys;
        let last = &p[p.len() - 1];
        if last.at <= t {
            return last.val;
        }
        if p[0].at >= t {
            return p[0].val;
        }
        // Maps can list points out of order. This search picks the same pair
        // as the mod does then.
        let (mut l, mut i) = (0, p.len());
        while l + 1 < i {
            let m = (l + i) / 2;
            if p[m].at < t {
                l = m
            } else {
                i = m
            }
        }
        let (a, b) = (&p[l], &p[i.min(p.len() - 1)]);
        let gap = b.at - a.at;
        let u = if gap == 0. { 0. } else { (t - a.at) / gap };
        let u = b.ease.at(u.clamp(0., 1.));
        if !b.spline || self.rotation {
            return a.val.mix(b.val, u, self.rotation);
        }
        let prev = p[i.saturating_sub(2)].val.v;
        let next = p[(i + 1).min(p.len() - 1)].val.v;
        let x = a.val.v;
        let y = b.val.v;
        let v = x
            + ((y - prev)
                + ((prev * 2. - x * 5. + y * 4. - next) + (x * 3. - y * 3. + next - prev) * u) * u)
                * (u * 0.5);
        Value {
            v,
            alpha: a.val.alpha + (b.val.alpha - a.val.alpha) * u,
            ..a.val
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Prop {
    Position,
    Absolute,
    World,
    Local,
    Size,
    Dissolve,
    Arrow,
    Interact,
    Tint,
    Time,
    // Version 3 parents and players are put in place by these.
    Place,
    Near,
    Spin,
}
use Prop::*;
// Names in version 3 and version 2 charts.
const PROPS: [(Prop, &str, &str); 13] = [
    (Position, "offsetPosition", "_position"),
    (Absolute, "definitePosition", "_definitePosition"),
    (World, "offsetWorldRotation", "_rotation"),
    (Local, "localRotation", "_localRotation"),
    (Size, "scale", "_scale"),
    (Dissolve, "dissolve", "_dissolve"),
    (Arrow, "dissolveArrow", "_dissolveArrow"),
    (Interact, "interactable", "_interactable"),
    (Tint, "color", "_color"),
    (Time, "time", "_time"),
    (Place, "position", ""),
    (Near, "localPosition", ""),
    (Spin, "rotation", ""),
];
fn props(old: bool) -> impl Iterator<Item = (Prop, &'static str)> {
    PROPS
        .iter()
        .map(move |&(prop, new, legacy)| (prop, if old { legacy } else { new }))
        .filter(|(_, key)| !key.is_empty())
}
#[derive(Clone, PartialEq)]
struct Event {
    start: f32,
    duration: f32,
    ease: Ease,
    repeat: f32,
    curve: Option<Curve>,
}
impl Event {
    // The last time this event changes its value.
    fn end(&self) -> f32 {
        match &self.curve {
            Some(curve) if curve.keys.len() > 1 => self.start + self.duration * (self.repeat + 1.),
            _ => self.start,
        }
    }
    fn progress(&self, t: f32) -> f32 {
        if self.duration <= 0. {
            return 1.;
        }
        let x = ((t - self.start) / self.duration).max(0.);
        self.ease
            .at(if x >= self.repeat + 1. { 1. } else { x.fract() })
    }
}
#[derive(Default, PartialEq)]
struct Channel {
    path: Vec<Event>,
    anim: Vec<Event>,
}
impl Channel {
    fn at(events: &[Event], t: f32, path: Option<f32>) -> Option<Value> {
        let i = events.partition_point(|k| k.start <= t);
        let e = events.get(i.checked_sub(1)?)?;
        let curve = e.curve.as_ref()?;
        let u = e.progress(t);
        if let Some(k) = path {
            let value = curve.at(k);
            if u < 1. && i >= 2 {
                if let Some(prev) = &events[i - 2].curve {
                    return Some(prev.at(k).mix(value, u, curve.rotation));
                }
            }
            Some(value)
        } else {
            Some(curve.at(u))
        }
    }
}
#[derive(Default, PartialEq)]
struct Track {
    channels: [Channel; PROPS.len()],
    // Nodes this track was put under, in order of time.
    parents: Vec<usize>,
}
/// A parent or player in the scene. Each chart event makes a new one.
#[derive(Clone, PartialEq)]
struct Node {
    start: f32,
    track: usize,
    raw: Transform,
    // Version 3 can also give its start in the space of the room.
    place: Option<V>,
    spin: Option<Rotation>,
    sized: bool,
    // The start inside the parent it has at that time.
    base: Transform,
}
impl Node {
    fn new(start: f32, track: usize, raw: Transform) -> Self {
        Self {
            start,
            track,
            raw,
            place: None,
            spin: None,
            sized: false,
            base: raw,
        }
    }
    fn mirror(&self) -> Self {
        let mut raw = self.raw.mirror();
        if self.sized {
            raw.scale.0 = -raw.scale.0;
        }
        Self {
            raw,
            place: self.place.map(flip),
            spin: self.spin.map(Rotation::mirror),
            ..self.clone()
        }
    }
}
#[derive(Default, PartialEq)]
pub(super) struct Timeline {
    tracks: Vec<Track>,
    nodes: Vec<Node>,
    player: Vec<usize>,
    /// Version 2 charts, where Noodle leaves the start of a parent unmirrored.
    old: bool,
}
#[derive(Clone, Copy, PartialEq)]
struct Transform {
    pos: V,
    world: Rotation,
    local: Rotation,
    scale: V,
}
impl Default for Transform {
    fn default() -> Self {
        Self {
            pos: V::ZERO,
            world: Rotation::default(),
            local: Rotation::default(),
            scale: ONE,
        }
    }
}
impl Transform {
    fn mirror(self) -> Self {
        Self {
            pos: flip(self.pos),
            world: self.world.mirror(),
            local: self.local.mirror(),
            ..self
        }
    }
    fn parse(c: &J, old: bool) -> Self {
        let [world, local, scale] = if old {
            ["_rotation", "_localRotation", ""]
        } else {
            ["worldRotation", "localRotation", "scale"]
        };
        Self {
            world: Rotation::parse(&c[world]),
            local: Rotation::parse(&c[local]),
            scale: vector(&c[scale], ONE),
            ..Self::default()
        }
    }
    fn add(&mut self, p: Prop, val: Value) {
        match p {
            Position => self.pos = self.pos + offset(val.v),
            World => self.world = self.world * val.r,
            Local => self.local = self.local * val.r,
            Size => self.scale = mul(self.scale, val.v),
            _ => (),
        }
    }
}
/// Where something ends up in the room after all of its parents.
#[derive(Clone, Copy)]
struct Spot {
    pos: V,
    axes: [V; 3],
    rot: Rotation,
    signs: V,
    size: V,
}
impl Default for Spot {
    fn default() -> Self {
        Self {
            pos: V::ZERO,
            axes: [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)],
            rot: Rotation::default(),
            signs: ONE,
            size: ONE,
        }
    }
}
impl Spot {
    fn even(&self) -> bool {
        self.size.0 == self.size.1 && self.size.1 == self.size.2
    }
    fn lengths(axes: [V; 3]) -> V {
        V(axes[0].len(), axes[1].len(), axes[2].len())
    }
    fn map(&self, v: V) -> V {
        self.axes[0] * v.0 + self.axes[1] * v.1 + self.axes[2] * v.2
    }
    fn unmap(&self, v: V) -> V {
        if self.size == ONE && self.signs == ONE {
            return self.rot.inv().apply(v);
        }
        let [a, b, c] = self.axes;
        let volume = a.dot(b.cross(c));
        if volume == 0. {
            return v;
        }
        V(b.cross(c).dot(v), c.cross(a).dot(v), a.cross(b).dot(v)) * volume.recip()
    }
    fn join(self, pos: V, turn: Rotation, scale: V) -> Self {
        let sign = |x: f32| if x < 0. { -1. } else { 1. };
        let axis = |v: V| self.map(turn.apply(v));
        let axes = [
            axis(V(1., 0., 0.)) * scale.0,
            axis(V(0., 1., 0.)) * scale.1,
            axis(V(0., 0., 1.)) * scale.2,
        ];
        Self {
            pos: self.pos + self.map(pos),
            axes,
            rot: self.rot * turn.through(self.signs),
            signs: mul(self.signs, V(sign(scale.0), sign(scale.1), sign(scale.2))),
            size: if self.even() {
                V(scale.0.abs(), scale.1.abs(), scale.2.abs()) * self.size.0
            } else {
                Self::lengths(axes)
            },
        }
    }
    // The same object as seen by someone who moved to this spot.
    fn seen(&self, object: Self) -> Self {
        let axes = object.axes.map(|v| self.unmap(v));
        Self {
            pos: self.unmap(object.pos - self.pos),
            axes,
            rot: self.within(object.rot),
            signs: mul(self.signs, object.signs),
            size: if self.even() && self.size.0 > 0. {
                object.size * self.size.0.recip()
            } else {
                Self::lengths(axes)
            },
        }
    }
    fn within(&self, turn: Rotation) -> Rotation {
        (self.rot.inv() * turn).through(self.signs)
    }
    // Notes and walls look the same from the left and right, so any flip can
    // be written as a half turn.
    fn turn(&self) -> Rotation {
        let V(x, y, z) = self.signs;
        let x = x * (x * y * z);
        if x > 0. && y > 0. {
            self.rot
        } else if x > 0. {
            self.rot * Rotation([1., 0., 0., 0.])
        } else if y > 0. {
            self.rot * Rotation([0., 1., 0., 0.])
        } else {
            self.rot * Rotation([0., 0., 1., 0.])
        }
    }
}
// Charts may put tracks under each other in a circle.
struct Chain<'a> {
    id: usize,
    up: Option<&'a Chain<'a>>,
}
impl Chain<'_> {
    fn has(&self, id: usize) -> bool {
        self.id == id || self.up.is_some_and(|up| up.has(id))
    }
}
const DEPTH: usize = 16;
impl Timeline {
    fn mirror(&self) -> Self {
        let events = |list: &[Event], prop| {
            list.iter()
                .map(|event| {
                    let mut event = event.clone();
                    if let Some(curve) = &mut event.curve {
                        curve.mirror(prop);
                    }
                    event
                })
                .collect()
        };
        let mut out = Self {
            player: self.player.clone(),
            old: self.old,
            nodes: if self.old {
                self.nodes.clone()
            } else {
                self.nodes.iter().map(Node::mirror).collect()
            },
            tracks: self
                .tracks
                .iter()
                .map(|track| Track {
                    channels: std::array::from_fn(|i| Channel {
                        path: events(&track.channels[i].path, PROPS[i].0),
                        anim: events(&track.channels[i].anim, PROPS[i].0),
                    }),
                    parents: track.parents.clone(),
                })
                .collect(),
        };
        out.settle();
        out
    }
    // Version 3 parents can start at a place in the room, and a player keeps
    // the last place when it changes tracks.
    fn settle(&mut self) {
        if self.old {
            return;
        }
        for i in 0..self.nodes.len() {
            let node = &self.nodes[i];
            let mut base = node.raw;
            if let Some(k) = self.player.iter().position(|&p| p == i) {
                if let Some(&before) = k.checked_sub(1).and_then(|k| self.player.get(k)) {
                    base = self.resolve(before, node.start, None, DEPTH).0;
                }
            } else if node.place.is_some() || node.spin.is_some() {
                let chain = Chain {
                    id: node.track,
                    up: None,
                };
                let mut parents = self.tracks[node.track].parents.iter().rev();
                let outer = parents
                    .find(|&&p| p < i)
                    .and_then(|&p| self.spot(p, node.start, Some(&chain), DEPTH))
                    .unwrap_or_default();
                if let Some(place) = node.place {
                    base.pos = outer.unmap(place - outer.pos);
                }
                if let Some(spin) = node.spin {
                    base.local = outer.within(spin);
                }
            }
            self.nodes[i].base = base;
        }
    }
    fn parent(&self, track: usize, t: f32) -> Option<usize> {
        let parents = &self.tracks[track].parents;
        let i = parents.partition_point(|&p| self.nodes[p].start <= t);
        parents.get(i.checked_sub(1)?).copied()
    }
    fn player(&self, t: f32) -> Option<usize> {
        let i = self.player.partition_point(|&p| self.nodes[p].start <= t);
        self.player.get(i.checked_sub(1)?).copied()
    }
    fn above(&self, track: usize, t: f32, chain: &Chain, room: usize) -> Option<Spot> {
        self.spot(self.parent(track, t)?, t, Some(chain), room)
    }
    fn spot(&self, node: usize, t: f32, up: Option<&Chain>, room: usize) -> Option<Spot> {
        if room == 0 || up.is_some_and(|up| up.has(self.nodes[node].track)) {
            return None;
        }
        let (x, outer) = self.resolve(node, t, up, room - 1);
        Some(outer.join(x.pos, x.world * x.local, x.scale))
    }
    // A node inside its parent, and where that parent is.
    fn resolve(&self, node: usize, t: f32, up: Option<&Chain>, room: usize) -> (Transform, Spot) {
        let Node {
            start, track, base, ..
        } = self.nodes[node];
        let chain = Chain { id: track, up };
        let outer = self.above(track, t, &chain, room).unwrap_or_default();
        let tr = &self.tracks[track];
        let mut x = base;
        if self.old {
            for prop in [Position, World, Local, Size] {
                if let Some(v) = Channel::at(&tr.channels[prop as usize].anim, t, None) {
                    x.add(prop, v)
                }
            }
            x.pos = x.world.apply(x.pos);
            return (x, outer);
        }
        // Version 3 sets the whole transform whenever its track changes.
        // Between changes it rides along with its parent.
        let moved = self
            .parent(track, t)
            .filter(|&p| p > node)
            .map(|p| self.nodes[p].start);
        let Some(last) = tr
            .changed(start, t)
            .into_iter()
            .chain(moved)
            .reduce(f32::max)
        else {
            return (x, outer);
        };
        let parent = |at: f32| {
            if at == t {
                outer
            } else {
                // Looking back costs more than walking up.
                self.above(track, at, &chain, room.saturating_sub(4))
                    .unwrap_or_default()
            }
        };
        if let Some((v, _)) = tr.held(Size, last, start) {
            x.scale = v.v;
        }
        if let Some((v, at, near)) = tr.either(Local, Spin, last, start) {
            x.local = if near { v.r } else { parent(at).within(v.r) };
        }
        if let Some((v, at, near)) = tr.either(Near, Place, last, start) {
            let v = meters(v.v);
            x.pos = if near {
                v
            } else {
                let outer = parent(at);
                outer.unmap(v - outer.pos)
            };
        }
        (x, outer)
    }
}
impl Track {
    fn changed(&self, since: f32, t: f32) -> Option<f32> {
        self.channels
            .iter()
            .filter_map(|ch| {
                let i = ch.anim.partition_point(|e| e.start <= t);
                Some(ch.anim[i.checked_sub(1)?].end().min(t))
            })
            .filter(|&at| at >= since)
            .reduce(f32::max)
    }
    // The value set at a time. A cleared property leaves its last value.
    fn held(&self, prop: Prop, t: f32, since: f32) -> Option<(Value, f32)> {
        let events = &self.channels[prop as usize].anim;
        let i = events.partition_point(|e| e.start <= t).checked_sub(1)?;
        if let Some(curve) = &events[i].curve {
            return Some((curve.at(events[i].progress(t)), t));
        }
        let j = events[..i].iter().rposition(|e| e.curve.is_some())?;
        let at = events[j + 1].start;
        let curve = events[j].curve.as_ref().filter(|_| at > since)?;
        Some((curve.at(events[j].progress(at)), at))
    }
    // The value inside the parent wins over the one in the room.
    fn either(&self, near: Prop, far: Prop, t: f32, since: f32) -> Option<(Value, f32, bool)> {
        let far = self.held(far, t, since).map(|(v, at)| (v, at, false));
        let near = self.held(near, t, since).map(|(v, at)| (v, at, true));
        match (near, far) {
            (Some(near), Some(far)) => Some(if near.1 >= far.1 { near } else { far }),
            (near, far) => near.or(far),
        }
    }
}
pub(super) struct Loader<'a> {
    defs: HashMap<&'a str, &'a J>,
    names: HashMap<&'a str, usize>,
    data: Arc<Timeline>,
}
fn names(v: &J) -> impl Iterator<Item = &str> {
    v.as_str()
        .into_iter()
        .chain(list(v).iter().filter_map(J::as_str))
}
impl<'a> Loader<'a> {
    pub(super) fn new(cd: &'a J, tempo: &Tempo, old: bool) -> Self {
        let mut defs = HashMap::new();
        let points = get(cd, "pointDefinitions|_pointDefinitions");
        if let Some(map) = points.as_object() {
            for (k, v) in map {
                defs.insert(k.as_str(), v);
            }
        }
        for p in list(points) {
            defs.insert(s(p, "name|_name"), get(p, "points|_points"));
        }
        let mut ids = HashMap::new();
        let mut data = Timeline {
            old,
            ..Timeline::default()
        };
        let mut id = |k: &'a str, tracks: &mut Vec<Track>| {
            *ids.entry(k).or_insert_with(|| {
                tracks.push(Track::default());
                tracks.len() - 1
            })
        };
        let mut events: Vec<_> = list(get(cd, "customEvents|_customEvents")).iter().collect();
        events.sort_by(|a, b| n(a, "b|_time").total_cmp(&n(b, "b|_time")));
        for event in events {
            let d = get(event, "d|_data|data");
            let beat = n(event, "b|_time");
            let start = tempo.at(beat);
            let kind = s(event, "t|_type|type");
            let tracks = get(d, "track|_track");
            match kind {
                "AssignTrackParent" => {
                    let Some(name) = get(d, "parentTrack|_parentTrack").as_str() else {
                        continue;
                    };
                    let parent = id(name, &mut data.tracks);
                    let mut node = if old {
                        let mut base = Transform::parse(d, true);
                        base.pos = offset(vector(&d["_position"], V::ZERO));
                        base.scale = vector(&d["_scale"], ONE);
                        Node::new(start, parent, base)
                    } else {
                        let place =
                            |k: &str| d[k].is_array().then(|| meters(vector(&d[k], V::ZERO)));
                        let turn = |k: &str| (!d[k].is_null()).then(|| Rotation::parse(&d[k]));
                        let (near, local) = (place("localPosition"), turn("localRotation"));
                        let raw = Transform {
                            pos: near.unwrap_or(V::ZERO),
                            local: local.unwrap_or_default(),
                            scale: vector(&d["scale"], ONE),
                            ..Transform::default()
                        };
                        Node {
                            place: place("position").filter(|_| near.is_none()),
                            spin: turn("rotation").filter(|_| local.is_none()),
                            ..Node::new(start, parent, raw)
                        }
                    };
                    node.sized = d["scale"].is_array();
                    data.nodes.push(node);
                    for k in names(get(d, "childrenTracks|_childrenTracks")) {
                        let child = id(k, &mut data.tracks);
                        if child != parent {
                            data.tracks[child].parents.push(data.nodes.len() - 1);
                        }
                    }
                }
                "AssignPlayerToTrack" if matches!(s(d, "target|_target"), "" | "Root" | "root") => {
                    if let Some(k) = tracks.as_str() {
                        let track = id(k, &mut data.tracks);
                        data.player.push(data.nodes.len());
                        data.nodes
                            .push(Node::new(start, track, Transform::default()));
                    }
                }
                "AnimateTrack" | "AssignPathAnimation" => {
                    let path = kind == "AssignPathAnimation";
                    // The mod uses the tempo at the event for the whole length.
                    let duration = (n(d, "duration|_duration") * 60. / tempo.bpm_at(beat)).max(0.);
                    let ease = Ease::parse(s(d, "easing|_easing"));
                    let repeat = if old {
                        0.
                    } else {
                        n(d, "repeat").max(0.).floor()
                    };
                    for (prop, key) in props(old) {
                        let used = match prop {
                            Absolute => path,
                            Place | Near | Spin | Time => !path,
                            _ => true,
                        };
                        let v = &d[key];
                        if !used || v.is_null() && d.get(key).is_none() {
                            continue;
                        }
                        let curve = Curve::parse(v, prop, &defs);
                        if !v.is_null() && curve.is_none() {
                            continue;
                        }
                        for k in names(tracks) {
                            let index = id(k, &mut data.tracks);
                            let ch = &mut data.tracks[index].channels[prop as usize];
                            let dst = if path { &mut ch.path } else { &mut ch.anim };
                            dst.push(Event {
                                start,
                                duration,
                                ease,
                                repeat,
                                curve: curve.clone(),
                            });
                        }
                    }
                }
                _ => (),
            }
        }
        data.settle();
        Self {
            defs,
            names: ids,
            data: Arc::new(data),
        }
    }
    /// Most arcs stand still in their lane and need no animation.
    pub(super) fn arc(&self, c: &J, turn: i32) -> Option<Box<Animation>> {
        let keys = if self.data.old {
            "_track|_animation|_rotation|_localRotation"
        } else {
            "track|animation|worldRotation|localRotation|scale"
        };
        if get(c, keys).is_null() && self.data.player.is_empty() {
            return None;
        }
        self.animation(c, turn)
    }
    pub(super) fn animation(&self, c: &J, turn: i32) -> Option<Box<Animation>> {
        if !c.is_object() && self.data.player.is_empty() && turn == 0 {
            return None;
        }
        let a = get(c, "animation|_animation");
        let track = get(c, "track|_track");
        let tracks: Vec<_> = names(track)
            .filter_map(|k| self.names.get(k).copied())
            .collect();
        let mut base = Transform::parse(c, self.data.old);
        // A custom rotation replaces the one from the chart's lane events.
        if get(c, "worldRotation|_rotation").is_null() {
            base.world = Rotation::from_angles(V(0., turn as f32, 0.));
        }
        let flip = get(c, "flip|_flip");
        let flip = flip.is_array().then(|| {
            [
                flip[0].as_f64().map(|x| (x as f32 + 0.5) * 0.6),
                flip[1].as_f64().map(|y| y as f32),
            ]
        });
        let local: Vec<_> = if a.is_object() {
            props(self.data.old)
                .filter(|(prop, _)| (*prop as usize) < Time as usize)
                .filter_map(|(prop, key)| Some((prop, Curve::parse(&a[key], prop, &self.defs)?)))
                .collect()
        } else {
            vec![]
        };
        let rgba = get(c, "color|_color");
        let tint = (list(rgba).len() >= 3).then(|| {
            [
                num(&rgba[0], 1.),
                num(&rgba[1], 1.),
                num(&rgba[2], 1.),
                num(&rgba[3], 1.),
            ]
        });
        if tint.is_none()
            && local.is_empty()
            && tracks.is_empty()
            && self.data.player.is_empty()
            && base == Transform::default()
            && flip.is_none()
        {
            return None;
        }
        Some(Box::new(Animation {
            tint,
            base,
            flip,
            local,
            tracks,
            lone: names(track).count() == 1,
            data: self.data.clone(),
        }))
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Animation {
    tint: Option<[f32; 4]>,
    base: Transform,
    pub(super) flip: Option<[Option<f32>; 2]>,
    local: Vec<(Prop, Curve)>,
    tracks: Vec<usize>,
    // The mod looks up a single track's interactable path under a wrong name.
    lone: bool,
    data: Arc<Timeline>,
}
pub(super) struct Frame {
    tint: Option<[f32; 4]>,
    transform: Transform,
    absolute: Option<V>,
    opacity: f32,
    arrow: Option<f32>,
    interact: f32,
}
impl Frame {
    fn add(&mut self, p: Prop, v: Value) {
        match p {
            Absolute => self.absolute = Some(self.absolute.unwrap_or(V::ZERO) + offset(v.v)),
            Tint => {
                let color = self.tint.get_or_insert([1.; 4]);
                for (c, v) in color.iter_mut().zip([v.v.0, v.v.1, v.v.2, v.alpha]) {
                    *c *= v;
                }
            }
            Dissolve => self.opacity *= v.v.0,
            Arrow => *self.arrow.get_or_insert(1.) *= v.v.0,
            Interact => self.interact *= v.v.0,
            _ => self.transform.add(p, v),
        }
    }
}
impl Animation {
    // All objects of a chart share one timeline, so it is mirrored once.
    pub(super) fn mirror(&mut self, shared: &mut Option<Arc<Timeline>>) {
        self.base = self.base.mirror();
        for (prop, curve) in &mut self.local {
            curve.mirror(*prop);
        }
        let data = &self.data;
        self.data = shared
            .get_or_insert_with(|| Arc::new(data.mirror()))
            .clone();
    }
    pub(super) fn clock(&self, t: f32) -> Option<f32> {
        self.tracks.iter().find_map(|&i| {
            Channel::at(&self.data.tracks[i].channels[Time as usize].anim, t, None).map(|v| v.v.0)
        })
    }
    fn frame(&self, t: f32, k: f32) -> (Frame, Option<usize>) {
        let mut f = Frame {
            tint: None,
            transform: self.base,
            absolute: None,
            opacity: 1.,
            arrow: None,
            interact: 1.,
        };
        let mut parent = None;
        for &i in &self.tracks {
            parent = self.data.parent(i, t).or(parent);
            for (ch, prop) in self.data.tracks[i]
                .channels
                .iter()
                .zip(PROPS)
                .take(Time as usize)
            {
                if let Some(v) = Channel::at(&ch.anim, t, None) {
                    f.add(prop.0, v)
                }
            }
        }
        for &i in &self.tracks {
            for (ch, (prop, ..)) in self.data.tracks[i]
                .channels
                .iter()
                .zip(PROPS)
                .take(Time as usize)
            {
                if ch.path.is_empty()
                    || prop == Interact && self.lone
                    || self.local.iter().any(|(p, _)| *p == prop)
                {
                    continue;
                }
                if let Some(v) = Channel::at(&ch.path, t, Some(k)) {
                    f.add(prop, v)
                }
            }
        }
        for (p, curve) in &self.local {
            f.add(*p, curve.at(k))
        }
        (f, parent)
    }
    // Where the object is for the player, and the turn of its lane.
    fn spot(&self, t: f32, x: Transform, parent: Option<usize>) -> (Spot, Rotation) {
        let outer = parent
            .and_then(|p| self.data.spot(p, t, None, DEPTH))
            .unwrap_or_default();
        let lane = outer.rot * x.world.through(outer.signs);
        let spot = outer.join(x.pos, x.world * x.local, x.scale);
        match self
            .data
            .player(t)
            .and_then(|p| self.data.spot(p, t, None, DEPTH))
        {
            Some(player) => (player.seen(spot), player.within(lane)),
            None => (spot, lane),
        }
    }
    pub(super) fn apply(&self, t: f32, k: f32, anchor: V, sample: &mut Sample) {
        let (f, parent) = self.frame(t, k);
        let mut x = f.transform;
        x.pos = x
            .world
            .apply(f.absolute.map_or(sample.p, |v| anchor + v) + x.pos);
        let (spot, world) = self.spot(t, x, parent);
        let turn = spot.turn();
        sample.p = spot.pos;
        sample.axes = sample.axes.map(|axis| turn.apply(axis));
        sample.lane = Some(Lane { world, turn });
        sample.size = mul(sample.size, spot.size);
        sample.opacity = f.opacity.clamp(0., 1.);
        sample.tint = f.tint.or(self.tint);
        // Body and symbol have independent cutout channels.
        sample.arrow = f.arrow.unwrap_or(1.).clamp(0., 1.);
        sample.interactive = f.interact >= 1.;
    }
}
/// An arc that a map moves as a whole.
pub(crate) struct ArcMotion {
    spot: Spot,
    depth: f32,
    /// Song time its shape is drawn for.
    pub(crate) time: f32,
    pub(crate) opacity: f32,
}
impl ArcMotion {
    pub(super) fn new(
        anim: &Animation,
        time: f32,
        (start, end): (f32, f32),
        (speed, half): (f32, f32),
        hit_plane: f32,
    ) -> Self {
        let span = 1.5 * half + end - start;
        let (k, clock) = match anim.clock(time) {
            Some(k) => (k, start - half + k * span),
            None => ((time - start + half) / span, time),
        };
        let (f, parent) = anim.frame(time, k.max(0.));
        // The arc turns and grows around the depth of its first point.
        let depth = hit_plane - (start - clock) * speed;
        let mut x = f.transform;
        x.pos = match f.absolute {
            Some(v) => v + x.pos,
            None => x.world.apply(x.pos + V(0., 0., depth)),
        };
        Self {
            spot: anim.spot(time, x, parent).0,
            depth,
            time: clock,
            opacity: f.opacity.clamp(0., 1.),
        }
    }
    pub(crate) fn place(&self, v: V) -> V {
        self.spot.pos + self.spot.map(v - V(0., 0., self.depth))
    }
    /// A point of the room as the still arc would see it.
    pub(crate) fn lane(&self, v: V) -> V {
        self.spot.unmap(v - self.spot.pos) + V(0., 0., self.depth)
    }
}
#[derive(PartialEq)]
pub(super) struct WallMotion {
    pub(super) jump: Option<(f32, f32)>,
    pub(super) depth: Option<f32>,
    pub(super) anim: Option<Box<Animation>>,
}
// The turn a map animation gives an object's lane, and the object in it.
#[derive(Clone, Copy)]
pub(crate) struct Lane {
    world: Rotation,
    turn: Rotation,
}
impl Sample {
    // The way to the head, seen from the object's own lane.
    pub(super) fn way(&self, head: V) -> V {
        let way = head - self.p;
        self.lane.map_or(way, |lane| lane.world.inv().apply(way))
    }
    // Takes the direction the object faces in its lane.
    pub(crate) fn face(&mut self, axes: [V; 3]) {
        self.axes = self
            .lane
            .map_or(axes, |lane| axes.map(|v| lane.turn.apply(v)));
    }
    pub(crate) fn facing(&self) -> [V; 3] {
        let axes = self.axes;
        self.lane
            .map_or(axes, |lane| axes.map(|v| lane.turn.inv().apply(v)))
    }
    pub(crate) fn project(&self, v: V) -> V {
        V(
            v.dot(self.axes[0]),
            v.dot(self.axes[1]),
            v.dot(self.axes[2]),
        )
    }
    pub(crate) fn contains(&self, p: V) -> bool {
        let q = self.project(p - self.p);
        self.interactive
            && q.0.abs() <= self.size.0
            && q.1.abs() <= self.size.1
            && q.2.abs() <= self.size.2
    }
}
impl Wall {
    pub(crate) fn animated(&self) -> bool {
        self.motion.is_some()
    }
    pub(crate) fn sample(&self, t: f32, head_z: f32, speed: f32, half: f32) -> Option<Sample> {
        let m = self.motion.as_ref();
        let (speed, half) = m.and_then(|m| m.jump).unwrap_or((speed, half));
        let len = self.end - self.t;
        let dt = self.t - t;
        if dt > half + 0.5 || dt < -len - half {
            return None;
        }
        let anim = m.and_then(|m| m.anim.as_ref());
        let span = (2. * half + len).max(0.0001);
        let k = anim.and_then(|a| a.clock(t)).filter(|_| dt <= half);
        let delta = k.map_or(dt, |x| half - x * span);
        let depth = m.and_then(|m| m.depth).unwrap_or(len * speed * 0.5);
        let front = head_z + crate::scene::wall_front(delta, half, speed);
        // The obstacle transform is at bottom center on the approaching face.
        let mut wall = Sample {
            p: V(self.center.0, self.center.1 - self.ext.1, front),
            size: V(self.ext.0, self.ext.1, depth),
            axes: [V(1., 0., 0.), V(0., 1., 0.), V(0., 0., 1.)],
            opacity: 1.,
            arrow: 1.,
            tint: None,
            interactive: true,
            lane: None,
        };
        if let Some(a) = anim {
            let anchor = V(wall.p.0, wall.p.1, -(dt - half).max(0.) * 200.);
            a.apply(t, k.unwrap_or((half - dt) / span), anchor, &mut wall);
        }
        wall.p = wall.p + wall.axes[1] * wall.size.1 - wall.axes[2] * wall.size.2;
        wall.size = V(wall.size.0.abs(), wall.size.1.abs(), wall.size.2.abs());
        Some(wall)
    }
}
#[cfg(test)]
mod checks {
    use super::*;
    use crate::game::tests::chart_needing;
    use crate::map::{Chart, HIT_DEPTH};
    fn chart_from_json(beatmap: &str) -> Chart {
        chart_needing(beatmap, "Noodle Extensions")
    }
    #[test]
    fn charts_without_the_requirement_keep_only_colors() {
        let text = r#"{"colorNotes":[{"b":4,"x":1,"customData":{"color":[0.8,0.6,0.4],"track":"a","coordinates":[2,2],"noteJumpMovementSpeed":30,"noteJumpStartBeatOffset":1,"uninteractable":true,"animation":{"offsetPosition":[1,0,0]}}}],
            "customData":{"fakeColorNotes":[{"b":5,"x":1}],"customEvents":[{"b":0,"t":"AnimateTrack","d":{"track":"a","offsetPosition":[1,0,0]}}]}}"#;
        let bare = r#"{"colorNotes":[{"b":4,"x":1}]}"#;
        let plain = chart_needing(bare, "Chroma");
        for need in ["Chroma", ""] {
            let c = chart_needing(text, need);
            assert_eq!(c.notes.len(), 1);
            let (a, b) = (&c.notes[0], &plain.notes[0]);
            assert_eq!((a.speed, a.half, a.fake), (b.speed, b.half, false));
            for t in [1.5, 1.9, 2.] {
                assert_eq!(a.sample(t).p, b.sample(t).p);
            }
            assert_eq!(a.sample(2.).tint, Some([0.8, 0.6, 0.4, 1.]));
        }
        assert_ne!(chart_from_json(text).notes[0].speed, plain.notes[0].speed);
    }
    #[test]
    fn parent_and_player_cancel_across_seeks() {
        let c = chart_from_json(
            r#"{"_notes":[{"_time":4,"_lineIndex":1,"_customData":{"_track":"child","_animation":{"_dissolve":"fade","_dissolveArrow":[1]}}}],"_customData":{"_pointDefinitions":[{"_name":"fade","_points":[[0,0],[1,1,"easeInQuad"]]}],"_customEvents":[{"_time":0,"_type":"AssignTrackParent","_data":{"_childrenTracks":["child"],"_parentTrack":"parent"}},{"_time":0,"_type":"AssignPlayerToTrack","_data":{"_track":"player"}},{"_time":0,"_type":"AnimateTrack","_data":{"_track":["player","parent"],"_duration":8,"_position":[[0,0,0,0],[0,1000,200,1]]}},{"_time":0,"_type":"AnimateTrack","_data":{"_track":"player","_localRotation":[0,60,30]}},{"_time":0,"_type":"AssignTrackParent","_data":{"_childrenTracks":["child"],"_parentTrack":"rotation"}},{"_time":0,"_type":"AssignTrackParent","_data":{"_childrenTracks":["rotation"],"_parentTrack":"parent"}},{"_time":0,"_type":"AnimateTrack","_data":{"_track":"rotation","_rotation":[0,60,30]}},{"_time":3,"_type":"AnimateTrack","_data":{"_track":"child","_position":[1,0,0]}}]}}"#,
        );
        let note = &c.notes[0];
        let at = note.sample(2.);
        assert!((at.p.1 - note.p.1).abs() < 0.001 && (at.p.0 - note.p.0 - 0.6).abs() < 0.001);
        assert!((at.opacity - 0.25).abs() < 0.001 && at.arrow == 1.);
        assert!((note.sample(1.4).p.0 - note.p.0).abs() < 0.001);
        assert_eq!(note.sample(2.).p, at.p);
    }
    #[test]
    fn animated_wall_bounds_and_path_override() {
        let c = chart_from_json(
            r#"{"colorNotes":[{"b":4,"x":1,"customData":{"track":"a","animation":{"offsetPosition":[1,0,0]}}}],"obstacles":[{"b":4,"d":1,"w":1,"h":3,"customData":{"track":"a","size":[1,3,2],"localRotation":[0,0,90]}}],"customData":{"customEvents":[{"b":0,"t":"AssignPathAnimation","d":{"track":"a","offsetPosition":[2,0,0]}},{"b":0,"t":"AnimateTrack","d":{"track":"a","offsetPosition":[1,0,0]}}]}}"#,
        );
        let n = &c.notes[0];
        assert!((n.sample(2.).p.0 - n.p.0 - 1.2).abs() < 0.001);
        let w = &c.walls[0];
        let s = w.sample(2., 0., 10., 1.).unwrap();
        assert!((s.p.0 - w.center.0 - 0.9).abs() < 0.001);
        assert!(s.contains(s.p + V(0.7, 0., 0.)));
        assert!(!s.contains(s.p + V(0., 0.7, 0.)));
    }
    #[test]
    fn animated_colors_seek_and_body_dissolve_leaves_the_symbol_visible() {
        let c = chart_from_json(
            r#"{"colorNotes":[{"b":4,"x":1,"customData":{"color":[0.8,0.6,0.4],"animation":{"dissolve":[0]}}}],
            "obstacles":[{"b":4,"w":1,"h":2,"d":2,"customData":{"track":"sky","animation":{"color":"blue"}}}],
            "customData":{"pointDefinitions":{"blue":[0.5,1,1,0.5]},"customEvents":[{"b":0,"t":"AnimateTrack","d":{"track":"sky","duration":8,"color":[[0,0,1,0,0],[1,1,1,1,1]]}}]}}"#,
        );
        let s = c.notes[0].sample(2.);
        assert_eq!(s.tint, Some([0.8, 0.6, 0.4, 1.]));
        assert_eq!((s.opacity, s.arrow), (0., 1.));
        let at = |time| c.walls[0].sample(time, 0., 10., 2.).unwrap().tint.unwrap();
        assert_eq!(at(2.), [0.25, 0.5, 1., 0.25]);
        assert_eq!(at(1.), [0.125, 0.25, 1., 0.125]);
    }
    #[test]
    fn animated_notes_turn_like_plain_ones_in_their_lane() {
        use crate::game::{Game, Mods};
        // On this beat both spots start their jump with the same random tilt.
        let play = |custom: &str, lane: Rotation| {
            let c = chart_from_json(&format!(
                r#"{{"colorNotes":[{{"b":3.98,"d":4,"customData":{{{custom}}}}}]}}"#
            ));
            let mut g = Game::new(&c, Mods::default(), 0.);
            let n = &c.notes[0];
            // Late cuts keep the last direction before the beat.
            let frames = (0..200).map(|i| {
                let t = n.t - 0.9 + i as f32 * 0.005;
                // Beat Saber shifts a turned lane by the depth of the head in
                // the room. On this path both lanes see the same depth.
                let w = 0.2 * (t * 5.).sin();
                let head = lane.apply(V(w, 1.6, w));
                g.tick(&c, t, [None; 2], head);
                [g.sample(&c, 0, t), n.at_head(t, head)]
                    .map(|s| [s.p, s.axes[0], s.axes[1], s.axes[2]].map(|v| lane.inv().apply(v)))
            });
            frames.collect::<Vec<_>>()
        };
        let same = |a: &[[[V; 4]; 2]], b: &[[[V; 4]; 2]]| {
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                for (a, b) in a.as_flattened().iter().zip(b.as_flattened()) {
                    assert!((*a - *b).len() < 0.001, "frame {i} {a:?} {b:?}");
                }
            }
        };
        let still = Rotation::default();
        let plain = play(r#""coordinates":[1,0]"#, still);
        let moved = r#""coordinates":[0.6,0],"animation":{"offsetPosition":[0.4,0,0]}"#;
        same(&play(moved, still), &plain);
        let side = Rotation::from_angles(V(0., 90., 0.));
        same(
            &play(r#""coordinates":[1,0],"worldRotation":[0,90,0]"#, side),
            &plain,
        );
        let roll = Rotation::from_angles(V(0., 0., 30.));
        let tilted = play(r#""coordinates":[1,0],"localRotation":[0,0,30]"#, still);
        let expected = plain
            .iter()
            .map(|f| f.map(|[p, x, y, z]| [p, roll.apply(x), roll.apply(y), roll.apply(z)]))
            .collect::<Vec<_>>();
        same(&tilted, &expected);
    }
    // A version 3 chart with one note on track "n", and its place without events.
    fn modern(events: &str, custom: &str) -> (Chart, Chart) {
        let chart = |events: &str| {
            chart_from_json(&format!(
                r#"{{"colorNotes":[{{"b":4,"x":2,"y":1,"customData":{{{custom}}}}}],"customData":{{"customEvents":[{events}]}}}}"#
            ))
        };
        (chart(events), chart(""))
    }
    fn close(a: V, b: V) {
        assert!((a - b).len() < 0.001, "{a:?} {b:?}");
    }
    const TRACK: &str = r#""track":"n""#;
    #[test]
    fn modern_parents_are_placed_in_metres() {
        let up = r#"{"b":0,"t":"AssignTrackParent","d":{"parentTrack":"p","childrenTracks":["n"],"position":[1,2,3],"rotation":[0,90,0]}}"#;
        let side = Rotation::from_angles(V(0., 90., 0.));
        let (c, still) = modern(up, TRACK);
        let p = still.notes[0].sample(1.9).p;
        close(c.notes[0].sample(1.9).p, V(1., 2., -3.) + side.apply(p));
        // The names for notes and walls do nothing to a parent here.
        let more = r#",{"b":0,"t":"AnimateTrack","d":{"track":"p","offsetPosition":[5,0,0],"offsetWorldRotation":[0,45,0]}}"#;
        let (c, _) = modern(&format!("{up}{more}"), TRACK);
        close(c.notes[0].sample(1.9).p, V(1., 2., -3.) + side.apply(p));
        // Animated values replace the start.
        let more = r#",{"b":1,"t":"AnimateTrack","d":{"track":"p","position":[2,0,0]}},{"b":3,"t":"AnimateTrack","d":{"track":"p","position":null}}"#;
        let (c, _) = modern(&format!("{up}{more}"), TRACK);
        for t in [1.4, 1.9] {
            let p = still.notes[0].sample(t).p;
            close(c.notes[0].sample(t).p, V(2., 0., 0.) + side.apply(p));
        }
    }
    #[test]
    fn modern_parents_keep_world_and_local_starts_apart() {
        let chain = |start: &str, more: &str| {
            let (c, still) = modern(
                &format!(
                    r#"{{"b":0,"t":"AssignTrackParent","d":{{"parentTrack":"g","childrenTracks":["p"],"position":[10,0,0],"rotation":[0,90,0]}}}},
                    {{"b":0,"t":"AssignTrackParent","d":{{"parentTrack":"p","childrenTracks":["n"],{start}}}}}{more}"#
                ),
                TRACK,
            );
            (c.notes[0].sample(1.9).p, still.notes[0].sample(1.9).p)
        };
        let side = Rotation::from_angles(V(0., 90., 0.));
        let (at, p) = chain(r#""position":[1,0,0],"rotation":[0,0,0]"#, "");
        close(at, V(1., 0., 0.) + p);
        let (at, p) = chain(r#""localPosition":[1,0,0],"position":[7,7,7]"#, "");
        close(at, V(10., 0., 0.) + side.apply(V(1., 0., 0.) + p));
        // A parent that was placed in the room still rides along afterwards.
        let ride = r#",{"b":2,"t":"AnimateTrack","d":{"track":"g","position":[30,0,0]}}"#;
        let (at, p) = chain(r#""position":[1,0,0],"rotation":[0,0,0]"#, ride);
        close(at, V(21., 0., 0.) + p);
        let hold = r#",{"b":2,"t":"AnimateTrack","d":{"track":"g","position":[30,0,0]}},
            {"b":3,"t":"AnimateTrack","d":{"track":"p","position":[1,0,0]}}"#;
        let (at, p) = chain(r#""position":[1,0,0],"rotation":[0,0,0]"#, hold);
        close(at, V(1., 0., 0.) + p);
    }
    #[test]
    fn modern_parents_scale_and_change() {
        let up = r#"{"b":0,"t":"AssignTrackParent","d":{"parentTrack":"p","childrenTracks":["n"],"localPosition":[1,0,0],"scale":[2,1,0.5]}}"#;
        let (mut c, mut still) = modern(up, TRACK);
        let (a, b) = (c.notes[0].sample(1.9), still.notes[0].sample(1.9));
        close(a.p, V(1. + 2. * b.p.0, b.p.1, 0.5 * b.p.2));
        close(a.size, V(2. * b.size.0, b.size.1, 0.5 * b.size.2));
        // Noodle also flips a fixed scale when left handed.
        c.mirror();
        still.mirror();
        let (a, b) = (c.notes[0].sample(1.9), still.notes[0].sample(1.9));
        close(a.p, V(-1. - 2. * b.p.0, b.p.1, 0.5 * b.p.2));
        assert!(a.size.0 > 0.);
        let swap = r#",{"b":3,"t":"AssignTrackParent","d":{"parentTrack":"q","childrenTracks":["n"],"localPosition":[0,4,0]}}"#;
        let (c, still) = modern(&format!("{up}{swap}"), TRACK);
        let p = still.notes[0].sample(1.9).p;
        close(c.notes[0].sample(1.9).p, p + V(0., 4., 0.));
        let ring = r#",{"b":0,"t":"AssignTrackParent","d":{"parentTrack":"n","childrenTracks":["p"],"position":[1,0,0]}}"#;
        let (c, _) = modern(&format!("{up}{ring}"), TRACK);
        assert!(c.notes[0].sample(1.9).p.len().is_finite());
    }
    #[test]
    fn modern_players_move_turn_and_scale() {
        let first = r#"{"b":0,"t":"AssignPlayerToTrack","d":{"track":"a"}},{"b":0,"t":"AnimateTrack","d":{"track":"a","position":[1,0,2],"scale":[2,2,2],"localRotation":[0,90,0]}}"#;
        let side = Rotation::from_angles(V(0., 90., 0.));
        let (c, still) = modern(first, "");
        let (a, b) = (c.notes[0].sample(1.9), still.notes[0].sample(1.9));
        let place = side.inv().apply(b.p - V(1., 0., -2.)) * 0.5;
        close(a.p, place);
        close(a.size, b.size * 0.5);
        // The player stays where the first track left it.
        let next = r#",{"b":3,"t":"AssignPlayerToTrack","d":{"track":"b"}}"#;
        let (c, _) = modern(&format!("{first}{next}"), "");
        close(c.notes[0].sample(1.9).p, place);
    }
    #[test]
    fn modern_values_follow_the_mod() {
        let shift = |events: &str, custom: &str, t: f32| {
            let (c, _) = modern(events, custom);
            let (still, _) = modern("", TRACK);
            c.notes[0].sample(t).p.0 - still.notes[0].sample(t).p.0
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.001, "{a} {b}");
        let twice = r#"{"b":0,"t":"AnimateTrack","d":{"track":"n","duration":2,"repeat":1,"offsetPosition":[[0,0,0,0],[1,0,0,1]]}}"#;
        near(shift(twice, TRACK, 1.5), 0.3);
        near(shift(twice, TRACK, 2.), 0.6);
        // Point order is kept as written.
        let mixed = r#"{"b":0,"t":"AnimateTrack","d":{"track":"n","duration":4,"offsetPosition":[[0,0,0,0],[4,0,0,0.9],[2,0,0,0.5],[3,0,0,1]]}}"#;
        near(shift(mixed, TRACK, 1.5), 0.6 * 2.5);
        for (value, expected) in [
            (r#"[1,0,0,[2,1,1,"opMul"]]"#, 2.),
            (
                r#"[[0,0,0,0],[1,0,0,[2,0,0,[1,0,0,"opSub"],"opAdd"],1]]"#,
                2.,
            ),
            (r#"[6,0,0,[2,1,1,"opDiv"]]"#, 3.),
        ] {
            let event = format!(
                r#"{{"b":0,"t":"AnimateTrack","d":{{"track":"n","duration":1,"offsetPosition":{value}}}}}"#
            );
            near(shift(&event, TRACK, 1.9), expected * 0.6);
        }
        // Version 2 names do nothing in a version 3 chart.
        near(
            shift(
                "",
                r#""track":"n","animation":{"_position":[1,0,0],"position":[1,0,0]}"#,
                1.9,
            ),
            0.,
        );
        let off = r#"{"b":0,"t":"AssignPathAnimation","d":{"track":"n","interactable":[0]}}"#;
        assert!(modern(off, TRACK).0.notes[0].sample(1.9).interactive);
        assert!(
            !modern(off, r#""track":["n","m"]"#).0.notes[0]
                .sample(1.9)
                .interactive
        );
    }
    #[test]
    fn version_2_charts_do_not_repeat() {
        let c = chart_from_json(
            r#"{"_notes":[{"_time":4,"_lineIndex":2,"_customData":{"_track":"n"}}],"_customData":{"_customEvents":[{"_time":0,"_type":"AnimateTrack","_data":{"_track":"n","_duration":2,"_repeat":1,"_position":[[0,0,0,0],[1,0,0,1]]}}]}}"#,
        );
        let n = &c.notes[0];
        assert!((n.sample(1.5).p.0 - n.p.0 - 0.6).abs() < 0.001);
    }
    #[test]
    fn arcs_move_with_their_own_track() {
        let chart = |custom: &str, events: &str| {
            let text = format!(
                r#"{{"colorNotes":[{{"b":4,"x":1}}],"sliders":[{{"b":4,"x":1,"tb":6,"tx":2,"mu":1,"tmu":1,"customData":{{{custom}}}}}],"customData":{{"customEvents":[{events}]}}}}"#
            );
            chart_needing(&text, "Noodle Extensions")
        };
        let eye = V(0., 1.6, 0.);
        let motion = |c: &Chart, t: f32| {
            let arc = &c.arcs[0];
            c.arc_motion(arc, t, (c.arc_speed(arc, t), c.arc_half(arc, t)), eye)
        };
        let v = V(0.3, 1., -4.);
        assert!(motion(&chart("", ""), 1.8).is_none());
        let up = r#"{"b":0,"t":"AssignTrackParent","d":{"parentTrack":"p","childrenTracks":["n"],"position":[1,2,3]}},{"b":0,"t":"AnimateTrack","d":{"track":"n","dissolve":[0.25]}}"#;
        let m = motion(&chart(TRACK, up), 1.8).unwrap();
        close(m.place(v), v + V(1., 2., -3.));
        close(m.lane(m.place(v)), v);
        assert!((m.opacity - 0.25).abs() < 0.001 && m.time == 1.8);
        // A definite position holds the arc in place.
        let fixed = chart(r#""animation":{"definitePosition":[1,0,5]}"#, "");
        let (a, b) = (motion(&fixed, 1.7).unwrap(), motion(&fixed, 1.9).unwrap());
        let start = |t: f32, m: &ArcMotion| {
            let arc = &fixed.arcs[0];
            let z = -HIT_DEPTH - (arc.start - t) * fixed.arc_speed(arc, t);
            m.place(V(0., 0., z))
        };
        close(start(1.7, &a), V(0.6, 0., -3.));
        close(start(1.9, &b), V(0.6, 0., -3.));
        // The track's time decides how far along the arc is.
        let halt = r#"{"b":0,"t":"AnimateTrack","d":{"track":"n","time":[0.5]}}"#;
        let c = chart(TRACK, halt);
        assert_eq!(motion(&c, 1.7).unwrap().time, motion(&c, 1.9).unwrap().time);
    }
    #[test]
    fn installed_noodle() {
        let Some(root) = std::env::var_os("PULSECUT_TEST_LIBRARY") else {
            return;
        };
        for f in std::fs::read_dir(root).unwrap().flatten() {
            let Ok(song) = super::super::song(&f.path()) else {
                continue;
            };
            for (i, _) in song.diffs.iter().enumerate().filter(|(_, d)| d.noodle) {
                let c = super::super::load(&song, i).unwrap();
                let mut far = 0;
                let mut hidden = 0;
                for n in &c.notes {
                    let s = n.sample(n.t);
                    assert!(s.p.len().is_finite() && s.size.len().is_finite());
                    if !n.fake && s.opacity <= 0.001 && s.arrow <= 0.001 {
                        hidden += 1;
                    }
                    if !n.fake && s.p.len() > 4. {
                        far += 1;
                    }
                }
                for w in &c.walls {
                    if let Some(s) = w.sample(w.t, 0., 10., 1.) {
                        assert!(s.p.len().is_finite() && s.size.len().is_finite());
                    }
                }
                println!(
                    "{} {i} {} notes {} walls {hidden} hidden {far} far",
                    song.title,
                    c.notes.len(),
                    c.walls.len()
                );
            }
        }
    }
}
