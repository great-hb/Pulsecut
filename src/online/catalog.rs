//! Song search in SongDetailsCache, a catalog of every published map.
use super::{discover, *};
use std::{collections::HashSet, ops::Range, time::SystemTime};

const MODES: [&str; 8] = [
    "Custom",
    "Standard",
    "OneSaber",
    "NoArrows",
    "90Degree",
    "360Degree",
    "Lightshow",
    "Lawless",
];
const LEVELS: [&str; 5] = ["Easy", "Normal", "Hard", "Expert", "Expert+"];
const SOURCE: &str = "https://cdn.jsdelivr.net/gh/kinsi55/BeatSaberScrappedData/songDetails2_v3.gz";
const MISSING: &str = "Song catalog unavailable. Try again later.";
/// Songs in one page of results.
const PAGE: usize = 200;

/// The fields of one protobuf message.
struct Fields<'a>(&'a [u8]);
enum Item<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}
impl<'a> Fields<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= ((byte & 127) as u64) << shift;
            if byte < 128 {
                return Some(value);
            }
        }
        None
    }
    fn take(&mut self, size: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(head)
    }
    fn next(&mut self) -> Result<Option<(u64, Item<'a>)>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let mut read = || {
            let key = self.varint()?;
            let item = match key & 7 {
                0 => Item::Number(self.varint()?),
                1 => Item::Number(u64::from_le_bytes(self.take(8)?.try_into().ok()?)),
                2 => {
                    let size = self.varint()?.try_into().ok()?;
                    Item::Bytes(self.take(size)?)
                }
                5 => Item::Number(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as u64),
                _ => return None,
            };
            Some((key >> 3, item))
        };
        read().map(Some).context("Incompatible song catalog")
    }
}

struct Chart {
    mode: u64,
    level: u64,
    ss: f64,
    bl: f64,
    njs: f64,
    notes: u64,
    mods: u64,
}
#[derive(Default)]
struct Song<'a> {
    hash: &'a [u8],
    bpm: f32,
    up: u64,
    down: u64,
    uploaded: u64,
    id: u64,
    length: u64,
    name: &'a str,
    artist: &'a str,
    mapper: &'a str,
    uploader: &'a str,
    charts: Range<usize>,
    ranked: u64,
    states: u64,
    tags: u64,
    flags: u64,
}
impl Song<'_> {
    fn votes(&self) -> u64 {
        self.up.saturating_add(self.down)
    }
    /// The share of upvotes, closer to one half when few people voted.
    fn rating(&self) -> f64 {
        if self.votes() == 0 {
            return 0.;
        }
        let votes = self.votes() as f64;
        let ratio = self.up as f64 / votes;
        ratio - (ratio - 0.5) * 2f64.powf(-(votes + 1.).log10())
    }
}
struct Catalog<'a> {
    songs: Vec<Song<'a>>,
    charts: Vec<Chart>,
    tags: Vec<&'a str>,
}

fn string(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).context("Incompatible song catalog")
}
fn chart(bytes: &[u8]) -> Result<Chart> {
    // Fields with their usual value are left out of the file.
    let mut v = [0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut fields = Fields(bytes);
    while let Some((key, item)) = fields.next()? {
        if let (Some(slot), Item::Number(n)) = (v.get_mut(key as usize), item) {
            *slot = n;
        }
    }
    Ok(Chart {
        mode: v[1],
        level: v[2],
        ss: v[4] as f64 / 100.,
        bl: v[5] as f64 / 100.,
        njs: v[6] as i32 as f64 / 100.,
        notes: v[8],
        mods: v[10],
    })
}
impl<'a> Catalog<'a> {
    fn read(blob: &'a [u8]) -> Result<Self> {
        let (mut version, mut hashes) = (0, &[][..]);
        let mut all = Self {
            songs: Vec::new(),
            charts: Vec::new(),
            tags: Vec::new(),
        };
        let mut fields = Fields(blob);
        while let Some(field) = fields.next()? {
            match field {
                (1, Item::Number(n)) => version = n,
                (3, Item::Bytes(b)) => hashes = b,
                (4, Item::Bytes(b)) => all.song(b)?,
                (5, Item::Bytes(b)) => all.tags.push(string(b)?),
                _ => {}
            }
        }
        ensure!(
            version == 3 && !all.songs.is_empty() && hashes.len() == 20 * all.songs.len(),
            "Incompatible song catalog"
        );
        for (song, hash) in all.songs.iter_mut().zip(hashes.chunks_exact(20)) {
            song.hash = hash;
        }
        Ok(all)
    }
    fn song(&mut self, bytes: &'a [u8]) -> Result<()> {
        let mut song = Song::default();
        let first = self.charts.len();
        let mut fields = Fields(bytes);
        while let Some(field) = fields.next()? {
            match field {
                (1, Item::Number(n)) => song.bpm = f32::from_bits(n as u32),
                (2, Item::Number(n)) => song.up = n,
                (3, Item::Number(n)) => song.down = n,
                (4, Item::Number(n)) => song.uploaded = n,
                (5, Item::Number(n)) => song.id = n,
                (6, Item::Number(n)) => song.length = n,
                (7, Item::Bytes(b)) => song.name = string(b)?,
                (8, Item::Bytes(b)) => song.artist = string(b)?,
                (9, Item::Bytes(b)) => song.mapper = string(b)?,
                (10, Item::Bytes(b)) => song.uploader = string(b)?,
                (11, Item::Bytes(b)) => self.charts.push(chart(b)?),
                (12, Item::Number(n)) => song.ranked = n,
                (13, Item::Number(n)) => song.states = n,
                (14, Item::Number(n)) => song.tags = n,
                (15, Item::Number(n)) => song.flags = n,
                _ => {}
            }
        }
        song.charts = first..self.charts.len();
        self.songs.push(song);
        Ok(())
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}
/// The newer of the game's own copy and the downloaded one.
fn local(root: &Path) -> Option<(SystemTime, PathBuf)> {
    let game = root.parent().and_then(Path::parent);
    let own = game.map(|g| g.join("UserData").join("SongDetailsCache.proto"));
    let files = own
        .into_iter()
        .chain([discover::cache().join("songs.proto")]);
    files.filter_map(|p| Some((modified(&p)?, p))).max()
}
fn load(root: &Path) -> Result<Vec<u8>> {
    let found = local(root);
    let age = |t: &SystemTime| t.elapsed().map_or(0, |age| age.as_secs());
    if found.as_ref().is_none_or(|(t, _)| age(t) > 86400) {
        let download = || -> Result<Vec<u8>> {
            let packed = discover::read(SOURCE, 32_000_000)?;
            let mut blob = Vec::new();
            flate2::read::GzDecoder::new(&packed[..])
                .take(256 << 20)
                .read_to_end(&mut blob)?;
            Catalog::read(&blob)?;
            // A catalog that cannot be saved is only downloaded again.
            let _ = store(&discover::cache().join("songs.proto"), &blob);
            Ok(blob)
        };
        if let Ok(blob) = download() {
            return Ok(blob);
        }
    }
    fs::read(found.context(MISSING)?.1).context(MISSING)
}

pub type Owned = HashMap<String, String>;

fn hex(hash: &[u8]) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}
/// One Discover row with the given charts of a song.
fn entry(
    song: &Song,
    mut charts: Vec<&Chart>,
    stars: impl Fn(&str, &Chart) -> f64,
    owned: &Owned,
) -> Value {
    charts.sort_by_key(|c| (c.mode != 1, c.mode, c.level));
    let mut labels = Vec::new();
    let mut lines = Vec::new();
    for c in charts {
        let name = |list: &[&'static str], i: u64| list.get(i as usize).copied().unwrap_or("");
        let label = format!("{} {}", name(&MODES, c.mode), name(&LEVELS, c.level));
        let nps = c.notes as f64 / song.length.max(1) as f64;
        let mut line = format!("{label}   {nps:.1} NPS   {} NJS", short(c.njs, 6));
        let star = stars(&label, c);
        if star != 0. {
            line += &format!("   {star:.2}★");
        }
        lines.push(line);
        labels.push(label);
    }
    let time = format!("{}:{:02}", song.length / 60, song.length % 60);
    let liked = match song.votes() {
        0 => "–".into(),
        _ => format!("{:.0}%", song.rating() * 100.),
    };
    let hash = hex(song.hash);
    json!({
        "name": song.name,
        "sub": song.artist,
        "mapper": song.mapper,
        "path": owned.get(&hash),
        "h": hash,
        "note": format!("{} BPM    {time}    {liked}    #{:x}", song.bpm.round_ties_even(), song.id),
        "cells": [time, liked],
        "label": labels.first().map_or("", String::as_str),
        "labels": labels,
        "lines": lines,
    })
}

/// Rows for charts given by hash, label and stars, or None for each unknown
/// one. Reads the local catalog and never downloads one.
pub fn known(root: &Path, charts: &[(String, String, f64)], owned: &Owned) -> Vec<Option<Value>> {
    let find = || -> Option<Vec<Option<Value>>> {
        let blob = fs::read(local(root)?.1).ok()?;
        let all = Catalog::read(&blob).ok()?;
        let wanted: HashSet<_> = charts.iter().map(|c| c.0.as_str()).collect();
        let songs: HashMap<_, _> = all
            .songs
            .iter()
            .map(|s| (hex(s.hash), s))
            .filter(|(hash, _)| wanted.contains(hash.as_str()))
            .collect();
        let rows = charts.iter().map(|(hash, label, stars)| {
            let song = songs.get(hash)?;
            let charts = all.charts[song.charts.clone()].iter().collect();
            let star = |name: &str, _: &Chart| if name == label { *stars } else { 0. };
            let row = entry(song, charts, star, owned);
            let labels = row["labels"].as_array()?;
            labels.iter().any(|x| x == label).then_some(row)
        });
        Some(rows.collect())
    };
    let none = || charts.iter().map(|_| None).collect();
    if charts.is_empty() {
        return Vec::new();
    }
    find().unwrap_or_else(none)
}

/// Hashes of the maps the player has cleared in Beat Saber.
fn passed(root: &Path) -> HashSet<String> {
    let game = root.parent().and_then(Path::parent);
    let best = game.map(|g| g.join("UserData").join("BestAccuracies.json.dat"));
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let player =
        home.map(|h| h.join("AppData/LocalLow/Hyperbolic Magnetism/Beat Saber/PlayerData.dat"));
    let json = |path: Option<PathBuf>| -> Value {
        let data = path.and_then(|p| fs::read(p).ok()).unwrap_or_default();
        serde_json::from_slice(&data).unwrap_or_default()
    };
    let mut result = HashSet::new();
    let mut add = |x: &Value| {
        let id = x["levelId"].as_str().unwrap_or("");
        if let Some(hash) = id.strip_prefix("custom_level_") {
            result.insert(hash.to_lowercase());
        }
    };
    let best = json(best);
    best["bestRecords"]
        .as_array()
        .into_iter()
        .flatten()
        .for_each(&mut add);
    let player = json(player);
    let levels = player["localPlayers"][0]["levelsStatsData"].as_array();
    let levels = levels.into_iter().flatten();
    levels
        .filter(|x| truthy(&x["validScore"]))
        .for_each(&mut add);
    result
}

/// Seconds since 1970 at the start of a month, counted from January 2018.
fn month(count: u64) -> u64 {
    let mut days = 17532;
    for i in 0..count {
        let year = 2018 + i / 12;
        days += match i % 12 {
            1 if year % 4 == 0 => 29,
            1 => 28,
            3 | 5 | 8 | 10 => 30,
            _ => 31,
        };
    }
    days * 86400
}

pub fn search(r: &Value, root: &Path, owned: &Owned) -> Result<Value> {
    query(&load(root)?, r, root, owned)
}
fn query(blob: &[u8], r: &Value, root: &Path, owned: &Owned) -> Result<Value> {
    let all = Catalog::read(blob)?;
    let f = |i: usize| r["advanced"][i].as_u64().unwrap_or(0);
    let bit = |i: usize| 1u64 << (f(i).max(1) - 1).min(63);
    let q = text(&r["q"]).trim().to_lowercase();
    let id = q
        .strip_prefix('#')
        .and_then(|id| u64::from_str_radix(id, 16).ok());
    let passed = if f(2) > 0 {
        passed(root)
    } else {
        HashSet::new()
    };
    let tag = |name: &str| {
        let i = all.tags.iter().position(|t| *t == name);
        i.filter(|&i| i < 62).map_or(0, |i| 1u64 << i)
    };
    const STYLES: [&str; 8] = [
        "",
        "accuracy",
        "balanced",
        "challenge",
        "dance-style",
        "fitness",
        "speed",
        "tech",
    ];
    let style = STYLES.get(f(21) as usize).map_or(0, |name| tag(name));
    let genres = |state: u64| {
        let list = r["genres"].as_object().into_iter().flatten();
        list.filter(|(_, v)| v.as_u64() == Some(state))
            .fold(0, |mask, (name, _)| mask | tag(name))
    };
    let (include, exclude) = (genres(1), genres(2));
    let uploader = text(&r["uploader"]).trim().to_lowercase();
    let without = uploader.starts_with('!');
    let names: Vec<_> = uploader
        .trim_start_matches('!')
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .collect();
    let since = month(f(20));
    let beatleader = matches!(f(3), 2 | 4) || (!matches!(f(3), 1 | 3) && f(9) > 0);
    let either = f(3) == 5;
    let status = match f(3) {
        5 => 0b0011,
        6 => 0b1100,
        _ => bit(3),
    };
    // Charts ranked on only one of the two services show the stars they have.
    let stars = |song: &Song, c: &Chart| {
        let listed = |stars, bit| match either && song.states & bit == 0 {
            true => 0.,
            false => stars,
        };
        let (ss, bl) = (listed(c.ss, 1), listed(c.bl, 2));
        let (first, other) = if beatleader { (bl, ss) } else { (ss, bl) };
        if either && first == 0. {
            other
        } else {
            first
        }
    };
    let within = |i: usize, value: f64, step: f64| {
        let limit = |n: u64| round(n as f64 * step, 2);
        (f(i) == 0 || value >= limit(f(i))) && (f(i + 1) == 0 || value <= limit(f(i + 1)))
    };

    let mut found = Vec::new();
    for song in &all.songs {
        let has = |i: usize, listed: bool| f(i) == 0 || listed == (f(i) == 2);
        let hash = if f(1) + f(2) > 0 {
            hex(song.hash)
        } else {
            String::new()
        };
        let fits = has(1, owned.contains_key(&hash))
            && has(2, passed.contains(&hash))
            && (f(3) == 0 || song.states & status != 0)
            && (f(7) == 0 || song.flags & 1 != 0)
            && (f(8) == 0 || song.flags & 2 != 0)
            && within(10, song.length as f64, 15.)
            && (f(18) == 0 || song.rating() >= f(18) as f64 / 100.)
            && song.votes() >= f(19)
            && (f(20) == 0 || song.uploaded >= since)
            && (f(21) == 0 || song.tags & style != 0)
            && (include == 0 || song.tags & include != 0)
            && song.tags & exclude == 0
            && (names.is_empty()
                || names.contains(&song.uploader.to_lowercase().as_str()) != without);
        if !fits {
            continue;
        }
        let mut words = String::new();
        if let Some(id) = id {
            if song.id != id {
                continue;
            }
        } else if !q.is_empty() {
            let parts = [song.name, song.artist, song.mapper, song.uploader];
            words = parts.join(" ").to_lowercase();
            if !q.split_whitespace().all(|word| words.contains(word)) {
                continue;
            }
        }
        let charts: Vec<_> = all.charts[song.charts.clone()]
            .iter()
            .filter(|c| {
                let nps = c.notes as f64 / song.length.max(1) as f64;
                (f(4) == 0 || c.mode == f(4) - 1)
                    && (f(5) == 0 || c.level == f(5) - 1)
                    && (f(6) == 0 || c.mods & bit(6) != 0)
                    && (!matches!(f(3), 1 | 2 | 5) || stars(song, c) > 0.)
                    && within(12, c.njs, 0.5)
                    && within(14, nps, 0.5)
                    && within(16, stars(song, c), 0.2)
            })
            .collect();
        if charts.is_empty() {
            continue;
        }
        let rated = charts.iter().map(|c| stars(song, c));
        // The song with the largest number comes first.
        let order = match f(0) {
            0 => song.uploaded as f64,
            1 => -(song.uploaded as f64),
            2 => song.ranked as f64,
            3 => rated.fold(0., f64::max),
            4 => -rated.filter(|s| *s != 0.).fold(999., f64::min),
            5 => song.rating(),
            _ if song.rating() == 0. => -2.,
            _ => -song.rating(),
        };
        let phrase = !q.is_empty() && id.is_none();
        let place = (
            phrase && words.starts_with(&q),
            phrase && words.contains(&q),
        );
        found.push((place, order, song, charts));
    }
    found.sort_by(|a, b| {
        (b.0.cmp(&a.0))
            .then(b.1.total_cmp(&a.1))
            .then(b.2.id.cmp(&a.2.id))
    });
    let start = r["page"].as_u64().unwrap_or(0) as usize * PAGE;
    let more = found.len() > start + PAGE;
    let page = found.into_iter().skip(start).take(PAGE);
    let rows: Vec<_> = page
        .map(|(_, _, song, charts)| entry(song, charts, |_, c| stars(song, c), owned))
        .collect();
    Ok(json!({"rows": rows, "more": more}))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// One map with two charts. Its mode and one level have their usual value.
    pub fn blob() -> Vec<u8> {
        let mut blob = vec![8, 3, 0x1a, 20];
        blob.extend([0xab; 20]);
        blob.extend([0x22, 22, 0x28, 1, 0x30, 100, 0x3a, 1, b'A']);
        blob.extend([0x5a, 5, 0x10, 2, 0x30, 0xe8, 7]);
        blob.extend([0x5a, 6, 0x30, 0xd0, 0x0f, 0x40, 0x8c, 5]);
        blob
    }
    #[test]
    fn ranked_and_qualified_maps_can_come_from_either_service() {
        let find = |states: u8, status: u64| {
            // Give the second chart one BeatLeader star and the map a status.
            let mut blob = blob();
            let chart = blob.len() - 7;
            (blob[25], blob[chart]) = (26, 8);
            blob.extend([0x28, 100, 0x68, states]);
            let mut r =
                json!({"q": "", "page": 0, "advanced": vec![0; 22], "genres": {}, "uploader": ""});
            r["advanced"][3] = json!(status);
            query(&blob, &r, Path::new(""), &Owned::new()).unwrap()["rows"].clone()
        };
        let ranked = find(2, 5);
        assert_eq!(ranked[0]["labels"].as_array().unwrap().len(), 1);
        assert!(ranked[0]["lines"][0].as_str().unwrap().contains("1.00★"));
        assert_eq!(find(2, 1), json!([]));
        // ScoreSaber ranked this map, but the chart has only BeatLeader stars.
        assert_eq!(find(1, 5), json!([]));
        assert_eq!(find(8, 5), json!([]));
        for states in [4, 8] {
            assert_eq!(find(states, 6).as_array().unwrap().len(), 1);
        }
        assert_eq!(find(3, 6), json!([]));
        assert_eq!(find(0, 0).as_array().unwrap().len(), 1);
    }
    #[test]
    fn one_chart_must_match_all_conditions() {
        let mut r =
            json!({"q": "A", "page": 0, "advanced": vec![0; 22], "genres": {}, "uploader": ""});
        let find =
            |r: &Value| query(&blob(), r, Path::new(""), &Owned::new()).unwrap()["rows"].clone();
        r["advanced"][5] = json!(3);
        r["advanced"][12] = json!(30);
        assert_eq!(find(&r), json!([]));
        r["advanced"][5] = json!(5);
        let rows = find(&r);
        assert_eq!(rows[0]["labels"], json!(["Standard Expert+"]));
        // Nobody has voted for this map.
        assert_eq!(rows[0]["cells"], json!(["1:40", "–"]));
        assert_eq!(rows[0]["lines"][0], "Standard Expert+   6.5 NPS   20 NJS");
        r["q"] = json!("#2");
        assert_eq!(find(&r), json!([]));
    }
    #[test]
    fn months_and_broken_catalogs() {
        assert_eq!(month(0), 1514764800);
        assert_eq!(month(26), 1583020800);
        assert_eq!(month(107), 1796083200);
        let blob = blob();
        for cut in 0..blob.len() {
            assert!(Catalog::read(&blob[..cut]).is_err());
        }
    }
}
