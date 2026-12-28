//! Chart leaderboards in the library. Selecting a score opens its details.
use super::*;
const X: f32 = 1350.;
const W: f32 = 950.;
/// The scroll bar with the space around it.
const BAR: f32 = 44.;

/// Points at the replay of a score when there is one.
fn replay(v: &Value, i: usize, local: bool, recordings: &Path) -> Option<Action> {
    if local {
        recording_path(recordings, v).map(|_| Action::WatchLocal(i))
    } else {
        hub::has_replay(v).then_some(Action::Watch(i))
    }
}
/// The place of a score and its color. The first three stand out.
fn place(v: &Value, i: usize) -> (String, C) {
    let rank = v["rank"].as_u64().unwrap_or(i as u64 + 1);
    let color = match rank {
        1 => GOLD,
        2 => [0.79, 0.84, 0.91, 1.],
        3 => [0.86, 0.60, 0.40, 1.],
        _ => MUTED,
    };
    (format!("#{rank}"), color)
}
fn name(v: &Value, local: bool) -> String {
    if local {
        format!("{} combo", v["combo"])
    } else {
        v["name"].as_str().unwrap_or("Player").to_owned()
    }
}
fn accuracy(v: &Value) -> String {
    v["accuracy"]
        .as_f64()
        .map_or("–".into(), |a| format!("{a:.2}%"))
}
/// The ground of a score. Online scores open their details.
fn ground(d: &mut Draw, b: &mut Button<'_>, [x, y, w, h]: [f32; 4], online: Option<usize>) {
    if let Some(i) = online {
        b(d, x, y, w, h, "", false, Action::Score(ScoreAction::Row(i)));
    } else {
        round(d, x, y, w, h, corner(h), 0.004, SLAB);
    }
}
/// Empty rows keep the shape of the list while its scores load.
fn placeholders(d: &mut Draw, list: &Scroll, x: f32, w: f32, h: f32) {
    for i in 0..list.shown {
        if let Some([y, ..]) = list.row(i, h) {
            round(d, x, y, w, h, corner(h), 0.004, SLAB);
            if i == 0 {
                mid(d, x, y + h * 0.5 - 11.9, 22., w, MUTED, "Loading scores…");
            }
        }
    }
}
/// The last line of a list whose service has more scores.
fn further(d: &mut Draw, list: &Scroll, [x, w]: [f32; 2], [y, h]: [f32; 2], hub: &Hub) {
    let text = if hub.stalled() {
        "More scores didn't load, trying again"
    } else {
        "Loading more scores…"
    };
    list.clip(d, y, h, |d| {
        let size = if d.measure(text, 20.) <= w { 20. } else { 15. };
        mid(d, x, y + h * 0.5 - size * 0.54, size, w, MUTED, text);
    });
}
/// Stands in place of the scores.
fn notice(d: &mut Draw, x: f32, w: f32, local: bool, hub: &Hub) {
    let text = if local {
        "No scores yet"
    } else if hub.status.is_empty() {
        "No scores available"
    } else {
        &hub.status
    };
    if d.measure(text, 24.) <= w - 20. {
        mid(d, x, 330., 24., w, MUTED, text);
    } else {
        label_lines(d, x + 14., 280., 21., w - 28., MUTED, text, 7);
    }
}

impl App {
    pub(in crate::app) fn switch_board(&mut self, tab: usize) {
        let old = self.prefs.board;
        if old == tab {
            return;
        }
        self.prefs.board = tab;
        self.save_prefs();
        if self.library.pending.is_some() {
            return;
        }
        if old == 0 || tab == 0 || self.hub.tab != old {
            self.library.changed();
            return;
        }
        // Keep each provider's scores while switching on the same song.
        let files = self.hub.files.take();
        let cache = &mut self.library.standby;
        cache[old - 1] = std::mem::take(&mut self.hub);
        self.hub = std::mem::take(&mut cache[tab - 1]);
        self.hub.files = files;
        if self.hub.tab == tab {
            self.boards.prepare(tab);
        } else {
            self.request_side_board(tab);
        }
        self.hub.poll();
        self.boards.poll(&self.hub);
    }
    /// What a service needs to list the scores of the chosen chart.
    fn board_request(&self, tab: usize) -> Option<(PathBuf, String, Value)> {
        let song = &self.songs[*self.filter.get(self.sel)?];
        let diff = &song.diffs[self.diff];
        let mut options = self.boards.options(tab);
        if tab == hub::HB {
            options["maxScore"] = serde_json::json!(self.chart.as_ref().map(|c| c.max_score));
        }
        let folder = diff.file.parent().unwrap_or(Path::new(".")).to_owned();
        Some((folder, diff.label.clone(), options))
    }
    pub(in crate::app) fn request_side_board(&mut self, tab: usize) {
        let Some((folder, label, options)) = self.board_request(tab) else {
            return;
        };
        self.library.ranking[tab].reset();
        let board = if tab == self.prefs.board {
            self.boards.prepare(tab);
            &mut self.hub
        } else {
            &mut self.library.standby[tab - 1]
        };
        self.library
            .workers
            .request(board, tab, folder, label, options);
    }
    /// Load more scores before the list reaches its end.
    fn extend_board(&mut self) {
        let list = &self.library.ranking[self.prefs.board];
        let near = self.hub.rows.len() as f32 - list.top - (list.shown as f32) < 10.;
        let used = self.library.over_ranking || list.drag.is_some();
        if near && used && self.hub.wants_more() {
            if let Some((folder, label, options)) = self.board_request(self.prefs.board) {
                self.hub.extend(folder, label, options);
            }
        }
    }
    pub(in crate::app) fn update_side_board(&mut self) {
        let tab = self.prefs.board;
        if self.filter.get(self.sel).is_none() {
            return;
        }
        if let Some(changed) = self.library.pending {
            if tab == 0 || !self.interactive {
                self.hub.reset();
                self.library.keep_board();
                return;
            }
            if changed.elapsed() < Duration::from_millis(100) {
                return;
            }
            // Each provider has its own worker and keeps only the latest selection.
            self.request_side_board(tab);
            for other in 1..=hub::HB {
                if other != tab {
                    self.request_side_board(other);
                }
            }
            self.library.keep_board();
        }
        if tab > 0 && self.hub.tab == tab {
            for board in &mut self.library.standby {
                board.poll();
            }
            self.hub.poll();
            self.boards.poll(&self.hub);
            self.extend_board();
        }
    }
    fn scores_loading(&self) -> bool {
        self.prefs.board > 0
            && (self.library.pending.is_some() || self.hub.busy() && self.hub.rows.is_empty())
    }
    /// The leaderboard card beside the library on the desktop.
    pub(super) fn compact_board(&mut self, b: &mut Button<'_>) {
        const ROWS: usize = 5;
        const REPLAY: f32 = 56.;
        let x = 1323.;
        let w = 286.;
        let tab = self.prefs.board;
        let local = tab == 0;
        let loading = self.scores_loading();
        let ready = local || !loading && self.hub.tab == tab;
        let d = &mut self.draw;
        for (dx, delta, icon) in [(0., hub::HB, Icon::Left), (235., 1, Icon::Right)] {
            let to = Action::Board((tab + delta) % hub::BOARD_NAMES.len());
            b(d, x + dx, 19., 51., 60., "", false, to);
            icon.draw(d, x + dx + 25.5, 49., 26., WHITE);
        }
        mid(d, x + 54., 35.5, 25., 178., GOLD, hub::BOARD_NAMES[tab]);
        if self.filter.is_empty() {
            mid(d, x, 330., 24., w, MUTED, "Choose a song");
            return;
        }
        let only = |shown: bool, action| if shown { action } else { Action::None };
        if local {
            let all = Action::ChartReplays;
            b(d, x, 623., w, 60., "Chart replays", false, all);
        } else {
            let half = (w - 7.) / 2.;
            let map = ready && self.hub.board["info"].is_array();
            let map = only(map, Action::Score(ScoreAction::Map));
            b(d, x, 88., half, 46., "Map", false, map);
            let again = only(ready, Action::RefreshBoard);
            b(d, x + half + 7., 88., half, 46., "Refresh", false, again);
            let choice = ready && scores::scopes(tab).len() > 1;
            let filters = only(choice, Action::Score(ScoreAction::Filters));
            b(d, x, 623., w, 60., self.boards.scope(tab), false, filters);
        }
        let data = if local { &self.rows } else { &self.hub.rows };
        let count = match data.len() {
            n if ready && n > 0 => n + usize::from(!local && self.hub.more),
            _ => 0,
        };
        let top = if local { 95. } else { 144. };
        let step = (619. - top) / ROWS as f32;
        let height = step - 7.;
        let list = &mut self.library.ranking[tab];
        let visible = list.fit(count, ROWS, top, step);
        let w = if list.moves() || loading { w - 14. } else { w };
        if loading {
            placeholders(d, list, x, w, height);
        } else if count == 0 {
            notice(d, x, w, local, &self.hub);
        }
        for i in visible {
            let Some([y, high, part]) = list.row(i, height) else {
                continue;
            };
            let Some(v) = data.get(i) else {
                further(d, list, [x, w], [y, height], &self.hub);
                continue;
            };
            let watch = replay(v, i, local, &self.recording_dir);
            // The columns stay put on rows without a replay button.
            let inner = if local || self.hub.columns.replay {
                w - REPLAY - 6.
            } else {
                w
            };
            let width = if watch.is_some() { inner } else { w };
            ground(d, b, [x, high, width, part], (!local).then_some(i));
            if let Some(action) = watch {
                b(d, x + w - REPLAY, high, REPLAY, part, "", true, action);
            }
            let (rank, color) = place(v, i);
            let mut left = x + 12. + d.measure(&rank, 21.) + 10.;
            let picture = [left, y + 7., 31.];
            let pictured = local || {
                let seen = list.window(picture[1], picture[2]);
                left += 39.;
                self.boards.avatar(d, v, picture, seen)
            };
            list.clip(d, y, height, |d| {
                if watch.is_some() {
                    let at = [x + w - REPLAY * 0.5, y + height * 0.5];
                    Icon::Play.draw(d, at[0], at[1], 32., GREEN);
                }
                if !pictured {
                    scores::no_avatar(d, picture);
                }
                line(d, x + 12., y + 11., 21., 110., color, &rank);
                let room = x + inner - 10. - left;
                line(d, left, y + 10., 23., room, WHITE, &name(v, local));
                if local {
                    let mode = v["mode"].as_str().unwrap_or_default();
                    let run = format!("{mode}    {}%", v["multiplier"]);
                    line(d, x + 12., y + 38., 17., inner - 20., MUTED, &run);
                }
                let result = if tab == hub::ACC {
                    scores::points(v)
                } else {
                    scores::digits(scores::result(v))
                };
                let below = y + height - 33.;
                line(d, x + 12., below, 21., inner - 112., MUTED, &result);
                ending(d, x + inner - 12., below, 21., 96., GREEN, &accuracy(v));
            });
        }
        list.bar_at(d, b, 1594., Action::BoardRail);
    }
    /// The leaderboard panel to the right of the library in the headset.
    pub(super) fn right_wing(&mut self, b: &mut Button<'_>) {
        const ROWS: usize = 10;
        const STEP: f32 = 53.35;
        const HEIGHT: f32 = 49.;
        const REPLAY: f32 = 71.;
        /// The column of the points.
        const POINTS: f32 = 146.;
        let tab = self.prefs.board;
        let local = tab == 0;
        let loading = self.scores_loading();
        let ready = local || !loading && self.hub.tab == tab;
        let d = &mut self.draw;
        for (i, provider) in hub::BOARD_ORDER.into_iter().enumerate() {
            let title = hub::BOARD_NAMES[provider];
            let to = Action::Board(provider);
            let left = X + i as f32 * 192.;
            b(d, left, 19., 182., 60., title, provider == tab, to);
        }
        if self.filter.is_empty() {
            mid(d, X, 330., 24., W, MUTED, "Choose a song");
            return;
        }
        let only = |shown: bool, action| if shown { action } else { Action::None };
        if local {
            line(d, X + 10., 101., 24., 600., WHITE, "On this device");
            let all = Action::ChartReplays;
            b(d, X + 640., 90., 310., 48., "Chart replays", false, all);
        } else {
            let choice = ready && scores::scopes(tab).len() > 1;
            let filters = only(choice, Action::Score(ScoreAction::Filters));
            b(d, X, 90., 219., 48., self.boards.scope(tab), false, filters);
            let map = ready && self.hub.board["info"].is_array();
            let map = only(map, Action::Score(ScoreAction::Map));
            b(d, X + 230., 90., 208., 48., "Map details", false, map);
            if ready {
                scores::summary(d, &self.hub.board, X + 455., 96.5, 429.);
            }
            let again = only(ready, Action::RefreshBoard);
            b(d, X + W - 56., 90., 56., 48., "", false, again);
            let color = if ready { WHITE } else { QUIET };
            Icon::Reset.draw(d, X + W - 28., 114., 26., color);
        }
        let data = if local { &self.rows } else { &self.hub.rows };
        let count = match data.len() {
            n if ready && n > 0 => n + usize::from(!local && self.hub.more),
            _ => 0,
        };
        let list = &mut self.library.ranking[tab];
        let visible = list.fit(count, ROWS, 149., STEP);
        let w = if list.moves() || loading { W - BAR } else { W };
        if loading {
            placeholders(d, list, X, w, HEIGHT);
        } else if count == 0 {
            notice(d, X, W, local, &self.hub);
        }
        // Every row has the same columns. A chart without points and a service
        // without countries leave more room for the names.
        let columns = &self.hub.columns;
        let right = X + w
            - if local || columns.replay {
                REPLAY + 21.
            } else {
                14.
            };
        let edge = if local || columns.points {
            right - POINTS
        } else {
            right
        };
        let left = X + if !local && columns.country {
            170.
        } else {
            134.
        };
        for i in visible {
            let Some([y, high, part]) = list.row(i, HEIGHT) else {
                continue;
            };
            let Some(v) = data.get(i) else {
                further(d, list, [X, w], [y, HEIGHT], &self.hub);
                continue;
            };
            let watch = replay(v, i, local, &self.recording_dir);
            let width = if watch.is_some() { w - REPLAY - 7. } else { w };
            ground(d, b, [X, high, width, part], (!local).then_some(i));
            if let Some(action) = watch {
                b(d, X + w - REPLAY, high, REPLAY, part, "", true, action);
            }
            let picture = [X + 78., y + 3.5, 42.];
            let pictured = local || {
                let flag = [X + 128., y + 14.5];
                self.boards.flag(d, v, flag, list.window(flag[1], 20.));
                let seen = list.window(picture[1], picture[2]);
                self.boards.avatar(d, v, picture, seen)
            };
            list.clip(d, y, HEIGHT, |d| {
                let at = |size: f32| y + HEIGHT * 0.5 - size * 0.54;
                if watch.is_some() {
                    let middle = X + w - REPLAY * 0.5;
                    Icon::Play.draw(d, middle, y + HEIGHT * 0.5, 30., GREEN);
                }
                let (rank, color) = place(v, i);
                let size = if rank.len() > 5 { 17. } else { 21. };
                mid(d, X + 3., at(size), size, 72., color, &rank);
                if local {
                    let mode = v["mode"].as_str().unwrap_or("Local");
                    mid(d, X + 78., at(19.), 19., 42., MUTED, mode);
                } else if !pictured {
                    scores::no_avatar(d, picture);
                }
                let room = edge - 292. - left;
                line(d, left, at(23.), 23., room, WHITE, &name(v, local));
                let (errors, color) = if v["fc"] == true {
                    ("FC".into(), GREEN)
                } else {
                    let count = &v[if local { "mistakes" } else { "mistakeCount" }];
                    let errors = count.as_u64().map(|n| format!("×{n}"));
                    (errors.unwrap_or_default(), MUTED)
                };
                ending(d, edge - 236., at(20.), 20., 56., color, &errors);
                let score = scores::digits(scores::result(v));
                ending(d, edge - 108., at(22.), 22., 122., WHITE, &score);
                ending(d, edge, at(22.), 22., 98., GREEN, &accuracy(v));
                let extra = if local {
                    format!("{}%", v["multiplier"])
                } else {
                    scores::points(v)
                };
                ending(d, right, at(20.), 20., POINTS - 10., GOLD, &extra);
            });
        }
        list.bar_at(d, b, X + W - BAR, Action::BoardRail);
    }
}
