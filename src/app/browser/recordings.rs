use super::*;

// Store just the browser position while a recording temporarily selects another chart.
struct Bookmark {
    sel: usize,
    diff: usize,
    top: f32,
    start: i32,
    query: String,
    favorites: bool,
}
#[derive(Default)]
pub(in crate::app) struct Recordings {
    pub(in crate::app) query: String,
    pub(in crate::app) source: usize,
    pub(in crate::app) selected: bool,
    pub(in crate::app) best: bool,
    pub(in crate::app) scroll: Scroll,
    previous: Option<Bookmark>,
    index: Vec<(String, Option<usize>)>,
    matches: Vec<usize>,
    filter: Option<(usize, bool, bool, String, Option<usize>, usize)>,
}
impl Recordings {
    pub(in crate::app) fn bookmark(
        &mut self,
        sel: usize,
        diff: usize,
        top: f32,
        start: i32,
        query: &str,
        favorites: bool,
    ) {
        self.previous = Some(Bookmark {
            sel,
            diff,
            top,
            start,
            query: query.to_owned(),
            favorites,
        });
    }
    pub(in crate::app) fn refresh(&mut self) {
        self.index.clear();
        self.filter = None;
        self.matches.clear();
    }
    fn update(
        &mut self,
        files: &[Value],
        songs: &[Song],
        data: &SortData,
        selection: Option<usize>,
        diff: usize,
    ) {
        const SOURCES: [&str; 4] = ["", "Pulsecut", "BeatLeader", "ScoreSaber"];
        if self.index.len() != files.len() {
            // Artwork is only a visual hint. Movie::locate verifies the chart before playback.
            let mut titles = std::collections::HashMap::new();
            let mut hashes = std::collections::HashMap::new();
            let mut folders = std::collections::HashMap::new();
            for (i, s) in songs.iter().enumerate() {
                if let Some(hash) = data.hash(i) {
                    hashes.insert(hash, i);
                }
                titles.entry(s.title.trim().to_lowercase()).or_insert(i);
                if let Some(name) = s
                    .audio
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|p| p.to_str())
                {
                    folders.insert(name, i);
                }
            }
            self.index = files
                .iter()
                .map(|v| {
                    let title = v["title"].as_str().unwrap_or("").trim().to_lowercase();
                    let id = chart_hash(v)
                        .and_then(|h| hashes.get(h.to_ascii_lowercase().as_str()))
                        .or_else(|| v["folder"].as_str().and_then(|n| folders.get(n)))
                        .or_else(|| titles.get(&title))
                        .copied();
                    let mut text = title;
                    for k in ["label", "artist", "mapper", "mods", "end", "folder"] {
                        if let Some(field) = v[k].as_str() {
                            text.push(' ');
                            text.push_str(&field.to_lowercase());
                        }
                    }
                    if let Some(i) = id {
                        text.push(' ');
                        text.push_str(&songs[i].artist.to_lowercase());
                        if let Some(d) = songs[i].diffs.iter().find(|d| v["label"] == d.label) {
                            text.push(' ');
                            text.push_str(&d.mapper.to_lowercase());
                        }
                    }
                    (text, id)
                })
                .collect();
            self.filter = None;
        }
        let key = (
            self.source,
            self.selected,
            self.best,
            self.query.clone(),
            selection,
            diff,
        );
        if self.filter.as_ref() == Some(&key) {
            return;
        }
        self.filter = Some(key);
        let q = self.query.to_lowercase();
        let chart = selection.map(|i| (&songs[i], &songs[i].diffs[diff]));
        self.matches = files
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                if self.source != 0 && v["source"] != SOURCES[self.source] {
                    return None;
                }
                if self.selected
                    && !chart.is_some_and(|(s, d)| {
                        let folder = v["folder"].as_str().filter(|f| !f.is_empty());
                        let matched = if let Some((h, local)) =
                            chart_hash(v).zip(selection.and_then(|i| data.hash(i)))
                        {
                            h.eq_ignore_ascii_case(local)
                        } else if let Some(f) = folder {
                            s.audio
                                .parent()
                                .and_then(Path::file_name)
                                .and_then(|p| p.to_str())
                                .is_some_and(|name| name.eq_ignore_ascii_case(f))
                        } else {
                            v["title"]
                                .as_str()
                                .is_some_and(|t| t.trim().eq_ignore_ascii_case(s.title.trim()))
                        };
                        matched
                            && v["label"]
                                .as_str()
                                .is_some_and(|l| l.eq_ignore_ascii_case(&d.label))
                    })
                {
                    return None;
                }
                q.split_whitespace()
                    .all(|w| self.index[i].0.contains(w))
                    .then_some(i)
            })
            .collect();
        if self.best {
            self.matches
                .sort_by_key(|&i| std::cmp::Reverse(files[i]["score"].as_u64().unwrap_or(0)));
        }
    }
}

fn chart_hash(v: &Value) -> Option<&str> {
    let h = v["hash"].as_str()?.trim_start_matches("custom_level_");
    (h.len() == 40).then_some(h)
}

pub(in crate::app) fn recording_path(dir: &Path, row: &Value) -> Option<PathBuf> {
    replay::recording_file(dir, row["recording"].as_str()?)
}
pub(in crate::app) fn has_replay(v: &Value) -> bool {
    ["localReplay", "replay"]
        .iter()
        .any(|k| v[*k].as_str().is_some_and(|s| !s.is_empty()))
}
pub(in crate::app) fn play_button(
    d: &mut Draw,
    b: &mut Button<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    a: Action,
) {
    b(d, x, y, w, h, "", true, a);
    Icon::Play.draw(d, x + w * 0.5, y + h * 0.5, (h * 0.62).min(32.), GREEN);
}

impl App {
    pub(in crate::app) fn restore_selection(&mut self) {
        if let Some(previous) = self.recordings.previous.take() {
            self.query = previous.query;
            self.favorites_only = previous.favorites;
            self.refilter();
            self.select(previous.sel);
            self.library.top = previous.top;
            self.start = previous.start;
            self.diff = previous.diff;
            self.read_chart();
            self.preview_pending = false;
        }
    }
    pub(in crate::app) fn recordings_menu(&mut self, b: &mut Button<'_>) {
        let d = &mut self.draw;
        let h = &self.hub;
        let state = &mut self.recordings;
        let busy = h.busy();
        let selected = self.filter.get(self.sel).copied();
        let files = h.files.as_deref().unwrap_or_default();
        state.update(files, &self.songs, &self.sort_data, selected, self.diff);
        let count = state.matches.len();
        brand(d);
        line(d, 284., 20., 30., 225., WHITE, "Replays");
        b(
            d,
            521.,
            15.,
            186.,
            53.,
            "Recent",
            !state.best,
            Action::ReplayOrder(false),
        );
        b(
            d,
            717.,
            15.,
            222.,
            53.,
            "High score",
            state.best,
            Action::ReplayOrder(true),
        );
        b(d, 953., 15., 216., 53., "Back", false, Action::Back);
        let query = !state.query.is_empty();
        b(
            d,
            35.,
            96.,
            if query { 390. } else { 461. },
            56.,
            if query {
                &state.query
            } else {
                "Search recordings"
            },
            query,
            Action::Input(Input::Replay),
        );
        if query {
            b(
                d,
                434.,
                96.,
                62.,
                56.,
                "×",
                false,
                Action::ClearReplaySearch,
            );
        }
        b(
            d,
            510.,
            96.,
            226.,
            56.,
            "All songs",
            !state.selected,
            Action::ReplayScope(false),
        );
        b(
            d,
            747.,
            96.,
            236.,
            56.,
            "This chart",
            state.selected,
            if selected.is_some() {
                Action::ReplayScope(true)
            } else {
                Action::None
            },
        );
        b(
            d,
            995.,
            96.,
            168.,
            56.,
            "Refresh",
            false,
            if busy { Action::None } else { Action::Refresh },
        );
        for (i, title) in ["All sources", "Pulsecut", "BeatLeader", "ScoreSaber"]
            .into_iter()
            .enumerate()
        {
            b(
                d,
                35. + i as f32 * 285.,
                164.,
                273.,
                50.,
                title,
                state.source == i,
                Action::ReplaySource(i),
            );
        }
        let lines = state.scroll.fit(count, 6, 228., 62.);
        let list = &state.scroll;
        // Rows end before the scroll bar when the list has one.
        let bar = if list.moves() { 41. } else { 0. };
        let paths = state.matches[lines.clone()]
            .iter()
            .filter_map(|&idx| self.songs.get(state.index[idx].1?)?.cover.as_deref())
            .collect::<Vec<_>>();
        self.covers.update(d, &paths);
        for i in lines {
            let Some([y, high, height]) = list.row(i, 57.) else {
                continue;
            };
            let file = state.matches[i];
            let v = &files[file];
            b(
                d,
                35.,
                high,
                1129. - bar,
                height,
                "",
                false,
                Action::Watch(file),
            );
            let song = state.index[file].1.and_then(|i| self.songs.get(i));
            let art = song.and_then(|s| self.covers.slot(s.cover.as_deref()?));
            if let Some(slot) = art {
                let part = list.window(y + 5., 47.);
                if part[0] < part[1] {
                    d.image_slice(slot, [43., y + 5., 47., 47.], part, corner(47.));
                }
            }
            list.clip(d, y, 57., |d| {
                if art.is_none() {
                    if let Some(s) = song {
                        cover(d, &self.covers, s, 43., y + 5., 47.);
                    } else {
                        Icon::Music.draw(d, 66., y + 28., 27., MUTED);
                    }
                }
                line(
                    d,
                    104.,
                    y + 1.,
                    22.,
                    461.,
                    WHITE,
                    v["title"].as_str().unwrap_or("Untitled"),
                );
                line(
                    d,
                    104.,
                    y + 29.,
                    18.,
                    224.,
                    MUTED,
                    v["label"].as_str().unwrap_or(""),
                );
                let outcome = if v["start"].as_f64().is_some_and(|t| t > 0.) {
                    "Practice"
                } else if v["failed"] == true {
                    "Fail"
                } else {
                    v["end"].as_str().unwrap_or("")
                };
                if !outcome.is_empty() {
                    mid(
                        d,
                        336.,
                        y + 28.,
                        18.,
                        120.,
                        match outcome {
                            "Clear" => GREEN,
                            "Fail" => GOLD,
                            _ => MUTED,
                        },
                        outcome,
                    );
                }
                let source = v["source"].as_str().unwrap_or("");
                let color = match source {
                    "BeatLeader" => ACCENT,
                    "ScoreSaber" => GOLD,
                    _ => GREEN,
                };
                mid(d, 572., y + 4., 20., 160., color, source);
                if let Some(time) = v["stamp"].as_u64().filter(|&n| n > 0) {
                    mid(d, 545., y + 30., 17., 193., MUTED, &short_date(time));
                }
                if v["hsv"] == true || v["profile"].is_object() {
                    pill(d, 472., y + 29., 65., 25., MUTED, "HSV");
                }
                if let Some(mods) = v["mods"].as_str() {
                    for (n, m) in mods
                        .split([',', ' '])
                        .filter(|m| !m.is_empty())
                        .take(3)
                        .enumerate()
                    {
                        pill(d, 746. + n as f32 * 51., y + 12., 47., 33., MUTED, m);
                    }
                }
                mid(
                    d,
                    904.,
                    y + 13.,
                    24.,
                    171. - bar * 0.55,
                    WHITE,
                    &scores::digits(&v["score"]),
                );
                Icon::Play.draw(d, 1120. - bar, y + 28., 31., GREEN);
            });
        }
        list.bar(d, b);
        if busy || count == 0 {
            mid(
                d,
                42.,
                369.,
                27.,
                1116.,
                MUTED,
                if busy {
                    "Loading recordings…"
                } else if state.selected {
                    "No replays for this chart"
                } else {
                    "No recordings found"
                },
            );
        }
        if !h.status.is_empty() && !busy {
            line(d, 36., 622., 18., 626., MUTED, &h.status);
        } else if let Some(i) = selected.filter(|_| state.selected) {
            let s = &self.songs[i];
            line(d, 40., 618., 22., 421., WHITE, &s.title);
            pill(d, 474., 612., 209., 41., GREEN, &s.diffs[self.diff].label);
        } else if !busy {
            line(
                d,
                40.,
                625.,
                21.,
                491.,
                MUTED,
                &format!(
                    "{count} {}",
                    if count == 1 {
                        "recording"
                    } else {
                        "recordings"
                    }
                ),
            );
        }
    }
}
fn short_date(stamp: u64) -> String {
    // Civil date of the recording file in UTC.
    let z = (stamp / 86400) as i64 + 719468;
    let era = z / 146097;
    let doe = z % 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{} {day}, {year} at {:02}:{:02}",
        MONTHS[month as usize - 1],
        stamp / 3600 % 24,
        stamp / 60 % 60
    )
}
