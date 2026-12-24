//! How the surfaces of a saber model are drawn.
use crate::{
    draw::{shade, C},
    math::V,
};
use anyhow::{ensure, Result};

/// Material properties in the order of the mesh renderer's slots.
#[derive(Clone)]
pub struct Material {
    /// Use the color of the hand.
    pub custom: bool,
    pub color: [f32; 3],
    pub light: [f32; 3],
    pub glow: f32,
    pub bloom: f32,
}
#[derive(Clone)]
pub struct Surface {
    pub vertices: Vec<V>,
    custom: bool,
    color: C,
    light: V,
    glow: f32,
    bloom: f32,
}
impl Surface {
    /// An unknown material is drawn in the color of the hand.
    pub fn new(vertices: Vec<V>, material: Option<&Material>) -> Result<Self> {
        ensure!(
            !vertices.is_empty() && vertices.len() % 3 == 0,
            "Invalid saber surface"
        );
        // This also rejects positions that are not numbers.
        ensure!(
            vertices.iter().all(|p| p.len() < 100.),
            "Invalid mesh transform"
        );
        let (color, light) = material.map_or(([0.; 3], [0.; 3]), |m| (m.color, m.light));
        let (glow, bloom) = material.map_or((0., 0.), |m| (m.glow, m.bloom));
        let attributes = color.iter().chain(&light).chain([&glow, &bloom]);
        ensure!(
            attributes.copied().all(f32::is_finite),
            "Invalid material property"
        );
        let [r, g, b] = color;
        let [x, y, z] = light;
        Ok(Self {
            vertices,
            custom: material.map_or(true, |m| m.custom),
            color: [r, g, b, 1.],
            light: V(x, y, z).unit(),
            glow,
            bloom,
        })
    }
    pub fn color(&self, hand: C, normal: V) -> C {
        let base = if self.custom { hand } else { self.color };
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
