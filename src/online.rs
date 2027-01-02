//! Read-only leaderboards, score details and chart identification.
mod accsaber;
pub mod beatleader;
mod catalog;
pub mod discover;
mod hitbloq;
pub mod scoresaber;

use crate::http;
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

pub const LEVELS: [(u64, &str); 5] = [
    (1, "Easy"),
    (3, "Normal"),
    (5, "Hard"),
    (7, "Expert"),
    (9, "ExpertPlus"),
];

/// The folder that holds the program's files.
pub fn base() -> PathBuf {
    if cfg!(test) {
        return env!("CARGO_MANIFEST_DIR").into();
    }
    crate::library::home()
}

pub fn get(url: &str, hosts: &[&str]) -> Result<Value> {
    let body = http::fetch(url, hosts, "", http::JSON_LIMIT)?;
    serde_json::from_slice(&body).map_err(|_| anyhow!("invalid public response"))
}

pub const REPLAY_LIMIT: usize = 64 << 20;

/// A download kept in target/discover for this many seconds.
pub fn cached(url: &str, hosts: &[&str], keep: u64, limit: usize) -> Result<Vec<u8>> {
    let name = format!("{:x}", sha2::Sha256::digest(url));
    let path = discover::cache().join(name);
    let fresh = fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().map_or(true, |age| age.as_secs() < keep));
    if fresh {
        if let Ok(body) = fs::read(&path) {
            return Ok(body);
        }
    }
    let body = http::fetch(url, hosts, "", limit)?;
    // A copy that cannot be saved only costs another download.
    let _ = store(&path, &body);
    Ok(body)
}
/// A name that no other file of this or another running game has.
pub fn unique() -> String {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{count}", std::process::id())
}
/// A folder that disappears again, unless its content was moved away.
pub struct Temporary(pub PathBuf);
#[cfg(test)]
impl Temporary {
    pub fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("pulsecut-{}", unique()));
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}
impl std::ops::Deref for Temporary {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
/// Write a file completely before it replaces the old one.
pub fn store(path: &Path, body: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let part = path.with_extension(unique());
    let done = fs::write(&part, body).and_then(|()| fs::rename(&part, path));
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

/// Whether a value is neither missing, zero nor empty.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truthy(a) {
        a
    } else {
        b
    }
}
fn full(v: &Value) -> Value {
    or(v, &Value::Null).clone()
}
/// The first of these fields that exists.
pub fn pick<'a>(v: &'a Value, names: &[&str]) -> &'a Value {
    names.iter().find_map(|n| v.get(n)).unwrap_or(&Value::Null)
}
pub fn finite(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|n: &f64| n.is_finite())
}
pub fn number(v: &Value) -> f64 {
    finite(v).unwrap_or(0.)
}
pub fn whole(v: &Value) -> Option<i64> {
    finite(v).map(|n| n as i64)
}
/// Plain text of a value. Missing values and switches have none.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(_) => String::new(),
        Value::String(s) => s.trim().into(),
        _ => v.to_string(),
    }
}
/// Accuracy arrives as a fraction or a percentage.
pub fn percent(v: &Value) -> f64 {
    let n = number(v);
    (if (0. ..=1.).contains(&n) { n * 100. } else { n }).clamp(0., 100.)
}
pub fn round(v: f64, places: usize) -> f64 {
    format!("{v:.places$}").parse().unwrap_or(v)
}
/// An identifier that is safe inside an address.
pub fn id(v: &Value, most: usize, extra: &str) -> Result<String> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_f64() => {
            let n = n.as_f64().unwrap_or(0.5);
            ensure!(n.fract() == 0., "invalid public score");
            format!("{n:.0}")
        }
        Value::Number(n) => n.to_string(),
        _ => bail!("invalid public score"),
    };
    let letters = !extra.is_empty();
    ensure!(
        (1..=most).contains(&text.len())
            && text.chars().all(|c| c.is_ascii_digit()
                || letters && c.is_ascii_alphabetic()
                || extra.contains(c)),
        "invalid public score"
    );
    Ok(text)
}
pub const SCORE: usize = 24;

/// "Up 3" for a gain of three ranks.
pub fn rank_change(v: &Value) -> Value {
    match v.as_i64() {
        None => Value::Null,
        Some(0) => "No change".into(),
        Some(n) => {
            let way = if n > 0 { "Up" } else { "Down" };
            format!("{way} {}", grouped(n.abs() as f64, 0)).into()
        }
    }
}

/// A number with separators between thousands.
pub fn grouped(v: f64, places: usize) -> String {
    let plain = format!("{:.places$}", v.abs());
    let (whole, rest) = plain.split_at(plain.find('.').unwrap_or(plain.len()));
    let mut out = String::new();
    if v.is_sign_negative() && plain.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        out.push('-');
    }
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out + rest
}
/// The shortest form with this many significant digits.
pub fn short(v: f64, digits: usize) -> String {
    fn trim(s: &str) -> &str {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.')
        } else {
            s
        }
    }
    let science = format!("{v:.*e}", digits - 1);
    let (mantissa, power) = science.split_once('e').unwrap_or((&science, "0"));
    let power: i32 = power.parse().unwrap_or(0);
    if power < -4 || power >= digits as i32 {
        let sign = if power < 0 { '-' } else { '+' };
        return format!("{}e{sign}{:02}", trim(mantissa), power.abs());
    }
    trim(&format!("{v:.*}", (digits as i32 - 1 - power) as usize)).into()
}
/// Text for one value in a list of details.
pub fn shown(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Value::Number(n) if !n.is_f64() => grouped(n.as_f64().unwrap_or(0.), 0),
        Value::Number(n) => {
            let n = n.as_f64().unwrap_or(0.);
            if n != 0. && n.abs() < 0.001 {
                return short(n, 3);
            }
            let s = grouped(n, if n.abs() >= 1000. { 2 } else { 3 });
            s.trim_end_matches('0').trim_end_matches('.').into()
        }
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
/// Labels and texts of the values that exist.
pub fn pairs<const N: usize>(items: [(&str, Value); N]) -> Vec<Value> {
    items
        .into_iter()
        .filter(|(_, v)| !v.is_null() && v.as_str() != Some(""))
        .map(|(k, v)| json!([k, shown(&v)]))
        .collect()
}
/// Gregorian year, month and day from days since the Unix epoch.
pub(crate) fn civil_date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36524 - day / 146_096) / 365;
    let rest = day - (365 * year + year / 4 - year / 100);
    let month = (5 * rest + 2) / 153;
    let d = rest - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    let y = year + era * 400 + i64::from(m <= 2);
    (y, m, d)
}
/// UTC date and time of a Unix time in seconds.
pub fn utc(seconds: i64) -> Option<(String, String)> {
    let (y, m, d) = civil_date(seconds.div_euclid(86400));
    let s = seconds.rem_euclid(86400);
    (1..=9999).contains(&y).then(|| {
        (
            format!("{y:04}-{m:02}-{d:02}"),
            format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
        )
    })
}

struct Chart {
    root: PathBuf,
    text: String,
    info: Value,
}
fn read(folder: &Path) -> Result<Chart> {
    let broken = || anyhow!("cannot read chart Info.dat");
    let root = folder.canonicalize().map_err(|_| broken())?;
    let mut text = fs::read_to_string(root.join("Info.dat")).map_err(|_| broken())?;
    // SongCore drops a byte order mark before it hashes the text.
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    let info: Value = serde_json::from_str(&text).map_err(|_| broken())?;
    ensure!(info.is_object(), "invalid chart Info.dat");
    Ok(Chart { root, text, info })
}
fn chart_file(root: &Path, name: &Value) -> Result<Option<PathBuf>> {
    let Some(name) = name.as_str().filter(|n| !n.is_empty() && !n.contains('\0')) else {
        return Ok(None);
    };
    let inside = Path::new(name)
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    ensure!(inside, "unsafe chart file path");
    let path = match root.join(name).canonicalize() {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => bail!("unsafe chart file path"),
    };
    ensure!(path.starts_with(root), "unsafe chart file path");
    Ok(path.is_file().then_some(path))
}
impl Chart {
    fn maps(&self) -> &Value {
        pick(&self.info, &["difficultyBeatmaps", "_difficultyBeatmaps"])
    }
    fn sets(&self) -> &Value {
        pick(
            &self.info,
            &["_difficultyBeatmapSets", "difficultyBeatmapSets"],
        )
    }
    fn v4(&self) -> bool {
        let version = text(pick(&self.info, &["_version", "version"]));
        let major = version
            .split('.')
            .next()
            .and_then(|v| v.parse::<i32>().ok());
        major.unwrap_or(0) >= 4 || self.maps().is_array()
    }
    /// The files that identify the song, in SongCore's order.
    fn files(&self) -> Result<Vec<PathBuf>> {
        let mut names = Vec::new();
        if self.v4() {
            let audio = pick(&self.info, &["audio", "_audio"]);
            names.push(pick(audio, &["audioDataFilename", "_audioDataFilename"]));
            for map in self
                .maps()
                .as_array()
                .context("invalid v4 chart metadata")?
            {
                names.push(pick(map, &["beatmapDataFilename", "_beatmapDataFilename"]));
                names.push(pick(
                    map,
                    &["lightshowDataFilename", "_lightshowDataFilename"],
                ));
            }
        } else {
            for set in self
                .sets()
                .as_array()
                .context("invalid v2 chart metadata")?
            {
                let maps = pick(set, &["_difficultyBeatmaps", "difficultyBeatmaps"]);
                for map in maps.as_array().into_iter().flatten() {
                    names.push(pick(map, &["_beatmapFilename", "beatmapFilename"]));
                }
            }
        }
        let mut files = Vec::new();
        for name in names {
            files.extend(chart_file(&self.root, name)?);
        }
        Ok(files)
    }
    fn hash(&self, files: Vec<PathBuf>) -> Result<String> {
        let mut sum = Sha1::new();
        sum.update(&self.text);
        for path in files {
            sum.update(fs::read(path).map_err(|_| anyhow!("cannot read chart data"))?);
        }
        Ok(format!("{:x}", sum.finalize()))
    }
    fn has(&self, mode: &str, level: u64) -> bool {
        let mode = mode.to_lowercase();
        let same = |v: &Value| text(v).to_lowercase() == mode;
        if self.v4() {
            return self.maps().as_array().into_iter().flatten().any(|map| {
                same(pick(map, &["characteristic", "_characteristic"]))
                    && difficulty(pick(map, &["difficulty", "_difficulty"])) == Some(level)
            });
        }
        self.sets().as_array().into_iter().flatten().any(|set| {
            let maps = pick(set, &["_difficultyBeatmaps", "difficultyBeatmaps"]);
            same(pick(
                set,
                &["_beatmapCharacteristicName", "beatmapCharacteristicName"],
            )) && maps
                .as_array()
                .into_iter()
                .flatten()
                .any(|map| difficulty(pick(map, &["_difficulty", "difficulty"])) == Some(level))
        })
    }
}
/// SongCore's level ID for a song folder, in lower case.
pub fn song_hash(folder: &Path) -> Result<String> {
    let chart = read(folder)?;
    chart.hash(chart.files()?)
}
pub fn difficulty(v: &Value) -> Option<u64> {
    if let Some(n) = v.as_f64() {
        return LEVELS.iter().map(|l| l.0).find(|l| *l as f64 == n);
    }
    let key = v.as_str()?.to_lowercase().replace([' ', '_'], "");
    let key = key.replace("expert+", "expertplus");
    LEVELS
        .iter()
        .find(|l| l.1.eq_ignore_ascii_case(&key))
        .map(|l| l.0)
}
pub fn level_name(level: u64) -> &'static str {
    LEVELS.iter().find(|l| l.0 == level).map_or("", |l| l.1)
}
/// Whether a service's mode name means this mode.
pub fn same_mode(v: &Value, mode: &str) -> bool {
    let name = text(v).to_lowercase();
    name.strip_prefix("solo").unwrap_or(&name) == mode.to_lowercase()
}
fn select(label: &str) -> Result<(String, u64)> {
    let (mode, name) = label
        .trim()
        .rsplit_once(' ')
        .context("chart must be 'mode difficulty'")?;
    let level = difficulty(&name.into()).filter(|_| !mode.is_empty());
    Ok((
        mode.into(),
        level.context("invalid chart mode or difficulty")?,
    ))
}
pub(crate) fn is_hash(level: &str) -> bool {
    level.len() == 40 && level.bytes().all(|b| b.is_ascii_hexdigit())
}
/// Name a chart the way each service does. Built-in songs have a level ID and
/// no hash.
fn board_id(provider: &str, level: String) -> Result<String> {
    if provider == "bl" || is_hash(&level) {
        return Ok(level);
    }
    match provider {
        "ss" => Ok(format!("ost_{level}")),
        "acc" => bail!("Built-in songs have no AccSaber leaderboard."),
        _ => bail!("Built-in songs have no Hitbloq leaderboard."),
    }
}

/// ScoreSaber has no maximum score for built-in songs and reports their accuracy
/// as 0.
fn fill_accuracy(result: &mut Value, most: f64) {
    for row in result["rows"].as_array_mut().into_iter().flatten() {
        if most > 0. && !truthy(&row["accuracy"]) {
            row["accuracy"] = percent(&json!(number(&row["score"]) / most)).into();
        }
    }
}
pub fn detail(provider: &str, score: &str) -> Result<Value> {
    match provider {
        "bl" => beatleader::detail(score),
        "ss" => scoresaber::detail(score),
        _ => bail!("invalid public score"),
    }
}
/// The replay file of a score such as "bl:123".
pub fn replay(reference: &str) -> Result<Vec<u8>> {
    let (provider, score) = reference
        .split_once(':')
        .context("invalid replay reference")?;
    let score = id(&json!(score), SCORE, "").map_err(|_| anyhow!("invalid replay reference"))?;
    match provider {
        "bl" => beatleader::replay(&score),
        "ss" => scoresaber::replay(&score),
        _ => bail!("invalid replay reference"),
    }
}

/// One page of a leaderboard for a chart such as "Standard Expert+".
pub fn board(
    provider: &str,
    folder: &Path,
    label: &str,
    page: usize,
    options: &Value,
) -> Result<Value> {
    let fetch = match provider {
        "bl" => beatleader::board,
        "ss" => scoresaber::board,
        "acc" => accsaber::board,
        "hb" => hitbloq::board,
        _ => bail!("Unknown provider"),
    };
    ensure!((1..=1_000_000).contains(&page), "invalid page");
    let (mode, level) = select(label)?;
    let chart = read(folder)?;
    ensure!(
        chart.has(&mode, level),
        "selected chart difficulty was not found"
    );
    let files = chart.files()?;
    ensure!(!files.is_empty(), "chart has no readable beatmap data");
    let song = if chart.info["builtIn"] == true {
        let name = chart.root.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    } else {
        chart.hash(files)?
    };
    let song = board_id(provider, song)?;
    let mut result = fetch(&song, &mode, level, page, options)?;
    if song.starts_with("ost_") {
        fill_accuracy(&mut result, number(&options["maxScore"]));
    }
    if provider == "ss" && options["includeRealms"] == true {
        let realms = scoresaber::realms();
        if !realms.is_null() {
            result["realms"] = realms;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_the_same_everywhere() {
        for (value, want) in [
            (json!(null), ""),
            (json!(true), "Yes"),
            (json!(1234567), "1,234,567"),
            (json!(-1234), "-1,234"),
            (json!(1234.5), "1,234.5"),
            (json!(1234.567), "1,234.57"),
            (json!(12.3456), "12.346"),
            (json!(72.0), "72"),
            (json!(0.0), "0"),
            (json!(0.00012345), "0.000123"),
            (json!(0.0000012345), "1.23e-06"),
            (json!("text"), "text"),
        ] {
            assert_eq!(shown(&value), want, "{value}");
        }
        assert_eq!(short(12.5, 6), "12.5");
        assert_eq!(short(-0.5, 6), "-0.5");
        assert_eq!(short(0., 6), "0");
        assert_eq!(short(1234567., 6), "1.23457e+06");
        assert_eq!(percent(&json!(0.5)), 50.);
        assert_eq!(percent(&json!("97.5")), 97.5);
        assert_eq!(percent(&json!(140)), 100.);
        let at = utc(1_709_210_096).unwrap();
        assert_eq!((at.0.as_str(), at.1.as_str()), ("2024-02-29", "12:34:56"));
        assert_eq!(utc(-1).unwrap().0, "1969-12-31");
    }

    #[test]
    fn difficulties_and_ids_are_checked() {
        assert_eq!(select("Standard Expert+").unwrap(), ("Standard".into(), 9));
        assert_eq!(select("One Saber Hard").unwrap(), ("One Saber".into(), 5));
        assert!(select("Expert").is_err());
        assert_eq!(difficulty(&json!("Expert_Plus")), Some(9));
        assert_eq!(difficulty(&json!(7.0)), Some(7));
        assert_eq!(difficulty(&json!(2)), None);
        assert_eq!(difficulty(&json!(true)), None);
        assert_eq!(id(&json!(12), SCORE, "").unwrap(), "12");
        assert!(id(&json!("12/3"), SCORE, "").is_err());
        assert!(id(&json!("ab"), SCORE, "").is_err());
        assert_eq!(id(&json!("a-b"), 48, "_-").unwrap(), "a-b");
        let level = "BeatSaber";
        assert_eq!(board_id("ss", level.into()).unwrap(), "ost_BeatSaber");
        assert_eq!(board_id("bl", level.into()).unwrap(), level);
        assert!(board_id("hb", level.into()).is_err());
    }

    #[test]
    fn songs_hash_like_songcore() {
        let dir = Temporary::new();
        let sum = |parts: &[&str]| format!("{:x}", Sha1::digest(parts.concat()));
        let put = |name: &str, body: &str| fs::write(dir.join(name), body).unwrap();
        put("song.ogg", "audio");
        put("a.dat", "first");
        put("b.dat", "second");
        put("light.dat", "lights");
        let info = r#"{"_version":"2.0.0","_difficultyBeatmapSets":[{"_beatmapCharacteristicName":"Standard","_difficultyBeatmaps":[{"_difficulty":"Hard","_beatmapFilename":"a.dat"},{"_difficulty":"ExpertPlus","_beatmapFilename":"missing.dat"},{"_difficulty":"Expert","_beatmapFilename":"b.dat"}]}]}"#;
        put("Info.dat", &format!("\u{feff}{info}"));
        assert_eq!(song_hash(&dir).unwrap(), sum(&[info, "first", "second"]));
        assert!(read(&dir).unwrap().has("standard", 5));
        assert!(!read(&dir).unwrap().has("Standard", 1));
        let info = r#"{"version":"4.0.0","audio":{"audioDataFilename":"song.ogg"},"difficultyBeatmaps":[{"characteristic":"Standard","difficulty":"Hard","beatmapDataFilename":"b.dat","lightshowDataFilename":"light.dat"},{"characteristic":"Standard","difficulty":"Expert","beatmapDataFilename":"a.dat","lightshowDataFilename":"light.dat"}]}"#;
        put("Info.dat", info);
        assert_eq!(
            song_hash(&dir).unwrap(),
            sum(&[info, "audio", "second", "lights", "first", "lights"])
        );
        put("Info.dat", &info.replace("b.dat", "../b.dat"));
        assert!(song_hash(&dir).is_err());
    }
}
