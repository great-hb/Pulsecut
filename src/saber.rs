//! Static saber geometry from .saber and .whacker files. Scripts in them never
//! run.
use crate::{
    math::V,
    saber_material::{Material, Surface},
    unity::{Bundle, Field, Opened},
};
use anyhow::{ensure, Context, Result};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::Path,
};

type Point = [f64; 3];
const DEPTH: usize = 128;

pub struct Model {
    /// The surfaces of the left and the right saber.
    pub sabers: [Vec<Surface>; 2],
    /// Length in frames and width in meters of the trail.
    pub trail: Option<(f32, f32)>,
}

fn is_whacker(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("whacker"))
}
fn open(path: &Path) -> Result<Opened> {
    let mut data = fs::read(path)?;
    if is_whacker(path) {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data))?;
        let mut entry = |name: &str, limit: u64| -> Result<Vec<u8>> {
            let mut out = Vec::new();
            archive
                .by_name(name)?
                .take(limit + 1)
                .read_to_end(&mut out)?;
            ensure!(out.len() as u64 <= limit, "Saber file is too large");
            Ok(out)
        };
        let about: serde_json::Value = serde_json::from_slice(&entry("package.json", 1 << 20)?)?;
        let name = about["pcFileName"]
            .as_str()
            .context("Saber has no PC model")?;
        data = entry(name, 256 << 20)?;
    }
    Bundle::new(&data)?.open()
}

fn half(bits: u16) -> f64 {
    let (exponent, fraction) = ((bits >> 10 & 31) as i32, (bits & 1023) as f64);
    let value = match exponent {
        0 => fraction / 1024. * 2f64.powi(-14),
        31 => f64::NAN,
        e => (1. + fraction / 1024.) * 2f64.powi(e - 15),
    };
    if bits >> 15 == 0 {
        value
    } else {
        -value
    }
}
/// The corners of every triangle in a mesh.
fn corners(mesh: &Field, bundle: &Opened) -> Result<Vec<Point>> {
    let vertices = &mesh["m_VertexData"];
    let (count, indices) = (
        vertices["m_VertexCount"].size(),
        mesh["m_IndexBuffer"].bytes(),
    );
    if count == 0 || indices.is_empty() {
        return Ok(vec![]);
    }
    let mut raw = vertices["m_DataSize"].bytes();
    if raw.is_empty() {
        let stream = &mesh["m_StreamData"];
        let (offset, size) = (stream["offset"].size(), stream["size"].size());
        raw = bundle.slice(stream["path"].text(), offset, size)?;
    }
    // Unity packs channel flags into the high nibble. Each stream starts at a
    // 16-byte boundary and has its own vertex stride.
    const WIDTHS: [usize; 12] = [4, 2, 1, 1, 2, 2, 1, 1, 2, 2, 4, 4];
    let channel = |c: &Field| {
        let field = |name| c[name].size();
        let format = field("format");
        let width = *WIDTHS.get(format).context("Unknown saber mesh format")?;
        let dimension = field("dimension") & 15;
        Ok((field("stream"), field("offset"), format, dimension, width))
    };
    let channels: Result<Vec<_>> = vertices["m_Channels"].list().iter().map(channel).collect();
    let channels = channels?;
    let &(stream, offset, format, dimension, width) =
        channels.first().context("Unknown saber mesh format")?;
    ensure!(
        format < 2 && dimension >= 3 && count <= 300_000,
        "Unknown saber mesh format"
    );
    let mut strides = HashMap::new();
    for &(stream, offset, _, dimension, width) in &channels {
        if dimension > 0 {
            let stride = strides.entry(stream).or_insert(0);
            *stride = offset.saturating_add(width * dimension).max(*stride);
        }
    }
    let mut stride = strides[&stream];
    if strides.len() == 1 && raw.len() % count == 0 {
        stride = raw.len() / count;
    }
    let before = strides.iter().filter(|(&s, _)| s < stream);
    let start = offset
        + before
            .map(|(_, w)| (w * count).next_multiple_of(16))
            .sum::<usize>();
    ensure!(
        stride >= 3 * width && start + (count - 1) * stride + 3 * width <= raw.len(),
        "Damaged saber mesh"
    );
    let point = |i: usize| -> Point {
        std::array::from_fn(|axis| {
            let at = start + i * stride + axis * width;
            match format {
                0 => f32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as f64,
                _ => half(u16::from_le_bytes([raw[at], raw[at + 1]])),
            }
        })
    };
    let index = |raw: &[u8]| {
        let i = raw.iter().rev().fold(0, |n, &b| n << 8 | b as usize);
        ensure!(i < count, "Damaged saber mesh");
        Ok(point(i))
    };
    indices.chunks_exact(index_size(mesh)).map(index).collect()
}
fn index_size(mesh: &Field) -> usize {
    if mesh["m_IndexFormat"].whole() == 0 {
        2
    } else {
        4
    }
}
fn transform(p: Point, t: &Field) -> Point {
    let part = |field: &str, axis: &str| t[field][axis].real();
    let turn = |axis| part("m_LocalRotation", axis);
    let (x, y, z, w) = (turn("x"), turn("y"), turn("z"), turn("w"));
    let a = p[0] * part("m_LocalScale", "x");
    let b = p[1] * part("m_LocalScale", "y");
    let c = p[2] * part("m_LocalScale", "z");
    let i = 2. * (y * c - z * b);
    let j = 2. * (z * a - x * c);
    let k = 2. * (x * b - y * a);
    [
        part("m_LocalPosition", "x") + a + w * i + y * k - z * j,
        part("m_LocalPosition", "y") + b + w * j + z * i - x * k,
        part("m_LocalPosition", "z") + c + w * k + x * j - y * i,
    ]
}
/// The properties of a material that Pulsecut draws, if it has a color.
fn material(object: &Field) -> Option<Material> {
    let saved = &object["m_SavedProperties"];
    let find = |group: &str, name: &str| {
        let mut pairs = saved[group].list().iter().rev();
        let pair = pairs.find(|p| p["first"].text() == name);
        pair.map(|p| &p["second"])
    };
    let scalar = |name| find("m_Floats", name).map_or(0., Field::real) as f32;
    let rgb = |c: &Field| ["r", "g", "b"].map(|part| c[part].real() as f32);
    let color = find("m_Colors", "_Color").or_else(|| find("m_Colors", "_BaseColor"))?;
    Some(Material {
        custom: scalar("_CustomColors") > 0. || scalar("_CustomColor") > 0.,
        color: rgb(color),
        light: find("m_Colors", "_LightDir").map_or([0.; 3], rgb),
        glow: scalar("_Glow"),
        bloom: scalar("_Bloom"),
    })
}
/// Depth of a point on the saber, below the outermost object.
fn depth(transforms: &HashMap<i64, Field>, mut key: i64) -> Option<f64> {
    let mut point = [0.; 3];
    for _ in 0..DEPTH {
        let t = transforms.get(&key)?;
        key = t["m_Father"].target();
        if key == 0 {
            return Some(point[2]);
        }
        point = transform(point, t);
    }
    None
}

pub fn load(path: &Path) -> Result<Model> {
    let bundle = open(path)?;
    let asset = &bundle.asset;
    let mut meshes = HashMap::new();
    let mut transforms = HashMap::new();
    let mut by_object = HashMap::new();
    let mut names = HashMap::new();
    let mut filters: Vec<(i64, i64)> = Vec::new();
    let mut hidden = HashSet::new();
    let mut materials = HashMap::new();
    let mut slots = HashMap::new();
    let mut trail = None;
    for (key, class) in asset.objects() {
        let owner = |o: &Field| o["m_GameObject"].target();
        match class {
            1 => {
                let object = asset.value(key)?;
                names.insert(key, object["m_Name"].text().to_lowercase());
                if object["m_IsActive"].whole() == 0 {
                    hidden.insert(key);
                }
            }
            4 => {
                let object = asset.value(key)?;
                by_object.insert(owner(&object), key);
                transforms.insert(key, object);
            }
            // A custom shader may not expose any standard properties.
            21 => {
                if let Some(m) = asset.value(key).ok().and_then(|o| material(&o)) {
                    materials.insert(key, m);
                }
            }
            23 => {
                let object = asset.value(key)?;
                if object["m_Enabled"].whole() == 0 {
                    hidden.insert(owner(&object));
                }
                let used = object["m_Materials"].list().iter().map(Field::target);
                slots.insert(owner(&object), used.collect::<Vec<_>>());
            }
            33 => {
                let object = asset.value(key)?;
                filters.push((owner(&object), object["m_Mesh"].target()));
            }
            43 => {
                meshes.insert(key, asset.value(key)?);
            }
            114 if trail.is_none()
                && asset.has(key, "PointStart")
                && asset.has(key, "TrailMaterial") =>
            {
                trail = asset
                    .value(key)
                    .ok()
                    .filter(|o| o["TrailMaterial"].target() != 0);
            }
            _ => {}
        }
    }

    let mut sabers = [vec![], vec![]];
    let mut counts = [0; 2];
    let mirror = is_whacker(path) && !names.values().any(|n| n == "rightsaber");
    for (object, mesh) in filters {
        let (Some(mesh), Some(&place)) = (meshes.get(&mesh), by_object.get(&object)) else {
            continue;
        };
        if hidden.contains(&object) {
            continue;
        }
        let (mut chain, mut parent) = (Vec::new(), place);
        while let Some(t) = transforms.get(&parent) {
            ensure!(chain.len() < DEPTH, "Invalid saber hierarchy");
            chain.push(t);
            parent = t["m_Father"].target();
        }
        let owners: Vec<_> = chain.iter().map(|t| t["m_GameObject"].target()).collect();
        let labels: Option<Vec<_>> = owners.iter().map(|k| names.get(k)).collect();
        let labels = labels.context("Invalid saber hierarchy")?;
        let named = labels
            .iter()
            .position(|k| k.contains("saber") && (k.contains("left") || k.contains("right")));
        let side = named.unwrap_or(labels.len() - 1);
        if owners[..side].iter().any(|k| hidden.contains(k))
            || labels.iter().any(|k| k.contains("trail"))
        {
            continue;
        }
        let points = corners(mesh, &bundle)?.into_iter().map(|p| {
            let [x, y, z] = chain[..side].iter().fold(p, |p, t| transform(p, t));
            V(x as f32, y as f32, z as f32)
        });
        let points: Vec<_> = points.collect();
        if points.is_empty() {
            continue;
        }

        let hand = labels[side].contains("right") as usize;
        let used = slots.get(&object).map_or(&[][..], |s| s);
        let parts = mesh["m_SubMeshes"].list();
        let ranges: Vec<_> = if used.len() > 1 && parts.len() == used.len() {
            let range = |p: &Field| {
                let first = p["firstByte"].size() / index_size(mesh);
                (first, p["indexCount"].size())
            };
            parts.iter().map(range).collect()
        } else {
            vec![(0, points.len())]
        };
        for (i, (first, count)) in ranges.into_iter().enumerate() {
            if count == 0 {
                continue;
            }
            let part = points.get(first..).and_then(|rest| rest.get(..count));
            let part = part.context("Damaged saber mesh")?;
            counts[hand] += count;
            ensure!(counts[hand] <= 1_500_000, "Saber has too many triangles");
            let look = used.get(i).and_then(|m| materials.get(m));
            sabers[hand].push(Surface::new(part.to_vec(), look)?);
            if mirror && hand == 0 {
                // Reversing triangle winding preserves lighting under reflection.
                let other = part.iter().rev().map(|&V(x, y, z)| V(-x, y, z));
                sabers[1].push(Surface::new(other.collect(), look)?);
            }
        }
    }
    let [left, right] = &mut sabers;
    if left.is_empty() {
        left.clone_from(right);
    } else if right.is_empty() {
        right.clone_from(left);
    }
    ensure!(!sabers[0].is_empty(), "Saber has no visible model");

    let trail = trail.and_then(|t| {
        let length = t["Length"].whole();
        let point = |name: &str| depth(&transforms, t[name].target());
        let width = (point("PointEnd")? - point("PointStart")?).abs();
        let valid = (1..=100).contains(&length) && width > 0. && width <= 2.;
        valid.then_some((length as f32, width as f32))
    });
    Ok(Model { sabers, trail })
}
