use crate::math::V;
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub trail: TrailSettings,
    pub saber: SaberSettings,
}

#[derive(Clone, Debug)]
pub(crate) struct TrailSettings {
    /// Number of pose samples kept in the trail. BigThinSabre's SF cache uses 30.
    pub length: f32,
    /// Distance from the saber tip down its local +Z axis, in meters.
    /// BigThinSabre's SF cache uses 0.08439171.
    pub width: f32,
    /// Shift along the drawn blade in meters, independent of mesh scale.
    pub offset: f32,
    /// Multiplier for the current hand-color trail alpha.
    pub opacity: f32,
    /// Number of rows used to draw the trail.
    pub granularity: usize,
    /// Maximum history sampling rate. BigThinSabre's preset uses 90 Hz.
    pub sampling_frequency: f32,
    /// Per-hand RGB multipliers, applied to the game hand colors.
    pub tint: [[f32; 3]; 2],
}

#[derive(Clone, Debug)]
pub(crate) struct SaberSettings {
    /// Applied in model-local coordinates before rotation and translation.
    pub scale: [f32; 3],
    /// Euler rotation in degrees, applied X then Y then Z.
    pub rotation: [f32; 3],
    /// Translation in model-local meters.
    pub position: [f32; 3],
    /// Per-hand RGB multipliers for the imported saber mesh.
    pub tint: [[f32; 3]; 2],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            trail: TrailSettings::default(),
            saber: SaberSettings::default(),
        }
    }
}

impl Default for TrailSettings {
    fn default() -> Self {
        Self {
            length: 30.0,
            width: 0.08439171,
            offset: 0.,
            opacity: 1.0,
            granularity: 70,
            sampling_frequency: 90.0,
            tint: [[1.0; 3]; 2],
        }
    }
}

impl Default for SaberSettings {
    fn default() -> Self {
        Self {
            // The BigThinSabre preset's root and module transforms are identity.
            scale: [1.0; 3],
            rotation: [0.0; 3],
            position: [0.0; 3],
            tint: [[1.0; 3]; 2],
        }
    }
}

impl Settings {
    pub(crate) fn from_value(value: &Value) -> Self {
        let defaults = Self::default();
        let trail = &value["trail"];
        let saber = &value["saber"];
        Self {
            trail: TrailSettings {
                length: number(trail, "length", defaults.trail.length, 1.0, 100.0),
                width: number(trail, "width", defaults.trail.width, 0.0, 2.0),
                offset: number(trail, "offset", 0., -1., 1.),
                opacity: number(trail, "opacity", defaults.trail.opacity, 0.0, 2.0),
                granularity: integer(trail, "granularity", defaults.trail.granularity, 16, 192),
                sampling_frequency: number(
                    trail,
                    "samplingFrequency",
                    defaults.trail.sampling_frequency,
                    15.0,
                    240.0,
                ),
                tint: colors(trail, "tint", defaults.trail.tint, 0.0, 4.0),
            },
            saber: SaberSettings {
                scale: vector(saber, "scale", defaults.saber.scale, 0.1, 4.0),
                rotation: vector(saber, "rotation", defaults.saber.rotation, -180.0, 180.0),
                position: vector(saber, "position", defaults.saber.position, -1.0, 1.0),
                tint: colors(saber, "tint", defaults.saber.tint, 0.0, 4.0),
            },
        }
    }

    pub(crate) fn to_value(&self) -> Value {
        json!({
            "trail": {
                "length": self.trail.length,
                "width": self.trail.width,
                "offset": self.trail.offset,
                "opacity": self.trail.opacity,
                "granularity": self.trail.granularity,
                "samplingFrequency": self.trail.sampling_frequency,
                "tint": self.trail.tint,
            },
            "saber": {
                "scale": self.saber.scale,
                "rotation": self.saber.rotation,
                "position": self.saber.position,
                "tint": self.saber.tint,
            },
        })
    }
}

impl SaberSettings {
    pub(crate) fn transform(&self, point: V) -> V {
        let mut p = V(
            point.0 * self.scale[0],
            point.1 * self.scale[1],
            point.2 * self.scale[2],
        );
        let [rx, ry, rz] = self.rotation.map(f32::to_radians);
        p = rotate_x(p, rx);
        p = rotate_y(p, ry);
        p = rotate_z(p, rz);
        p + V(self.position[0], self.position[1], self.position[2])
    }

    pub(crate) fn tint(&self, hand: usize, base: [f32; 4]) -> [f32; 4] {
        let color = self.tint[hand.min(1)];
        [
            base[0] * color[0],
            base[1] * color[1],
            base[2] * color[2],
            base[3],
        ]
    }
}

fn number(value: &Value, key: &str, default: f32, min: f32, max: f32) -> f32 {
    value[key]
        .as_f64()
        .map(|n| n as f32)
        .filter(|n| n.is_finite())
        .unwrap_or(default)
        .clamp(min, max)
}

fn integer(value: &Value, key: &str, default: usize, min: usize, max: usize) -> usize {
    value[key]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(default)
        .clamp(min, max)
}

fn vector(value: &Value, key: &str, default: [f32; 3], min: f32, max: f32) -> [f32; 3] {
    let Some(values) = value[key].as_array() else {
        return default;
    };
    if values.len() != 3 {
        return default;
    }
    std::array::from_fn(|i| {
        values[i]
            .as_f64()
            .map(|n| n as f32)
            .filter(|n| n.is_finite())
            .unwrap_or(default[i])
            .clamp(min, max)
    })
}

fn colors(value: &Value, key: &str, default: [[f32; 3]; 2], min: f32, max: f32) -> [[f32; 3]; 2] {
    let Some(values) = value[key].as_array() else {
        return default;
    };
    if values.len() != 2 {
        return default;
    }
    std::array::from_fn(|hand| {
        let Some(color) = values[hand].as_array() else {
            return default[hand];
        };
        if color.len() != 3 {
            return default[hand];
        }
        std::array::from_fn(|channel| {
            color[channel]
                .as_f64()
                .map(|n| n as f32)
                .filter(|n| n.is_finite())
                .unwrap_or(default[hand][channel])
                .clamp(min, max)
        })
    })
}

fn rotate_x(p: V, angle: f32) -> V {
    let (s, c) = angle.sin_cos();
    V(p.0, p.1 * c - p.2 * s, p.1 * s + p.2 * c)
}

fn rotate_y(p: V, angle: f32) -> V {
    let (s, c) = angle.sin_cos();
    V(p.0 * c + p.2 * s, p.1, -p.0 * s + p.2 * c)
}

fn rotate_z(p: V, angle: f32) -> V {
    let (s, c) = angle.sin_cos();
    V(p.0 * c - p.1 * s, p.0 * s + p.1 * c, p.2)
}
