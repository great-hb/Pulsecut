use super::*;
use std::{
    cmp::Ordering,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

mod controls;
mod details;
mod playlists;
pub(in crate::app) use controls::BrowseAction;
#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) enum Drawer {
    Sort,
    Filters,
    Playlists,
}

#[derive(Default)]
pub(in crate::app) struct Filters {
    pub playlist: Option<usize>,
    pub native: bool,
    pub reverse_playlist: bool,
    pub choices: [usize; 7],
}

const DIFFICULTIES: [&str; 6] = ["Any", "Easy", "Normal", "Hard", "Expert", "Expert+"];
pub(super) fn rank(label: &str) -> Option<usize> {
    DIFFICULTIES[1..]
        .iter()
        .position(|&name| name == difficulty(label))
}

// Step up only when even the easiest available chart is harder.
pub(super) fn closest<'a>(
    choices: impl Iterator<Item = (usize, &'a str)>,
    wanted: usize,
) -> Option<usize> {
    choices
        .min_by_key(|(_, label)| match rank(label) {
            Some(r) if r <= wanted => (0, wanted - r),
            Some(r) => (1, r),
            None => (2, 0),
        })
        .map(|(i, _)| i)
}
pub(super) fn mode_charts(song: &Song, current: usize) -> Vec<(usize, &crate::map::Diff)> {
    let name = mode(&song.diffs[current].label);
    let mut charts: Vec<_> = song
        .diffs
        .iter()
        .enumerate()
        .filter(|(_, d)| mode(&d.label) == name)
        .collect();
    charts.sort_by_key(|(_, d)| rank(&d.label).unwrap_or(usize::MAX));
    charts
}
const MODES: [&str; 8] = [
    "Any",
    "Standard",
    "OneSaber",
    "Lawless",
    "NoArrows",
    "90Degree",
    "360Degree",
    "Other",
];
impl Filters {
    pub fn active(&self) -> bool {
        self.choices != [0; 7]
    }
    fn matches_diff(&self, d: &crate::map::Diff) -> bool {
        let [diff, kind, ..] = self.choices;
        (self.choices[6] == 0 || d.tags & (1 << (self.choices[6] - 1)) != 0)
            && (diff == 0 || difficulty(&d.label) == DIFFICULTIES[diff])
            && (kind == 0
                || (if kind == 7 {
                    !MODES[1..7].contains(&mode(&d.label))
                } else {
                    mode(&d.label) == MODES[kind]
                }))
    }
}

pub(in crate::app) const SORTS: [&str; 19] = [
    "Song name",
    "Download date",
    "SS stars",
    "Song length",
    "BPM",
    "BeatSaver date",
    "Default",
    "Artist",
    "Mapper",
    "BL stars",
    "Play count",
    "NJS",
    "Most notes",
    "BeatSaver votes",
    "Chart count",
    "Last played",
    "Accuracy",
    "Mistakes",
    "Note density",
];

/// Finds a sort by its saved name. BetterSongList and older settings
/// capitalize every word.
pub(in crate::app) fn sort_named(saved: &Value) -> Option<usize> {
    let saved = saved.as_str()?;
    SORTS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(saved))
}
#[test]
fn saved_sort_names_ignore_capitals() {
    for (saved, sort) in [("Download Date", 1), ("Download date", 1), ("BPM", 4)] {
        assert_eq!(sort_named(&Value::from(saved)), Some(sort));
    }
    assert_eq!(sort_named(&Value::from("Unknown")), None);
    assert_eq!(sort_named(&Value::Null), None);
}

#[derive(Default)]
pub(in crate::app) struct SortData {
    keys: Vec<Key>,
    accuracy_rows: Vec<Option<(usize, u32)>>,
    lists: Vec<playlists::Playlist>,
    pub initial: Option<(usize, bool)>,
}
#[derive(Default)]
struct Key {
    duration: Option<f32>,
    download: Option<u64>,
    details: details::Details,
    artist: String,
    title: String,
    mapper: String,
    plays: u32,
    last: Option<usize>,
    stats: Performance,
    by_chart: HashMap<String, u32>,
    speed: f32,
    hash: Option<String>,
}

#[derive(Default, Clone, Copy)]
struct Performance {
    acc: Option<u32>,
    mistakes: Option<u32>,
    non_fc: bool,
}
impl Performance {
    fn add(&mut self, acc: Option<f64>, mistakes: Option<u64>, fc: Option<bool>) {
        self.acc = self.acc.max(acc.map(|x| (100. * x).round() as u32));
        self.non_fc |= fc == Some(false);
        if let Some(n) = mistakes.or_else(|| (fc == Some(true)).then_some(0)) {
            self.mistakes = Some(self.mistakes.unwrap_or(u32::MAX).min(n as u32));
        }
    }
}
impl SortData {
    // Build sort keys and read installed playlists once on the indexing thread.
    pub(in crate::app) fn load(songs: &[Song]) -> Self {
        let user_data = user_data_dir(songs);
        let read = |name: &str| {
            user_data
                .as_ref()
                .and_then(|p| fs::read(p.join(name)).ok())
                .unwrap_or_default()
        };
        let config: Value =
            serde_json::from_slice(&read("BetterSongList.json")).unwrap_or_default();
        let initial = sort_named(&config["LastSort"]).map(|i| (i, config["SortAsc"] == false));
        let (durations, ids) = parse_duration_cache(&read("SongCore/SongDurationCache.dat"));
        let extra = details::read(&read("SongDetailsCache.proto"), &ids).unwrap_or_default();
        let mut hashes: HashMap<_, _> = ids
            .into_iter()
            .filter_map(|(id, folder)| {
                let hash = id.strip_prefix("custom_level_")?;
                (hash.len() == 40).then(|| (folder, hash.to_owned()))
            })
            .collect();
        let mut history = HashMap::<String, u32>::new();
        let mut stats = HashMap::<String, Performance>::new();
        let mut charts = HashMap::<String, HashMap<String, u32>>::new();
        let mut remember = |hash: &str, label: String, percent: f64| {
            let value = (percent * 100.).round() as u32;
            let entry = charts
                .entry(hash.to_ascii_lowercase())
                .or_default()
                .entry(label)
                .or_default();
            *entry = (*entry).max(value);
        };
        let best = read("BestAccuracies.json.dat");
        let best: Value =
            serde_json::from_slice(best.strip_prefix(&[239, 187, 191]).unwrap_or(&best))
                .unwrap_or_default();
        for r in best["bestRecords"].as_array().into_iter().flatten() {
            if let (Some(h), Some(mode), Some(diff), Some(a)) = (
                r["levelId"]
                    .as_str()
                    .and_then(|x| x.strip_prefix("custom_level_")),
                r["type"].as_str(),
                r["difficulty"].as_str(),
                r["accuracy"].as_f64(),
            ) {
                remember(
                    h,
                    format!("{} {}", mode, diff.replace("Plus", "+")),
                    if a <= 1. { a * 100. } else { a },
                );
            }
        }
        let dates: Value =
            serde_json::from_slice(&read("LastPlayedDates.json.dat")).unwrap_or_default();
        let mut recency = HashMap::new();
        for (i, r) in dates["latestRecords"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .enumerate()
        {
            if let Some(h) = r["levelId"]
                .as_str()
                .and_then(|s| s.strip_prefix("custom_level_"))
            {
                recency.insert(h.to_lowercase(), i);
            }
        }
        let pb = read("SessionRecap/pb_store.json");
        let pb: Value = serde_json::from_slice(pb.strip_prefix(&[239, 187, 191]).unwrap_or(&pb))
            .unwrap_or_default();
        for (k, r) in pb["entries"].as_object().into_iter().flatten() {
            if let Some(h) = k
                .split('|')
                .next()
                .and_then(|s| s.strip_prefix("custom_level_"))
            {
                if let (Some((diff, mode)), Some(a)) = (
                    k.split_once('|').and_then(|(_, s)| s.split_once('|')),
                    r["accuracy"].as_f64(),
                ) {
                    remember(
                        h,
                        format!("{} {}", mode, diff.replace("Plus", "+")),
                        100. * a,
                    );
                }
                stats.entry(h.to_lowercase()).or_default().add(
                    r["accuracy"].as_f64().map(|a| 100. * a),
                    None,
                    r["fullCombo"].as_bool(),
                );
            }
        }
        // Beat Saber 1.40.8 saves FC flags but no mistake counts in PlayerData.
        if let Some(dir) = &user_data {
            for entry in fs::read_dir(dir.join("BeatLeader/Replays"))
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = entry.path();
                if path
                    .extension()
                    .is_none_or(|ext| !ext.eq_ignore_ascii_case("bsor"))
                {
                    continue;
                }
                let Ok((header, m)) = crate::bsor::summary(&path) else {
                    continue;
                };
                if header.fail_time > 0. || m.start > 0. || header.score <= 0 {
                    continue;
                }
                let Ok(r) = crate::bsor::read(&path) else {
                    continue;
                };
                let mut count = 0;
                let mut mistakes = r.walls.len() as u64;
                let mut bombs = 0;
                let mut max = 0;
                for note in &r.notes {
                    if note.event == 3 {
                        bombs += 1;
                        continue;
                    }
                    if note.event != 0 {
                        mistakes += 1
                    }
                    count += 1;
                    max += match note.kind {
                        4 => 85u64,
                        5 => 20,
                        _ => 115,
                    } * match count {
                        1 => 1,
                        2..=5 => 2,
                        6..=13 => 4,
                        _ => 8,
                    };
                }
                if max == 0 {
                    continue;
                }
                let acc = (r.modifiers.trim().is_empty() && r.score as u64 <= max)
                    .then_some(100. * r.score as f64 / max as f64);
                if let Some(a) = acc {
                    remember(&m.hash, m.label, a);
                }
                stats.entry(m.hash.to_ascii_lowercase()).or_default().add(
                    acc,
                    Some(mistakes),
                    Some(mistakes + bombs == 0),
                );
            }
        }
        let player = crate::library::player_data();
        for record in player["localPlayers"][0]["levelsStatsData"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(hash) = record["levelId"]
                .as_str()
                .and_then(|id| id.strip_prefix("custom_level_"))
            {
                if record["validScore"] == true {
                    stats.entry(hash.to_lowercase()).or_default().add(
                        None,
                        record["missedCount"].as_u64().map(|n| {
                            n + record["badCutsCount"].as_u64().unwrap_or(0)
                                + record["obstaclesHitCount"].as_u64().unwrap_or(0)
                        }),
                        record["fullCombo"].as_bool(),
                    );
                }
                let count = history.entry(hash.to_ascii_lowercase()).or_default();
                *count = count.saturating_add(record["playCount"].as_u64().unwrap_or(0) as u32);
            }
        }
        let mut keys: Vec<_> = songs
            .iter()
            .map(|song| {
                let folder = folder_key(&song.audio).unwrap_or_default();
                // Importing the built-in songs should not make them the newest.
                let download = song
                    .audio
                    .parent()
                    .filter(|_| !song.built_in)
                    .and_then(|p| fs::metadata(p).ok())
                    .and_then(|m| m.created().or_else(|_| m.modified()).ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|t| t.as_secs());
                Key {
                    artist: song.artist.to_lowercase(),
                    title: song.title.trim().to_lowercase(),
                    mapper: song.all_mappers.to_lowercase(),
                    speed: song.diffs.iter().map(|d| d.speed).fold(0f32, f32::max),
                    plays: hashes
                        .get(&folder)
                        .and_then(|h| history.get(h))
                        .copied()
                        .unwrap_or_default(),
                    stats: hashes
                        .get(&folder)
                        .and_then(|h| stats.get(h))
                        .copied()
                        .unwrap_or_default(),
                    last: hashes.get(&folder).and_then(|h| recency.get(h)).copied(),
                    by_chart: hashes
                        .get(&folder)
                        .and_then(|h| charts.get(h))
                        .cloned()
                        .unwrap_or_default(),
                    hash: hashes.remove(&folder),
                    duration: durations.get(&folder).copied().or(song.length),
                    download,
                    details: extra.get(&folder).copied().unwrap_or_default(),
                }
            })
            .collect();
        let lists = playlists::load(
            songs,
            &mut keys,
            user_data.as_deref().and_then(Path::parent),
            &playlist_base(),
        );
        Self {
            keys,
            accuracy_rows: Vec::new(),
            initial,
            lists,
        }
    }
    pub fn local_history(&mut self, songs: &[Song], board: &Board) {
        let files: HashMap<_, _> = songs
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                s.diffs
                    .iter()
                    .map(move |d| (d.file.as_path(), (i, d.label.as_str())))
            })
            .collect();
        for (n, row) in board.rows.iter().enumerate() {
            let Some(file) = row["file"].as_str().map(Path::new) else {
                continue;
            };
            if let Some(&(i, label)) = files.get(file) {
                self.played(i, label, n, row);
            }
        }
    }
    pub fn accuracy_row(&self, row: usize) -> Option<(usize, u32)> {
        self.accuracy_rows.get(row).copied().flatten()
    }
    pub fn played(&mut self, i: usize, label: &str, n: usize, row: &Value) {
        let k = &mut self.keys[i];
        if let Some(a) = row["accuracy"].as_f64() {
            let x = k.by_chart.entry(label.to_owned()).or_default();
            *x = (*x).max((a * 100.).round() as u32);
        }
        k.plays = k.plays.saturating_add(1);
        k.last = Some(usize::MAX / 2 + n);
        k.stats.add(
            row["accuracy"].as_f64(),
            row["mistakes"].as_u64(),
            row["fc"].as_bool(),
        );
    }
    pub fn accepts(&self, id: usize, song: &Song, f: &Filters) -> bool {
        if f.playlist
            .is_some_and(|p| !self.lists[p].positions.contains_key(&id))
        {
            return false;
        }
        let k = &self.keys[id];
        let [_, _, rank, history, length, speed, _] = f.choices;
        let ss = k.details.stars.is_some();
        let bl = k.details.bl_stars.is_some();
        let valid = match rank {
            1 => ss,
            2 => bl,
            3 => ss || bl,
            4 | 5 => k.details.qualified[rank - 4],
            6 => k.details.uploaded != 0 && !ss && !bl,
            7 => k.details.curated,
            _ => true,
        };
        valid
            && (match history {
                3 => k.stats.non_fc,
                0 => true,
                _ => (history == 1) == (k.plays > 0),
            })
            && (length == 0
                || k.duration.is_some_and(|v| match length {
                    1 => v < 120.,
                    2 => (120. ..240.).contains(&v),
                    _ => v >= 240.,
                }))
            && match speed {
                1 => song.bpm < 120.,
                2 => (120. ..180.).contains(&song.bpm),
                3 => song.bpm >= 180.,
                _ => true,
            }
            && song.diffs.iter().any(|d| f.matches_diff(d))
    }
    pub(super) fn suggestions(&self, id: usize, f: &Filters) -> &[usize] {
        f.playlist
            .and_then(|list| self.lists[list].positions.get(&id))
            .map_or(&[], |(_, suggested)| suggested.as_slice())
    }
    pub fn preferred(song: &Song, f: &Filters, last: &(String, usize)) -> usize {
        let choices = song
            .diffs
            .iter()
            .enumerate()
            .filter(|(_, d)| f.matches_diff(d))
            .map(|(i, d)| (i, d.label.as_str()));
        let Some(preferred) = choices
            .clone()
            .map(|(_, label)| mode(label))
            .min_by_key(|&name| {
                if name == last.0 {
                    0
                } else {
                    [
                        "Standard",
                        "OneSaber",
                        "NoArrows",
                        "90Degree",
                        "360Degree",
                        "Lawless",
                        "Lightshow",
                    ]
                    .iter()
                    .position(|&m| m == name)
                    .unwrap_or(7)
                        + 1
                }
            })
        else {
            return 0;
        };
        closest(
            choices.filter(|(_, label)| mode(label) == preferred),
            last.1,
        )
        .unwrap_or(0)
    }
    pub fn list_name(&self, f: &Filters) -> &str {
        f.playlist
            .map_or("All songs", |i| self.lists[i].title.as_str())
    }
    pub(super) fn artwork(&self, first: usize) -> impl Iterator<Item = &Path> {
        self.lists
            .iter()
            .skip(first)
            .take(library::STRIP.max(library::COLS * (library::GRID_ROWS + 1)))
            .filter_map(|p| p.artwork.as_deref())
    }
    pub(super) fn row_value(&self, id: usize, song: &Song, order: usize, desc: bool) -> String {
        let key = &self.keys[id];
        match order {
            2 | 9 => {
                let stars = if order == 2 {
                    key.details.stars
                } else {
                    key.details.bl_stars
                };
                stars.map_or_else(String::new, |s| {
                    format!("{:.2} ★", s[desc as usize] as f32 / 100.)
                })
            }
            4 => format!("{:.0} bpm", song.bpm),
            10 => format!("{}×", key.plays),
            11 => format!("{:.1} njs", key.speed),
            12 => key.notes().map_or_else(String::new, |n| n.to_string()),
            13 => key
                .upload()
                .map_or_else(String::new, |_| key.details.votes.to_string()),
            16 => key
                .stats
                .acc
                .map_or_else(String::new, |a| format!("{:.2}%", a as f32 / 100.)),
            17 => key
                .stats
                .mistakes
                .map_or_else(String::new, |a| format!("{a} err")),
            18 => key
                .density()
                .map_or_else(String::new, |a| format!("{:.2} nps", a as f32 / 100.)),
            14 => format!("{} diffs", song.diffs.len()),
            _ => key.duration.map_or_else(String::new, clock),
        }
    }
    pub fn list_count(&self) -> usize {
        self.lists.len()
    }

    pub(in crate::app) fn hash(&self, i: usize) -> Option<&str> {
        self.keys.get(i)?.hash.as_deref()
    }
    fn compare(
        &self,
        songs: &[Song],
        a: usize,
        b: usize,
        sort: usize,
        descending: bool,
    ) -> Ordering {
        let (x, y) = (&self.keys[a], &self.keys[b]);
        let dir = |ord: Ordering| if descending { ord.reverse() } else { ord };
        match sort {
            0 => dir(x.title.cmp(&y.title)),
            1 => known_first(x.download, y.download, descending),
            2 => known_first(x.stars(descending), y.stars(descending), descending),
            3 => known_first(
                x.duration.map(f32::to_bits),
                y.duration.map(f32::to_bits),
                descending,
            ),
            4 => dir(songs[a].bpm.total_cmp(&songs[b].bpm)),
            5 => known_first(x.upload(), y.upload(), descending),
            7 => dir(x.artist.cmp(&y.artist)),
            8 => dir(x.mapper.cmp(&y.mapper)),
            9 => known_first(
                x.details.bl_stars.map(|s| s[descending as usize]),
                y.details.bl_stars.map(|s| s[descending as usize]),
                descending,
            ),
            10 => dir(x.plays.cmp(&y.plays)),
            11 => dir(x.speed.total_cmp(&y.speed)),
            12 => known_first(x.notes(), y.notes(), descending),
            13 => known_first(
                x.upload().map(|_| x.details.votes),
                y.upload().map(|_| y.details.votes),
                descending,
            ),
            14 => dir(songs[a].diffs.len().cmp(&songs[b].diffs.len())),
            16 => known_first(x.stats.acc, y.stats.acc, descending),
            17 => known_first(x.stats.mistakes, y.stats.mistakes, descending),
            18 => known_first(x.density(), y.density(), descending),
            15 => known_first(x.last, y.last, descending),
            _ => dir(a.cmp(&b)),
        }
        .then_with(|| a.cmp(&b))
    }
    pub(super) fn marker(&self, id: usize, song: &Song, sort: usize, pos: usize) -> String {
        let k = &self.keys[id];
        let first = |text: &str| match text.chars().next() {
            Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase().to_string(),
            Some(c) if c > 'z' => "…".to_owned(),
            _ => "#".to_owned(),
        };
        match sort {
            0 => first(&k.title),
            7 => first(&k.artist),
            8 => first(&k.mapper),
            4 => format!("{:.0}", song.bpm),
            11 => format!("{:.0}", k.speed),
            3 => k
                .duration
                .map_or("–".into(), |s| format!("{}m", s as u32 / 60)),
            10 => k.plays.to_string(),
            16..=18 => self
                .row_value(id, song, sort, false)
                .split_whitespace()
                .next()
                .unwrap_or("–")
                .into(),
            14 => song.diffs.len().to_string(),
            _ => {
                if pos >= 1000 {
                    format!("{:.1}k", pos as f32 / 1000.)
                } else {
                    (pos + 1).to_string()
                }
            }
        }
    }
}
fn playlist_base() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned))
        .unwrap_or_default()
}
impl Key {
    fn density(&self) -> Option<u32> {
        Some((100. * self.notes()? as f32 / self.duration?).round() as u32)
    }
    fn notes(&self) -> Option<u32> {
        (self.details.notes > 0).then_some(self.details.notes)
    }
    fn stars(&self, desc: bool) -> Option<u32> {
        self.details.stars.map(|s| s[desc as usize])
    }
    fn upload(&self) -> Option<u32> {
        (self.details.uploaded > 0).then_some(self.details.uploaded)
    }
}
fn known_first<T: Ord>(x: Option<T>, y: Option<T>, desc: bool) -> Ordering {
    match (x, y) {
        (Some(a), Some(b)) => {
            if desc {
                b.cmp(&a)
            } else {
                a.cmp(&b)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}
impl App {
    pub(in crate::app) fn sort_songs(&mut self) {
        self.preview_cache.invalidate();
        let data = &mut self.sort_data;
        let f = &self.library.filters;
        let (sort, desc) = (self.sort, self.descending);
        if !data.accuracy_rows.is_empty() {
            let mut seen = std::collections::HashSet::new();
            self.filter.retain(|id| seen.insert(*id));
            data.accuracy_rows.clear();
        }
        if sort == 16 && !f.native {
            let mut rows = Vec::new();
            for &id in &self.filter {
                let before = rows.len();
                for (j, d) in self.songs[id].diffs.iter().enumerate() {
                    if f.matches_diff(d) {
                        if let Some(&a) = data.keys[id].by_chart.get(&d.label) {
                            rows.push((id, Some((j, a))))
                        }
                    }
                }
                if rows.len() == before {
                    rows.push((id, None))
                }
            }
            rows.sort_unstable_by(|a, b| {
                known_first(a.1.map(|r| r.1), b.1.map(|r| r.1), desc).then_with(|| a.cmp(b))
            });
            (self.filter, data.accuracy_rows) = rows.into_iter().unzip();
        } else if let Some(index) = f.playlist.filter(|_| f.native) {
            let list = &data.lists[index];
            self.filter
                .sort_by_key(|i| list.positions.get(i).map_or(usize::MAX, |v| v.0));
            if f.reverse_playlist {
                self.filter.reverse();
            }
        } else {
            self.filter
                .sort_unstable_by(|&a, &b| data.compare(&self.songs, a, b, sort, desc));
        }
    }
}

fn folder_key(audio: &Path) -> Option<String> {
    audio
        .parent()?
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
}

fn user_data_dir(songs: &[Song]) -> Option<PathBuf> {
    songs.iter().find_map(|song| {
        song.audio
            .ancestors()
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("CustomLevels"))
            })?
            .parent()?
            .parent()
            .map(|root| root.join("UserData"))
    })
}

fn parse_duration_cache(bytes: &[u8]) -> (HashMap<String, f32>, HashMap<String, String>) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return (HashMap::new(), HashMap::new());
    };
    let mut durations = HashMap::new();
    let mut ids = HashMap::new();
    if let Some(entries) = value.as_object() {
        for (path, entry) in entries {
            let Some(folder) = path
                .rsplit(|ch| ch == '\\' || ch == '/')
                .next()
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let folder = folder.to_lowercase();
            if let Some(duration) = entry["duration"]
                .as_f64()
                .map(|value| value as f32)
                .filter(|value| value.is_finite() && *value > 0.)
            {
                durations.insert(folder.clone(), duration);
            }
            if let Some(id) = entry["id"].as_str() {
                ids.insert(id.to_ascii_lowercase(), folder);
            }
        }
    }
    (durations, ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficulty_falls_back_downward_even_when_harder_chart_is_closer() {
        let labels = ["Standard Expert+", "Standard Easy", "Standard Normal"];
        let pick = |r| closest(labels.iter().copied().enumerate(), r).unwrap();
        assert_eq!(labels[pick(4)], "Standard Expert+");
        assert_eq!(labels[pick(3)], "Standard Normal");
        assert_eq!(labels[pick(1)], "Standard Normal");
        assert_eq!(
            closest(["Expert+", "Hard"].into_iter().enumerate(), 0),
            Some(1)
        );
    }

    #[test]
    fn duration_cache_maps_folder_and_level_id() {
        let bytes = br#"{".\\Beat Saber_Data\\CustomLevels\\abc (Song)":{"id":"custom_level_0123","duration":123.5}}"#;
        let (durations, ids) = parse_duration_cache(bytes);
        assert_eq!(durations.get("abc (song)"), Some(&123.5));
        assert_eq!(
            ids.get("custom_level_0123").map(String::as_str),
            Some("abc (song)")
        );
    }

    #[test]
    fn unknown_values_follow_ranked_songs_in_both_directions() {
        for desc in [false, true] {
            assert_eq!(known_first(Some(100), None, desc), Ordering::Less);
            assert_eq!(known_first(None, Some(100), desc), Ordering::Greater);
        }
    }
}
