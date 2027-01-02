use super::*;
use std::sync::OnceLock;
mod gpu;
mod noise;
pub(crate) use gpu::Batch;

const BODY: usize = 0;
const ARROW: usize = 1;
const BOMB: usize = 3;
const LINK: usize = 4;
const CUBE_SIDE: usize = 256;
const CUBE_LEVELS: usize = 9;
const CUBE_FACE_BYTES: usize = CUBE_SIDE * CUBE_SIDE;
const REFLECTION_SPLIT_THRESHOLD: f32 = 0.045;
// ChroViewer core/colors.ts defaults. Materials convert these from sRGB.
pub(crate) const NOTE_COLORS: [[f32; 3]; 2] = [[0.7352942, 0., 0.], [0., 0.3701827, 0.7352942]];

#[derive(Clone, Copy)]
struct Vertex {
    p: V,
    n: V,
}

struct MeshData {
    meshes: [Vec<Vertex>; 5],
    indices: [Vec<usize>; 5],
    reflection: [Vec<f32>; CUBE_LEVELS],
}

fn data() -> &'static MeshData {
    static DATA: OnceLock<MeshData> = OnceLock::new();
    DATA.get_or_init(|| {
        let bytes = include_bytes!("../../assets/notes/chroviewer.bin");
        assert_eq!(&bytes[..4], b"PCN1", "invalid ChroViewer note asset");
        let mut at = 4;
        let mesh_count = take_u32(bytes, &mut at) as usize;
        assert_eq!(mesh_count, 5, "unexpected ChroViewer mesh count");
        let mut meshes: [Vec<Vertex>; 5] = std::array::from_fn(|_| Vec::new());
        for mesh in &mut meshes {
            let count = take_u32(bytes, &mut at) as usize;
            assert_eq!(count % 3, 0, "invalid ChroViewer triangle mesh");
            mesh.reserve(count);
            let mut next = || f32::from_bits(take_u32(bytes, &mut at));
            for _ in 0..count {
                mesh.push(Vertex {
                    p: V(next(), next(), next()),
                    n: V(next(), next(), next()),
                });
            }
        }

        let expected = 6 * CUBE_FACE_BYTES;
        assert_eq!(bytes.len() - at, expected, "invalid reflection cube map");
        let mut reflection: [Vec<f32>; CUBE_LEVELS] = std::array::from_fn(|_| Vec::new());
        reflection[0] = bytes[at..]
            .iter()
            .map(|value| srgb_to_linear(*value as f32 / 255.))
            .collect();
        for level in 1..CUBE_LEVELS {
            let side = CUBE_SIDE >> level;
            let previous_side = side * 2;
            let mut mip = Vec::with_capacity(6 * side * side);
            for face in 0..6 {
                let previous = &reflection[level - 1];
                let previous_face = face * previous_side * previous_side;
                for y in 0..side {
                    for x in 0..side {
                        let top_left = previous_face + y * 2 * previous_side + x * 2;
                        mip.push(
                            (previous[top_left]
                                + previous[top_left + 1]
                                + previous[top_left + previous_side]
                                + previous[top_left + previous_side + 1])
                                * 0.25,
                        );
                    }
                }
            }
            reflection[level] = mip;
        }
        // Single shading pass per distinct (position, normal) pair. Preserve
        // source triangle order and separate normals on every hard edge.
        let mut indices: [Vec<usize>; 5] = Default::default();
        for k in [BODY, BOMB, LINK] {
            let mut seen = std::collections::HashMap::new();
            for vertex in std::mem::take(&mut meshes[k]) {
                let V(x, y, z) = vertex.p;
                let V(a, b, c) = vertex.n;
                let key = [x, y, z, a, b, c].map(f32::to_bits);
                let index = *seen.entry(key).or_insert_with(|| {
                    meshes[k].push(vertex);
                    meshes[k].len() - 1
                });
                indices[k].push(index);
            }
            assert!(meshes[k].len() <= 512);
        }
        MeshData {
            meshes,
            indices,
            reflection,
        }
    })
}

fn take_u32(bytes: &[u8], at: &mut usize) -> u32 {
    let result = u32::from_le_bytes(bytes[*at..*at + 4].try_into().unwrap());
    *at += 4;
    result
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> f32 {
    let value = value.max(0.);
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    }
}

fn cube_coordinates(direction: V) -> (usize, f32, f32) {
    let ax = direction.0.abs();
    let ay = direction.1.abs();
    let az = direction.2.abs();
    if ax >= ay && ax >= az {
        if direction.0 >= 0. {
            (0, -direction.2 / ax, -direction.1 / ax)
        } else {
            (1, direction.2 / ax, -direction.1 / ax)
        }
    } else if ay >= az {
        if direction.1 >= 0. {
            (2, direction.0 / ay, direction.2 / ay)
        } else {
            (3, direction.0 / ay, -direction.2 / ay)
        }
    } else if direction.2 >= 0. {
        (4, direction.0 / az, -direction.1 / az)
    } else {
        (5, -direction.0 / az, -direction.1 / az)
    }
}

fn cube_direction(face: usize, u: f32, v: f32) -> V {
    match face {
        0 => V(1., -v, -u),
        1 => V(-1., -v, u),
        2 => V(u, 1., v),
        3 => V(u, -1., -v),
        4 => V(u, -v, 1.),
        _ => V(-u, -v, -1.),
    }
}

fn cube_texel(texture: &[f32], side: usize, face: usize, x: isize, y: isize) -> f32 {
    if x >= 0 && x < side as isize && y >= 0 && y < side as isize {
        return texture[face * side * side + y as usize * side + x as usize];
    }
    let u = ((x as f32 + 0.5) * 2. / side as f32) - 1.;
    let v = ((y as f32 + 0.5) * 2. / side as f32) - 1.;
    let (sample_face, sample_u, sample_v) = cube_coordinates(cube_direction(face, u, v));
    let sample_x = (((sample_u + 1.) * 0.5 * side as f32).floor() as isize)
        .clamp(0, side as isize - 1) as usize;
    let sample_y = (((sample_v + 1.) * 0.5 * side as f32).floor() as isize)
        .clamp(0, side as isize - 1) as usize;
    texture[sample_face * side * side + sample_y * side + sample_x]
}

fn cube_sample_level(texture: &[f32], side: usize, direction: V) -> f32 {
    let (face, u, v) = cube_coordinates(direction);
    let x = (u + 1.) * 0.5 * side as f32 - 0.5;
    let y = (v + 1.) * 0.5 * side as f32 - 0.5;
    let x0 = x.floor() as isize;
    let y0 = y.floor() as isize;
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let a = cube_texel(texture, side, face, x0, y0) * (1. - tx)
        + cube_texel(texture, side, face, x0 + 1, y0) * tx;
    let b = cube_texel(texture, side, face, x0, y0 + 1) * (1. - tx)
        + cube_texel(texture, side, face, x0 + 1, y0 + 1) * tx;
    a * (1. - ty) + b * ty
}

fn tone_map(value: f32) -> f32 {
    ((value * (2.505 * value + 0.031)) / (value * (2.425 * value + 0.592) + 0.141)).clamp(0., 1.)
}

fn transform_point(sample: &Sample, p: V, mesh_scale: f32, offset: V) -> V {
    let local = V(
        (p.0 * mesh_scale + offset.0) * sample.size.0,
        (p.1 * mesh_scale + offset.1) * sample.size.1,
        (p.2 * mesh_scale + offset.2) * sample.size.2,
    );
    sample.p + sample.axes[0] * local.0 + sample.axes[1] * local.1 + sample.axes[2] * local.2
}

fn transform_normal(sample: &Sample, n: V) -> V {
    let scale = |value: f32| if value.abs() > 1e-6 { 1. / value } else { 0. };
    let local = V(
        n.0 * scale(sample.size.0),
        n.1 * scale(sample.size.1),
        n.2 * scale(sample.size.2),
    );
    (sample.axes[0] * local.0 + sample.axes[1] * local.1 + sample.axes[2] * local.2).unit()
}

fn cube_sample(texture: &[Vec<f32>; CUBE_LEVELS], direction: V, lod: f32) -> f32 {
    let lod = lod.clamp(0., (CUBE_LEVELS - 1) as f32);
    let low = lod.floor() as usize;
    let high = (low + 1).min(CUBE_LEVELS - 1);
    let blend = lod - low as f32;
    let sample_level = |level: usize| {
        let side = CUBE_SIDE >> level;
        cube_sample_level(&texture[level], side, direction)
    };
    sample_level(low) * (1. - blend) + sample_level(high) * blend
}

fn reflective_color(
    mesh_data: &MeshData,
    sample: &Sample,
    p: V,
    local_normal: V,
    camera: V,
    base: [f32; 3],
    gain: f32,
    edge_material: bool,
) -> [f32; 3] {
    let world_normal = transform_normal(sample, local_normal);
    let toward_camera = (camera - p).unit();
    let incident = toward_camera * -1.;
    let reflected = incident - world_normal * (2. * incident.dot(world_normal));
    let reflection_direction = V(-reflected.0, reflected.1, -reflected.2);
    let distance = (camera - p).len();
    let mut edge = 0.;
    let mut edge_shadow = 0.;
    let gloss = if edge_material { 0.95 } else { 1. };
    if edge_material {
        edge = ((0.9 - toward_camera.dot(world_normal)) * 2. + (distance - 5.).max(0.) * 0.03)
            .clamp(0., 1.);
        edge_shadow = 0.2;
    }
    let distance_roughness = (distance * 0.01 - 0.3).clamp(0., 1.);
    let roughness = (1. - gloss + edge + distance_roughness).max(0.);
    let roughness_curve = roughness * (1.7 - 0.7 * roughness);
    let mip = (roughness_curve * (CUBE_LEVELS - 1) as f32 - 0.6).max(0.9);
    let reflection = cube_sample(&mesh_data.reflection, reflection_direction, mip);
    let surface = reflection * gain * (1. - edge * edge_shadow);
    base.map(|channel| linear_to_srgb(tone_map(channel * surface)))
}

fn draw_reflective(
    d: &mut Draw,
    mesh_data: &MeshData,
    sample: &Sample,
    mesh: usize,
    camera: V,
    base: [f32; 3],
    opacity: f32,
) {
    let (mesh_scale, gain, edge_material) = if mesh == BOMB {
        (1., 0.2, false)
    } else {
        (0.01, 0.92, true)
    };
    let base = base.map(srgb_to_linear);
    let shade_point = |p: V, normal: V| {
        let [r, g, b] = reflective_color(
            mesh_data,
            sample,
            p,
            normal,
            camera,
            base,
            gain,
            edge_material,
        );
        (p, [r, g, b, opacity])
    };
    let mut shaded = [(V::ZERO, [0.; 4]); 512];
    for (vertex, out) in mesh_data.meshes[mesh].iter().zip(&mut shaded) {
        *out = shade_point(
            transform_point(sample, vertex.p, mesh_scale, V::ZERO),
            vertex.n,
        );
    }
    let shade_midpoint = |left: usize, right: usize| {
        let normal = (mesh_data.meshes[mesh][left].n + mesh_data.meshes[mesh][right].n).unit();
        shade_point((shaded[left].0 + shaded[right].0) * 0.5, normal)
    };
    for tri in mesh_data.indices[mesh].chunks_exact(3) {
        let [ia, ib, ic] = [tri[0], tri[1], tri[2]];
        let [a, b, c] = [shaded[ia], shaded[ib], shaded[ic]];
        let spread = (0..3).fold(0.0_f32, |spread, channel| {
            let max = a.1[channel].max(b.1[channel]).max(c.1[channel]);
            let min = a.1[channel].min(b.1[channel]).min(c.1[channel]);
            spread.max(max - min)
        });
        if spread > REFLECTION_SPLIT_THRESHOLD {
            let ab = shade_midpoint(ia, ib);
            let bc = shade_midpoint(ib, ic);
            let ca = shade_midpoint(ic, ia);
            d.tri_colors([a.0, ab.0, ca.0], [a.1, ab.1, ca.1]);
            d.tri_colors([ab.0, b.0, bc.0], [ab.1, b.1, bc.1]);
            d.tri_colors([ca.0, bc.0, c.0], [ca.1, bc.1, c.1]);
            d.tri_colors([ab.0, bc.0, ca.0], [ab.1, bc.1, ca.1]);
        } else {
            d.tri_colors([a.0, b.0, c.0], [a.1, b.1, c.1]);
        }
    }
}

fn arrow_feather(uv: [f32; 2]) -> f32 {
    let point = V((uv[0] - 0.5) * 2., 1. - uv[1], 0.);
    let outline = [
        V(-0.535714, 0.334286, 0.),
        V(0.535714, 0.334286, 0.),
        V(0.535714, 0.423571, 0.),
        V(0., 0.655714, 0.),
        V(-0.535714, 0.423571, 0.),
    ];
    let mut inside = true;
    let mut distance = f32::INFINITY;
    for index in 0..outline.len() {
        let start = outline[index];
        let end = outline[(index + 1) % outline.len()];
        let segment = end - start;
        let offset = point - start;
        let progress = (offset.dot(segment) / segment.dot(segment)).clamp(0., 1.);
        distance = distance.min((offset - segment * progress).len());
        inside &= segment.0 * offset.1 - segment.1 * offset.0 >= 0.;
    }
    if inside {
        return 1.;
    }
    let halo = (-10.76 * distance).exp() * (1. - smoothstep(0.08, 0.34, distance));
    halo.clamp(0., 1.)
}

pub(super) fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn dot_feather(uv: [f32; 2], glow: bool) -> f32 {
    let x = uv[0] - 0.5;
    let y = uv[1] - 0.5;
    let radius = (x * x + y * y).sqrt();
    let core = 1. - smoothstep(0.153, 0.158, radius);
    if !glow {
        return core;
    }
    let halo =
        0.46 * (-20.25 * (radius - 0.158).max(0.)).exp() * (1. - smoothstep(0.269, 0.316, radius));
    core.max(halo)
}

fn draw_glow_plane(d: &mut Draw, sample: &Sample, color: [f32; 3], arrow: bool, opacity: f32) {
    let (columns, rows, width, height, y_offset) = if arrow {
        (16, 8, 0.56, 0.28, 0.1036)
    } else {
        (16, 16, 0.5, 0.5, 0.)
    };
    let table = if arrow {
        &glow_feathers().arrow
    } else if d.arrow_glow {
        &glow_feathers().dot
    } else {
        &glow_feathers().plain_dot
    };
    let color = color.map(srgb_to_linear);
    let dissolve = opacity.clamp(0., 1.);
    let vertex = |x: usize, y: usize| {
        let u = x as f32 / columns as f32;
        let v = y as f32 / rows as f32;
        let local = V((u - 0.5) * width, y_offset + (v - 0.5) * height, 0.2532);
        let point = transform_point(sample, local, 1., V::ZERO);
        let feather = table[y * (columns + 1) + x];
        let alpha = feather * dissolve * dissolve;
        let rgb = color.map(|channel| {
            if alpha <= 1e-6 {
                0.
            } else {
                let linear = channel * alpha + if arrow { 0. } else { alpha * alpha };
                linear_to_srgb(linear.min(1.))
            }
        });
        (point, [rgb[0], rgb[1], rgb[2], alpha])
    };
    let mut previous: [_; 17] = std::array::from_fn(|x| vertex(x, 0));
    for y in 0..rows {
        let next: [_; 17] = std::array::from_fn(|x| vertex(x, y + 1));
        for x in 0..columns {
            let a = previous[x];
            let b = previous[x + 1];
            let c = next[x + 1];
            let e = next[x];
            d.glow_quad([a.0, b.0, c.0, e.0], [a.1, b.1, c.1, e.1], arrow);
        }
        previous = next;
    }
}

struct GlowFeathers {
    arrow: Vec<f32>,
    dot: Vec<f32>,
    plain_dot: Vec<f32>,
}

fn glow_feathers() -> &'static GlowFeathers {
    static FEATHERS: OnceLock<GlowFeathers> = OnceLock::new();
    fn table(rows: usize, feather: impl Fn([f32; 2]) -> f32) -> Vec<f32> {
        let mut values = Vec::with_capacity(17 * (rows + 1));
        for y in 0..=rows {
            for x in 0..=16 {
                let f = feather([x as f32 / 16., y as f32 / rows as f32]);
                values.push(f * f);
            }
        }
        values
    }
    FEATHERS.get_or_init(|| GlowFeathers {
        arrow: table(8, arrow_feather),
        dot: table(16, |uv| dot_feather(uv, true)),
        plain_dot: table(16, |uv| dot_feather(uv, false)),
    })
}

fn draw_arrow(d: &mut Draw, mesh_data: &MeshData, sample: &Sample, opacity: f32) {
    let white = linear_to_srgb(tone_map(1.71875));
    let color = [white, white, white, opacity.clamp(0., 1.)];
    let offset = V(0., 0.108, 0.2535);
    for triangle in mesh_data.meshes[ARROW].chunks_exact(3) {
        let points = [0, 1, 2].map(|i| transform_point(sample, triangle[i].p, 1., offset));
        d.tri(points, color);
    }
}

/// CPU version of the accuracy dot in note.vert, seen from the head.
fn draw_accuracy_dot(
    d: &mut Draw,
    sample: &Sample,
    color: [f32; 3],
    camera: V,
    radius: f32,
    opacity: f32,
    rim: bool,
) {
    let away = (camera - sample.p).len().max(1e-4);
    let f = (camera - sample.p) * (1. / away);
    let reach = [sample.size.0, sample.size.1, sample.size.2]
        .into_iter()
        .zip(sample.axes)
        .map(|(size, axis)| 0.2532 * size.abs() / axis.dot(f).abs().max(1e-4))
        .fold(f32::INFINITY, f32::min);
    let lift = (reach + 0.02 + radius * 0.5).min(away * 0.8);
    let center = sample.p + f * lift;
    let side = V(f.2, 0., -f.0).unit();
    let up = f.cross(side);
    let shrink = 1. - lift / away;
    let mut disc = |center: V, radius: f32, [r, g, b]: [f32; 3]| {
        let point = |i: usize| {
            let (s, c) = (i as f32 * std::f32::consts::TAU / 20.).sin_cos();
            center + (side * c + up * s) * radius
        };
        for i in 0..20 {
            d.tri(
                [center, point(i), point(i + 1)],
                [r, g, b, opacity * opacity],
            );
        }
    };
    if rim {
        // White dots would vanish against the white arrow without an edge.
        let outer = (radius + 0.006 + away * 0.0015) * shrink;
        disc(center - f * 0.002, outer, [0.; 3]);
    }
    disc(center, radius * shrink, color);
}

fn symbol_alpha(depth: f32, distance: f32, ghost: bool) -> f32 {
    let (start, end) = if ghost { (10., 4.) } else { (14., 8.) };
    let far = (depth * 0.8).min(start);
    let near = (depth * 0.5).min(end);
    if far <= near {
        return 0.;
    }
    ((distance - near) / (far - near)).clamp(0., 1.)
}

// Fit our meshes to the 1.44.1 chain bounds once. The head extends
// from -4 cm to +24.7384 cm on local Y. Links span +/-4 cm.
fn fit_chain(sample: &mut Sample, link: bool) {
    static FIT: OnceLock<[(V, V); 2]> = OnceLock::new();
    let fits = FIT.get_or_init(|| {
        [BODY, LINK].map(|mesh| {
            let [low, high] = crate::math::bounds(data().meshes[mesh].iter().map(|v| v.p * 0.01));
            let range = |lo: f32, hi: f32, half: f32, center: f32| {
                let factor = 2. * half / (hi - lo);
                (factor, center - (hi + lo) * 0.5 * factor)
            };
            let x = range(low.0, high.0, 0.247384, 0.);
            let y = if mesh == BODY {
                range(low.1, high.1, 0.143692, 0.103692)
            } else {
                range(low.1, high.1, 0.04, 0.)
            };
            let z = range(low.2, high.2, 0.247384, 0.);
            (V(x.0, y.0, z.0), V(x.1, y.1, z.1))
        })
    });
    let (factor, shift) = fits[usize::from(link)];
    let V(x, y, z) = sample.size;
    sample.p = sample.p
        + sample.axes[0] * (x * shift.0)
        + sample.axes[1] * (y * shift.1)
        + sample.axes[2] * (z * shift.2);
    sample.size = V(x * factor.0, y * factor.1, z * factor.2);
}

fn note_colors(d: &Draw) -> [[f32; 3]; 2] {
    d.scheme
        .map_or(NOTE_COLORS, |pair| pair.map(|[r, g, b, _]| [r, g, b]))
}

pub(super) fn render(d: &mut Draw, c: &Chart, g: &Game, t: f32) {
    let mesh_data = data();
    let camera = g.head;
    let colors = note_colors(d);
    let linear = colors.map(|rgb| rgb.map(srgb_to_linear));
    let small = if g.m.small { 0.75 } else { 1. };
    let mut decorations = 0;
    for index in visible(c, t) {
        let note = &c.notes[index];
        if note.t < g.practice_start
            || (g.done[index] && !note.fake)
            || (note.fake && (decorations >= 96 || t - note.t > note.half))
            || note.t - t > note.spawn_ahead
            || (g.m.no_bombs && note.kind == Kind::Bomb)
        {
            continue;
        }
        let mut sample = g.visual_sample(c, index, t);
        // A note is hidden once its body would cross the left limit.
        let flat = c.rotates && d.near_limit.is_finite();
        let mut lane = turned(sample.p, -note.turn);
        let mut viewer = turned(g.head, -note.turn).2;
        if flat {
            viewer = g.head.2;
            lane.2 += viewer;
        }
        if lane.2 > (viewer + 0.3).min(d.near_limit) || lane.0 < d.left_limit + 0.25 {
            continue;
        }

        if flat {
            // The practice preview shows every lane straight ahead.
            sample.p = lane;
            sample.axes = crate::map::axes(note.angle, V(0., 0., 1.));
        }
        sample.size = sample.size * (small * d.note_scale);
        // Every object in the opening chord retains its normal appearance.
        let ghost = g.m.vision == 2 && note.kind != Kind::Bomb && Some(note.t) != g.first_note_time;
        let opacity = if ghost {
            0.
        } else {
            sample.opacity.clamp(0., 1.)
        };
        let outline = d.accuracy_outline;
        let dot = note.any || note.kind == Kind::Link || g.m.vision == 3;
        let fade = if ghost || (g.m.vision == 1 && note.kind != Kind::Bomb) {
            let half = c.half_at(note, t);
            if note.t - t > half {
                1.
            } else {
                let depth = g
                    .fade_depth
                    .get(index)
                    .copied()
                    .flatten()
                    .unwrap_or_else(|| {
                        crate::map::HIT_DEPTH + half * c.note_speed(note, t)
                            - c.depth(camera, note.turn)
                    });
                symbol_alpha(depth, (lane.2 - turned(camera, -note.turn).2).abs(), ghost)
            }
        } else {
            1.
        };
        let arrow_alpha = sample.arrow * fade;
        if opacity <= 0.
            && (arrow_alpha <= 0. || note.kind == Kind::Bomb || (note.kind == Kind::Link && !ghost))
        {
            continue;
        }
        if note.fake {
            decorations += 1;
        }
        let rgb = sample
            .tint
            .map(|[r, g, b, _]| [r, g, b].map(|v| v.clamp(0., 1.)));
        let base = rgb.unwrap_or(colors[note.hand]);
        let lit = rgb.map_or(linear[note.hand], |c| c.map(srgb_to_linear));
        let hide_symbol = arrow_alpha <= 0. || (!dot && arrow_alpha.is_nan());
        let mut head;
        let body = if note.burst_head || note.kind == Kind::Link {
            head = Sample { ..sample };
            fit_chain(&mut head, note.kind == Kind::Link);
            &head
        } else {
            &sample
        };
        if let Some(notes) = &mut d.notes {
            match note.kind {
                Kind::Bomb => notes.push(
                    BOMB,
                    &sample,
                    if rgb.is_some() {
                        lit
                    } else {
                        [srgb_to_linear(0.538); 3]
                    },
                    opacity,
                ),
                Kind::Link if ghost => notes.dot(&sample, lit, arrow_alpha, d.arrow_glow),
                Kind::Link => notes.push(LINK, body, lit, opacity),
                _ => {
                    if opacity > 0. {
                        notes.push(BODY, body, lit, opacity);
                    }
                    if hide_symbol {
                        continue;
                    }
                    if !dot {
                        if arrow_alpha < 1. {
                            notes.cutout_arrow(&sample, arrow_alpha, index);
                        } else {
                            notes.push(ARROW, &sample, lit, arrow_alpha);
                        }
                        if d.arrow_glow {
                            notes.push(gpu::HALO, &sample, lit, arrow_alpha);
                        }
                    }
                    if let Some(radius) = d.accuracy_dot {
                        // Without a block, only the dot can show which hand to use.
                        let color = if ghost { lit } else { [1.; 3] };
                        notes.accuracy_dot(&sample, color, radius, arrow_alpha, outline);
                    } else if dot {
                        notes.dot(&sample, lit, arrow_alpha, d.arrow_glow);
                    }
                }
            }
            continue;
        }
        match note.kind {
            Kind::Bomb => draw_reflective(
                d,
                mesh_data,
                &sample,
                BOMB,
                camera,
                rgb.unwrap_or([0.538; 3]),
                opacity,
            ),
            Kind::Link if ghost => draw_glow_plane(d, &sample, base, false, arrow_alpha),
            Kind::Link => draw_reflective(d, mesh_data, body, LINK, camera, base, opacity),
            _ => {
                if opacity > 0. {
                    draw_reflective(d, mesh_data, body, BODY, camera, base, opacity);
                }
                if hide_symbol {
                    continue;
                }
                if !dot {
                    if d.arrow_glow {
                        draw_glow_plane(d, &sample, base, true, arrow_alpha);
                    }
                    draw_arrow(d, mesh_data, &sample, arrow_alpha);
                }
                if let Some(radius) = d.accuracy_dot {
                    let color = if ghost { base } else { [1.; 3] };
                    draw_accuracy_dot(d, &sample, color, camera, radius, arrow_alpha, outline);
                } else if dot {
                    draw_glow_plane(d, &sample, base, false, arrow_alpha);
                }
            }
        }
    }
    if let Some(notes) = &d.notes {
        notes.upload();
    }
}

pub(crate) fn editor_notes(d: &mut Draw) {
    let colors = note_colors(d);
    for (hand, x, y, z, angle) in [
        (0, -0.3, 0.85, -3.4, 0.),
        (1, 0.3, 1.45, -3.9, 180.),
        (0, -0.9, 1.45, -5.1, 45.),
        (1, 0.9, 0.85, -5.6, -45.),
        (0, -0.3, 1.9, -7.4, 180.),
        (1, 0.3, 1.9, -7.4, 180.),
    ] {
        let sample = Sample {
            p: V(x, y, z),
            size: V(1., 1., 1.) * d.note_scale,
            opacity: 1.,
            arrow: 1.,
            tint: None,
            interactive: true,
            lane: None,
            axes: crate::map::axes(angle * std::f32::consts::PI / 180., V(0., 0., 1.)),
        };
        let rgb = colors[hand];
        if let Some(notes) = &mut d.notes {
            let color = rgb.map(srgb_to_linear);
            let kinds = [BODY, ARROW, gpu::HALO];
            for &kind in &kinds[..if d.arrow_glow { 3 } else { 2 }] {
                notes.push(kind, &sample, color, 1.);
            }
        } else {
            draw_reflective(d, data(), &sample, BODY, V(0., 1.6, 0.), rgb, 1.);
            if d.arrow_glow {
                draw_glow_plane(d, &sample, rgb, true, 1.);
            }
            draw_arrow(d, data(), &sample, 1.);
        }
    }
    if let Some(notes) = &d.notes {
        notes.upload();
    }
}

#[test]
fn dot_stays_solid_without_its_glow() {
    for glow in [false, true] {
        assert_eq!(dot_feather([0.5, 0.5], glow), 1.);
        assert_eq!(dot_feather([0.5, 0.7], glow) > 0., glow);
    }
}

#[test]
fn symbol_fade_distance_limits() {
    for (ghost, depth, far, near) in [
        (false, 20., 14., 8.),
        (false, 12., 9.6, 6.),
        (true, 20., 10., 4.),
        (true, 10., 8., 4.),
        (true, 6., 4.8, 3.),
    ] {
        assert_eq!(symbol_alpha(depth, far, ghost), 1.);
        assert_eq!(symbol_alpha(depth, near, ghost), 0.);
        assert_eq!(symbol_alpha(depth, 0.9, ghost), 0.);
        assert!((symbol_alpha(depth, (far + near) * 0.5, ghost) - 0.5).abs() < 1e-6);
    }
}

#[test]
fn chain_bounds_follow_note_scale_and_cut_direction() {
    for scale in [0.5, 1., 1.5] {
        for mesh in [BODY, LINK] {
            let mut sample = Sample {
                p: V::ZERO,
                size: V(scale, scale, scale),
                axes: crate::map::axes(std::f32::consts::FRAC_PI_2, V(0., 0., 1.)),
                opacity: 1.,
                arrow: 1.,
                tint: None,
                interactive: true,
                lane: None,
            };
            fit_chain(&mut sample, mesh == LINK);
            let mut lo = f32::INFINITY;
            let mut hi = f32::NEG_INFINITY;
            let mut width = 0f32;
            for v in &data().meshes[mesh] {
                let p = transform_point(&sample, v.p, 0.01, V::ZERO);
                lo = lo.min(-p.0);
                hi = hi.max(-p.0);
                width = width.max(p.1.abs());
            }
            let top = if mesh == LINK { 0.04 } else { 0.247384 };
            assert!((lo + 0.04 * scale).abs() < 1e-6);
            assert!((hi - top * scale).abs() < 1e-6);
            assert!((width - 0.247384 * scale).abs() < 1e-6);
        }
    }
}
