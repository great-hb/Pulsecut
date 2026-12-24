//! Chart leaderboards in the library. Selecting a score opens its details.
use super::*;
const X: f32 = 1350.;
const W: f32 = 950.;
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
        // Keep each provider's page while switching on the same song.
        let files = self.hub.files.take();
        let cache = &mut self.library.standby;
        cache[old - 1] = std::mem::take(&mut self.hub);
        self.hub = std::mem::take(&mut cache[tab - 1]);
        self.hub.files = files;
        if self.hub.tab == tab {
            self.boards.prepare(tab, true);
        } else {
            self.request_side_board(tab);
        }
        self.hub.poll();
        self.boards.poll(&self.hub, &mut self.draw);
    }
    pub(in crate::app) fn request_side_board(&mut self, tab: usize) {
        let Some(&i) = self.filter.get(self.sel) else {
            return;
        };
        let song = &self.songs[i];
        let diff = &song.diffs[self.diff];
        let (board, mut options) = if tab == self.prefs.board {
            (&mut self.hub, self.boards.prepare(tab, true))
        } else {
            (
                &mut self.library.standby[tab - 1],
                self.boards.options(tab, true),
            )
        };
        if tab == hub::HB {
            options["maxScore"] = serde_json::json!(self.chart.as_ref().map(|c| c.max_score));
        }
        self.library.workers.request(
            board,
            tab,
            diff.file.parent().unwrap_or(Path::new(".")).to_owned(),
            diff.label.clone(),
            options,
        );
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
            self.boards.poll(&self.hub, &mut self.draw);
        }
    }
    pub(in crate::app) fn side_page(&mut self, step: i32) {
        if self.prefs.board == 0 {
            self.library.local_page = self
                .library
                .local_page
                .saturating_add_signed(step as isize)
                .min(self.rows.len().saturating_sub(1) / if self.vr { 10 } else { 5 });
            return;
        }
        if self.hub.busy() || self.library.pending.is_some() {
            return;
        }
        if !self.vr && self.boards.turn(&self.hub, step) {
            return;
        }
        let tab = self.prefs.board;
        let Some(&idx) = self.filter.get(self.sel) else {
            return;
        };
        let diff = &self.songs[idx].diffs[self.diff];
        let page = self.hub.page.saturating_add_signed(step as isize);
        let opts = self.boards.prepare(tab, false);
        if !self.vr && step < 0 {
            self.boards.last_set();
        }
        self.hub.load(
            tab,
            page,
            diff.file.parent().unwrap_or(Path::new(".")).to_owned(),
            diff.label.clone(),
            opts,
        );
    }
    pub(super) fn compact_board(&mut self, b: &mut Button<'_>) {
        let d = &mut self.draw;
        let x = 1323.;
        let w = 286.;
        let tab = self.prefs.board;
        let local = tab == 0;
        let waiting = !local && (self.library.pending.is_some() || self.hub.busy());
        let has_song = !self.filter.is_empty();
        let rows = if local { &self.rows } else { &self.hub.rows };
        let start = if local {
            self.library.local_page * 5
        } else if self.boards.second_set && rows.len() > 5 {
            5
        } else {
            0
        };
        for (dx, delta, icon) in [(0., hub::HB, Icon::Left), (235., 1, Icon::Right)] {
            b(
                d,
                x + dx,
                19.,
                51.,
                60.,
                "",
                false,
                Action::Board((tab + delta) % hub::BOARD_NAMES.len()),
            );
            icon.draw(d, x + dx + 25., 49., 26., WHITE);
        }
        mid(d, x + 54., 35., 25., 178., GOLD, hub::BOARD_NAMES[tab]);
        if !local && has_song && !waiting && self.hub.tab == tab {
            let map = self.hub.board["info"].is_array();
            let width = (w + 7.) / (1 + usize::from(map)) as f32;
            let mut left = x;
            for (shown, name, action) in [
                (map, "Map", Action::Score(ScoreAction::Map)),
                (true, "Refresh", Action::RefreshBoard),
            ] {
                if shown {
                    b(d, left, 88., width - 7., 46., name, false, action);
                    left += width;
                }
            }
        }
        if !has_song || waiting || (rows.is_empty()) || !local && self.hub.tab != tab {
            let status = if !has_song {
                "Choose a song"
            } else if waiting {
                "Loading scores…"
            } else if local {
                "No scores yet"
            } else if !self.hub.status.is_empty() {
                &self.hub.status
            } else {
                "No scores available"
            };
            if d.measure(status, 22.) <= w {
                mid(d, x, 300., 22., w, MUTED, status);
            } else {
                label_lines(d, x + 14., 260., 21., w - 28., MUTED, status, 7);
            }
        } else {
            let top = if local { 95. } else { 144. };
            let step = (619. - top) / 5.;
            let height = step - 7.;
            for (slot, (i, row)) in rows.iter().enumerate().skip(start).take(5).enumerate() {
                let y = top + step * slot as f32;
                let watch = if local {
                    recording_path(&self.recording_dir, row).map(|_| Action::WatchLocal(i))
                } else {
                    has_replay(row).then_some(Action::Watch(i))
                };
                let width = if watch.is_some() { w - 62. } else { w };
                // The columns stay put on rows without a replay button.
                let inner = w - 62.;
                if local {
                    round(d, x, y, width, height, 10., 0.004, SLAB);
                } else {
                    b(
                        d,
                        x,
                        y,
                        width,
                        height,
                        "",
                        false,
                        Action::Score(ScoreAction::Row(i)),
                    );
                }
                let rank = row["rank"].as_u64().unwrap_or((i + 1) as u64);
                let place = format!("#{rank}");
                if local {
                    line(
                        d,
                        x + 12.,
                        y + 35.,
                        18.,
                        inner - 20.,
                        MUTED,
                        &format!(
                            "{}    {}%",
                            row["mode"].as_str().unwrap_or_default(),
                            row["multiplier"]
                        ),
                    );
                }
                let rw = (d.measure(&place, 21.) + 10.).min(99.);
                line(
                    d,
                    x + 12.,
                    y + 6.,
                    21.,
                    rw,
                    if rank <= 3 { GOLD } else { MUTED },
                    &place,
                );
                // The picture sits between the place and the name.
                let rw = if local {
                    rw
                } else {
                    let at = x + 10. + rw;
                    self.boards.avatar(d, i, at, y + 4., 31.);
                    rw + 36.
                };
                let name = if local {
                    format!("{} combo", row["combo"])
                } else {
                    row["name"].as_str().unwrap_or("Player").to_owned()
                };
                line(d, x + 14. + rw, y + 5., 23., inner - rw - 20., WHITE, &name);
                let score = if row["modified"].is_number() {
                    &row["modified"]
                } else {
                    &row["score"]
                };
                let acc = row["accuracy"]
                    .as_f64()
                    .map_or("–".into(), |a| format!("{a:.2}%"));
                line(
                    d,
                    x + 12.,
                    y + height - 34.,
                    21.,
                    inner - 106.,
                    MUTED,
                    &if tab == hub::ACC {
                        scores::points(row)
                    } else {
                        scores::digits(score)
                    },
                );
                mid(d, x + inner - 98., y + height - 35., 22., 96., GREEN, &acc);
                if let Some(a) = watch {
                    play_button(d, b, x + w - 56., y, 56., height, a);
                }
            }
        }
        let ready = has_song && !waiting;
        let paged =
            start > 0 || rows.len() > start + 5 || !local && (self.hub.page > 0 || self.hub.more);
        if !ready {
            return;
        }
        if paged {
            for (offset, delta, enabled, icon) in [
                (0., -1, start > 0 || !local && self.hub.page > 0, Icon::Left),
                (
                    228.,
                    1,
                    rows.len() > start + 5 || !local && self.hub.more,
                    Icon::Right,
                ),
            ] {
                b(
                    d,
                    x + offset,
                    623.,
                    58.,
                    60.,
                    "",
                    false,
                    if enabled {
                        Action::SidePage(delta)
                    } else {
                        Action::None
                    },
                );
                icon.draw(
                    d,
                    x + offset + 29.,
                    653.,
                    26.,
                    if enabled { WHITE } else { QUIET },
                );
            }
        }
        let (left, width) = if paged { (x + 66., 154.) } else { (x, w) };
        if local {
            b(
                d,
                left,
                623.,
                width,
                60.,
                "Chart replays",
                false,
                Action::ChartReplays,
            );
        } else {
            b(
                d,
                left,
                623.,
                width,
                60.,
                self.boards.scope(),
                false,
                Action::Score(ScoreAction::Filters),
            );
        }
    }
    pub(super) fn right_wing(&mut self, b: &mut Button<'_>) {
        let tab = self.prefs.board;
        let d = &mut self.draw;
        for (i, provider) in hub::BOARD_ORDER.into_iter().enumerate() {
            b(
                d,
                X + i as f32 * 192.,
                19.,
                182.,
                60.,
                hub::BOARD_NAMES[provider],
                provider == tab,
                Action::Board(provider),
            );
        }
        if self.filter.is_empty() {
            mid(d, X, 310., 29., W, MUTED, "Choose a song");
            return;
        }
        let local = tab == 0;
        let waiting = !local && (self.library.pending.is_some() || self.hub.busy());
        let data = if local { &self.rows } else { &self.hub.rows };
        let start = if local {
            self.library.local_page * 10
        } else {
            0
        };
        let end = (start + 10).min(data.len());
        let visible = local || (!waiting && self.hub.tab == tab);
        if local {
            line(d, X + 10., 102., 25., 621., WHITE, "On this device");
            b(
                d,
                X + 640.,
                90.,
                310.,
                48.,
                "Chart replays",
                false,
                Action::ChartReplays,
            );
        } else {
            b(
                d,
                X,
                90.,
                219.,
                48.,
                if visible {
                    self.boards.scope()
                } else {
                    "Scores"
                },
                false,
                if visible {
                    Action::Score(ScoreAction::Filters)
                } else {
                    Action::None
                },
            );
            b(
                d,
                X + 230.,
                90.,
                208.,
                48.,
                "Map details",
                false,
                if visible && self.hub.board["info"].is_array() {
                    Action::Score(ScoreAction::Map)
                } else {
                    Action::None
                },
            );
            if visible {
                scores::summary(d, &self.hub.board, X + 455., 96., 495.);
            }
        }
        if !visible || (data.is_empty()) {
            let msg = if local {
                "No scores yet"
            } else if waiting {
                "Loading scores…"
            } else if !self.hub.status.is_empty() {
                &self.hub.status
            } else {
                "No scores available"
            };
            if local || waiting {
                mid(d, X, 294., 30., W, WHITE, msg);
            } else {
                label_lines(d, X + 30., 239., 24., W - 60., MUTED, msg, 5);
            }
        } else {
            let step = 47.;
            let height = step - 4.;
            let regular = (start..end).map(|i| (i, &data[i]));
            for (row, (i, v)) in regular.enumerate() {
                let y = 149. + step * row as f32;
                let watch = if local {
                    recording_path(&self.recording_dir, v).map(|_| Action::WatchLocal(i))
                } else {
                    has_replay(v).then_some(Action::Watch(i))
                };
                if let Some(action) = watch {
                    play_button(d, b, X + 879., y, 71., height, action);
                }
                let width = if watch.is_some() { 872. } else { W };
                if local {
                    round(d, X, y, width, height, 9., 0.004, SLAB);
                } else {
                    b(
                        d,
                        X,
                        y,
                        width,
                        height,
                        "",
                        false,
                        Action::Score(ScoreAction::Row(i)),
                    );
                }
                let y = y + (height - 43.) * 0.5;
                let rank = v["rank"].as_u64().unwrap_or((i + 1) as u64);
                mid(
                    d,
                    X + 3.,
                    y + 8.,
                    if rank > 99999 { 19. } else { 22. },
                    95.,
                    if rank <= 3 { GOLD } else { MUTED },
                    &format!("#{rank}"),
                );
                let (left, name) = if local {
                    mid(
                        d,
                        X + 100.,
                        y + 10.,
                        19.,
                        76.,
                        MUTED,
                        v["mode"].as_str().unwrap_or("Local"),
                    );
                    (X + 193., format!("{} combo", v["combo"]))
                } else {
                    self.boards.avatar(d, i, X + 100., y + 3., 37.);
                    self.boards.flag(d, i, X + 148., y + 11.);
                    (X + 193., v["name"].as_str().unwrap_or("Player").to_owned())
                };
                line(d, left, y + 7., 23., X + 409. - left, WHITE, &name);
                let score = if v["modified"].is_number() {
                    &v["modified"]
                } else {
                    &v["score"]
                };
                let extra = if local {
                    format!("{}%", v["multiplier"])
                } else {
                    scores::points(v)
                };
                let acc = v["accuracy"]
                    .as_f64()
                    .map_or("–".into(), |v| format!("{v:.2}%"));
                let errors = if v["fc"] == true {
                    "FC".into()
                } else {
                    v["mistakeCount"]
                        .as_u64()
                        .map_or(String::new(), |m| format!("×{m}"))
                };
                mid(
                    d,
                    X + 410.,
                    y + 9.,
                    20.,
                    62.,
                    if v["fc"] == true { GREEN } else { MUTED },
                    &errors,
                );
                mid(
                    d,
                    X + 473.,
                    y + 8.,
                    22.,
                    138.,
                    WHITE,
                    &scores::digits(score),
                );
                mid(d, X + 612., y + 7., 23., 116., GREEN, &acc);
                mid(d, X + 731., y + 9., 20., 138., GOLD, &extra);
            }
        }
        let prev = visible && (start > 0 || !local && self.hub.page > 0);
        let next = visible && (data.len() > end || !local && self.hub.more);
        let page = if local {
            self.library.local_page
        } else {
            self.hub.page
        };
        if !prev && !next {
            if visible && !local {
                b(
                    d,
                    X + 365.,
                    626.,
                    220.,
                    56.,
                    "Refresh",
                    false,
                    Action::RefreshBoard,
                );
            }
            return;
        }
        b(
            d,
            X,
            626.,
            170.,
            56.,
            "Previous",
            false,
            if prev {
                Action::SidePage(-1)
            } else {
                Action::None
            },
        );
        if !local {
            b(
                d,
                X + 278.,
                626.,
                205.,
                56.,
                "Refresh",
                false,
                if visible {
                    Action::RefreshBoard
                } else {
                    Action::None
                },
            );
        }
        if visible {
            mid(
                d,
                X + if local { 386. } else { 506. },
                640.,
                23.,
                177.,
                MUTED,
                &format!("Page {}", page + 1),
            );
        }
        b(
            d,
            X + 780.,
            626.,
            170.,
            56.,
            "Next",
            false,
            if next {
                Action::SidePage(1)
            } else {
                Action::None
            },
        );
    }
}
