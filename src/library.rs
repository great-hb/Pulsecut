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
                games().into_iter().next().map_or_else(
                    || {
                        std::env::current_exe()
                            .unwrap_or_default()
                            .with_file_name("Game")
                    },
                    |(_, path)| path,
                )
            })
    })
}
pub const SABERS: &str = "CustomSabers";
pub const PROFILES: &str = "HitScoreVisualizer";
fn home() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or(Path::new("")).to_owned()
}
/// Resolve a saved path beside the executable. An empty path means built-in.
pub fn beside(path: &str) -> PathBuf {
    if path.is_empty() {
        PathBuf::new()
    } else {
        home().join(path)
    }
}
/// Save paths beside the executable as relative ones, so the folder can move.
pub fn portable(path: &Path) -> &Path {
    path.strip_prefix(home()).unwrap_or(path)
}
pub fn default_levels() -> PathBuf {
    let songs = install().join(LEVELS);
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
/// Work through a list on a few threads. The results keep the order of the list.
pub fn spread<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> Option<R> + Sync) -> Vec<R> {
    std::thread::scope(|s| {
        let workers: Vec<_> = items
            .chunks(items.len().div_ceil(6).max(1))
            .map(|chunk| s.spawn(|| chunk.iter().filter_map(&work).collect::<Vec<_>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    })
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
    let mut songs = spread(&paths, |p| map::song(p).ok());
    ensure!(
        !songs.is_empty(),
        "No readable levels under {}",
        root.display()
    );
    songs.sort_by_cached_key(|s| s.title.to_lowercase());
    Ok(songs)
}
/// The levels folder. A game library also has the built-in songs.
pub fn songs(root: &Path) -> Result<Vec<Song>> {
    let mut songs = index(root)?;
    if root == default_levels() || root.ends_with(LEVELS) {
        match crate::ost::songs() {
            Ok(more) => songs.extend(more),
            Err(e) => eprintln!("Built-in songs are missing. {e:#}"),
        }
        songs.sort_by_cached_key(|s| s.title.to_lowercase());
    }
    Ok(songs)
}
/// A folder of songs offered in Settings.
#[derive(Debug, PartialEq)]
pub struct Folder {
    pub name: String,
    pub path: PathBuf,
}
const LEVELS: &str = r"Beat Saber_Data\CustomLevels";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn user_setting(key: &str, name: &str) -> Option<String> {
    use winapi::um::winreg::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut text = [0u16; 1024];
    let mut size = std::mem::size_of_val(&text) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let end = text.iter().position(|&c| c == 0)?;
    (code == 0).then(|| String::from_utf16_lossy(&text[..end]))
}
fn user_keys(key: &str) -> Vec<String> {
    use winapi::um::{
        winnt::KEY_READ,
        winreg::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY_CURRENT_USER},
    };
    let mut names = vec![];
    unsafe {
        let mut open = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            0,
            KEY_READ,
            &mut open,
        ) != 0
        {
            return names;
        }
        let none = std::ptr::null_mut();
        loop {
            let mut name = [0u16; 256];
            let mut size = 256;
            let at = names.len() as u32;
            let out = name.as_mut_ptr();
            if RegEnumKeyExW(
                open,
                at,
                out,
                &mut size,
                none,
                none.cast(),
                none,
                none.cast(),
            ) != 0
            {
                break;
            }
            names.push(String::from_utf16_lossy(&name[..size as usize]));
        }
        RegCloseKey(open);
    }
    names
}
/// The library folders listed in Steam's libraryfolders.vdf.
fn steam_libraries(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|line| {
            let mut parts = line.split('"').skip(1);
            (parts.next()? == "path").then_some(())?;
            Some(parts.nth(1)?.replace(r"\\", r"\").into())
        })
        .collect()
}
/// Games installed through Steam, then through the Meta app.
fn games() -> Vec<(&'static str, PathBuf)> {
    let steam = user_setting(r"Software\Valve\Steam", "SteamPath")
        .map(|path| PathBuf::from(path.replace('/', r"\")))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("ProgramFiles(x86)").unwrap_or_default()).join("Steam")
        });
    let list = fs::read_to_string(steam.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
    let mut found = vec![steam];
    found.extend(steam_libraries(&list));
    let mut games: Vec<_> = found
        .into_iter()
        .map(|path| ("Steam", path.join(r"steamapps\common\Beat Saber")))
        .collect();
    let meta = r"Software\Oculus VR, LLC\Oculus\Libraries";
    for id in user_keys(meta) {
        if let Some(path) = user_setting(&format!(r"{meta}\{id}"), "OriginalPath") {
            let path = Path::new(&path).join(r"Software\hyperbolic-magnetism-beat-saber");
            games.push(("Meta", path));
        }
    }
    games.retain(|(_, path)| path.join("Beat Saber.exe").is_file());
    games
}
/// The versions installed with BSManager, newest first.
fn managed() -> Vec<PathBuf> {
    let config = std::env::var_os("APPDATA")
        .map(|dir| PathBuf::from(dir).join(r"bs-manager\config.json"))
        .and_then(|file| fs::read_to_string(file).ok())
        .unwrap_or_default();
    let config: Value = serde_json::from_str(&config).unwrap_or_default();
    let base = config["installation-folder"]
        .as_str()
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_default();
    let mut found: Vec<_> = fs::read_dir(base.join(r"BSManager\BSInstances"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    found.sort_by_cached_key(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let parts = name.split(|c: char| !c.is_ascii_digit());
        std::cmp::Reverse(parts.map(|n| n.parse().unwrap_or(0)).collect::<Vec<u32>>())
    });
    found
}
/// Song folders on this computer, including the current one.
pub fn folders(current: &Path) -> Vec<Folder> {
    let mut found = vec![];
    if let Ok(exe) = std::env::current_exe() {
        found.push(("Pulsecut songs".into(), exe.with_file_name("CustomLevels")));
    }
    for (store, path) in games() {
        found.push((format!("Beat Saber from {store}"), path.join(LEVELS)));
    }
    for path in managed() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        found.push((format!("Beat Saber {name}"), path.join(LEVELS)));
    }
    let game = install();
    if game.join("Beat Saber.exe").is_file() {
        found.push(("Beat Saber".into(), game.join(LEVELS)));
    }
    // Keep the current folder first, under its own name.
    found.sort_by_key(|(_, path)| path != current);
    let own = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
    let open = own(current);
    let mut seen = vec![];
    let mut list = vec![];
    for (name, mut path) in found {
        let real = own(&path);
        let used = fs::read_dir(&path).is_ok_and(|mut files| files.next().is_some());
        // Versions can share one folder through links.
        if !used || seen.contains(&real) {
            continue;
        }
        if real == open {
            path = current.into();
        }
        seen.push(real);
        list.push(Folder { name, path });
    }
    if !seen.contains(&open) {
        let name = current.file_name().unwrap_or(current.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let path = current.into();
        list.insert(0, Folder { name, path });
    }
    list
}
/// The song folder meant by a chosen game folder, song folder or single song.
pub fn levels_in(path: PathBuf) -> PathBuf {
    for inner in [LEVELS, "CustomLevels"] {
        let levels = path.join(inner);
        if levels.is_dir() {
            return levels;
        }
    }
    match path.parent() {
        Some(parent) if path.join("Info.dat").is_file() => parent.into(),
        _ => path,
    }
}
/// Ask for a folder with the Windows dialog. Blocks until it closes.
pub fn pick_folder() -> Option<PathBuf> {
    use std::{os::windows::ffi::OsStringExt, ptr::null_mut};
    use winapi::{
        shared::wtypesbase::CLSCTX_INPROC_SERVER,
        um::{
            combaseapi::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            objbase::COINIT_APARTMENTTHREADED,
            shobjidl::{IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS},
            shobjidl_core::{FileOpenDialog, SIGDN_FILESYSPATH},
        },
        Class, Interface,
    };
    unsafe {
        if CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED) < 0 {
            return None;
        }
        let mut dialog: *mut IFileOpenDialog = null_mut();
        let made = CoCreateInstance(
            &FileOpenDialog::uuidof(),
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IFileOpenDialog::uuidof(),
            (&mut dialog as *mut *mut IFileOpenDialog).cast(),
        );
        let mut picked = None;
        if made >= 0 && !dialog.is_null() {
            let dialog = &*dialog;
            let mut item = null_mut();
            dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
            dialog.SetTitle(wide("Choose a song folder").as_ptr());
            if dialog.Show(null_mut()) >= 0 && dialog.GetResult(&mut item) >= 0 {
                let mut name = null_mut();
                if (*item).GetDisplayName(SIGDN_FILESYSPATH, &mut name) >= 0 {
                    let size = (0..).take_while(|&i| *name.add(i) != 0).count();
                    let text = std::slice::from_raw_parts(name, size);
                    picked = Some(std::ffi::OsString::from_wide(text).into());
                    CoTaskMemFree(name.cast());
                }
                (*item).Release();
            }
            dialog.Release();
        }
        CoUninitialize();
        picked
    }
}
#[test]
fn finds_song_folders() -> Result<()> {
    let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Steam Library\"\n\t\t\"label\"\t\t\"path\"\n";
    assert_eq!(steam_libraries(vdf), [PathBuf::from(r"D:\Steam Library")]);
    let dir = std::env::temp_dir().join(format!("pulsecut-folders-{}", std::process::id()));
    let levels = dir.join(LEVELS);
    let song = levels.join("one");
    fs::create_dir_all(&song)?;
    fs::write(song.join("Info.dat"), "{}")?;
    for path in [&dir, &dir.join("Beat Saber_Data"), &levels, &song] {
        assert_eq!(levels_in(path.clone()), levels);
    }
    let list = folders(&levels);
    assert_eq!(list.iter().filter(|f| f.path == levels).count(), 1);
    fs::remove_dir_all(dir)?;
    Ok(())
}
pub struct Picker {
    pub files: Vec<PathBuf>,
    pub index: usize,
}
impl Picker {
    /// List a command line file or folder, the configured folder, or the
    /// default one beside the executable, which is created when missing.
    pub fn open(
        given: Option<PathBuf>,
        folder: Option<&Path>,
        name: &str,
        ext: &str,
        saved: Option<&Path>,
    ) -> Self {
        if let Some(path) = given {
            let dir = if path.is_dir() {
                path.as_path()
            } else {
                path.parent().unwrap_or(Path::new("."))
            };
            return Self::new(dir, ext, path.clone());
        }
        let dir = folder.map_or_else(|| beside(name), Path::to_owned);
        if folder.is_none() {
            if let Err(e) = fs::create_dir_all(&dir) {
                eprintln!("Could not create {}. {e}", dir.display());
            }
        }
        Self::new(&dir, ext, saved.unwrap_or(Path::new("")).to_owned())
    }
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
#[test]
fn pickers_use_the_configured_folder_and_keep_saved_files() {
    let dir = std::env::temp_dir().join(format!("pulsecut-picker-{}", std::process::id()));
    let other = dir.join("other");
    fs::create_dir_all(&other).unwrap();
    let (first, second) = (dir.join("a.json"), other.join("b.json"));
    fs::write(&first, "{}").unwrap();
    fs::write(&second, "{}").unwrap();
    let open = |saved: Option<&Path>| Picker::open(None, Some(&dir), PROFILES, "json", saved);
    let list = open(None);
    assert_eq!(list.files, [PathBuf::new(), first.clone()]);
    assert!(list.current().is_none());
    assert_eq!(open(Some(&first)).current(), Some(first.as_path()));
    // An earlier choice from another folder stays available.
    assert_eq!(open(Some(&second)).current(), Some(second.as_path()));
    assert!(open(Some(&dir.join("gone.json"))).current().is_none());
    let given = Picker::open(
        Some(second.clone()),
        Some(&dir),
        PROFILES,
        "json",
        Some(&first),
    );
    assert_eq!(given.files, [PathBuf::new(), second]);
    fs::remove_dir_all(dir).unwrap();

    // The default folder is created beside the executable.
    let name = format!("picker-{}", std::process::id());
    assert_eq!(Picker::open(None, None, &name, "json", None).files.len(), 1);
    assert!(beside(&name).is_dir());
    fs::remove_dir(beside(&name)).unwrap();
}
pub fn check(root: &Path, saber: Option<&Path>, all: bool) -> Result<()> {
    if let Some(saber) = saber {
        let mesh = crate::saber::load(saber)?.sabers;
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
