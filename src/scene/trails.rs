use super::{notes::smoothstep, *};
use crate::saber_settings::{Settings, TrailSettings};

const WIDTH_STEPS: [f32; 5] = [0.0, 0.25, 0.60, 0.95, 1.0];

#[derive(Clone, Copy)]
struct Node {
    time: f32,
    base: V,
    axis: V,
}

#[derive(Default)]
pub struct Trails {
    nodes: [Vec<Node>; 2],
    head: [Option<Node>; 2],
    last_sample_time: [f32; 2],
    last_time: Option<f32>,
}

impl Trails {
    pub fn clear(&mut self) {
        for nodes in &mut self.nodes {
            nodes.clear();
        }
        self.head = [None; 2];
        self.last_time = None;
    }

    fn sample(
        &mut self,
        poses: [Option<Pose>; 2],
        song_time: f32,
        duration: f32,
        sample_interval: f32,
        settings: &Settings,
    ) {
        if !song_time.is_finite() {
            self.clear();
            return;
        }
        if self
            .last_time
            .is_some_and(|last| song_time < last || song_time - last > duration)
        {
            self.clear();
        }
        if self.last_time == Some(song_time) {
            return;
        }

        let mut line = None;
        let cutoff = song_time - duration;
        for hand in 0..2 {
            let Some(pose) = poses[hand] else {
                self.nodes[hand].clear();
                self.head[hand] = None;
                continue;
            };
            if let Some(previous) = self.head[hand] {
                if previous.time - self.last_sample_time[hand] + 1e-6 >= sample_interval {
                    self.nodes[hand].push(previous);
                    self.last_sample_time[hand] = previous.time;
                }
            } else {
                self.last_sample_time[hand] = song_time;
            }
            let (base, axis) = *line.get_or_insert_with(|| blade_line(settings));
            self.head[hand] = Some(Node {
                time: song_time,
                base: pose.point(base),
                axis: pose.dir(axis),
            });

            let remove = self.nodes[hand]
                .iter()
                .skip(1)
                .take_while(|node| node.time <= cutoff)
                .count();
            if remove > 0 {
                self.nodes[hand].drain(..remove);
            }
        }
        self.last_time = Some(song_time);
    }

    // A replay can advance several controller samples per rendered frame.
    // Keep those poses, including the recent history on the first frame after a seek.
    pub fn replay_with(
        &mut self,
        d: &mut Draw,
        frames: &[crate::replay::Frame],
        song_time: f32,
        rate: f32,
        settings: &Settings,
    ) {
        let (duration, sample_interval) = timing(&settings.trail, rate);
        let limit = self
            .last_time
            .unwrap_or(f32::NEG_INFINITY)
            .max(song_time - duration);
        let first = frames.partition_point(|f| f.t <= limit);
        for frame in &frames[first..] {
            if frame.pause > 0. {
                self.clear();
            }
            self.sample(frame.hands, frame.t, duration, sample_interval, settings);
        }
        self.render(d, song_time, duration, settings);
    }

    pub fn draw_with(
        &mut self,
        d: &mut Draw,
        poses: [Option<Pose>; 2],
        song_time: f32,
        rate: f32,
        settings: &Settings,
    ) {
        let (duration, sample_interval) = timing(&settings.trail, rate);
        self.sample(poses, song_time, duration, sample_interval, settings);
        self.render(d, song_time, duration, settings);
    }

    fn render(&self, d: &mut Draw, song_time: f32, duration: f32, settings: &Settings) {
        for hand in 0..2 {
            if d.idle_hand == Some(hand) {
                continue;
            }
            let Some(head) = self.head[hand] else {
                continue;
            };
            draw_hand(
                d,
                hand,
                &self.nodes[hand],
                head,
                song_time,
                duration,
                &settings.trail,
            );
        }
    }
}

/// The trail of one even swing, for a saber standing still in the menu.
pub struct Still {
    nodes: Vec<Node>,
    duration: f32,
}

impl Still {
    /// Radians per second. The usual trail then covers over a quarter turn.
    const SPEED: f32 = 5.5;

    pub fn new(settings: &Settings) -> Self {
        let (duration, interval) = timing(&settings.trail, 1.);
        // A long trail ends just before it would reach the saber again.
        let speed = Self::SPEED.min(6. / duration);
        let (base, axis) = blade_line(settings);
        let nodes = (0..=(duration / interval).round() as usize)
            .rev()
            .map(|i| {
                let age = i as f32 * interval;
                let (sin, cos) = (age * speed).sin_cos();
                let turn = |v: V| V(v.0, v.1 * cos - v.2 * sin, v.1 * sin + v.2 * cos);
                Node {
                    time: -age,
                    base: turn(base),
                    axis: turn(axis),
                }
            })
            .collect();
        Self { nodes, duration }
    }

    /// Both edges of the trail, in the frame of the saber.
    pub fn points(&self) -> impl Iterator<Item = V> + '_ {
        self.nodes.iter().flat_map(|n| [n.base, n.base + n.axis])
    }

    pub fn draw(mut self, d: &mut Draw, pose: Pose, size: f32, settings: &TrailSettings) {
        for n in &mut self.nodes {
            n.base = pose.point(n.base * size);
            n.axis = pose.dir(n.axis) * size;
        }
        let (head, nodes) = self.nodes.split_last().unwrap();
        draw_hand(d, 1, nodes, *head, 0., self.duration, settings);
    }
}

/// The lower end of the trail on the blade, and the way to its upper end.
fn blade_line(settings: &Settings) -> (V, V) {
    let at = |z: f32| settings.saber.transform(V(0., 0., z));
    let tip = 1.0 + settings.trail.offset / settings.saber.scale[2];
    let base = at(tip - settings.trail.width);
    (base, at(tip) - base)
}

fn timing(trail: &TrailSettings, rate: f32) -> (f32, f32) {
    let hz = trail.sampling_frequency;
    (trail.length / hz * rate, rate / hz)
}

fn hermite([previous, from, to, next]: [V; 4], t: f32, span: f32, before: f32, after: f32) -> V {
    let from_tangent = (to - previous) * (span / before.max(1e-6));
    let to_tangent = (next - from) * (span / after.max(1e-6));
    let t2 = t * t;
    let t3 = t2 * t;
    from * (2.0 * t3 - 3.0 * t2 + 1.0)
        + from_tangent * (t3 - 2.0 * t2 + t)
        + to * (-2.0 * t3 + 3.0 * t2)
        + to_tangent * (t3 - t2)
}

fn draw_hand(
    d: &mut Draw,
    hand: usize,
    nodes: &[Node],
    head: Node,
    time: f32,
    duration: f32,
    settings: &TrailSettings,
) {
    let point = |index: usize| nodes.get(index).copied().unwrap_or(head);
    let Some(first) = nodes.first() else { return };
    let mut segment = nodes.len() - 1;
    let row_count = settings.granularity;
    let color = d.scheme.unwrap_or(HANDS)[hand];
    let tint = [0, 1, 2].map(|i| color[i] * settings.tint[hand][i]);
    // The fade toward the long edges is the same for every row.
    let edges = WIDTH_STEPS
        .map(|u| smoothstep(0., 0.35, u).powf(2.2) * smoothstep(0., 0.05, 1. - u).powf(2.2));
    let mut sample = |row: usize| -> [(V, C); WIDTH_STEPS.len()] {
        let age = row as f32 / (row_count - 1) as f32;
        let sample_time = (time - duration * age).max(first.time);
        while segment > 0 && point(segment).time > sample_time {
            segment -= 1;
        }
        let previous = point(segment.saturating_sub(1));
        let from = point(segment);
        let to = point(segment + 1);
        let next = point(segment + 2);
        let span = to.time - from.time;
        let amount = ((sample_time - from.time) / span.max(1e-6)).clamp(0.0, 1.0);
        let (before, after) = (to.time - previous.time, next.time - from.time);
        let near = [previous, from, to, next];
        let base = hermite(near.map(|n| n.base), amount, span, before, after);
        let axis = hermite(near.map(|n| n.axis), amount, span, before, after);
        let length = from.axis.len();
        let length = length + (to.axis.len() - length) * amount;
        let axis = axis.unit() * length;
        let fade = (1. - age).powi(2);
        let heat = 1. - smoothstep(0., 0.04, age * duration);
        std::array::from_fn(|i| {
            let u = WIDTH_STEPS[i];
            let intensity = fade * edges[i] * settings.opacity;
            let hot = heat * u * u * 0.6;
            let [r, g, b] = tint.map(|v| (v + (1. - v) * hot) * intensity);
            (base + axis * u, [r, g, b, intensity * 0.3])
        })
    };
    let mut previous = sample(0);
    for row in 1..row_count {
        let next = sample(row);
        for w in 0..WIDTH_STEPS.len() - 1 {
            let quad = [previous[w], previous[w + 1], next[w + 1], next[w]];
            d.glow_quad(quad.map(|v| v.0), quad.map(|v| v.1), true);
        }
        previous = next;
    }
}

#[test]
fn still_trail_ends_at_the_blade_and_never_overlaps() {
    let mut settings = Settings::default();
    for (length, covered) in [(1., 3.5), (30., 105.), (100., 343.8)] {
        settings.trail.length = length;
        let still = Still::new(&settings);
        let tip = |n: &Node| n.base + n.axis;
        assert!((tip(still.nodes.last().unwrap()) - V::FRONT).len() < 1e-5);
        let V(x, y, z) = tip(&still.nodes[0]);
        let angle = y.atan2(-z).to_degrees().rem_euclid(360.);
        assert!(
            x.abs() < 1e-6 && (angle - covered).abs() < 0.1,
            "{length} {angle}"
        );
    }
}
