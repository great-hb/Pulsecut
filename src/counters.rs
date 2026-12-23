use crate::game::Mods;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::mpsc,
};

pub const N: usize = 21;
pub const NAMES: [&str; N] = [
    "Combo",
    "Score",
    "Accuracy",
    "Rank",
    "Misses",
    "FC percentage",
    "Time",
    "Map info",
    "AccSaber",
    "Energy",
    "NPS graph",
    "Multiplier",
    "Personal best",
    "Notes left",
    "BeatLeader PP",
    "ScoreSaber PP",
    "AccSaber AP",
    "Mistakes",
    "NPS",
    "Best combo",
    "SimpleClock",
];
#[derive(Clone, Copy)]
pub struct Item {
    pub on: bool,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub color: usize,
    pub depth: f32,
    pub angle: f32,
}
pub type Layout = [Item; N];
pub fn defaults() -> Layout {
    let pos = [
        (-3.2, 1.8),
        (-3.2, 1.17),
        (-3.2, 0.87),
        (-3.2, 0.43),
        (3.2, 1.85),
        (3.2, 1.09),
        (0., -1.04),
        (0., 4.12),
        (0., 2.93),
        (0., -0.64),
        (0., -0.4),
        (3.2, 2.8),
        (-3.2, 2.83),
        (3.2, 0.36),
        (-3.2, 3.6),
        (3.2, 3.6),
        (0., 3.16),
        (3.2, -0.21),
        (-3.2, -0.41),
        (-3.2, -0.92),
        (0., 2.75),
    ];
    std::array::from_fn(|i| Item {
        on: i < 11 || i == 20,
        x: pos[i].0,
        y: pos[i].1,
        scale: 1.,
        color: 0,
        depth: match i {
            9 => 7.75,
            10 => 2.25,
            20 => 4.,
            _ => 7.,
        },
        angle: 0.,
    })
}
#[derive(Clone)]
pub struct Profiles {
    pub layouts: [Layout; 3],
    pub active: usize,
    pub selected: usize,
    pub warning: bool,
    pub remaining: bool,
    pub circular: bool,
    pub background: bool,
    pub decimals: usize,
}
impl Profiles {
    pub fn load(v: &Value) -> Self {
        let mut layouts = [defaults(); 3];
        for (j, l) in layouts.iter_mut().enumerate() {
            for (i, it) in l.iter_mut().enumerate() {
                let row = &v["layouts"][j][i];
                let num = |n: usize, base: f32, min: f32, max: f32| {
                    row[n].as_f64().map_or(base, |a| (a as f32).clamp(min, max))
                };
                // Keep custom placements. Move the old stock category out of
                // the clock's line of sight and use the plugin graph plane.
                let legacy = match i {
                    8 => Some(3.61),
                    10 => Some(-1.92),
                    _ => None,
                };
                let migrate = ((i == 9 && (row[2].as_f64().unwrap_or(0.) + 0.47).abs() < 0.0001)
                    || (v["layouts"][j][20].is_null()
                        && legacy
                            .is_some_and(|y| (row[2].as_f64().unwrap_or(0.) - y).abs() < 0.0001)))
                    && row[1].as_f64() == Some(0.)
                    && row[5].as_f64() == Some(7.);
                it.on = row[0].as_bool().unwrap_or(it.on);
                it.x = num(1, it.x, -5., 5.);
                if !migrate {
                    it.y = num(2, it.y, -3., 6.);
                    it.depth = num(5, it.depth, 1., 12.);
                }
                it.scale = num(3, 1., 0.3, 2.5);
                it.color = num(4, 0., 0., 5.) as usize;
                it.angle = num(6, 0., -180., 180.);
            }
        }
        Self {
            layouts,
            active: v["active"].as_u64().unwrap_or(0).min(2) as usize,
            selected: 0,
            warning: v["warning"] != false,
            circular: v["circular"] == true,
            remaining: v["remaining"] == true,
            background: v["background"] == true,
            decimals: v["decimals"].as_u64().unwrap_or(2).min(4) as usize,
        }
    }
    pub fn current(&self) -> Layout {
        self.layouts[self.active]
    }
    pub fn value(&self) -> Value {
        json!({"layouts":self.layouts.map(|l|l.map(|a|json!([a.on,a.x,a.y,a.scale,a.color,a.depth,a.angle]))),"active":self.active,"warning":self.warning,"circular":self.circular,"remaining":self.remaining,"background":self.background,"decimals":self.decimals})
    }
}
pub struct Hud {
    pub layout: Layout,
    pub warning: bool,
    pub remaining: bool,
    pub circular: bool,
    pub background: bool,
    pub decimals: usize,
    pub title: String,
    pub pb: Option<f64>,
    pub ratings: [Value; 3],
    rx: Option<mpsc::Receiver<Value>>,
}
impl Default for Hud {
    fn default() -> Self {
        Self {
            layout: defaults(),
            warning: true,
            remaining: false,
            circular: false,
            background: false,
            decimals: 2,
            title: String::new(),
            pb: None,
            ratings: Default::default(),
            rx: None,
        }
    }
}
impl Hud {
    pub fn apply(&mut self, p: &Profiles) {
        self.layout = p.current();
        self.warning = p.warning;
        self.remaining = p.remaining;
        self.circular = p.circular;
        self.background = p.background;
        self.decimals = p.decimals;
    }
    pub fn begin(
        &mut self,
        title: &str,
        label: &str,
        hash: Option<&str>,
        rows: &[Value],
        m: Mods,
        online: bool,
    ) {
        self.title = format!(
            "{}     {}",
            title.chars().take(40).collect::<String>(),
            label
        );
        self.pb = rows
            .iter()
            .filter_map(|v| v["accuracy"].as_f64())
            .reduce(f64::max);
        self.ratings = Default::default();
        self.rx = None;
        if !online || ![7, 8, 14, 15, 16].iter().any(|&i| self.layout[i].on) {
            return;
        }
        let Some(hash) = hash else { return };
        let (mode, diff) = label.rsplit_once(' ').unwrap_or(("Standard", label));
        let mods = json!({"SongSpeed":([0,2,3,1][m.speed]),"NoFail":m.life==1,"InstaFail":m.life==2,"FourLives":m.life==3,"NoBombs":m.no_bombs,"NoWalls":m.no_walls,"NoArrows":m.vision==3,"DisappearingArrows":m.vision==1,"GhostNotes":m.vision==2,"SmallNotes":m.small,"ProMode":m.pro,"StrictAngles":m.strict});
        let args = [
            hash.to_owned(),
            mode.to_owned(),
            diff.to_owned(),
            mods.to_string(),
        ];
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let path = exe
                .with_file_name("Counters")
                .join("runtime")
                .join("Counters.dll");
            if !path.is_file() {
                return;
            }
            let Ok(mut child) = Command::new("dotnet")
                .arg(path)
                .args(args)
                .creation_flags(0x08000000)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            for line in BufReader::new(child.stdout.take().unwrap())
                .lines()
                .map_while(Result::ok)
            {
                if let Ok(v) = serde_json::from_str(&line) {
                    if tx.send(v).is_err() {
                        break;
                    }
                }
            }
            let _ = child.wait();
        });
    }
    pub fn poll(&mut self) {
        if let Some(rx) = &self.rx {
            for v in rx.try_iter() {
                if let Some(i) = v["provider"].as_u64().filter(|i| *i < 3) {
                    self.ratings[i as usize] = v
                }
            }
        }
    }
    pub fn points(&self, i: usize, acc: f32, failed: bool) -> Option<f64> {
        let a = &self.ratings[i]["samples"][failed as usize];
        let t = 1000. * (1. - (1. - acc.clamp(0., 1.) as f64).sqrt());
        let j = t.floor() as usize;
        let lo = a[j].as_f64()?;
        Some(lo + (a[(j + 1).min(1000)].as_f64()? - lo) * t.fract())
    }
}
