//! A fixed selection between the scrolling list and the live leaderboard.
//! The setup, song and ranking panels share one world-space cylinder.
use super::*;
#[derive(Clone, Copy, Default, PartialEq)]
pub(in crate::app) enum Wing {
    #[default]
    Mods,
    Player,
    Sabers,
    Colors,
}
#[derive(Default)]
pub(in crate::app) struct Library {
    pub(in crate::app) setup_open: bool,
    pub(in crate::app) drawer: Option<Drawer>,
    pub(in crate::app) filters: Filters,
    pub(super) playlist_top: f32,
    pub(super) playlist_max: f32,
    pub(in crate::app) sort_top: f32,
    pub(in crate::app) drag: Option<(usize, f32)>,
    pub(in crate::app) searching: bool,
    pub(in crate::app) preview_time: f32,
    pub(in crate::app) equipment_from_library: bool,
    pub(super) model_page: bool,
    pub(in crate::app) top: f32,
    pub(in crate::app) wing: Wing,
    pub(in crate::app) pending: Option<Instant>,
    pub(in crate::app) standby: [Hub; hub::HB],
    pub(super) workers: hub::BoardWorkers,
    /// The place in each leaderboard.
    pub(in crate::app) ranking: [Scroll; hub::BOARD_NAMES.len()],
    pub(in crate::app) over_ranking: bool,
}
impl Library {
    pub(in crate::app) fn changed(&mut self) {
        for board in &mut self.standby {
            board.reset();
        }
        self.pending = Some(Instant::now());
        self.ranking.iter_mut().for_each(Scroll::reset);
    }
    pub(in crate::app) fn keep_board(&mut self) {
        self.pending = None;
    }
    pub(in crate::app) fn scroll(&mut self, rows: f32, count: usize) {
        self.top = (self.top + rows).clamp(0., count.saturating_sub(ROWS) as f32);
    }
    pub(in crate::app) fn reveal(&mut self, i: usize, count: usize) {
        self.top = self
            .top
            .clamp((i + 1).saturating_sub(ROWS) as f32, i as f32);
        self.scroll(0., count);
    }
    pub(in crate::app) fn over_sort((x, y): (f32, f32)) -> bool {
        (-64. ..242.).contains(&x) && (SORT_TOP - 8. ..SORT_END + 8.).contains(&y)
    }
    pub(in crate::app) fn over_songs((x, y): (f32, f32)) -> bool {
        (-65. ..618.).contains(&x) && (TOP..END).contains(&y)
    }
    pub(super) fn sort_count(&self) -> usize {
        SORTS.len() + usize::from(self.filters.playlist.is_some())
    }
    pub(super) fn playlist_range(&mut self, count: usize) {
        self.playlist_max = count.div_ceil(COLS).saturating_sub(GRID_ROWS) as f32;
        self.playlist_top = self.playlist_top.min(self.playlist_max);
    }
    pub(in crate::app) fn scroll_playlists(&mut self, rows: i32) {
        self.playlist_top = (self.playlist_top.round() + rows as f32).clamp(0., self.playlist_max);
    }
    pub(in crate::app) fn playlist_first(&self) -> usize {
        if self.drawer == Some(Drawer::Playlists) {
            self.playlist_top.floor() as usize * COLS
        } else {
            self.filters.playlist.unwrap_or(0).saturating_sub(STRIP - 1)
        }
    }
    fn scroll_range(&mut self, count: usize) -> (&mut f32, f32, f32, f32) {
        if self.drawer == Some(Drawer::Sort) {
            let max = (self.sort_count() - SORT_ROWS) as f32;
            (&mut self.sort_top, max, SORT_TOP, SORT_END)
        } else if self.drawer == Some(Drawer::Playlists) {
            (
                &mut self.playlist_top,
                self.playlist_max,
                GRID_TOP,
                GRID_END,
            )
        } else {
            (&mut self.top, count.saturating_sub(ROWS) as f32, TOP, END)
        }
    }
    pub(in crate::app) fn begin_drag(&mut self, hand: usize, y: f32, count: usize) {
        let (position, max, top, bottom) = self.scroll_range(count);
        if max == 0. {
            return;
        }
        let thumb = top + 25. + (bottom - top - 50.) * *position / max;
        self.drag = Some((
            hand,
            if (thumb - y).abs() < 25. {
                thumb - y
            } else {
                0.
            },
        ));
        self.drag_to(y, count);
    }
    pub(in crate::app) fn drag_to(&mut self, y: f32, count: usize) {
        if let Some((_, offset)) = self.drag {
            let (position, max, top, bottom) = self.scroll_range(count);
            *position = ((y + offset - top - 25.) / (bottom - top - 50.)).clamp(0., 1.) * max;
        }
    }
    pub(in crate::app) fn end_drag(&mut self, count: usize) {
        self.drag = None;
        let (position, ..) = self.scroll_range(count);
        *position = position.round();
    }
    pub(in crate::app) fn advance(&mut self, axis: Option<f32>, dt: f32, count: usize) {
        self.preview_time += dt;
        let Some(axis) = axis else { return };
        let strength = ((axis.abs() - 0.22) / 0.78).clamp(0., 1.);
        let dt = dt.min(0.06);
        let drawer = self.drawer;
        let (position, max, ..) = self.scroll_range(count);
        let delta = if strength > 0. {
            let speed = if drawer == Some(Drawer::Playlists) {
                0.6 + 3.4 * strength * strength
            } else if drawer == Some(Drawer::Sort) {
                1.5 + 8.5 * strength * strength
            } else {
                1.5 + 12. * strength * strength + 18.5 * strength.powi(3)
            };
            -axis.signum() * speed * dt
        } else {
            let gap = position.round() - *position;
            if gap.abs() < 0.004 {
                gap
            } else {
                gap * (1. - (-22. * dt).exp())
            }
        };
        *position = (*position + delta).clamp(0., max);
    }
    pub(in crate::app) fn scroll_sort(&mut self, rows: i32) {
        self.sort_top =
            (self.sort_top.round() + rows as f32).clamp(0., (self.sort_count() - SORT_ROWS) as f32);
    }
}
pub(super) const STRIP: usize = 8;
pub(super) const COLS: usize = 3;
pub(super) const GRID_ROWS: usize = 2;
pub(super) const GRID_TOP: f32 = 111.;
pub(super) const GRID_STEP: f32 = 290.;
pub(super) const GRID_END: f32 = GRID_TOP + GRID_STEP * GRID_ROWS as f32;
pub(super) const SORT_ROWS: usize = 7;
pub(super) const SORT_STEP: f32 = 52.;
pub(super) const SORT_END: f32 = 616.;
pub(super) const SORT_TOP: f32 = SORT_END - SORT_STEP * SORT_ROWS as f32;
const TOP: f32 = 246.;
const STEP: f32 = 72.;
const END: f32 = TOP + STEP * ROWS as f32;
const LW: f32 = 950.;
pub(in crate::app) const BG: C = [0.035, 0.056, 0.108, 1.];
const EDGE: C = [0.103, 0.17, 0.26, 1.];
pub(super) const LILAC: C = [0.76, 0.69, 1., 1.];
pub(super) fn surface(d: &mut Draw, x: f32, y: f32, w: f32, h: f32, color: C) {
    round(d, x, y, w, h, 21., -0.033, EDGE);
    round(d, x + 1.5, y + 1.5, w - 3., h - 3., 20., -0.027, BG);
    // The colored line fades out toward both corners.
    gradient(d, [x + 22., y + 1.5, 70., 3.], 0., -0.020, BG, color);
    gradient(d, [x + 92., y + 1.5, w - 114., 3.], 0., -0.020, color, BG);
}
/// The tint of a score change, which costs score or adds some.
fn change_tint(change: &str) -> C {
    if change.starts_with('+') {
        GREEN
    } else {
        [1., 0.58, 0.62, 1.]
    }
}

impl App {
    pub(in crate::app) fn library_menu(&mut self, b: &mut Button<'_>, cursor: (f32, f32)) {
        if self.discover.open {
            self.discover_menu(b);
            return;
        }
        if self.library.setup_open {
            self.left_wing(b, 125.);
            return;
        }
        let first = (self.library.top.floor() as usize).min(self.filter.len().saturating_sub(ROWS));
        let end = (first + ROWS + 1).min(self.filter.len());
        let paths: Vec<_> = self
            .filter
            .get(self.sel)
            .into_iter()
            .chain(&self.filter[first..end])
            .filter_map(|&k| self.songs[k].cover.as_deref())
            .chain(self.sort_data.artwork(self.library.playlist_first()))
            .chain(
                self.filter[end..(end + ROWS).min(self.filter.len())]
                    .iter()
                    .chain(&self.filter[first.saturating_sub(ROWS)..first])
                    .filter_map(|&k| self.songs[k].cover.as_deref()),
            )
            .collect();
        self.covers.update(&mut self.draw, &paths);
        let d = &mut self.draw;
        surface(d, -86., -3., 1372., 104., GREEN);
        wordmark(d, -56., -58., 36., "PULSECUT");
        // Equal buttons fill the row beside the name.
        let (mut x, places) = if self.vr { (212., 5.) } else { (246., 4.) };
        let pitch = (1265. - x) / places;
        for (name, a) in [
            ("Discover", Action::Discover("search", 0)),
            ("Replays", Action::Tab(hub::REPLAYS)),
            ("Settings", Action::Options(Section::Audio)),
            ("Reset view", Action::ResetView),
            ("Exit", Action::ExitMenu),
        ] {
            // Only the headset has a view to reset.
            if self.vr || name != "Reset view" {
                b(d, x, -90., pitch - 10., 64., name, false, a);
                x += pitch;
            }
        }
        if self.library.drawer != Some(Drawer::Playlists) {
            surface(d, -86., 111., 727., 589., GREEN);
            surface(d, 655., 111., 631., 589., ACCENT);
            self.song_list(b, first, end);
            if self.library.drawer == Some(Drawer::Filters) {
                self.filter_panel(b);
            } else {
                self.selected_song(b);
            }
            if self.library.drawer == Some(Drawer::Sort) {
                self.sort_popup(b);
            }
        }
        self.playlist_bar(b, cursor);
        if self.vr {
            surface(&mut self.draw, -1130., 0., 1010., 700., LILAC);
            surface(&mut self.draw, 1320., 0., 1010., 700., GOLD);
            self.left_wing(b, -1100.);
            self.right_wing(b);
        } else {
            surface(&mut self.draw, -426., 0., 320., 700., LILAC);
            surface(&mut self.draw, 1306., 0., 320., 700., GOLD);
            self.setup_shortcuts(b);
            self.compact_board(b);
        }
    }
    fn song_list(&mut self, b: &mut Button<'_>, first: usize, end: usize) {
        let d = &mut self.draw;
        let f = &self.library.filters;
        let count = self.filter.len();
        let top = self.library.top;
        let away = count > 0 && ((self.sel as f32) < top || self.sel as f32 >= top + ROWS as f32);
        let q = !self.query.is_empty();
        let editing = self.library.searching;
        let count_label = if self.sort == 16 && !f.native {
            format!("{count} entries")
        } else if count == 1 {
            "1 song".to_owned()
        } else {
            format!("{count} songs")
        };
        let end_x = if q { 425. } else { 496. };
        let count_w = d.measure(&count_label, 20.) + 29.;
        let width = end_x - count_w - 10.;
        const SEARCH: f32 = 125.;
        const MIDDLE: f32 = SEARCH + 26.;
        b(
            d,
            -64.,
            SEARCH,
            end_x + 64.,
            52.,
            "",
            editing || q,
            Action::Input(Input::Search),
        );
        Icon::Search.draw(
            d,
            -34.,
            MIDDLE,
            25.,
            if editing || q { GREEN } else { MUTED },
        );
        if editing || q {
            // Keep the end of a long query and the insertion point in view.
            let mut text = self.query.as_str();
            while !text.is_empty() && d.measure(text, 24.) > width - 9. {
                text = &text[text.chars().next().unwrap().len_utf8()..];
            }
            line(d, -8., MIDDLE - 13., 24., width, WHITE, text);
            if editing {
                let caret = d.measure(text, 24.) - 5.;
                rect(d, caret, MIDDLE - 13., 2., 26., 0.009, GREEN);
            }
        } else {
            let hint = if f.playlist.is_some() {
                self.sort_data.list_name(f)
            } else if self.favorites_only {
                "Search favorites"
            } else {
                "Search songs"
            };
            let size = (width / d.measure(hint, 1.).max(1.)).clamp(20., 25.);
            line(d, -8., MIDDLE - size * 0.54, size, width, WHITE, hint);
        }
        mid(
            d,
            end_x - count_w,
            MIDDLE - 11.,
            20.,
            count_w,
            MUTED,
            &count_label,
        );
        if q {
            b(d, 434., SEARCH, 62., 52., "", false, Action::ClearSearch);
            Icon::Close.draw(d, 465., MIDDLE, 25., WHITE);
        }
        let (action, icon) = if away {
            (Action::Locate, Icon::Locate)
        } else {
            (Action::Shuffle, Icon::Shuffle)
        };
        b(
            d,
            505.,
            SEARCH,
            112.,
            52.,
            "",
            away,
            if count < 2 { Action::None } else { action },
        );
        icon.draw(
            d,
            561.,
            MIDDLE,
            29.,
            if count < 2 {
                QUIET
            } else if away {
                GREEN
            } else {
                WHITE
            },
        );
        let scrollable = count > ROWS;
        let right = if scrollable { 570. } else { 617. };
        if count == 0 {
            let hint = if self.loading.is_some() {
                "Loading songs…"
            } else if self.songs.is_empty() {
                "No songs in this folder"
            } else if self.favorites_only {
                "No favorites here"
            } else {
                "No matching songs"
            };
            mid(d, -54., 390., 30., 655., WHITE, hint);
            if self.loading.is_none() {
                let (label, action) = if self.songs.is_empty() {
                    ("Choose song folder", Action::SongFolders)
                } else if q {
                    ("Clear search", Action::ClearSearch)
                } else if f.active() {
                    ("Clear filters", Action::Library(BrowseAction::ResetFilters))
                } else {
                    ("All songs", Action::Library(BrowseAction::ClearAll))
                };
                b(d, 112., 448., 325., 62., label, true, action);
            }
        }
        for i in first..end {
            let id = self.filter[i];
            let s = &self.songs[id];
            let selected = i == self.sel;
            let y = TOP + (i as f32 - top) * STEP;
            let high = y.max(TOP);
            let low = (y + STEP - 2.).min(END);
            if low - high < 6. {
                continue;
            }
            b(
                d,
                -65.,
                high,
                right + 65.,
                low - high,
                "",
                selected,
                Action::Song(i),
            );
            let image_y = y + 6.;
            let bounds = [
                ((TOP - image_y) / 58.).max(0.),
                ((END - image_y) / 58.).min(1.),
            ];
            if bounds[0] < bounds[1] {
                if let Some(slot) = s.cover.as_deref().and_then(|p| self.covers.slot(p)) {
                    d.image_slice(slot, [-49., image_y, 58., 58.], bounds, corner(58.));
                } else {
                    d.band(TOP, END, |d| {
                        cover(d, &self.covers, s, -49., image_y, 58.);
                    });
                }
            }
            let fav = self.prefs.favorites.contains(&s.audio);
            let key = if f.native { 6 } else { self.sort };
            let chart = self.sort_data.accuracy_row(i);
            let value = if key == 16 {
                chart.map_or_else(String::new, |(_, a)| format!("{:.2}%", a as f32 / 100.))
            } else {
                self.sort_data.row_value(id, s, key, self.descending)
            };
            let mapper = if selected {
                &s.diffs[self.diff].mapper
            } else {
                &s.diffs.last().unwrap().mapper
            };
            let byline = if let Some((j, _)) = chart {
                format!("{}    {}", s.diffs[j].label, s.artist)
            } else if s.artist.is_empty() {
                mapper.clone()
            } else if mapper.is_empty() || mapper == &s.artist {
                s.artist.clone()
            } else if key == 8 {
                format!("{mapper}    Music by {}", s.artist)
            } else {
                format!("{}    Mapped by {mapper}", s.artist)
            };
            let value_width = if value.is_empty() {
                0.
            } else {
                (d.measure(&value, 21.) + 14.).min(116.)
            };
            let limit = right - value_width - 12.;
            if fav && y + 24. >= TOP && y + 46. <= END {
                Icon::Star(true).draw(d, limit - 13., y + 35., 22., GOLD);
            }
            d.text_band(TOP, END, |d| {
                line(
                    d,
                    25.,
                    y + if byline.is_empty() { 20.5 } else { 5. },
                    27.,
                    limit - 25. - if fav { 34. } else { 0. },
                    if selected { GREEN } else { WHITE },
                    &s.title,
                );
                line(
                    d,
                    25.,
                    y + 39.,
                    21.,
                    limit - 25. - if fav { 34. } else { 0. },
                    MUTED,
                    &byline,
                );
                if !value.is_empty() {
                    mid(d, limit + 9., y + 22., 21., value_width, MUTED, &value);
                }
            });
        }
        if scrollable {
            b(
                d,
                572.,
                TOP,
                46.,
                END - TOP,
                "",
                self.library.drag.is_some() && self.library.drawer != Some(Drawer::Sort),
                Action::Rail(top / (count - ROWS) as f32),
            );
        }
        let sort_open = self.library.drawer == Some(Drawer::Sort);
        dropdown(
            d,
            b,
            [-64., 184., 306., 54.],
            if f.native {
                "Playlist order"
            } else {
                SORTS[self.sort]
            },
            sort_open,
            Action::SortMenu,
        );
        b(d, 251., 184., 72., 54., "", false, Action::Reverse);
        Icon::Sort(if f.native {
            f.reverse_playlist
        } else {
            self.descending
        })
        .draw(d, 287., 211., 30., WHITE);
        let filters = f.choices.iter().filter(|&&c| c != 0).count();
        let text = if filters > 0 {
            format!("Filters ({filters})")
        } else {
            "Filters".to_owned()
        };
        b(
            d,
            332.,
            184.,
            285.,
            54.,
            &text,
            filters > 0 || self.library.drawer == Some(Drawer::Filters),
            Action::Library(BrowseAction::Open(Drawer::Filters)),
        );
        if self.library.drag.is_some() && self.library.drawer != Some(Drawer::Sort) && scrollable {
            let id = self.filter[first];
            let mark = self.sort_data.marker(
                id,
                &self.songs[id],
                if f.native { 6 } else { self.sort },
                first,
            );
            let center = TOP + 37. + (END - TOP - 74.) * top / (count - ROWS) as f32;
            d.menu_overlay(|d| {
                round(d, 390., center - 36., 176., 72., 14., 0., GREEN);
                mid(d, 394., center - 34., 30., 168., INK, &mark);
                mid(
                    d,
                    394.,
                    center + 4.,
                    19.,
                    168.,
                    INK,
                    &format!("{} of {count}", first + 1),
                );
            });
        }
    }
    fn selected_song(&mut self, b: &mut Button<'_>) {
        let playable = self.can_start();
        let d = &mut self.draw;
        const X: f32 = 677.;
        const W: f32 = 587.;
        let Some(&index) = self.filter.get(self.sel) else {
            if self.loading.is_none() {
                Icon::Music.draw(d, 971., 355., 58., QUIET);
                mid(d, X, 410., 25., W, MUTED, "Select a song to play");
            }
            return;
        };
        let s = &self.songs[index];
        let diff = &s.diffs[self.diff];
        let tint = s
            .cover
            .as_deref()
            .and_then(|p| self.covers.tint(p))
            .unwrap_or(ACCENT);
        let rich = std::array::from_fn(|i| if i == 3 { 1. } else { BG[i] + 0.33 * tint[i] });
        gradient(d, [X, 125., W, 180.], 16., -0.016, rich, BG);
        cover(d, &self.covers, s, X + 10., 135., 160.);
        // The whole cover plays or stops the preview.
        let preview = self.preview_audio.is_some();
        if preview || self.pcm.is_some() || self.preview_cache.get(s).is_some() {
            b(d, X + 10., 135., 160., 160., "", preview, Action::Preview);
        }
        let fav = self.prefs.favorites.contains(&s.audio);
        b(d, 1189., 135., 65., 63., "", false, Action::Favorite);
        Icon::Star(fav).draw(d, 1221.5, 166., 34., if fav { GOLD } else { WHITE });
        let title = s.title.trim();
        let size = (317. / d.measure(title, 1.).max(1.)).clamp(27., 35.);
        let wrap = d.measure(title, size) > 318.;
        if wrap {
            let head = fit(d, title, size, 320.);
            let cut = head.trim_end_matches('…');
            let split = cut
                .rfind(' ')
                .filter(|&at| at > cut.len() / 2)
                .unwrap_or(cut.len());
            line(d, 863., 131., size, 323., WHITE, title[..split].trim_end());
            line(
                d,
                863.,
                164.,
                size,
                323.,
                WHITE,
                title[split..].trim_start(),
            );
        } else {
            line(d, 863., 142., size, 323., WHITE, title);
        }
        let artist = s.artist.trim();
        let mapper = diff.mapper.trim();
        for (y, icon, name, color) in [
            (205., Icon::Music, artist, GREEN),
            (237., Icon::Edit, mapper, MUTED),
        ] {
            if !name.is_empty() {
                icon.draw(d, 875., y + 13., 22., color);
                line(d, 896., y, 22., 358., color, name);
            }
        }
        let c = self.chart.as_ref();
        let rate = self.prefs.mods.rate();
        let nps = c.filter(|_| self.duration > 0.).map_or("–".into(), |c| {
            format!("{:.2}", c.count as f32 * rate / self.duration)
        });
        let duration = if self.duration > 0. {
            clock(self.duration / rate)
        } else {
            "–".to_owned()
        };
        line(
            d,
            863.,
            270.,
            20.,
            391.,
            MUTED,
            &format!(
                "{duration}      {:.0} BPM{}",
                s.bpm * rate,
                if c.is_some_and(|v| v.noodle) {
                    "      Noodle"
                } else {
                    ""
                }
            ),
        );
        // One chart per mode, in the order the map lists them.
        let mut modes: Vec<usize> = Vec::new();
        for (i, v) in s.diffs.iter().enumerate() {
            if !modes
                .iter()
                .any(|&k| mode(&s.diffs[k].label) == mode(&v.label))
            {
                modes.push(i);
            }
        }
        let current = mode(&diff.label);
        let titles: Vec<_> = modes
            .iter()
            .map(|&k| mode_name(mode(&s.diffs[k].label)))
            .collect();
        let gap = if modes.len() > 5 { 4. } else { 8. };
        let widths: Vec<_> = titles.iter().map(|t| d.measure(t, 20.)).collect();
        // Longer names get wider tabs. They only move closer in a full row.
        let spare = ((W + gap - widths.iter().sum::<f32>()) / modes.len() as f32 - gap).min(46.);
        let mut x = X;
        for ((&k, title), text) in modes.iter().zip(titles).zip(widths) {
            let w = text + spare;
            let active = mode(&s.diffs[k].label) == current;
            b(d, x, 317., w, 50., title, active, Action::Mode(k));
            x += w + gap;
        }
        round(d, X, 461., W, 72., 14., -0.002, SLAB);
        for (i, (name, value)) in [
            (
                "Notes",
                c.map_or_else(|| "–".into(), |c| c.count.to_string()),
            ),
            ("NPS", nps),
            (
                "Peak",
                c.map_or_else(|| "–".into(), |_| format!("{:.0}", self.peak * rate)),
            ),
            ("NJS", format!("{:.1}", diff.speed * rate)),
        ]
        .into_iter()
        .enumerate()
        {
            let x = X + W / 4. * i as f32;
            if i > 0 {
                rect(d, x - 1., 478., 2., 38., 0.002, EDGE);
            }
            mid(d, x, 472., 18., W / 4., MUTED, name);
            mid(d, x, 494., 25., W / 4., WHITE, &value);
        }
        let choices = sorting::mode_charts(s, self.diff);
        let suggestions = self.sort_data.suggestions(index, &self.library.filters);
        let at = choices
            .iter()
            .position(|(k, _)| *k == self.diff)
            .unwrap_or(0);
        let offset = at / 5 * 5;
        let count = (choices.len() - offset).min(5);
        let extra = choices.len() > 5;
        // A few tiles keep a sensible width at the left.
        let pitch = ((W + 8.) / count as f32).min(198.);
        for (i, (k, v)) in choices.iter().skip(offset).take(count).enumerate() {
            let x = X + pitch * i as f32;
            b(
                d,
                x,
                379.,
                pitch - 8.,
                70.,
                difficulty(&v.label),
                *k == self.diff,
                Action::Diff(*k),
            );
            // The selected playlist asks for this difficulty.
            if suggestions.contains(k) {
                Icon::List.draw(d, x + pitch - 21., 391., 15., GREEN);
            }
            let color = match difficulty(&v.label) {
                "Easy" => [0.34, 0.91, 0.65, 1.],
                "Normal" => [0.3, 0.72, 1., 1.],
                "Hard" => [1., 0.72, 0.26, 1.],
                "Expert" => [1., 0.4, 0.5, 1.],
                "Expert+" => [0.81, 0.55, 1., 1.],
                _ => MUTED,
            };
            let width = (pitch - 22.).min(38.);
            round(
                d,
                x + (pitch - 8. - width) * 0.5,
                437.,
                width,
                5.,
                2.,
                0.009,
                color,
            );
        }
        if extra {
            b(
                d,
                X,
                549.,
                72.,
                44.,
                "‹",
                false,
                Action::Diff(choices[(at + choices.len() - 1) % choices.len()].0),
            );
            b(
                d,
                X + W - 72.,
                549.,
                72.,
                44.,
                "›",
                false,
                Action::Diff(choices[(at + 1) % choices.len()].0),
            );
            mid(
                d,
                X + 66.,
                559.,
                22.,
                W - 132.,
                MUTED,
                &format!("{} of {}", at + 1, choices.len()),
            );
        } else if let Some(v) = self.rows.first().filter(|_| self.prefs.board != 0) {
            round(d, X, 545., W, 52., 14., -0.002, SLAB);
            Icon::Trophy.draw(d, X + 28., 571., 24., GOLD);
            line(d, X + 51., 560., 21., 138., WHITE, "Local best");
            mid(
                d,
                X + 185.,
                558.5,
                23.,
                177.,
                WHITE,
                &scores::digits(&v["score"]),
            );
            mid(
                d,
                X + 369.,
                558.5,
                23.,
                140.,
                GOLD,
                &format!("{:.2}%", v["accuracy"].as_f64().unwrap_or(0.)),
            );
            if recording_path(&self.recording_dir, v).is_some() {
                play_button(d, b, X + W - 79., 549., 75., 44., Action::WatchLocal(0));
            }
        }
        let broken = !playable && self.chart.is_none() && self.loading_chart.is_none();
        let launch = if self.start_pending {
            "Cancel start"
        } else if broken {
            self.chart_issue
        } else if !playable {
            "No audio"
        } else if self.prefs.mods.auto {
            "Autoplay"
        } else if self.start > 0 {
            "Start practice"
        } else {
            "Play"
        };
        let practice = if self.start > 0 {
            clock(self.start as f32)
        } else {
            "Practice".into()
        };
        b(
            d,
            X,
            611.,
            201.,
            72.,
            &practice,
            self.start > 0 && !broken,
            if broken {
                Action::None
            } else {
                Action::Options(Section::Practice)
            },
        );
        b(
            d,
            890.,
            611.,
            374.,
            72.,
            launch,
            playable && !self.start_pending,
            if playable {
                Action::Start
            } else {
                Action::None
            },
        );
    }

    // Keep the selected song readable on a flat monitor. Each summary
    // opens the same set of controls used on the left in the headset.
    fn setup_shortcuts(&mut self, b: &mut Button<'_>) {
        let d = &mut self.draw;
        let x = -409.;
        let w = 286.;
        line(d, x + 10., 32., 28., w - 20., LILAC, "Setup");
        let labels = self.prefs.mods.labels();
        for (y, h, action, icon, title) in [
            (
                78.,
                252.,
                Action::Wing(Wing::Mods),
                Icon::Sliders,
                "Modifiers",
            ),
            (342., 120., Action::Wing(Wing::Player), Icon::User, "Player"),
            (
                474.,
                90.,
                Action::Wing(Wing::Sabers),
                Icon::Sabers,
                "Sabers",
            ),
            (576., 52., Action::Wing(Wing::Colors), Icon::Grid, "Colors"),
            (636., 52., Action::Options(Section::Hud), Icon::Edit, "HUD"),
        ] {
            b(d, x, y, w, h, "", false, action);
            let cy = y + if h < 60. { h * 0.5 } else { 34. };
            icon.draw(d, x + 31., cy, 28., LILAC);
            line(d, x + 61., cy - 16., 27., 188., WHITE, title);
            Icon::Right.draw(d, x + w - 26., cy, 22., MUTED);
        }
        let defaults = Mods::default().labels();
        for (i, (key, index)) in [("Speed", 0), ("Energy", 1), ("Visibility", 2), ("Mode", 8)]
            .into_iter()
            .enumerate()
        {
            let y = 136. + i as f32 * 35.;
            let color = if labels[index] == defaults[index] {
                WHITE
            } else {
                GREEN
            };
            let value = labels[index].replace('-', "−");
            line(d, x + 17., y, 21., 90., MUTED, key);
            let h = (156. / d.measure(&value, 1.).max(1.)).min(22.);
            let width = d.measure(&value, h);
            line(d, x + w - 18. - width, y, h, width + 3., color, &value);
        }
        rect(d, x + 17., 278., w - 34., 2., 0.008, EDGE);
        line(d, x + 17., 294., 21., 165., MUTED, "Multiplier");
        mid(
            d,
            x + 178.,
            290.,
            27.,
            98.,
            GREEN,
            &format!("{}%", self.prefs.mods.factor(false)),
        );
        line(d, x + 20., 398., 22., w - 38., MUTED, self.hsv.name());
        line(
            d,
            x + 20.,
            429.,
            21.,
            w - 38.,
            MUTED,
            if self.record {
                "Recording enabled"
            } else {
                "Recording disabled"
            },
        );
        line(d, x + 20., 530., 22., w - 38., MUTED, self.saber.name());
    }
    fn left_wing(&mut self, b: &mut Button<'_>, left: f32) {
        let d = &mut self.draw;
        let pitch = if self.vr { 192. } else { 162. };
        if !self.vr {
            b(d, left + 820., 19., 130., 60., "Back", false, Action::Back);
        }
        for (i, (name, tab)) in [
            ("Modifiers", Wing::Mods),
            ("Player", Wing::Player),
            ("Sabers", Wing::Sabers),
            ("Colors", Wing::Colors),
        ]
        .into_iter()
        .enumerate()
        {
            b(
                d,
                left + i as f32 * pitch,
                19.,
                pitch - 10.,
                60.,
                name,
                self.library.wing == tab,
                Action::Wing(tab),
            );
        }
        // The HUD editor needs the whole view, so this opens it directly.
        b(
            d,
            left + 4. * pitch,
            19.,
            pitch - 10.,
            60.,
            "HUD",
            false,
            Action::Options(Section::Hud),
        );
        match self.library.wing {
            Wing::Mods => {
                let m = self.prefs.mods;
                for (row, (name, value, choices)) in [
                    (
                        "Speed",
                        m.speed,
                        [
                            ("Normal", ""),
                            ("Faster", "+8%"),
                            ("Super fast", "+10%"),
                            ("Slower", "−30%"),
                        ],
                    ),
                    (
                        "Energy",
                        m.life,
                        [
                            ("Normal", ""),
                            ("No fail", "−50% at zero energy"),
                            ("One life", ""),
                            ("Four lives", ""),
                        ],
                    ),
                    (
                        "Visibility",
                        m.vision,
                        [
                            ("Normal", ""),
                            ("Fade", "+7%"),
                            ("Ghost", "+11%"),
                            ("No arrows", "−30%"),
                        ],
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 104. + row as f32 * 85.;
                    label(d, left + 4., y + 17., 26., 150., LILAC, name);
                    for (i, (name, change)) in choices.into_iter().enumerate() {
                        let x = left + 158. + 200. * i as f32;
                        let on = value == i;
                        b(d, x, y, 192., 65., "", on, Action::ModChoice(row, i));
                        let top = if change.is_empty() { 20. } else { 9.5 };
                        let tint = if on { GREEN } else { WHITE };
                        mid(d, x, y + top, 23., 192., tint, name);
                        if !change.is_empty() {
                            mid(d, x, y + 36.5, 17., 192., change_tint(change), change);
                        }
                    }
                }
                rect(d, left, 366., LW, 2., -0.005, EDGE);
                for (i, (name, change, on)) in [
                    ("No bombs", "−10%", m.no_bombs),
                    ("No walls", "−5%", m.no_walls),
                    ("Strict angles", "", m.strict),
                    ("Small notes", "", m.small),
                    ("Pro hitboxes", "", m.pro),
                    ("Autoplay", "", m.auto),
                ]
                .into_iter()
                .enumerate()
                {
                    let x = left + (i % 3) as f32 * 320.;
                    let y = 390. + (i / 3) as f32 * 91.;
                    b(d, x, y, 310., 76., "", on, Action::Mod(i + 3));
                    round(
                        d,
                        x + 20.,
                        y + 23.,
                        30.,
                        30.,
                        7.,
                        0.009,
                        if on { GREEN } else { QUIET },
                    );
                    if on {
                        Icon::Check.draw(d, x + 35., y + 38., 24., INK);
                    } else {
                        round(d, x + 22., y + 25., 26., 26., 5., 0.011, SURFACE);
                    }
                    line(
                        d,
                        x + 66.,
                        y + 24.5,
                        25.,
                        237.,
                        if on { GREEN } else { WHITE },
                        name,
                    );
                    if !change.is_empty() {
                        let w = d.measure(change, 20.);
                        let tint = change_tint(change);
                        line(d, x + 290. - w, y + 27., 20., w + 3., tint, change);
                    }
                }
                let active = m.labels() != Mods::default().labels();
                round(d, left, 591., 630., 73., 14., -0.002, SLAB);
                line(
                    d,
                    left + 24.,
                    614.,
                    25.,
                    360.,
                    MUTED,
                    if m.auto {
                        "Autoplay"
                    } else {
                        "Score multiplier"
                    },
                );
                let total = format!("{}%", m.factor(false));
                let w = d.measure(&total, 38.);
                line(
                    d,
                    left + 606. - w,
                    607.,
                    38.,
                    w + 4.,
                    if active { GREEN } else { WHITE },
                    &total,
                );
                b(
                    d,
                    left + 640.,
                    591.,
                    310.,
                    73.,
                    "Reset",
                    false,
                    if active {
                        Action::ResetMods
                    } else {
                        Action::None
                    },
                );
            }
            Wing::Player => {
                let p = &self.prefs;
                for (i, title, value, a) in [
                    (
                        0,
                        "Controller offsets",
                        if self.controllers.draft.enabled {
                            "Custom"
                        } else {
                            "Default"
                        },
                        Action::Controllers,
                    ),
                    (
                        1,
                        "Hit score profile",
                        self.hsv.name(),
                        Action::Equipment(Equipment::Hsv),
                    ),
                ] {
                    let y = 96. + i as f32 * 74.;
                    b(d, left, y, LW, 64., "", false, a);
                    line(d, left + 22., y + 17., 27., 395., WHITE, title);
                    let shown = fit(d, value, 24., 440.);
                    let w = d.measure(&shown, 24.);
                    line(d, left + LW - w - 67., y + 19., 24., w + 4., GREEN, &shown);
                    Icon::Right.draw(d, left + LW - 31., y + 32., 29., MUTED);
                }
                rect(d, left, 251., LW, 2., 0., EDGE);
                options::note_size_row(d, b, left, 268., LW, p.note_size);
                toggle(
                    d,
                    b,
                    [left, 333., 644., 64.],
                    "Controller haptics",
                    p.haptics,
                    Action::Set(Setting::Haptics),
                );
                b(
                    d,
                    left + 658.,
                    333.,
                    292.,
                    64.,
                    "Test",
                    false,
                    if p.haptics {
                        Action::Set(Setting::TestHaptic)
                    } else {
                        Action::None
                    },
                );
                rect(d, left, 414., LW, 2., 0., EDGE);
                let song = self.filter.get(self.sel).map(|&i| &self.songs[i]);
                let (profile, rate) = (self.placement.0, p.mods.rate());
                let jump = song.and_then(|s| options::Jump::of(s, self.diff, profile, rate));
                options::jump_rows(d, b, left, 431., jump, p);
                rect(d, left, 573., LW, 2., 0., EDGE);
                toggle(
                    d,
                    b,
                    [left, 590., 308., 76.],
                    "Left handed",
                    p.left_handed,
                    Action::Set(Setting::LeftHanded),
                );
                let rules = format!("{} rules", crate::map::lanes::NEWER);
                let area = [left + 321., 590., 308., 76.];
                if song.is_some_and(|s| s.needs_newer(self.diff)) {
                    locked_toggle(d, b, area, &rules);
                } else {
                    let press = Action::Set(Setting::NewerRules);
                    toggle(d, b, area, &rules, p.newer, press);
                }
                toggle(
                    d,
                    b,
                    [left + 642., 590., 308., 76.],
                    "Record replays",
                    self.record,
                    Action::Record,
                );
            }
            Wing::Sabers => self.saber_wing(b, left, LW),
            Wing::Colors => self.prefs.colors.menu(d, b, left),
        }
    }
}
