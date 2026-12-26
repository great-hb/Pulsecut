use super::*;
use audio::{HitSound, OutputRoute};
use std::{collections::BTreeSet, fs};
mod colors;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Section {
    Audio,
    Display,
    Hud,
    Practice,
}
#[derive(Clone, Copy)]
pub(crate) enum Setting {
    Preset(usize),
    ColorTarget(usize),
    Swatch([u8; 3]),
    Channel(usize, u8),
    SwapHands,
    FillWalls,
    ArrowGlow,
    AccDotOn,
    AccDot(u8),
    AccDotOutline,
    Output(i32),
    Refresh,
    Music(i32),
    Hits(i32),
    Sound(i32),
    OnBeat(bool),
    HitOffset(i32),
    HitStart(i32),
    Test,
    Previews,
    LeftHanded,
    NewerRules,
    Haptics,
    TestHaptic,
    Trails,
    Center,
    Floor(i32),
    MenuScale(u8),
    AntiAliasing(u8),
    NoteSize(i32),
    JumpStep(i32),
    JumpSlide(f32),
    JumpMeters(bool),
    JumpAuto,
    StartAt(i32),
    PracticeRate(i32, Option<f32>),
    PracticeNjs(i32, Option<f32>),
    PracticeReset,
    NjsStep,
}
/// Slider range in real milliseconds. The buttons reach further.
const JUMP_SLIDER: [f32; 2] = [200., 1200.];
/// The jump setting on one difficulty at the chosen song speed.
#[derive(Clone, Copy)]
pub(in crate::app) struct Jump {
    /// Half jump in song seconds without a value of your own.
    auto: f32,
    speed: f32,
    rate: f32,
}
impl Jump {
    /// Needs only the song info, so the setting works before the notes have loaded.
    pub(in crate::app) fn of(
        song: &crate::map::Song,
        index: usize,
        profile: Option<f32>,
        rate: f32,
    ) -> Option<Self> {
        let diff = song.diffs.get(index)?;
        let auto = profile
            .unwrap_or_else(|| crate::map::base_jump(diff.speed, diff.offset, song.bpm) as f32);
        Some(Self {
            auto,
            speed: diff.speed,
            rate,
        })
    }
    /// Meters or real milliseconds in one song second of half jump.
    fn unit(self, meters: bool) -> f32 {
        if meters {
            2. * self.speed
        } else {
            1000. / self.rate
        }
    }
}
/// The number shown for a jump, in tenths of a meter or whole milliseconds.
fn tidy_jump(value: f32, meters: bool) -> f32 {
    let scale = if meters { 10. } else { 1. };
    (value * scale).round() / scale
}
pub(crate) struct Preferences {
    pub(in crate::app) colors: colors::Colors,
    pub mods: Mods,
    pub(in crate::app) view: view::Calibration,
    pub sound: audio::Settings,
    output_key: &'static str,
    outputs: Value,
    pub hud: crate::counters::Profiles,
    pub skip: [bool; 2],
    pub njs_step: usize,
    pub trails: bool,
    pub haptics: bool,
    pub left_handed: bool,
    /// Play with the 1.47.0 rules. Those scores stay local.
    pub newer: bool,
    pub previews: bool,
    pub mirror: bool,
    pub menu_scale: u8,
    pub samples: u8,
    pub note_size: i32,
    /// Fixed jump in the chosen unit. None follows the map.
    pub jump_value: Option<f32>,
    /// The value to return to when Auto is turned off.
    jump_last: Option<f32>,
    pub jump_meters: bool,
    pub favorites: BTreeSet<PathBuf>,
    pub board: usize,
    pub order: Option<(usize, bool)>,
    pub last_chart: (String, usize),
    pub model: crate::saber_settings::Settings,
    pub trail_override: bool,
    pub levels: Option<PathBuf>,
    pub saber_file: Option<PathBuf>,
    pub hsv_file: Option<PathBuf>,
    /// Edited in the settings file. Unset uses the folders beside the executable.
    pub saber_folder: Option<PathBuf>,
    pub hsv_folder: Option<PathBuf>,
}
fn path() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("pulsecut-settings.json"))
}
fn route_label(s: &audio::Settings) -> &str {
    match s.route {
        OutputRoute::Default => "Windows default",
        OutputRoute::Headset => "Prefer headset",
        OutputRoute::Device(id) => s
            .devices
            .iter()
            .find(|d| d.id == id)
            .map_or("Unavailable", |d| d.name.as_str()),
    }
}
// Beat Saber's stored speed order swaps Slower and Super Fast compared with
// the controls here. Keep the profile format separate from replay codes.
fn modifiers(v: &Value) -> Mods {
    Mods {
        speed: match v["songSpeed"].as_u64() {
            Some(1) => 1,
            Some(2) => 3,
            Some(3) => 2,
            _ => 0,
        },
        life: if v["instaFail"] == true {
            2
        } else if v["energyType"] == 1 {
            3
        } else if v["noFailOn0Energy"] == true {
            1
        } else {
            0
        },
        vision: if v["ghostNotes"] == true {
            2
        } else if v["noArrows"] == true {
            3
        } else {
            usize::from(v["disappearingArrows"] == true)
        },
        no_bombs: v["noBombs"] == true,
        no_walls: v["enabledObstacleType"] == 2,
        strict: v["strictAngles"] == true,
        small: v["smallCubes"] == true,
        pro: v["proMode"] == true,
        auto: false,
    }
}
fn saved_modifiers(m: Mods) -> Value {
    serde_json::json!({
        "songSpeed": ([0, 1, 3, 2][m.speed]),
        "energyType": i32::from(m.life >= 2),
        "noFailOn0Energy": m.life == 1,
        "instaFail": m.life == 2,
        "disappearingArrows": m.vision == 1,
        "ghostNotes": m.vision == 2,
        "noArrows": m.vision == 3,
        "enabledObstacleType": if m.no_walls { 2 } else { 0 },
        "noBombs": m.no_bombs,
        "strictAngles": m.strict,
        "smallCubes": m.small,
        "proMode": m.pro,
    })
}
impl Preferences {
    /// Chart rules for a new run on this song.
    pub fn rules(&self, song: &crate::map::Song, index: usize) -> crate::map::lanes::Rules {
        crate::map::lanes::Rules::of(song.version(index, self.newer)).handed(self.left_handed)
    }
    // Placement and replay metadata use song seconds. Convert the selected unit using the active chart or practice speed.
    pub(in crate::app) fn jump_half(
        &self,
        rate: f32,
        speed: f32,
        profile: Option<f32>,
    ) -> Option<f32> {
        self.jump_value
            .map(|value| {
                let half = if self.jump_meters {
                    value / (2. * speed)
                } else {
                    value * rate / 1000.
                };
                half.clamp(0.1, 5.)
            })
            .or(profile)
    }
    /// The current jump on this difficulty, in meters or real milliseconds.
    fn shown_jump(&self, jump: Jump, meters: bool) -> f32 {
        self.jump_half(jump.rate, jump.speed, None)
            .unwrap_or(jump.auto)
            * jump.unit(meters)
    }
    fn change_jump(&mut self, setting: Setting, jump: Jump) {
        let limited = |value: f32, meters| {
            let unit = jump.unit(meters);
            value.clamp(0.1 * unit, 5. * unit)
        };
        let meters = self.jump_meters;
        let value = match setting {
            Setting::JumpAuto => {
                if self.jump_value.is_some() {
                    self.jump_last = self.jump_value.take();
                    return;
                }
                self.jump_last
                    .unwrap_or_else(|| tidy_jump(self.shown_jump(jump, meters), meters))
            }
            Setting::JumpMeters(meters) => {
                let value = self.shown_jump(jump, meters);
                let fixed = self.jump_value.is_some();
                if fixed && meters == self.jump_meters {
                    return;
                }
                self.jump_meters = meters;
                // Converting without rounding brings back the same number later.
                if fixed {
                    value
                } else {
                    tidy_jump(value, meters)
                }
            }
            Setting::JumpStep(step) => {
                let (scale, size) = if meters { (10., 1) } else { (1., 5) };
                let shown = (self.shown_jump(jump, meters) * scale).round() as i32;
                let next = if step > 0 {
                    shown.div_euclid(size) + 1
                } else {
                    (shown - 1).div_euclid(size)
                };
                limited((next * size) as f32 / scale, meters)
            }
            Setting::JumpSlide(position) => {
                let size = if meters { 0.5 } else { 10. };
                let ms = JUMP_SLIDER[0] + position * (JUMP_SLIDER[1] - JUMP_SLIDER[0]);
                let value = ms / jump.unit(false) * jump.unit(meters);
                limited((value / size).round() * size, meters)
            }
            _ => unreachable!(),
        };
        self.jump_value = Some(value);
        self.jump_last = None;
    }

    pub(crate) fn load(vr: bool) -> Self {
        let v: Value = if cfg!(test) {
            Value::Null
        } else {
            path()
                .ok()
                .and_then(|f| fs::read(f).ok())
                .and_then(|r| serde_json::from_slice(&r).ok())
                .unwrap_or_default()
        };
        let first_run = !cfg!(test) && !v["gameplayModifiers"].is_object();
        let mut prefs = Self::from_value(vr, v);
        if first_run {
            prefs.mods = modifiers(&crate::library::gameplay_modifiers());
        }
        prefs
    }
    fn from_value(vr: bool, v: Value) -> Self {
        let mut sound = audio::Settings::default();
        let output_key = if vr { "vr" } else { "desktop" };
        let outputs = v
            .get("outputs")
            .filter(|x| x.is_object())
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        sound.route = match outputs[output_key].as_str() {
            Some("Windows default") => OutputRoute::Default,
            Some("Prefer headset") => OutputRoute::Headset,
            name => sound
                .devices
                .iter()
                .find(|d| Some(d.name.as_str()) == name)
                .map(|d| OutputRoute::Device(d.id))
                .unwrap_or(if vr {
                    OutputRoute::Headset
                } else {
                    OutputRoute::Default
                }),
        };
        sound.volume = v["music"].as_f64().unwrap_or(1.).clamp(0., 1.) as f32;
        sound.hit_volume = v["hits"].as_f64().unwrap_or(0.8).clamp(0., 1.) as f32;
        if let Some(&hit) = HitSound::all().iter().find(|x| v["sound"] == x.name()) {
            sound.hit_sound = hit;
        }
        sound.on_beat = v["hitsOnBeat"] == true;
        if let Some(ms) = v["hitOffset"].as_u64() {
            sound.hit_offset = ms.min(audio::HIT_OFFSET_MAX as u64) as u32;
        }
        if let Some(ms) = v["hitStart"].as_u64() {
            sound.hit_start = ms.min(audio::HIT_START_MAX as u64) as u32;
        }
        let jump_meters = v["jumpUnit"] == "m";
        let jump = |key: &str| {
            v[key].as_f64().map(|x| x as f32).filter(|x| {
                if jump_meters {
                    x.is_finite() && *x > 0.
                } else {
                    // Converting the 0.1–5 song-second limits at SF and SS can extend the range.
                    ((100.0_f32 / 1.5).floor()..=(5000.0_f32 / 0.85).ceil()).contains(x)
                }
            })
        };
        let folder = |key: &str| {
            let path = v[key].as_str().filter(|p| !p.trim().is_empty())?;
            Some(crate::library::beside(path))
        };
        Self {
            mods: modifiers(&v["gameplayModifiers"]),
            colors: colors::Colors::load(&v["colors"]),
            view: view::Calibration::load(&v["view"]),
            sound,
            output_key,
            outputs,
            trails: v["trails"] != false,
            haptics: v["haptics"] != false,
            left_handed: v["leftHanded"] == true,
            newer: v["newerRules"] == true,
            previews: v["previews"] != false,
            mirror: v["mirror"].as_bool().unwrap_or(false),
            samples: match v["msaa"].as_u64() {
                Some(n @ (0 | 2 | 4 | 8)) => n as u8,
                _ => 2,
            },
            jump_meters,
            jump_value: jump(if jump_meters {
                "jumpDistanceM"
            } else {
                "reactionTimeMs"
            }),
            jump_last: jump("jumpLast"),
            note_size: v["noteSize"].as_i64().unwrap_or(100).clamp(50, 150) as i32,
            menu_scale: match v["menuScale"].as_u64() {
                Some(115) => 115,
                Some(130) => 130,
                _ => 100,
            },
            favorites: serde_json::from_value(v["favorites"].clone()).unwrap_or_default(),
            last_chart: serde_json::from_value::<(String, usize)>(v["lastChart"].clone())
                .ok()
                .filter(|(name, rank)| !name.is_empty() && *rank <= 4)
                .or_else(|| {
                    if cfg!(test) {
                        None
                    } else {
                        crate::library::last_chart()
                    }
                })
                .unwrap_or_else(|| ("Standard".into(), 1)),
            order: sort_named(&v["songSort"]).map(|i| (i, v["descending"] == true)),
            board: v["board"]
                .as_u64()
                .filter(|&b| b <= hub::HB as u64)
                .unwrap_or(1) as usize,
            hud: crate::counters::Profiles::load(&v["hud"]),
            skip: [v["intro"] != false, v["outro"] != false],
            njs_step: v["njsStep"].as_u64().unwrap_or(0).min(2) as usize,
            model: crate::saber_settings::Settings::from_value(&v["saberSettings"]),
            trail_override: v["trailOverride"] == true,
            levels: v["songFolder"].as_str().map(PathBuf::from),
            saber_file: v["saberFile"].as_str().map(crate::library::beside),
            hsv_file: v["hsvFile"].as_str().map(crate::library::beside),
            saber_folder: folder("saberFolder"),
            hsv_folder: folder("hsvFolder"),
        }
    }
    fn to_value(&mut self) -> Value {
        let local =
            |p: &Option<PathBuf>| p.as_deref().map(|p| crate::library::portable(p).to_owned());
        let s = &self.sound;
        self.outputs[self.output_key] = Value::String(route_label(s).to_owned());
        serde_json::json!({"music":s.volume,"hits":s.hit_volume,"sound":s.hit_sound.name(),"mirror":self.mirror,
            "hitsOnBeat":s.on_beat,"hitOffset":s.hit_offset,"hitStart":s.hit_start,
            "gameplayModifiers":saved_modifiers(self.mods),
            "hud":self.hud.value(),"colors":self.colors.value(),
            "lastChart":self.last_chart,"njsStep":self.njs_step,"intro":self.skip[0],"outro":self.skip[1],
            "view":self.view.value(),
            "outputs":self.outputs,"trails":self.trails,"haptics":self.haptics,"leftHanded":self.left_handed,"newerRules":self.newer,"previews":self.previews,"favorites":self.favorites,"board":self.board,"menuScale":self.menu_scale,
            "noteSize":self.note_size,"jumpUnit":if self.jump_meters { "m" } else { "ms" },
            "reactionTimeMs":self.jump_value.filter(|_| !self.jump_meters),
            "jumpDistanceM":self.jump_value.filter(|_| self.jump_meters),"jumpLast":self.jump_last,"msaa":self.samples,"songSort":self.order.map(|v|SORTS[v.0]),"descending":self.order.map(|v|v.1),
            "trailOverride":self.trail_override,"songFolder":self.levels,"saberFile":local(&self.saber_file),"hsvFile":local(&self.hsv_file),"saberFolder":local(&self.saber_folder),"hsvFolder":local(&self.hsv_folder),"saberSettings":self.model.to_value()})
    }
    fn save(&mut self) -> Result<()> {
        if cfg!(test) {
            return Ok(());
        }
        let data = self.to_value();
        let file = path()?;
        let tmp = file.with_extension("partial");
        fs::write(&tmp, serde_json::to_vec_pretty(&data)?)?;
        fs::rename(tmp, file)?;
        Ok(())
    }
}
#[test]
fn equipment_folders_survive_saving_and_paths_beside_the_game_stay_relative() {
    let saved = serde_json::json!({
        "saberFile": r"CustomSabers\A.saber", "hsvFile": "",
        "saberFolder": r"D:\Sabers", "hsvFolder": " "
    });
    let mut p = Preferences::from_value(false, saved);
    assert!(p.saber_file.as_ref().unwrap().is_absolute());
    assert_eq!(p.saber_folder, Some(PathBuf::from(r"D:\Sabers")));
    assert_eq!(p.hsv_file, Some(PathBuf::new()));
    assert_eq!(p.hsv_folder, None);
    let v = p.to_value();
    assert_eq!(v["saberFile"], r"CustomSabers\A.saber");
    assert_eq!(v["hsvFile"], "");
    assert_eq!(v["saberFolder"], r"D:\Sabers");
    assert!(v["hsvFolder"].is_null());
}
#[test]
fn reaction_time_survives_restart_and_accounts_for_song_speed() {
    let mut p = Preferences::from_value(false, serde_json::Value::Null);
    assert_eq!(p.jump_half(1., 18., Some(0.4)), Some(0.4));
    assert_eq!(p.jump_half(1., 18., None), None);
    p.jump_value = Some(605.);
    let p = Preferences::from_value(true, p.to_value());
    for rate in [0.85, 1., 1.2, 1.5] {
        assert!((p.jump_half(rate, 18., Some(0.4)).unwrap() / rate - 0.605).abs() < 1e-6);
    }
}
#[test]
fn meter_override_tracks_chart_speed_and_ignores_song_rate() {
    let mut p = Preferences::from_value(
        false,
        serde_json::json!({"jumpUnit":"m","jumpDistanceM":21.6}),
    );
    let p = Preferences::from_value(true, p.to_value());
    for (rate, speed) in [(1., 18.), (1.5, 18.), (0.85, 12.)] {
        assert!((p.jump_half(rate, speed, Some(0.4)).unwrap() * 2. * speed - 21.6).abs() < 1e-5);
    }
}
#[test]
fn jump_changes_give_round_numbers_and_auto_returns_the_last_value() {
    let jump = Jump {
        auto: 0.6043,
        speed: 18.,
        rate: 1.,
    };
    let mut p = Preferences::from_value(false, Value::Null);
    let near = |p: &Preferences, value: f32| (p.jump_value.unwrap() - value).abs() < 1e-3;
    // Selecting a number keeps what it shows.
    p.change_jump(Setting::JumpMeters(false), jump);
    assert_eq!(p.jump_value, Some(604.));
    p.change_jump(Setting::JumpStep(1), jump);
    assert_eq!(p.jump_value, Some(605.));
    // The other unit describes the same jump, there and back.
    p.change_jump(Setting::JumpMeters(true), jump);
    assert!(p.jump_meters && near(&p, 21.78));
    p.change_jump(Setting::JumpMeters(false), jump);
    assert!(!p.jump_meters && near(&p, 605.));
    p.change_jump(Setting::JumpStep(-1), jump);
    assert_eq!(p.jump_value, Some(600.));
    p.change_jump(Setting::JumpSlide(0.4567), jump);
    assert_eq!(p.jump_value, Some(660.));
    p.change_jump(Setting::JumpMeters(true), jump);
    p.change_jump(Setting::JumpStep(1), jump);
    assert_eq!(p.jump_value, Some(23.9));
    p.change_jump(Setting::JumpSlide(0.5), jump);
    assert_eq!(p.jump_value, Some(25.));
    // Auto remembers the value and its unit through a restart.
    p.change_jump(Setting::JumpAuto, jump);
    assert_eq!(p.jump_half(1., 18., None), None);
    let mut p = Preferences::from_value(true, p.to_value());
    assert_eq!(p.jump_value, None);
    assert_eq!(p.shown_jump(jump, false).round(), 604.);
    p.change_jump(Setting::JumpAuto, jump);
    assert_eq!((p.jump_meters, p.jump_value), (true, Some(25.)));
    // Buttons go past the slider and stop at the supported limits.
    p.change_jump(Setting::JumpMeters(false), jump);
    for (step, limit) in [(1, 5000.), (-1, 100.)] {
        for _ in 0..1000 {
            p.change_jump(Setting::JumpStep(step), jump);
        }
        assert_eq!(p.jump_value, Some(limit));
    }
}
#[test]
fn gameplay_modifiers_survive_a_relaunch_and_reset_without_autoplay() {
    let mut prefs = Preferences::from_value(
        true,
        serde_json::json!({"gameplayModifiers":{
            "songSpeed":2,"energyType":1,"instaFail":true,"disappearingArrows":true,
            "enabledObstacleType":2,"noBombs":true,"smallCubes":true,"strictAngles":true,"proMode":true
        }}),
    );
    let m = prefs.mods;
    assert_eq!((m.rate(), m.life, m.vision), (0.85, 2, 1));
    assert!(m.no_walls && m.no_bombs && m.small && m.strict && m.pro);
    prefs.mods.speed = 2;
    prefs.mods.life = 1;
    prefs.mods.vision = 2;
    prefs.mods.auto = true;
    let mut reopened = Preferences::from_value(false, prefs.to_value());
    let m = reopened.mods;
    assert_eq!((m.rate(), m.life, m.vision), (1.5, 1, 2));
    assert!(!m.auto && m.no_walls && m.no_bombs && m.small && m.strict && m.pro);
    reopened.mods = Mods::default();
    assert_eq!(
        Preferences::from_value(true, reopened.to_value())
            .mods
            .labels(),
        Mods::default().labels()
    );
}
#[test]
fn hit_timing_survives_relaunch() {
    let mut prefs = Preferences::from_value(true, serde_json::json!({}));
    assert!(!prefs.sound.on_beat);
    assert_eq!((prefs.sound.hit_offset, prefs.sound.hit_start), (185, 0));
    prefs.sound.on_beat = true;
    prefs.sound.hit_offset = 200;
    prefs.sound.hit_start = 5;
    let reopened = Preferences::from_value(true, prefs.to_value());
    assert!(reopened.sound.on_beat);
    assert_eq!(
        (reopened.sound.hit_offset, reopened.sound.hit_start),
        (200, 5)
    );
    let edited = serde_json::json!({"hitOffset": 9000, "hitStart": 9000});
    let edited = Preferences::from_value(true, edited).sound;
    assert_eq!(edited.hit_offset, audio::HIT_OFFSET_MAX);
    assert_eq!(edited.hit_start, audio::HIT_START_MAX);
}
#[test]
fn mirror_survives_relaunch_and_desktop_changes() {
    let mut vr = Preferences::from_value(true, serde_json::json!({"music": 0.2}));
    assert!(!vr.mirror);
    assert_eq!(vr.samples, 2);
    assert_eq!(
        Preferences::from_value(false, serde_json::json!({"msaa":0})).samples,
        0
    );
    vr.mirror = true;
    vr.samples = 4;
    let mut desktop = Preferences::from_value(false, vr.to_value());
    desktop.previews = false;
    let mut reopened = Preferences::from_value(true, desktop.to_value());
    assert!(reopened.mirror && !reopened.previews);
    assert_eq!(reopened.samples, 4);
    assert_eq!(reopened.sound.volume, 0.2);
    reopened.mirror = false;
    assert!(!Preferences::from_value(true, reopened.to_value()).mirror);
}
impl App {
    /// Let go of a slider and save what it changed.
    pub(in crate::app) fn release_slider(&mut self) {
        if self.slider.take().is_some_and(|s| s.unsaved) {
            self.save_prefs();
        }
    }
    pub(in crate::app) fn save_prefs(&mut self) {
        // A held slider changes every frame, so its file is written on release.
        if let Some(slider) = &mut self.slider {
            slider.unsaved = true;
            return;
        }
        if let Err(e) = self.prefs.save() {
            self.error = format!("Could not save settings. {e}");
        }
    }
    pub(in crate::app) fn open_mixer(&mut self) {
        self.hits = None;
        match audio::HitFeedback::new(&self.prefs.sound) {
            Ok(mixer) => {
                self.sound_status = mixer.route_name().to_owned();
                self.hits = Some(mixer);
            }
            Err(e) => self.sound_status = format!("Hit sound unavailable. {e}"),
        }
    }
    pub(in crate::app) fn practice_values(&self) -> (i32, f32, f32) {
        let Some(c) = self.original.as_ref().or(self.chart.as_ref()) else {
            return (0, 0., 0.);
        };
        self.practice
            .get(&(self.filter[self.sel], self.diff))
            .copied()
            .unwrap_or((0, c.beat_info(0).1, c.speed))
    }
    /// Open the practice settings from a paused normal run, starting where it stopped.
    pub(in crate::app) fn practice_here(&mut self) {
        if self.page != Page::Paused || self.movie.is_some() || self.training {
            return;
        }
        let Some(c) = self.chart.as_ref() else {
            return;
        };
        // Saved practice settings keep their speed. Otherwise use the speed of this run.
        let key = (self.filter[self.sel], self.diff);
        let (rate, njs) = self
            .practice
            .get(&key)
            .map_or((self.prefs.mods.rate(), c.speed), |&(beat, bpm, njs)| {
                (bpm / c.beat_info(beat).1, njs)
            });
        let beat = c.beat_limit(self.time.clamp(0., (self.duration - 0.1).max(0.)));
        self.practice
            .insert(key, (beat, c.beat_info(beat).1 * rate, njs));
        self.resume_at = None;
        self.section = Section::Practice;
        self.page = Page::Options;
    }
    /// Practice settings opened from the pause menu.
    pub(in crate::app) fn editing_practice(&self) -> bool {
        self.page == Page::Options
            && self.section == Section::Practice
            && self.movie.is_none()
            && self.game.is_some()
    }
    /// Return to the pause menu and silence the start point preview.
    pub(in crate::app) fn close_practice_edit(&mut self) {
        self.preview_audio = None;
        self.preview_pending = false;
        self.preview_after = None;
        self.release_slider();
        self.page = Page::Paused;
    }
    /// Start time, playback rate and note speed for the chosen practice settings.
    pub(in crate::app) fn practice_plan(&self) -> Option<(f32, f32, f32)> {
        let base = self.original.as_ref().or(self.chart.as_ref())?;
        let (beat, target, njs) = self.practice_values();
        let (at, bpm) = base.beat_info(beat);
        Some((at, (target / bpm).clamp(0.1, 5.), njs))
    }
    /// Whether the paused run still uses an older speed or NJS.
    pub(in crate::app) fn practice_changed(&self) -> bool {
        let (Some(g), Some(c), Some((_, rate, njs))) =
            (&self.game, &self.chart, self.practice_plan())
        else {
            return false;
        };
        self.training && ((g.rate - rate).abs() > 1e-4 || c.speed != njs)
    }
    pub(in crate::app) fn update_preview(&mut self) {
        if !self.interactive {
            return;
        }
        if !matches!(
            self.page,
            Page::Library
                | Page::Options
                | Page::Hub
                | Page::Equipment(..)
                | Page::Songs
                | Page::Controllers
        ) || self.replay_origin.is_some()
            || self.pending_movie.is_some()
            || self.start_pending
            || !self.preview_pending
        {
            return;
        }
        let Some(&i) = self.filter.get(self.sel) else {
            return;
        };
        let (mut at, length) = previews::range(&self.songs[i]);
        if self.page == Page::Options && self.section == Section::Practice {
            if let Some(deadline) = self.preview_after {
                if Instant::now() < deadline || self.pcm.is_none() || self.chart.is_none() {
                    return;
                }
                at = self
                    .chart
                    .as_ref()
                    .unwrap()
                    .beat_info(self.practice_values().0)
                    .0;
                self.preview_after = None;
            }
        }
        let (pcm, start) = if let Some(pcm) = self.pcm.as_deref() {
            self.preview_cache.tail = None;
            (pcm.as_slice(), if at < self.duration { at } else { 0. })
        } else if let Some(clip) = self.preview_cache.get(&self.songs[i]) {
            (clip, 0.)
        } else {
            return;
        };
        self.preview_pending = false;
        let mut sound = self.prefs.sound.clone();
        if self.page != Page::Options {
            sound.volume *= 0.52;
        }
        match Audio::preview(pcm, start, start + length, &sound) {
            Ok(a) => {
                if self.pcm.is_none() {
                    self.preview_cache.tail = Some((i, at, length));
                }
                self.sound_status = a.route_name().to_owned();
                self.preview_audio = Some(a);
            }
            Err(e) => {
                self.sound_status = e.to_string();
                self.error = format!("Preview failed. {e}");
            }
        }
    }
    pub(in crate::app) fn apply_setting(&mut self, setting: Setting) {
        use Setting::*;
        let s = &mut self.prefs.sound;
        match setting {
            ColorTarget(index) => {
                self.prefs.colors.target = index;
                return;
            }
            Preset(_) | Swatch(_) | Channel(..) | SwapHands | FillWalls | ArrowGlow | AccDotOn
            | AccDot(_) | AccDotOutline => {
                let old = self.draw.scheme;
                self.prefs.colors.change(setting);
                self.prefs.colors.apply(&mut self.draw);
                if old != self.draw.scheme {
                    self.trails.clear();
                    if let Err(e) = self.draw.update_saber(&self.prefs.model.saber) {
                        self.error = format!("Saber colors unavailable. {e}");
                    }
                }
                self.save_prefs();
                return;
            }
            JumpStep(_) | JumpSlide(_) | JumpMeters(_) | JumpAuto => {
                let rate = self.prefs.mods.rate();
                let song = self.filter.get(self.sel).map(|&i| &self.songs[i]);
                let jump = song.and_then(|s| Jump::of(s, self.diff, self.placement.0, rate));
                if let Some(jump) = jump {
                    self.prefs.change_jump(setting, jump);
                    self.save_prefs();
                }
                return;
            }
            NoteSize(step) => {
                self.prefs.note_size = if step == 0 {
                    100
                } else {
                    (self.prefs.note_size + step * 5).clamp(50, 150)
                };
                self.draw.note_scale = self.prefs.note_size as f32 * 0.01;
                self.save_prefs();
                return;
            }
            AntiAliasing(samples) => {
                self.prefs.samples = samples;
                self.draw.samples = samples;
                self.save_prefs();
                return;
            }
            MenuScale(scale) => {
                self.prefs.menu_scale = scale;
                self.save_prefs();
                return;
            }
            Center => {
                self.menu_height = None;
                return;
            }
            Floor(step) => {
                let mut view = self.prefs.view;
                view.floor = (view.floor + step as f32 * 0.01).clamp(-2., 2.);
                self.apply_view(view);
                return;
            }
            NjsStep => self.prefs.njs_step = (self.prefs.njs_step + 1) % 3,
            StartAt(_) | PracticeRate(..) | PracticeNjs(..) | PracticeReset => {
                let Some(c) = self.original.as_ref().or(self.chart.as_ref()) else {
                    return;
                };
                let (mut beat, mut bpm, mut njs) = self.practice_values();
                match setting {
                    StartAt(b) => {
                        let next = b.clamp(0, c.beat_limit(self.duration - 0.1));
                        if next == beat {
                            return;
                        }
                        beat = next
                    }
                    PracticeRate(step, f) => {
                        bpm = f.map_or(bpm + step as f32, |p| c.beat_info(beat).1 * snap_speed(p))
                    }
                    PracticeNjs(step, f) => {
                        njs = f
                            .map_or(
                                njs + step as f32 * [1., 0.5, 0.1][self.prefs.njs_step],
                                |p| snap_njs(p, c.speed),
                            )
                            .clamp(1., 50.)
                    }
                    _ => {
                        beat = 0;
                        bpm = c.beat_info(0).1;
                        njs = c.speed;
                    }
                }
                let base = c.beat_info(beat).1;
                self.practice.insert(
                    (self.filter[self.sel], self.diff),
                    (beat, bpm.clamp(base * 0.1, base * 5.), njs),
                );
                if matches!(setting, StartAt(_) | PracticeReset) && self.prefs.previews {
                    self.preview_after = Some(Instant::now() + Duration::from_millis(150));
                    self.preview_pending = true;
                }
                return;
            }
            LeftHanded | NewerRules => {
                match setting {
                    LeftHanded => self.prefs.left_handed ^= true,
                    _ => self.prefs.newer ^= true,
                }
                self.request_chart();
                self.save_prefs();
                return;
            }
            Haptics => {
                self.prefs.haptics ^= true;
                if !self.prefs.haptics {
                    self.feedback.stop();
                } else {
                    self.feedback.test();
                }
            }
            TestHaptic => {
                if self.prefs.haptics {
                    self.feedback.test();
                }
                return;
            }
            Trails => self.prefs.trails ^= true,
            Previews => {
                self.prefs.previews ^= true;
                self.preview_audio = None;
                self.preview_pending = self.prefs.previews;
            }
            Output(step) => {
                let routes: Vec<_> = [OutputRoute::Headset, OutputRoute::Default]
                    .into_iter()
                    .chain(s.devices.iter().map(|d| OutputRoute::Device(d.id)))
                    .collect();
                let i = routes.iter().position(|r| *r == s.route).unwrap_or(0);
                s.route = routes[(i as i32 + step).rem_euclid(routes.len() as i32) as usize];
            }
            Refresh => {
                let old = route_label(s).to_owned();
                if let Err(e) = s.refresh_devices() {
                    self.sound_status = e.to_string();
                    return;
                }
                if matches!(s.route, OutputRoute::Device(_)) {
                    s.route = s
                        .devices
                        .iter()
                        .find(|d| d.name == old)
                        .map_or(OutputRoute::Headset, |d| OutputRoute::Device(d.id));
                }
            }
            Music(dir) => s.volume = ((s.volume * 10.).round() + dir as f32).clamp(0., 10.) / 10.,
            Hits(dir) => {
                s.hit_volume = ((s.hit_volume * 10.).round() + dir as f32).clamp(0., 10.) / 10.
            }
            Sound(dir) => {
                let all = HitSound::all();
                let i = all.iter().position(|x| *x == s.hit_sound).unwrap_or(0);
                s.hit_sound = all[(i as i32 + dir).rem_euclid(all.len() as i32) as usize];
            }
            OnBeat(on) => s.on_beat = on,
            HitOffset(dir) => {
                let ms = s.hit_offset.saturating_add_signed(dir * 5);
                s.hit_offset = ms.min(audio::HIT_OFFSET_MAX);
            }
            HitStart(dir) => {
                let ms = s.hit_start.saturating_add_signed(dir);
                s.hit_start = ms.min(audio::HIT_START_MAX);
            }
            Test => {}
        }
        if matches!(setting, Output(_) | Refresh | Music(_)) && self.preview_audio.take().is_some()
        {
            self.preview_pending = true;
        }
        if matches!(setting, Output(_) | Refresh) || self.hits.is_none() {
            self.open_mixer();
        }
        if let Some(mix) = &self.hits {
            mix.update_settings(&self.prefs.sound);
            if matches!(
                setting,
                Test | Output(_) | Refresh | Hits(_) | Sound(_) | HitStart(_)
            ) {
                mix.hit();
            }
        }
        if !matches!(setting, Test) {
            self.save_prefs();
        }
    }
}

/// Both jump values and one slider. The highlighted value stays the same on every map.
pub(super) fn jump_rows(
    d: &mut Draw,
    b: &mut Button<'_>,
    x: f32,
    y: f32,
    jump: Option<Jump>,
    prefs: &Preferences,
) {
    let fixed = prefs.jump_value.is_some();
    let set = |setting| match jump {
        Some(_) => Action::Set(setting),
        None => Action::None,
    };
    for (x, title, meters) in [
        (x, "Jump distance (JD)", true),
        (x + 481., "Reaction time (JD)", false),
    ] {
        let active = fixed && prefs.jump_meters == meters;
        let press = set(Setting::JumpMeters(meters));
        b(d, x, y, 469., 57., "", active, press);
        let tint = if active { WHITE } else { MUTED };
        line(d, x + 19., y + 16., 23., 270., tint, title);
        let Some(jump) = jump else { continue };
        let value = tidy_jump(prefs.shown_jump(jump, meters), meters);
        let label = if meters {
            format!("{value:.1} m")
        } else {
            format!("{value:.0} ms")
        };
        let tint = if active { GREEN } else { WHITE };
        let w = d.measure(&label, 27.);
        line(d, x + 450. - w, y + 14., 27., w + 4., tint, &label);
    }
    let y = y + 68.;
    let Some(jump) = jump else {
        line(d, x + 19., y + 16., 23., 400., MUTED, "Select a song");
        return;
    };
    let ms = prefs.shown_jump(jump, false);
    let half = ms / jump.unit(false);
    let step = |on, step| {
        if on {
            Action::Set(Setting::JumpStep(step))
        } else {
            Action::None
        }
    };
    let position = (ms - JUMP_SLIDER[0]) / (JUMP_SLIDER[1] - JUMP_SLIDER[0]);
    b(d, x, y, 70., 57., "−", false, step(half > 0.1001, -1));
    let slide = Action::Track(Track::Jump, position);
    b(d, x + 95., y, 560., 57., "", false, slide);
    b(d, x + 680., y, 70., 57., "+", false, step(half < 4.999, 1));
    toggle(
        d,
        b,
        [x + 764., y, 186., 57.],
        "Auto",
        !fixed,
        Action::Set(Setting::JumpAuto),
    );
}

pub(super) fn note_size_row(d: &mut Draw, b: &mut Button<'_>, x: f32, y: f32, w: f32, size: i32) {
    let right = x + w;
    round(d, x, y, w, 55., 12., -0.009, SLAB);
    line(d, x + 18., y + 11., 27., 390., WHITE, "Note size");
    let adjust = |step| Action::Set(Setting::NoteSize(step));
    b(
        d,
        right - 515.,
        y,
        85.,
        55.,
        "−",
        false,
        if size > 50 { adjust(-1) } else { Action::None },
    );
    mid(
        d,
        right - 425.,
        y + 11.,
        27.,
        166.,
        GREEN,
        &format!("{:.2}×", size as f32 / 100.),
    );
    b(
        d,
        right - 255.,
        y,
        85.,
        55.,
        "+",
        false,
        if size < 150 { adjust(1) } else { Action::None },
    );
    b(
        d,
        right - 158.,
        y,
        158.,
        55.,
        "Reset",
        false,
        if size != 100 { adjust(0) } else { Action::None },
    );
}

fn stepper(
    d: &mut Draw,
    b: &mut Button<'_>,
    y: f32,
    title: &str,
    value: &str,
    dec: Action,
    inc: Action,
    level: Option<(Track, f32)>,
) {
    line(d, 68., y + 18., 24., 281., WHITE, title);
    b(d, 356., y, 74., 64., "−", false, dec);
    if let Some((track, f)) = level {
        b(d, 459., y, 424., 64., "", false, Action::Track(track, f));
        mid(d, 912., y + 18., 24., 120., GREEN, value);
    } else {
        mid(d, 445., y + 18., 23., 586., GREEN, value);
    }
    b(d, 1058., y, 74., 64., "+", false, inc);
}

/// One labeled row of equal buttons, lined up with the steppers.
fn choices(
    d: &mut Draw,
    b: &mut Button<'_>,
    y: f32,
    title: &str,
    items: &[(String, bool, Action)],
) {
    line(d, 68., y + 18., 24., 281., WHITE, title);
    let pitch = 784. / items.len() as f32;
    for (i, (name, on, action)) in items.iter().enumerate() {
        b(
            d,
            356. + pitch * i as f32,
            y,
            pitch - 8.,
            64.,
            name,
            *on,
            *action,
        );
    }
}

impl App {
    pub(in crate::app) fn options_menu(&mut self, b: &mut Button<'_>) {
        use Action::Set;
        use Setting::*;
        let practice_values = self.practice_values();
        let editing = self.editing_practice();
        let training = self.training;
        let d = &mut self.draw;
        let practice = self.section == Section::Practice;
        if practice {
            header(d, b, "Practice", "Back");
        } else {
            settings_header(d, b, (self.section != Section::Audio) as usize);
        }
        match self.section {
            Section::Hud => unreachable!("HUD has a world-space editor"),
            Section::Audio => {
                let s = &self.prefs.sound;
                stepper(
                    d,
                    b,
                    104.,
                    "Output",
                    route_label(s),
                    Set(Output(-1)),
                    Set(Output(1)),
                    None,
                );
                stepper(
                    d,
                    b,
                    179.,
                    "Music",
                    &format!("{:.0}%", s.volume * 100.),
                    Set(Music(-1)),
                    Set(Music(1)),
                    Some((Track::Music, s.volume)),
                );
                stepper(
                    d,
                    b,
                    254.,
                    "Hit volume",
                    &format!("{:.0}%", s.hit_volume * 100.),
                    Set(Hits(-1)),
                    Set(Hits(1)),
                    Some((Track::Hits, s.hit_volume)),
                );
                stepper(
                    d,
                    b,
                    329.,
                    "Hit sound",
                    s.hit_sound.name(),
                    Set(Sound(-1)),
                    Set(Sound(1)),
                    None,
                );
                line(d, 68., 422., 24., 281., WHITE, "Hit timing");
                for (x, name, on) in [(356., "On hit", false), (552., "On beat", true)] {
                    b(
                        d,
                        x,
                        404.,
                        188.,
                        64.,
                        name,
                        s.on_beat == on,
                        Set(OnBeat(on)),
                    );
                }
                let (offset, set): (_, fn(i32) -> Setting) = if s.on_beat {
                    (format!("Offset {} ms", s.hit_offset), HitOffset)
                } else {
                    (format!("Start offset {} ms", s.hit_start), HitStart)
                };
                b(d, 748., 404., 74., 64., "−", false, Set(set(-1)));
                mid(d, 834., 422., 23., 212., GREEN, &offset);
                b(d, 1058., 404., 74., 64., "+", false, Set(set(1)));
                stepper(
                    d,
                    b,
                    479.,
                    "Audio offset",
                    &format!("{} ms", signed(self.offset as f32, 0)),
                    Action::Offset(-5),
                    Action::Offset(5),
                    None,
                );
                toggle(
                    d,
                    b,
                    [64., 556., 331., 64.],
                    "Song previews",
                    self.prefs.previews,
                    Set(Previews),
                );
                b(d, 407., 556., 228., 64., "Test hit", false, Set(Test));
                b(
                    d,
                    647.,
                    556.,
                    237.,
                    64.,
                    if self.preview_audio.is_some() {
                        "Stop music"
                    } else {
                        "Test music"
                    },
                    self.preview_audio.is_some(),
                    if self.pcm.is_some() {
                        Action::Preview
                    } else {
                        Action::None
                    },
                );
                b(d, 896., 556., 236., 64., "Refresh", false, Set(Refresh));
                let err = self.hits.as_ref().and_then(|m| m.last_error());
                let color = if self.hits.is_none() || err.is_some() {
                    HANDS[0]
                } else {
                    GREEN
                };
                Icon::Music.draw(d, 80., 655., 24., color);
                line(
                    d,
                    111.,
                    642.,
                    21.,
                    1012.,
                    MUTED,
                    err.as_deref().unwrap_or(&self.sound_status),
                );
            }
            Section::Display => {
                let samples = [0, 2, 4, 8].map(|v| {
                    let title = if v == 0 {
                        "Off".into()
                    } else {
                        format!("{v}×")
                    };
                    (title, d.samples == v, Set(AntiAliasing(v)))
                });
                choices(d, b, 120., "Anti-aliasing", &samples);
                let smoothing = [0, 2, 4, 8, 12, 20].map(|v| {
                    let title = if v == 0 { "Off".into() } else { v.to_string() };
                    (title, self.smooth == v, Action::Smoothing(v))
                });
                choices(d, b, 220., "Camera smoothing", &smoothing);
                if self.vr {
                    let size = |v| {
                        (
                            format!("{v}%"),
                            self.prefs.menu_scale == v,
                            Set(MenuScale(v)),
                        )
                    };
                    let recenter = ("Recenter menu".into(), false, Set(Center));
                    let sizes = [size(100), size(115), size(130)];
                    choices(d, b, 320., "Menu size", &sizes);
                    choices(d, b, 420., "Menu position", &[recenter]);
                }
            }
            Section::Practice => {
                let song = self.filter.get(self.sel).map(|&i| &self.songs[i]);
                if let Some(song) = song {
                    if let Some(art) = song.cover.as_deref() {
                        self.covers.update(d, &[art]);
                    }
                    cover(d, &self.covers, song, 64., 109., 124.);
                    line(d, 215., 126., 33., 902., WHITE, &song.title);
                    line(
                        d,
                        215.,
                        180.,
                        25.,
                        if editing { 610. } else { 902. },
                        GREEN,
                        &song.diffs[self.diff].label,
                    );
                }
                let Some(c) = self.original.as_ref().or(self.chart.as_ref()) else {
                    mid(d, 600., 330., 30., 950., MUTED, "Waiting for chart");
                    return;
                };
                let (beat, bpm, njs) = practice_values;
                let (t, base) = c.beat_info(beat);
                let max = c.beat_limit(self.duration - 0.1);
                let speed = bpm / base;
                if editing {
                    b(
                        d,
                        845.,
                        172.,
                        282.,
                        56.,
                        "Set start to pause point",
                        false,
                        Set(StartAt(c.beat_limit(self.time.max(0.)))),
                    );
                }
                let titles = [
                    format!("Beat {beat} of {max}      {t:.3} s      {base:.2} BPM"),
                    format!("Target   {bpm:.2} BPM      {:.1}%", speed * 100.),
                    format!("NJS   {njs:.1}      Map   {:.2}", c.speed_at(t)),
                ];
                for (i, (kind, f)) in [
                    (Track::Practice, beat as f32 / max.max(1) as f32),
                    (Track::Bpm, (speed - 0.1) / 4.9),
                    (Track::Njs, (njs - 1.) / 49.),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 253. + i as f32 * 98.;
                    line(d, 68., y, 25., 610., WHITE, &titles[i]);
                    b(
                        d,
                        65.,
                        y + 32.,
                        590.,
                        46.,
                        "",
                        false,
                        Action::Track(kind, f),
                    );
                    for (j, step) in [-10, -5, -1, 1, 5, 10].into_iter().enumerate() {
                        if i == 2 && j != 2 && j != 3 {
                            continue;
                        }
                        b(
                            d,
                            674. + j as f32 * 77.,
                            y + 9.,
                            71.,
                            56.,
                            &if i == 2 {
                                if step < 0 {
                                    "−".to_string()
                                } else {
                                    "+".to_string()
                                }
                            } else {
                                signed(step as f32, 0)
                            },
                            false,
                            match i {
                                0 => Action::Seek(step),
                                1 => Set(PracticeRate(step, None)),
                                _ => Set(PracticeNjs(step, None)),
                            },
                        );
                    }
                }
                b(
                    d,
                    674.,
                    458.,
                    145.,
                    56.,
                    &format!("Step {}", [1., 0.5, 0.1][self.prefs.njs_step]),
                    false,
                    Set(NjsStep),
                );
                b(
                    d,
                    982.,
                    458.,
                    145.,
                    56.,
                    "Reset all",
                    false,
                    Set(PracticeReset),
                );
                for hand in 0..2 {
                    let n = c.notes.iter().find(|n| {
                        n.t >= t
                            && n.hand == hand
                            && !n.fake
                            && !matches!(n.kind, map::Kind::Bomb | map::Kind::Link)
                    });
                    let hint = n.map_or("None", |n| {
                        ["↑", "↓", "←", "→", "↖", "↗", "↙", "↘", "●"]
                            .get(n.direction as usize)
                            .copied()
                            .unwrap_or("●")
                    });
                    mid(
                        d,
                        85. + hand as f32 * 250.,
                        581.,
                        29.,
                        225.,
                        HANDS[hand],
                        &format!("Next {}   {hint}", ["L", "R"][hand]),
                    );
                }
                let ready = self.pcm.is_some();
                if editing {
                    b(
                        d,
                        589.,
                        559.,
                        540.,
                        80.,
                        &if training {
                            format!("Restart at {}", clock(t))
                        } else {
                            format!("Start practice at {}", clock(t))
                        },
                        true,
                        Action::Start,
                    );
                    line(d, 64., 662., 17., 1072., HANDS[0], &self.error);
                    return;
                }
                b(
                    d,
                    589.,
                    559.,
                    540.,
                    80.,
                    if ready {
                        "Start practice"
                    } else {
                        "Loading audio"
                    },
                    ready,
                    if ready { Action::Start } else { Action::None },
                );
            }
        }
        line(d, 64., 662., 17., 1072., HANDS[0], &self.error);
    }
}

// Dragging a practice slider moves in coarse steps. The buttons stay precise.
/// The beat closest to a whole second of the song.
pub(in crate::app) fn snap_beat(fraction: f32, limit: i32, time: impl Fn(i32) -> f32) -> i32 {
    let limit = limit.max(0);
    let mut beat = ((fraction * limit as f32).round() as i32).clamp(0, limit);
    let second = time(beat).round();
    let gap = |b: i32| (time(b) - second).abs();
    while beat < limit && gap(beat + 1) < gap(beat) {
        beat += 1;
    }
    while beat > 0 && gap(beat - 1) < gap(beat) {
        beat -= 1;
    }
    beat
}
/// Playback speed from 10% to 500% in steps of 5%.
fn snap_speed(fraction: f32) -> f32 {
    ((0.1 + 4.9 * fraction) * 20.).round() / 20.
}
/// Whole NJS values, plus the map's own NJS.
fn snap_njs(fraction: f32, map: f32) -> f32 {
    let value = 1. + 49. * fraction;
    let whole = value.round();
    if (value - map).abs() < (value - whole).abs() {
        map
    } else {
        whole
    }
}

#[cfg(test)]
mod snap_tests {
    use super::*;
    #[test]
    fn practice_sliders_snap_to_coarse_steps() {
        // At 180 BPM each second is three beats.
        let time = |b: i32| b as f32 / 3.;
        assert_eq!(snap_beat(0.5, 101, time), 51);
        assert_eq!(snap_beat(0., 101, time), 0);
        assert_eq!(snap_beat(1., 3, time), 3);
        assert_eq!(snap_beat(1., 0, time), 0);
        // At 100 BPM the beat nearest 2 s is beat 3, at 1.8 s.
        assert_eq!(snap_beat(0.4, 10, |b| b as f32 * 0.6), 3);
        assert_eq!(snap_speed(0.), 0.1);
        assert_eq!(snap_speed(1.), 5.);
        assert_eq!(snap_speed((1.013 - 0.1) / 4.9), 1.);
        assert_eq!(snap_njs((17.7 - 1.) / 49., 16.), 18.);
        assert_eq!(snap_njs((18.4 - 1.) / 49., 18.5), 18.5);
        assert_eq!(snap_njs(1., 16.), 50.);
    }
}
