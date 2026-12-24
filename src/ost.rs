//! Songs that come with an installed copy of Beat Saber 1.47.0.
//! Charts, covers and previews are copied once. Full songs stay in the game.
use crate::{
    library::install,
    map::{self, lanes::NEWER, Song},
};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

mod import;
mod vorbis;

/// Raise this when the imported files change.
const FORMAT: u32 = 2;
/// Songs the base version does not have. Its other songs are the same in both,
/// except for the two charts below.
const NEW_SONGS: [&str; 8] = [
    "Flameblade",
    "GoneForGood",
    "LFG",
    "MemoryMarker",
    "NostalgiaIsACurse",
    "OneOfUs",
    "SignalJammer",
    "purr",
];
const CHANGED: [(&str, &str); 2] = [
    ("PopStars", "360Degree Expert+"),
    ("PopStars", "90Degree Expert+"),
];

/// Whether the base version lacks this chart or has other notes or walls in it.
pub fn needs_newer(id: &str, label: &str) -> bool {
    NEW_SONGS.contains(&id) || CHANGED.contains(&(id, label))
}

pub struct Pack {
    pub title: String,
    pub cover: PathBuf,
    pub songs: Vec<String>,
}

fn root() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Pulsecut").join(NEWER))
}
fn index() -> Value {
    root()
        .and_then(|p| fs::read(p.join("index.json")).ok())
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}
/// Identifies the installed game files, so an update is imported again.
fn stamp(data: &Path) -> Option<String> {
    let game = fs::metadata(data.join("globalgamemanagers")).ok()?;
    let changed = game.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let levels = fs::read_dir(data.join("StreamingAssets").join("BeatmapLevelsData")).ok()?;
    let (size, count) = (game.len(), levels.count());
    Some(format!("{FORMAT} {size} {} {count}", changed.as_secs()))
}
pub fn packs() -> Vec<Pack> {
    let Some(root) = root() else { return vec![] };
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let index = index();
    let packs = index["packs"].as_array().into_iter().flatten();
    packs
        .map(|p| Pack {
            title: text(&p["title"]),
            cover: root.join(text(&p["image"])),
            songs: p["songs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(text)
                .collect(),
        })
        .collect()
}
/// Empty when that version of the game is not installed.
pub fn songs() -> Result<Vec<Song>> {
    let data = std::env::var_os("PULSECUT_OST")
        .map(PathBuf::from)
        .unwrap_or_else(|| install().with_file_name(NEWER))
        .join("Beat Saber_Data");
    let (Some(stamp), Some(root)) = (stamp(&data), root()) else {
        return Ok(vec![]);
    };
    if index()["stamp"] != stamp.as_str() {
        fs::create_dir_all(root.parent().context("No cache folder")?)?;
        import::run(&data.join("StreamingAssets"), &root, &stamp)?;
    }
    let songs: Vec<_> = packs()
        .iter()
        .flat_map(|p| &p.songs)
        .filter_map(|id| map::song(&root.join(id)).ok())
        .collect();
    ensure!(!songs.is_empty(), "No built-in songs were imported");
    Ok(songs)
}
pub fn is_song(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "ost")
}
/// The full song as an Ogg stream.
pub fn audio(path: &Path) -> Result<Vec<u8>> {
    let song: Value = serde_json::from_slice(&fs::read(path)?)?;
    let source = song["source"].as_str().context("Damaged song")?;
    import::audio(Path::new(source))
}
#[cfg(test)]
mod tests {
    use super::needs_newer;
    #[test]
    fn only_charts_missing_from_the_base_version_need_newer_rules() {
        assert!(needs_newer("purr", "Standard Easy"));
        assert!(needs_newer("PopStars", "90Degree Expert+"));
        assert!(!needs_newer("PopStars", "Standard Expert+"));
        assert!(!needs_newer("Crystallized", "Standard Expert+"));
    }
}
/// The short copy next to the song and where it starts in the full song.
pub fn preview(path: &Path) -> Option<(PathBuf, f32)> {
    let song: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let start = song["previewStart"].as_f64()? as f32;
    Some((path.with_file_name("preview.ogg"), start))
}
