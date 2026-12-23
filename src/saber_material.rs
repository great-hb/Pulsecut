//! Static surface parameters exported by saber.py in mesh renderer slot order.
use crate::{
    draw::{shade, C},
    math::V,
};
use anyhow::{ensure, Result};

pub struct Surface {
    pub vertices: Vec<V>,
    custom: u32,
    color: C,
    light: V,
    glow: f32,
    bloom: f32,
}
impl Surface {
    pub fn read(data: &mut &[u8]) -> Result<Self> {
        ensure!(data.len() >= 40, "Short saber surface header");
        let count = u32::from_le_bytes(data[..4].try_into()?) as usize;
        let custom = u32::from_le_bytes(data[4..8].try_into()?);
        ensure!(
            custom <= 2
                && count > 0
                && count % 3 == 0
                && count <= 1_500_000
                && data.len() >= 40 + count * 12,
            "Invalid saber surface"
        );
        let mut attrs = [0.; 8];
        for (i, bytes) in data[8..40].chunks_exact(4).enumerate() {
            let v = f32::from_le_bytes(bytes.try_into()?);
            ensure!(v.is_finite(), "Invalid material property");
            attrs[i] = v;
        }
        let [r, g, b, x, y, z, glow, bloom] = attrs;
        let mut vertices = Vec::with_capacity(count);
        for p in data[40..40 + count * 12].chunks_exact(12) {
            let v = |i| f32::from_le_bytes(p[i..i + 4].try_into().unwrap());
            let p = V(v(0), v(4), v(8));
            ensure!(p.len() < 100., "Invalid mesh transform");
            vertices.push(p);
        }
        *data = &data[40 + count * 12..];
        Ok(Self {
            vertices,
            custom,
            color: [r, g, b, 1.],
            light: V(x, y, z).unit(),
            glow,
            bloom,
        })
    }
    pub fn color(&self, hand: C, normal: V) -> C {
        // 2 = unknown shader. Keep its hand color if there is no material.
        let base = if self.custom != 0 { hand } else { self.color };
        if self.light == V::ZERO || self.glow > 0. {
            return base;
        }
        shade(base, 0.35 + 0.65 * normal.dot(self.light).max(0.))
    }
    pub fn halo(&self) -> f32 {
        (self.glow * self.bloom).clamp(0., 1.)
    }
    pub fn blade(&self) -> Option<(f32, f32, f32)> {
        if self.halo() <= 0. {
            return None;
        }
        let (mut base, mut tip, mut r) = (f32::MAX, f32::MIN, 0f32);
        for &V(x, y, z) in &self.vertices {
            base = base.min(z);
            tip = tip.max(z);
            r = r.max(x * x + y * y);
        }
        (tip - base > 0.5 && r < 0.05 * 0.05).then_some((base.max(0.), tip, r.sqrt()))
    }
}
