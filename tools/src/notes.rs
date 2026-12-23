//! Extract ChroViewer's note meshes and procedural reflection cube map.
//!
//! The output is PCN1, followed by the five triangle meshes and six 256x256
//! reflection faces. Meshes keep ChroViewer's position and normal data.
use anyhow::{ensure, Context, Result};
use std::{fs, io::Read, path::Path};

const MESHES: [&str; 5] = [
    "noteBodyMesh",
    "arrowMesh",
    "dotMesh",
    "bombMesh",
    "chainLinkMesh",
];
const SIZE: usize = 256;

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let text = &text[text.find(start)? + start.len()..];
    Some(&text[..text.find(end)?])
}
fn base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}
fn mesh(source: &str, name: &str, out: &mut Vec<u8>) -> Result<()> {
    let find = || {
        let body = between(
            source,
            &format!("export const {name}: PackedMesh = {{"),
            "].join('')",
        )?;
        let count: usize = between(body, "vertexCount:", ",")?.trim().parse().ok()?;
        let quoted = body.split('\'').skip(1).step_by(2).collect::<String>();
        Some((count, base64(&quoted)?))
    };
    let (count, packed) = find().with_context(|| format!("could not find packed mesh {name}"))?;
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[..]).read_to_end(&mut data)?;
    ensure!(data.len() == count * 24 && count % 3 == 0, "invalid {name}");
    out.extend((count as u32).to_le_bytes());
    let (positions, normals) = data.split_at(count * 12);
    for (position, normal) in positions.chunks(12).zip(normals.chunks(12)) {
        out.extend(position);
        out.extend(normal);
    }
    Ok(())
}
fn reflections(source: &str, out: &mut Vec<u8>) -> Result<()> {
    let weights = between(source, "const WEIGHTS = new Float64Array([", "]);");
    let weights = weights.context("could not find the reflection weights")?;
    let weights: Vec<f64> = weights
        .split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let golden = std::f64::consts::PI * (3. - 5f64.sqrt());
    let terms = weights.iter().enumerate().map(|(i, weight)| {
        let y = 1. - 2. * (i as f64 + 0.5) / weights.len() as f64;
        let (radius, angle) = ((1. - y * y).sqrt(), i as f64 * golden);
        [angle.cos() * radius, y, angle.sin() * radius, *weight]
    });
    let terms: Vec<_> = terms.collect();
    let place = |i: usize| (i as f64 + 0.5) / SIZE as f64 * 2. - 1.;
    for i in 0..6 * SIZE * SIZE {
        let (u, v) = (place(i % SIZE), place(i / SIZE % SIZE));
        let direction = match i / (SIZE * SIZE) {
            0 => [1., -v, -u],
            1 => [-1., -v, u],
            2 => [u, 1., v],
            3 => [u, -1., -v],
            4 => [u, -v, 1.],
            _ => [-u, -v, -1.],
        };
        let scale = 1. / direction.iter().map(|x| x * x).sum::<f64>().sqrt();
        let [x, y, z] = direction.map(|c| c * scale);
        let mut value = 0.420983;
        for [tx, ty, tz, weight] in &terms {
            value += weight * (128. * (x * tx + y * ty + z * tz - 1.)).exp();
        }
        value = value.clamp(24. / 255., 1.);
        if value < 80. / 255. {
            value = 64. / 255. + (value - 24. / 255.) / (56. / 255.) * (16. / 255.);
        }
        out.push((value * 255. + 0.5) as u8);
    }
    Ok(())
}

pub fn write(chroviewer: &Path, output: &Path) -> Result<()> {
    let read = |name: &str| {
        let path = chroviewer.join("src/renderer").join(name);
        fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
    };
    let source = read("note-mesh-data.ts")?;
    let mut out = b"PCN1".to_vec();
    out.extend((MESHES.len() as u32).to_le_bytes());
    for name in MESHES {
        mesh(&source, name, &mut out)?;
    }
    reflections(&read("note-reflection.ts")?, &mut out)?;
    fs::write(output, out)?;
    Ok(())
}
