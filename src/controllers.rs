//! Controller-local transforms. Files from the game are read-only.
use crate::{
    library::install,
    math::{Pose, V},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const HANDS: [&str; 2] = ["Left", "Right"];
const FILE: &str = "pulsecut-controllers.json";
pub const LABELS: [&str; 7] = [
    "Pivot X",
    "Pivot Y",
    "Pivot Z",
    "Rotation X",
    "Rotation Y",
    "Rotation Z",
    "Z offset",
];
pub const STEPS: [f32; 3] = [0.1, 1., 0.01];
// Beat Saber's own Touch offsets from the grip pose, left then right.
pub const DEFAULTS: [[f32; 7]; 2] = [
    [-1., -4.5, 10., 20., 0., 0., 0.],
    [1., -4.5, 10., 20., 0., 0., 0.],
];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub model: String,
    pub hands: [[f32; 7]; 2],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            model: String::new(),
            hands: DEFAULTS,
        }
    }
}
pub fn source() -> PathBuf {
    install().join(r"UserData\EasyOffset.json")
}
pub fn destination() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(FILE))
}

// Unity stores each quadratic term as float before evaluating a matrix row.
// Preserve the same boundaries for the pivot, axial shift and blade tip.
pub fn rotate(q: [f32; 4], value: V) -> V {
    let [x, y, z, w] = q;
    let V(u, v, t) = value;
    let [u, v, t] = [u, v, t].map(f64::from);
    let [xx, yy, zz, xy, xz, yz, wx, wy, wz] = [
        2. * x * x,
        2. * y * y,
        2. * z * z,
        2. * x * y,
        2. * x * z,
        2. * y * z,
        2. * w * x,
        2. * w * y,
        2. * w * z,
    ]
    .map(f64::from);
    V(
        ((1. - (yy + zz)) * u + (xy - wz) * v + (xz + wy) * t) as f32,
        ((xy + wz) * u + (1. - (xx + zz)) * v + (yz - wx) * t) as f32,
        ((xz - wy) * u + (yz + wx) * v + (1. - (xx + yy)) * t) as f32,
    )
}
pub(crate) fn compose(parent: Pose, local: Pose) -> Pose {
    let [x, y, z, w] = parent.q.map(f64::from);
    let [a, b, c, d] = local.q.map(f64::from);
    Pose {
        p: parent.p + rotate(parent.q, local.p),
        q: [
            w * a + x * d + y * c - z * b,
            w * b + y * d + z * a - x * c,
            w * c + z * d + x * b - y * a,
            w * d - x * a - y * b - z * c,
        ]
        .map(|x| x as f32),
    }
}
pub(crate) fn transform(values: [f32; 7]) -> Pose {
    let [px, py, pz, x, y, z, shift] = values;
    // Unity rotates Z, X, Y in order. Reflect across Z to OpenXR:
    // (px,py,-pz) and (-qx,-qy,qz,qw). The axial shift follows rotation.
    // Round axis rotations once, after conversion from degrees. These
    // transforms are cached, so no double precision trig in the frame loop.
    let half_axis = |degrees: f32| {
        let (s, c) = (f64::from(degrees).to_radians() * 0.5).sin_cos();
        (s as f32, c as f32)
    };
    let (sx, cx) = half_axis(-x);
    let (sy, cy) = half_axis(-y);
    let (sz, cz) = half_axis(z);
    // Quaternion.Euler is native. Its products are single precision, even
    // when managed composition of an existing rotation uses wider terms.
    let [yx, yy, yz, yw] = [cy * sx, sy * cx, -sy * sx, cy * cx];
    let mut pose = Pose {
        p: V(px, py, -pz) * 0.01,
        q: [
            yx * cz + yy * sz,
            yy * cz - yx * sz,
            yw * sz + yz * cz,
            yw * cz - yz * sz,
        ],
    };
    pose.p = pose.p + rotate(pose.q, V::FRONT * (shift * 0.01));
    pose
}
impl Settings {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            fs::read_to_string(path).with_context(|| format!("Cannot read {}", path.display()))?;
        Self::parse(text.trim_start_matches('\u{feff}'))
    }
    fn parse(text: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(text)?;
        ensure!(
            v["ConfigVersion"] == "2.0",
            "Expected EasyOffset configuration 2.0"
        );
        let model = v["ControllerType"].as_str().unwrap_or("Custom");
        ensure!(
            model.len() <= 64 && !model.chars().any(char::is_control),
            "Invalid controller type"
        );
        let mut result = Self {
            enabled: v["Enabled"].as_bool().context("Missing Enabled switch")?,
            model: model.into(),
            ..Default::default()
        };
        for (hand, side) in HANDS.iter().enumerate() {
            let p = &v[format!("{side}SaberPivotPosition")];
            let r = &v[format!("{side}SaberRotationEuler")];
            let z = &v[format!("{side}SaberZOffset")];
            for (i, field) in [&p["x"], &p["y"], &p["z"], &r["x"], &r["y"], &r["z"], z]
                .iter()
                .enumerate()
            {
                let value = field
                    .as_f64()
                    .with_context(|| format!("Missing {side} {}", LABELS[i]))?
                    as f32;
                ensure!(value.abs() <= limit(i), "Invalid {side} {}", LABELS[i]);
                result.hands[hand][i] = value;
            }
        }
        Ok(result)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut v =
            json!({"ConfigVersion":"2.0","Enabled":self.enabled,"ControllerType":self.model});
        for (hand, side) in HANDS.iter().enumerate() {
            let [px, py, pz, x, y, z, shift] = self.hands[hand];
            v[format!("{side}SaberPivotPosition")] = json!({"x":px,"y":py,"z":pz});
            v[format!("{side}SaberRotationEuler")] = json!({"x":x,"y":y,"z":z});
            v[format!("{side}SaberZOffset")] = json!(shift);
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp)?;
        let save = (|| -> Result<()> {
            serde_json::to_writer_pretty(&file, &v)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)?;
            Ok(())
        })();
        if save.is_err() {
            let _ = fs::remove_file(tmp);
        }
        save
    }
    // Custom values apply only while they are switched on.
    fn active(&self) -> [[f32; 7]; 2] {
        if self.enabled {
            self.hands
        } else {
            DEFAULTS
        }
    }
    fn offsets(&self) -> [Pose; 2] {
        self.active().map(transform)
    }
}
fn limit(i: usize) -> f32 {
    if (3..6).contains(&i) {
        360.
    } else {
        100.
    }
}

pub fn import(path: &Path) -> Result<()> {
    let dest = destination()?;
    let settings = Settings::load(path)?;
    settings.save(&dest)?;
    ensure!(
        Settings::load(&dest)? == settings,
        "Controller save did not round-trip"
    );
    println!(
        "Imported {} (enabled: {}) to {}",
        settings.model,
        settings.enabled,
        dest.display()
    );
    for (i, hand) in settings.hands.iter().enumerate() {
        println!("{} pivot cm, Euler degrees, axial cm: {:?}", HANDS[i], hand);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub enum Edit {
    Toggle,
    Import,
    Step,
    Adjust(usize, usize, i32),
    Reset(usize),
    Save,
}
pub struct Editor {
    path: PathBuf,
    saved: Settings,
    pub draft: Settings,
    pub step: usize,
    pub message: String,
    pub failed: bool,
    local: [Pose; 2],
}
impl Editor {
    pub fn new(path: PathBuf) -> Self {
        let (saved, message) = match Settings::load(&path) {
            Ok(s) => (s, String::new()),
            Err(_) if !path.exists() => (Settings::default(), String::new()),
            Err(e) => (
                Settings::default(),
                format!("Could not load controller settings. {e}"),
            ),
        };
        Self {
            path,
            draft: saved.clone(),
            step: 0,
            failed: !message.is_empty(),
            message,
            local: saved.offsets(),
            saved,
        }
    }
    pub fn discard(&mut self) {
        self.draft = self.saved.clone();
        self.local = self.saved.offsets();
        self.message.clear();
        self.failed = false;
    }
    pub fn changed(&self) -> bool {
        self.draft != self.saved
    }
    // Positions in Unity metres, with the axial shift already applied.
    // Angles are the same Unity Euler degrees used to build the local pose.
    pub fn replay_offsets(&self) -> [[f32; 6]; 2] {
        let hands = self.draft.active();
        std::array::from_fn(|hand| {
            let V(x, y, z) = self.local[hand].p;
            let [_, _, _, rx, ry, rz, _] = hands[hand];
            [x, y, -z, rx, ry, rz]
        })
    }
    pub fn edit(&mut self, edit: Edit) -> Result<()> {
        self.failed = false;
        self.message.clear();
        match edit {
            Edit::Toggle => self.draft.enabled ^= true,
            Edit::Import => {
                self.draft = Settings::load(&source())?;
                self.message = "Loaded both hands from EasyOffset. Save to keep them.".into();
            }
            Edit::Step => self.step = (self.step + 1) % STEPS.len(),
            Edit::Reset(i) => self.draft.hands[i] = DEFAULTS[i],
            Edit::Adjust(i, j, dir) => {
                let value = &mut self.draft.hands[i][j];
                *value = (*value + dir as f32 * STEPS[self.step]).clamp(-limit(j), limit(j));
            }
            Edit::Save => {
                self.draft.save(&self.path)?;
                self.saved = self.draft.clone();
                self.message = "Saved for menu rays and gameplay.".into();
            }
        }
        self.local = self.draft.offsets();
        Ok(())
    }
    // The menu and playfield use the same calibrated ray. Never jump to
    // another tracking origin if the grip loses tracking during a cut.
    pub fn blades(&self, grip: [Option<Pose>; 2]) -> [Option<Pose>; 2] {
        std::array::from_fn(|i| grip[i].map(|pose| compose(pose, self.local[i])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: V, b: V) {
        assert!((a - b).len() < 1e-6, "{a:?} != {b:?}");
    }
    #[test]
    fn exported_offsets_include_the_rotated_z_shift() {
        let mut editor = Editor::new(PathBuf::new());
        editor.draft.enabled = false;
        let [left, right] = editor.replay_offsets();
        near(V(left[0], left[1], left[2]), V(-0.01, -0.045, 0.1));
        near(V(right[0], right[1], right[2]), V(0.01, -0.045, 0.1));
        assert_eq!([left[3], right[3]], [20.; 2]);
        editor.draft.hands = [
            [2., 1., -5., 0., 90., 0., 10.],
            [1., 2., 3., 0., 0., 0., 5.],
        ];
        editor.edit(Edit::Toggle).unwrap();
        let [left, right] = editor.replay_offsets();
        near(V(left[0], left[1], left[2]), V(0.12, 0.01, -0.05));
        assert_eq!(left[4], 90.);
        near(V(right[0], right[1], right[2]), V(0.01, 0.02, 0.08));
    }

    #[test]
    fn euler_order_handedness_and_axial_shift() {
        let a = transform([
            -2.800574, 0.1952004, -2.923867, 14.66526, 13.73444, 38.89424, 15.46455,
        ]);
        near(a.p, V(0.007514355, -0.037199816, -0.116090916));
        near(a.dir(V::FRONT), V(0.22968722, -0.25317142, -0.93975955));
        near(a.dir(V(1., 0., 0.)), V(0.79379305, 0.60742923, 0.0303699));
        let parent = transform([20., -10., 50., 0., 90., 0., 0.]);
        let world = compose(parent, a);
        near(world.p, parent.point(a.p));
        near(world.dir(V::FRONT), parent.dir(a.dir(V::FRONT)));
    }
    #[test]
    fn independent_hands_persist_and_missing_tracking_does_not_fall_back() -> Result<()> {
        let path =
            std::env::temp_dir().join(format!("pulsecut-control-test-{}.json", std::process::id()));
        let mut editor = Editor::new(path.clone());
        let grip = [None, Some(Pose::default())];
        // Defaults match Beat Saber: 1 cm in, 4.5 cm down, 10 cm ahead,
        // tilted 20 degrees down.
        let hands = editor.blades(grip);
        assert!(hands[0].is_none());
        let blade = hands[1].unwrap();
        near(blade.p, V(0.01, -0.045, -0.1));
        near(blade.dir(V::FRONT), V(0., -0.34202015, -0.9396926));
        editor.edit(Edit::Toggle)?;
        editor.draft.hands[1] = [0.; 7];
        editor.edit(Edit::Adjust(1, 6, 1))?;
        assert_eq!(editor.draft.hands[0], DEFAULTS[0]);
        let hands = editor.blades(grip);
        assert!(hands[0].is_none());
        near(hands[1].unwrap().p, V(0., 0., -0.001));
        editor.edit(Edit::Save)?;
        editor.edit(Edit::Reset(1))?;
        assert_eq!(editor.draft.hands[1], DEFAULTS[1]);
        editor.discard();
        assert!(!editor.changed());
        assert_eq!(Settings::load(&path)?, editor.draft);
        editor.edit(Edit::Save)?;
        fs::remove_file(path)?;
        Ok(())
    }
    #[test]
    fn missing_hand_and_unsupported_version_fail_closed() {
        for version in ["1.0", "2.0"] {
            assert!(
                Settings::parse(&json!({"ConfigVersion":version,"Enabled":true}).to_string())
                    .is_err()
            );
        }
    }
}
