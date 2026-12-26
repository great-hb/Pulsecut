use super::*;
use crate::saber_settings::{Settings, TrailSettings};

const WIDTH_STEPS: [f32; 5] = [0.0, 0.25, 0.60, 0.95, 1.0];

#[derive(Clone, Copy, Default)]
struct Node {
    time: f32,
    base: V,
    axis: V,
}

#[derive(Default)]
pub struct Trails {
    nodes: [Vec<Node>; 2],
    head: [Option<Node>; 2],
    last_sample_time: [Option<f32>; 2],
    last_time: Option<f32>,
}

impl Trails {
    pub fn clear(&mut self) {
        for nodes in &mut self.nodes {
            nodes.clear();
        }
        self.head = [None; 2];
        self.last_sample_time = [None; 2];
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

        let advance = self.last_time != Some(song_time);
        if advance {
            for hand in 0..2 {
                if let Some(pose) = poses[hand] {
                    if let Some(previous) = self.head[hand] {
                        let last_sample = self.nodes[hand]
                            .last()
                            .map(|node| node.time)
                            .or(self.last_sample_time[hand])
                            .unwrap_or(previous.time);
                        if previous.time < song_time
                            && previous.time - last_sample + 1e-6 >= sample_interval
                        {
                            self.nodes[hand].push(previous);
                            self.last_sample_time[hand] = Some(previous.time);
                        }
                    } else {
                        self.last_sample_time[hand] = Some(song_time);
                    }
                    let (base, axis) = blade_line(settings);
                    self.head[hand] = Some(Node {
                        time: song_time,
                        base: pose.point(base),
                        axis: pose.dir(axis),
                    });

                    let cutoff = song_time - duration;
                    let remove = self.nodes[hand]
                        .iter()
                        .skip(1)
                        .take_while(|node| node.time <= cutoff)
                        .count();
                    if remove > 0 {
                        self.nodes[hand].drain(..remove);
                    }
                } else {
                    self.nodes[hand].clear();
                    self.head[hand] = None;
                    self.last_sample_time[hand] = None;
                }
            }
            self.last_time = Some(song_time);
        }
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
        let duration = duration(settings, rate);
        let sample_interval = sample_interval(settings, rate);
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
        let duration = duration(settings, rate);
        self.sample(
            poses,
            song_time,
            duration,
            sample_interval(settings, rate),
            settings,
        );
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
            if self.nodes[hand].is_empty() {
                continue;
            }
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
        let duration = duration(settings, 1.);
        let interval = sample_interval(settings, 1.);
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

    pub fn draw(&self, d: &mut Draw, hand: usize, pose: Pose, size: f32, settings: &TrailSettings) {
        let placed = |n: &Node| Node {
            time: n.time,
            base: pose.point(n.base * size),
            axis: pose.dir(n.axis) * size,
        };
        let nodes: Vec<Node> = self.nodes.iter().map(placed).collect();
        if let Some((head, nodes)) = nodes.split_last().filter(|(_, rest)| !rest.is_empty()) {
            draw_hand(d, hand, nodes, *head, 0., self.duration, settings);
        }
    }
}

/// The lower end of the trail on the blade, and the way to its upper end.
fn blade_line(settings: &Settings) -> (V, V) {
    // Saber mesh coordinates use +Z forward. Draw flips Z when displaying the
    // mesh, so use the same conversion here.
    let at = |z: f32| {
        let p = settings.saber.transform(V(0., 0., z));
        V(p.0, p.1, -p.2)
    };
    let tip = 1.0 + settings.trail.offset / settings.saber.scale[2];
    let base = at(tip - settings.trail.width);
    (base, at(tip) - base)
}

fn duration(settings: &Settings, rate: f32) -> f32 {
    let length = if settings.trail.length.is_finite() {
        settings.trail.length.clamp(1.0, 100.0)
    } else {
        30.0
    };
    length / sample_frequency(settings) * playback_rate(rate)
}

fn sample_interval(settings: &Settings, rate: f32) -> f32 {
    playback_rate(rate) / sample_frequency(settings)
}

fn sample_frequency(settings: &Settings) -> f32 {
    let frequency = settings.trail.sampling_frequency;
    if frequency.is_finite() && frequency > 0.0 {
        frequency.clamp(1.0, 1000.0)
    } else {
        90.0
    }
}

fn playback_rate(rate: f32) -> f32 {
    if rate.is_finite() {
        rate.abs().clamp(0.01, 8.0)
    } else {
        1.0
    }
}

fn point(nodes: &[Node], head: Node, index: usize) -> Node {
    nodes.get(index).copied().unwrap_or(head)
}

fn hermite(previous: V, from: V, to: V, next: V, t: f32, span: f32, before: f32, after: f32) -> V {
    let from_tangent = (to - previous) * (span / before.max(1e-6));
    let to_tangent = (next - from) * (span / after.max(1e-6));
    let t2 = t * t;
    let t3 = t2 * t;
    from * (2.0 * t3 - 3.0 * t2 + 1.0)
        + from_tangent * (t3 - 2.0 * t2 + t)
        + to * (-2.0 * t3 + 3.0 * t2)
        + to_tangent * (t3 - t2)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// Fade toward both long edges of the ribbon. It depends only on the position
// across the ribbon, so callers evaluate it once per width step.
fn trail_edge(along: f32) -> f32 {
    smoothstep(0.0, 0.35, along).powf(2.2) * smoothstep(0.0, 0.05, 1.0 - along).powf(2.2)
}

fn trail_color(
    base: C,
    hand: usize,
    along: f32,
    edge: f32,
    age: f32,
    duration: f32,
    settings: &TrailSettings,
) -> C {
    let opacity = if settings.opacity.is_finite() {
        settings.opacity.clamp(0.0, 2.0)
    } else {
        1.0
    };
    let intensity = (1.0 - age).powi(2) * edge * opacity;
    let hot = (1.0 - smoothstep(0.0, 0.04, age * duration)) * along * along * 0.6;
    let tint = settings.tint[hand];
    [
        (base[0] * tint[0] + (1.0 - base[0] * tint[0]) * hot) * intensity,
        (base[1] * tint[1] + (1.0 - base[1] * tint[1]) * hot) * intensity,
        (base[2] * tint[2] + (1.0 - base[2] * tint[2]) * hot) * intensity,
        intensity * 0.3,
    ]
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
    let point_count = nodes.len() + 1;
    let first = nodes[0];
    let mut segment = point_count - 2;
    let row_count = settings.granularity;
    let mut rows = vec![(V::ZERO, V::ZERO); row_count];

    for (row, sample) in rows.iter_mut().enumerate() {
        let age = row as f32 / (row_count - 1) as f32;
        let sample_time = (time - duration * age).max(first.time);
        while segment > 0 && point(nodes, head, segment).time > sample_time {
            segment -= 1;
        }
        let from = point(nodes, head, segment);
        let to = point(nodes, head, segment + 1);
        let previous = if segment == 0 {
            from
        } else {
            point(nodes, head, segment - 1)
        };
        let next = if segment + 2 < point_count {
            point(nodes, head, segment + 2)
        } else {
            to
        };
        let span = to.time - from.time;
        let amount = ((sample_time - from.time) / span.max(1e-6)).clamp(0.0, 1.0);
        let base = hermite(
            previous.base,
            from.base,
            to.base,
            next.base,
            amount,
            span,
            to.time - previous.time,
            next.time - from.time,
        );
        let mut axis = hermite(
            previous.axis,
            from.axis,
            to.axis,
            next.axis,
            amount,
            span,
            to.time - previous.time,
            next.time - from.time,
        );
        let length = from.axis.len() + (to.axis.len() - from.axis.len()) * amount;
        axis = axis.unit() * length;
        *sample = (base, axis);
    }

    let color = d.scheme.unwrap_or(HANDS)[hand];
    // Colors depend only on a row's age and the width step. Evaluate each
    // once and share it between the quads that meet at that corner.
    let edges = WIDTH_STEPS.map(trail_edge);
    let row_colors = |row: usize| -> [C; 5] {
        let age = row as f32 / (row_count - 1) as f32;
        std::array::from_fn(|w| {
            trail_color(
                color,
                hand,
                WIDTH_STEPS[w],
                edges[w],
                age,
                duration,
                settings,
            )
        })
    };
    let mut colors0 = row_colors(0);
    for row in 0..row_count - 1 {
        let colors1 = row_colors(row + 1);
        let (base0, axis0) = rows[row];
        let (base1, axis1) = rows[row + 1];
        for w in 0..WIDTH_STEPS.len() - 1 {
            let (u0, u1) = (WIDTH_STEPS[w], WIDTH_STEPS[w + 1]);
            let points = [
                base0 + axis0 * u0,
                base0 + axis0 * u1,
                base1 + axis1 * u1,
                base1 + axis1 * u0,
            ];
            let colors = [colors0[w], colors0[w + 1], colors1[w + 1], colors1[w]];
            d.glow_quad(points, colors, true);
        }
        colors0 = colors1;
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
