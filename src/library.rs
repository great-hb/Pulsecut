use crate::{
    audio, draw,
    map::{self, Song},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub fn install() -> &'static Path {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        std::env::var_os("PULSECUT_GAME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let steam =
                    PathBuf::from(std::env::var_os("ProgramFiles(x86)").unwrap_or_default())
                        .join(r"Steam\steamapps\common\Beat Saber");
                if steam.join("Beat Saber.exe").is_file() {
                    steam
                } else {
                    std::env::current_exe()
                        .unwrap_or_default()
                        .with_file_name("Game")
                }
            })
    })
}
pub const DEFAULT_SABER: &str = r"CustomSabers\BigThinSabre.saber";
pub fn default_levels() -> PathBuf {
    let songs = install().join(r"Beat Saber_Data\CustomLevels");
    if songs.is_dir() && fs::read_dir(&songs).is_ok_and(|mut files| files.next().is_some()) {
        songs
    } else {
        std::env::current_exe()
            .unwrap_or_default()
            .with_file_name("CustomLevels")
    }
}
// Read only. Both placement and hand colors come from the first local profile.
pub(crate) fn player_data() -> Value {
    let Some(home) = std::env::var_os("USERPROFILE") else {
        return Value::Null;
    };
    let path = PathBuf::from(home)
        .join(r"AppData\LocalLow\Hyperbolic Magnetism\Beat Saber\PlayerData.dat");
    let raw = fs::read_to_string(path).unwrap_or_default();
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
}
pub fn gameplay_modifiers() -> Value {
    player_data()["localPlayers"][0]["gameplayModifiers"].clone()
}
pub fn last_chart() -> Option<(String, usize)> {
    let data = player_data();
    let player = &data["localPlayers"][0];
    let mode = player["lastSelectedBeatmapCharacteristicName"]
        .as_str()
        .unwrap_or("Standard");
    let rank = player["lastSelectedBeatmapDifficulty"]
        .as_u64()
        .filter(|&v| v <= 4)?;
    Some((mode.to_owned(), rank as usize))
}
pub fn hand_colors() -> Option<[draw::C; 2]> {
    let data = player_data();
    let s = &data["localPlayers"][0]["colorSchemesSettings"];
    if s["overrideDefaultColors"] != true {
        return None;
    }
    let id = s["selectedColorSchemeId"].as_str()?;
    if id == "Timbaland" {
        // Built-in schemes have an ID in PlayerData but no RGB entries.
        return Some([
            [0.5019608, 0.5019608, 0.5019608, 1.],
            [0.1, 0.55176467, 1., 1.],
        ]);
    }
    let scheme = s["colorSchemes"]
        .as_array()?
        .iter()
        .find(|v| v["colorSchemeId"] == id)?;
    let color = |v: &Value| -> Option<draw::C> {
        let component = |k: &str| v[k].as_f64().map(|c| c.clamp(0., 1.) as f32);
        Some([component("r")?, component("g")?, component("b")?, 1.])
    };
    Some([
        color(&scheme["saberAColor"])?,
        color(&scheme["saberBColor"])?,
    ])
}
pub fn placement() -> (Option<f32>, f32, bool) {
    let data = player_data();
    let s = &data["localPlayers"][0]["playerSpecificSettings"];
    let fixed = if s["_noteJumpDurationTypeSettingsSaveData"] == 1 {
        s["noteJumpFixedDuration"]
            .as_f64()
            .map(|x| x as f32)
            .filter(|x| (0.1..=5.).contains(x))
    } else {
        None
    };
    let height = s["playerHeight"].as_f64().unwrap_or(1.8) as f32;
    (fixed, height, s["automaticPlayerHeight"] == true)
}
pub fn index(root: &Path) -> Result<Vec<Song>> {
    if root.join("Info.dat").is_file() {
        return Ok(vec![map::song(root)?]);
    }
    let paths: Vec<_> = fs::read_dir(root)
        .with_context(|| root.display().to_string())?
        .flatten()
        .map(|e| e.path())
        .collect();
    let mut songs = std::thread::scope(|s| {
        let workers: Vec<_> = paths
            .chunks(paths.len().div_ceil(6).max(1))
            .map(|chunk| {
                s.spawn(|| {
                    chunk
                        .iter()
                        .filter_map(|p| map::song(p).ok())
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    ensure!(
        !songs.is_empty(),
        "No readable levels under {}",
        root.display()
    );
    songs.sort_by_cached_key(|s| s.title.to_lowercase());
    Ok(songs)
}
/// The levels folder. The default library also has the built-in songs.
pub fn songs(root: &Path) -> Result<Vec<Song>> {
    let mut songs = index(root)?;
    if root == default_levels() {
        match crate::ost::songs() {
            Ok(more) => songs.extend(more),
            Err(e) => eprintln!("Built-in songs are missing. {e:#}"),
        }
        songs.sort_by_cached_key(|s| s.title.to_lowercase());
    }
    Ok(songs)
}
pub struct Picker {
    pub files: Vec<PathBuf>,
    pub index: usize,
}
impl Picker {
    pub fn new(dir: &Path, ext: &str, default: PathBuf) -> Self {
        let mut files: Vec<_> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|s| {
                    s.eq_ignore_ascii_case(ext)
                        || (ext == "saber" && s.eq_ignore_ascii_case("whacker"))
                })
            })
            .collect();
        files.sort();
        files.insert(0, PathBuf::new());
        if !files.contains(&default) && default.is_file() {
            files.push(default.clone())
        }
        let index = files.iter().position(|p| p == &default).unwrap_or(0);
        Self { files, index }
    }
    pub fn current(&self) -> Option<&Path> {
        (self.index != 0).then(|| self.files[self.index].as_path())
    }
    pub fn name(&self) -> &str {
        self.label(self.index)
    }
    pub fn label(&self, index: usize) -> &str {
        self.files
            .get(index)
            .and_then(|p| p.file_stem()?.to_str())
            .unwrap_or("Built-in")
    }
}
pub fn hsv_path() -> PathBuf {
    let dir = install().join("UserData");
    let config = fs::read_to_string(dir.join("HitScoreVisualizer.json")).unwrap_or_default();
    let v: Value = serde_json::from_str(config.trim_start_matches('\u{feff}')).unwrap_or_default();
    dir.join("HitScoreVisualizer")
        .join(v["ConfigFilePath"].as_str().unwrap_or("Good HSV.json"))
}
pub fn check(root: &Path, saber: &Path, all: bool) -> Result<()> {
    if saber.is_file() {
        let mesh = draw::load_mesh(saber)?;
        println!(
            "Saber triangles {} / {}",
            mesh[0].iter().map(|m| m.vertices.len() / 3).sum::<usize>(),
            mesh[1].iter().map(|m| m.vertices.len() / 3).sum::<usize>()
        );
    }
    let songs = songs(root)?;
    println!("{} songs", songs.len());
    let duration = audio::seconds(&audio::decode(&songs[0].audio)?);
    let scan = |chunk: &[Song]| -> Result<[usize; 3]> {
        let (mut valid, mut empty, mut failed) = (0, 0, 0);
        for song in chunk {
            for (i, diff) in song.diffs.iter().enumerate() {
                match map::load(song, i) {
                    Ok(c) => {
                        if std::ptr::eq(song, &songs[0]) {
                            println!("{} / {}: {:.2}s, {} scoring objects, {:.3} NPS, peak 1s {:.0}, max {}",song.title,diff.label,duration,c.count,c.count as f32/duration,c.peak_nps(1.),c.max_score);
                            verify(&c)?;
                        }
                        valid += 1;
                    }
                    Err(e)
                        if ["Light show", "Empty chart"]
                            .iter()
                            .any(|k| e.to_string().starts_with(k)) =>
                    {
                        empty += 1
                    }
                    Err(e) => {
                        if failed < 5 {
                            eprintln!("{}: {e:#}", diff.file.display());
                        }
                        failed += 1;
                    }
                }
            }
        }
        Ok([valid, empty, failed])
    };
    let subset = if all { &songs[..] } else { &songs[..1] };
    let [valid, empty, failed] = std::thread::scope(|s| -> Result<[usize; 3]> {
        let workers: Vec<_> = subset
            .chunks(subset.len().div_ceil(6))
            .map(|chunk| s.spawn(move || scan(chunk)))
            .collect();
        let mut counts = [0; 3];
        for worker in workers {
            let tally = worker.join().unwrap()?;
            for i in 0..3 {
                counts[i] += tally[i]
            }
        }
        Ok(counts)
    })?;
    println!("{valid} charts parsed, {empty} without supported gameplay objects, {failed} read or parse errors");
    ensure!(valid > 0, "no valid difficulties");
    Ok(())
}
#[derive(Default)]
pub struct Board {
    path: PathBuf,
    pub(crate) rows: Vec<Value>,
}

fn verify(chart: &map::Chart) -> Result<()> {
    use crate::{
        game::{visible, Game, Mods},
        math::V,
    };
    let mut game = Game::new(
        chart,
        Mods {
            auto: true,
            ..Mods::default()
        },
        0.,
    );
    let end = chart.notes.last().map_or(0., |x| x.t);
    ensure!((0.0..=86400.).contains(&end), "invalid chart duration");
    let frames = (end * 144.).ceil() as usize + 100;
    let start = std::time::Instant::now();
    for frame in 0..frames {
        let t = frame as f32 / 144.;
        game.tick(chart, t, [None; 2], V::ZERO);
        for i in visible(chart, t) {
            if !game.done[i] {
                let sample = chart.notes[i].sample(t);
                ensure!(
                    std::hint::black_box(sample.p).len().is_finite(),
                    "nonfinite note at {t}"
                );
            }
        }
    }
    println!(
        "Autoplay {} points, {} ticks in {:0.1} ms (CPU simulation only)",
        game.score.raw,
        frames,
        start.elapsed().as_secs_f64() * 1000.
    );
    ensure!(
        game.score.raw == chart.max_score,
        "autoplay score mismatch against chart maximum"
    );
    Ok(())
}
impl Board {
    pub fn played_files(&self) -> impl Iterator<Item = &Path> {
        self.rows
            .iter()
            .filter_map(|v| v["file"].as_str().map(Path::new))
    }
    pub fn load(songs: &[Song], path: PathBuf, dir: &Path) -> Self {
        use crate::replay;
        use std::collections::HashMap;
        let mut rows: Vec<Value> = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter_map(|s| serde_json::from_str(s).ok())
            .collect();
        // Older scores lack a filename. Index only missing links, off the render thread.
        let charts: HashMap<_, _> = songs
            .iter()
            .flat_map(|s| &s.diffs)
            .map(|d| (d.file.as_path(), d))
            .collect();
        let mut missing = HashMap::new();
        for (i, row) in rows.iter_mut().enumerate() {
            if let Some(name) = row["recording"].as_str() {
                if !replay::recording_file(dir, name).is_some_and(|p| p.is_file()) {
                    row["recording"] = Value::Null;
                }
                continue;
            }
            let (Some(file), Some(score), Some(combo)) = (
                row["file"].as_str(),
                row["score"].as_u64(),
                row["combo"].as_u64(),
            ) else {
                continue;
            };
            let Some(diff) = charts.get(Path::new(file)) else {
                continue;
            };
            let Some(folder) = diff
                .file
                .parent()
                .and_then(Path::file_name)
                .and_then(|v| v.to_str())
            else {
                continue;
            };
            let key = (
                folder,
                diff.label.as_str(),
                score,
                combo,
                row["mode"] == "VR",
            );
            missing
                .entry(key)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(i));
        }
        if !missing.is_empty() {
            let mut candidates = HashMap::new();
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let Some(file) = replay::recording_file(dir, name) else {
                    continue;
                };
                let Some(r) = replay::clear_review(&file) else {
                    continue;
                };
                let (Some(label), Some(score), Some(combo), Some(vr)) = (
                    r["label"].as_str(),
                    r["adjusted"].as_u64(),
                    r["combo"].as_u64(),
                    r["vr"].as_bool(),
                ) else {
                    continue;
                };
                let Ok(meta) = replay::local_header(&file) else {
                    continue;
                };
                if meta["score"] != r["base"] || meta["label"] != label || meta["hash"] != r["hash"]
                {
                    continue;
                }
                let Some(folder) = meta["folder"].as_str() else {
                    continue;
                };
                if let Some(Some(i)) = missing.get(&(folder, label, score, combo, vr)) {
                    // Leave an ambiguous score unlinked, even if one match was seen earlier.
                    candidates
                        .entry(*i)
                        .and_modify(|slot| *slot = None)
                        .or_insert(Some(name.to_owned()));
                }
            }
            for (i, name) in candidates {
                if let Some(name) = name {
                    rows[i]["recording"] = name.into();
                }
            }
        }
        Self { path, rows }
    }
    pub fn top(&self, file: &Path) -> Vec<Value> {
        let key = file.to_string_lossy();
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .filter(|v| v["file"].as_str() == Some(key.as_ref()))
            .cloned()
            .collect();
        rows.sort_by_key(|v| std::cmp::Reverse(v["score"].as_u64().unwrap_or(0)));
        rows
    }
    pub fn record(
        &mut self,
        file: &Path,
        score: u64,
        accuracy: f32,
        combo: u32,
        mods: i32,
        vr: bool,
        mistakes: u32,
        fc: bool,
        recording: Option<&Path>,
    ) -> Result<()> {
        let mut row = json!({"mistakes":mistakes,"fc":fc,"file":file,"score":score,"accuracy":accuracy,"combo":combo,"multiplier":mods,"mode":if vr{"VR"}else{"PC"}});
        if let Some(name) = recording.and_then(Path::file_name).and_then(|v| v.to_str()) {
            row["recording"] = name.into();
        }
        let mut f = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.path)?;
        writeln!(f, "{row}")?;
        self.rows.push(row);
        Ok(())
    }
}
