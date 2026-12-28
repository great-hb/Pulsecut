use super::*;

#[derive(Clone, Copy)]
pub(in crate::app) enum BrowseAction {
    Open(Drawer),
    Filter(usize, usize),
    ResetFilters,
    ClearAll,
    List(Option<usize>),
    NewList,
    ToggleSong(usize),
    Original,
}
use library::{COLS, GRID_END, GRID_ROWS, GRID_STEP, GRID_TOP, STRIP};

const ORDER: [usize; 19] = [
    0, 7, 8, 1, 3, 4, 2, 9, 10, 15, 16, 17, 11, 12, 18, 5, 13, 14, 6,
];
impl App {
    pub(in crate::app) fn create_playlist(&mut self, title: &str) -> Result<()> {
        self.sort_data.add_list(
            &playlist_base().join("PulsecutPlaylists"),
            &self.songs,
            title,
            self.filter.get(self.sel).copied(),
        )?;
        if let Some(i) = &mut self.library.filters.playlist {
            *i += 1;
        }
        self.library.playlist_top = 0.;
        self.library.playlist_range(self.sort_data.list_count());
        Ok(())
    }
    pub(in crate::app) fn browse_action(&mut self, action: BrowseAction) {
        use BrowseAction::*;
        match action {
            Open(which) => {
                self.library.drawer = (self.library.drawer != Some(which)).then_some(which);
                self.library.playlist_range(self.sort_data.list_count());
            }
            Filter(row, col) => {
                self.library.filters.choices[row] = col;
                self.filter_in_place();
            }
            ResetFilters => {
                self.library.filters.choices = [0; 7];
                self.filter_in_place();
            }
            ClearAll => {
                self.library.filters = Filters::default();
                self.library.drawer = None;
                self.query.clear();
                self.favorites_only = false;
                self.refilter();
            }
            List(index) => self.collection(index, false),
            NewList => self.open_keyboard(Input::Playlist),
            ToggleSong(index) => {
                if let Some(&id) = self.filter.get(self.sel) {
                    if let Err(e) = self.sort_data.toggle(&self.songs, index, id) {
                        self.error = format!("Could not update playlist. {e}");
                    } else if self.library.filters.playlist == Some(index) {
                        self.filter_in_place();
                    }
                }
            }
            Original => {
                self.library.filters.native = true;
                self.library.filters.reverse_playlist = false;
                self.library.drawer = None;
                self.reorder();
            }
        }
    }
    pub(in crate::app) fn collection(&mut self, index: Option<usize>, favorites: bool) {
        self.library.drawer = None;
        let current = self.library.filters.playlist;
        if (current, self.favorites_only) == (index, favorites)
            && self.query.is_empty()
            && !self.library.filters.active()
        {
            self.library.reveal(self.sel, self.filter.len());
            return;
        }
        self.query.clear();
        self.favorites_only = favorites;
        self.library.filters = Filters {
            playlist: index,
            native: index.is_some(),
            ..Default::default()
        };
        if let Some(i) = index {
            let row = i / COLS;
            self.library.playlist_top = self
                .library
                .playlist_top
                .clamp(row.saturating_sub(GRID_ROWS - 1) as f32, row as f32);
            self.library.playlist_range(self.sort_data.list_count());
        }
        self.refilter();
    }
    pub(in crate::app) fn reorder(&mut self) {
        let old = self.filter.get(self.sel).copied();
        self.sort_songs();
        self.sel = self
            .filter
            .iter()
            .enumerate()
            .position(|(n, &id)| {
                Some(id) == old
                    && self
                        .sort_data
                        .accuracy_row(n)
                        .is_none_or(|(j, _)| j == self.diff)
            })
            .or_else(|| self.filter.iter().position(|&id| Some(id) == old))
            .unwrap_or(0);
        if let Some((j, _)) = self.sort_data.accuracy_row(self.sel) {
            if self.diff != j {
                self.diff = j;
                self.read_chart();
            }
        }
        self.library.reveal(self.sel, self.filter.len());
    }
    pub(in crate::app) fn filter_in_place(&mut self) {
        let old = self.filter.get(self.sel).copied();
        self.build_filter();
        if let Some(pos) = self.filter.iter().position(|&id| Some(id) == old) {
            self.sel = pos;
            let id = self.filter[pos];
            let song = &self.songs[id];
            if let Some((j, _)) = self.sort_data.accuracy_row(pos) {
                if self.diff != j {
                    self.diff = j;
                    self.read_chart();
                }
            } else if !self.library.filters.matches_diff(&song.diffs[self.diff]) {
                self.diff =
                    SortData::preferred(song, &self.library.filters, &self.prefs.last_chart);
                self.read_chart();
            }
            self.library.reveal(pos, self.filter.len());
        } else {
            self.library.top = 0.;
            self.select(0);
        }
    }
    pub(in crate::app) fn toggle_sort(&mut self) {
        if self.library.drawer == Some(Drawer::Sort) {
            self.library.drawer = None;
            return;
        }
        self.library.drawer = Some(Drawer::Sort);
        let selected = if self.library.filters.native {
            SORTS.len()
        } else {
            ORDER.iter().position(|&i| i == self.sort).unwrap_or(0)
        };
        self.library.sort_top = selected.saturating_sub(library::SORT_ROWS - 1) as f32;
    }

    pub(in crate::app::browser) fn sort_popup(&mut self, b: &mut Button<'_>) {
        use library::{SORT_END, SORT_ROWS, SORT_STEP, SORT_TOP};
        let f = &self.library.filters;
        let offset = self.library.sort_top;
        let first = offset.floor() as usize;
        let count = self.library.sort_count();
        let dragging = self.library.drag.is_some();
        self.draw.menu_overlay(|d| {
            dropdown_surface(d, -64., SORT_TOP - 8., 306., SORT_END - SORT_TOP + 16.);
            for index in first..(first + SORT_ROWS + 1).min(count) {
                let top = SORT_TOP + (index as f32 - offset) * SORT_STEP;
                let high = top.max(SORT_TOP);
                let low = (top + SORT_STEP - 3.).min(SORT_END);
                if low - high < 6. {
                    continue;
                }
                let (label, active, action) = match ORDER.get(index) {
                    Some(&i) => (SORTS[i], !f.native && self.sort == i, Action::ChooseSort(i)),
                    None => (
                        "Playlist order",
                        f.native,
                        Action::Library(BrowseAction::Original),
                    ),
                };
                b(d, -59., high, 252., low - high, "", active, action);
                d.text_band(SORT_TOP, SORT_END, |d| {
                    line(
                        d,
                        -43.,
                        top + 11.,
                        24.,
                        195.,
                        if active { GREEN } else { WHITE },
                        label,
                    );
                });
                if active && top + 12. >= SORT_TOP && top + 37. <= SORT_END {
                    Icon::Check.draw(d, 170., top + 24., 24., GREEN);
                }
            }
            b(
                d,
                194.,
                SORT_TOP,
                46.,
                SORT_END - SORT_TOP,
                "",
                dragging,
                Action::SortRail(offset / (count - SORT_ROWS) as f32),
            );
        });
    }
    pub(in crate::app::browser) fn filter_panel(&mut self, b: &mut Button<'_>) {
        let d = &mut self.draw;
        let f = &self.library.filters;
        line(d, 684., 128., 30., 360., WHITE, "Song filters");
        b(
            d,
            1098.,
            124.,
            165.,
            50.,
            "Clear filters",
            false,
            if f.active() {
                Action::Library(BrowseAction::ResetFilters)
            } else {
                Action::None
            },
        );
        let rows: [(&str, &[&str]); 7] = [
            ("Difficulty", &DIFFICULTIES),
            (
                "Mode",
                &[
                    "Any",
                    "Standard",
                    "1 saber",
                    "Lawless",
                    "No arrows",
                    "90°",
                    "360°",
                    "Other",
                ],
            ),
            (
                "Ranking",
                &[
                    "Any",
                    "SS",
                    "BL",
                    "Either",
                    "SS qualified",
                    "BL qualified",
                    "Unranked",
                    "Curated",
                ],
            ),
            ("Play history", &["Any", "Played", "Unplayed", "Not FC"]),
            ("Duration", &["Any", "< 2 min", "2–4 min", "4+ min"]),
            ("Tempo", &["Any", "< 120", "120–179", "180+ BPM"]),
            (
                "Map features",
                &["Any", "Vivify", "Chroma", "Noodle", "Mapping Ext."],
            ),
        ];
        for (row, (name, values)) in rows.into_iter().enumerate() {
            let y = 174. + row as f32 * 63.;
            line(d, 684., y, 20., 560., MUTED, name);
            // Share the spare space after measuring names so Standard and No arrows fit.
            let measured = matches!(row, 1 | 2);
            let size = if measured { 16. } else { 18. };
            let total: f32 = values.iter().map(|v| d.measure(v, size)).sum();
            let padding = (590. - total) / values.len() as f32;
            let mut x = 680.;
            for (col, &label) in values.iter().enumerate() {
                let step = if measured {
                    d.measure(label, size) + padding
                } else {
                    590. / values.len() as f32
                };
                b(
                    d,
                    x,
                    y + 23.,
                    step - 6.,
                    37.,
                    label,
                    f.choices[row] == col,
                    Action::Library(BrowseAction::Filter(row, col)),
                );
                x += step;
            }
        }
        b(d, 680., 620., 584., 60., "Done", true, Action::CloseSort);
    }
    pub(in crate::app::browser) fn playlist_bar(&mut self, b: &mut Button<'_>, cursor: (f32, f32)) {
        use BrowseAction::*;
        let d = &mut self.draw;
        let lists = &self.sort_data.lists;
        let current = self.library.filters.playlist;
        let first = self.library.playlist_first();
        let gallery = self.library.drawer == Some(Drawer::Playlists);
        let mut tip = None;
        if !gallery {
            b(
                d,
                -68.,
                14.,
                162.,
                68.,
                "All songs",
                current.is_none() && !self.favorites_only,
                Action::Library(List(None)),
            );
            b(
                d,
                99.,
                14.,
                172.,
                68.,
                "Favorites",
                self.favorites_only,
                Action::OnlyFavorites,
            );

            for (i, list) in lists.iter().enumerate().skip(first).take(STRIP) {
                let x = 293. + (i - first) as f32 * 96.;
                let active = current == Some(i);
                b(
                    d,
                    x,
                    6.,
                    85.,
                    85.,
                    "",
                    active,
                    Action::Library(List(Some(i))),
                );
                draw_art(d, &self.covers, list, x + 6., 12., 73.);
                if active {
                    round(d, x, 91., 85., 4., 2., 0.007, GREEN);
                }
                if (x..x + 85.).contains(&cursor.0) && (6. ..91.).contains(&cursor.1) {
                    tip = Some((x + 42.5, list));
                }
            }
            if lists.is_empty() {
                // With no covers yet, put the two useful actions within reach.
                // A folder without songs already offers its own folder picker.
                if !self.songs.is_empty() {
                    b(
                        d,
                        792.,
                        15.,
                        230.,
                        67.,
                        "Open library",
                        false,
                        Action::SongFolders,
                    );
                }
                b(
                    d,
                    1034.,
                    15.,
                    232.,
                    67.,
                    "New playlist",
                    false,
                    Action::Library(NewList),
                );
            } else {
                b(
                    d,
                    1078.,
                    15.,
                    188.,
                    67.,
                    "Playlists",
                    false,
                    Action::Library(Open(Drawer::Playlists)),
                );
            }
        } else {
            let song = self.filter.get(self.sel).copied();
            Icon::List.draw(d, -38., 48., 34., GREEN);
            line(d, -5., 26., 35., 236., WHITE, "Playlists");
            if self.library.playlist_max > 0. {
                b(
                    d,
                    1216.,
                    GRID_TOP,
                    56.,
                    GRID_END - GRID_TOP,
                    "",
                    self.library.drag.is_some(),
                    Action::Rail(self.library.playlist_top / self.library.playlist_max),
                );
            }
            b(
                d,
                886.,
                17.,
                232.,
                62.,
                "New playlist",
                false,
                Action::Library(NewList),
            );
            b(d, 1130., 17., 132., 62., "Back", false, Action::CloseSort);
            if lists.is_empty() {
                Icon::List.draw(d, 600., 345., 68., GREEN);
                mid(d, 0., 402., 30., 1200., WHITE, "No playlists yet");
                mid(
                    d,
                    0.,
                    450.,
                    23.,
                    1200.,
                    MUTED,
                    "Choose New playlist to start one with the selected song.",
                );
            }
            let pitch = if self.library.playlist_max > 0. {
                427.
            } else {
                447.
            };
            for (i, list) in lists
                .iter()
                .enumerate()
                .skip(first)
                .take(COLS * (GRID_ROWS + 1))
            {
                let x = -62. + (i % COLS) as f32 * pitch;
                let y = GRID_TOP + ((i / COLS) as f32 - self.library.playlist_top) * GRID_STEP;
                let hi = y.max(GRID_TOP);
                let lo = (y + 274.).min(GRID_END);
                if lo - hi < 8. {
                    continue;
                }
                let width = pitch - 18.;
                let active = current == Some(i);
                b(
                    d,
                    x,
                    hi,
                    width,
                    lo - hi,
                    "",
                    active,
                    Action::Library(List(Some(i))),
                );
                draw_art(d, &self.covers, list, x + width * 0.5 - 99., y + 11., 198.);
                let size = ((width - 18.) / d.measure(&list.title, 1.).max(1.)).clamp(20., 25.);
                let count = if list.positions.len() == list.total {
                    match list.total {
                        1 => "1 song".to_owned(),
                        n => format!("{n} songs"),
                    }
                } else {
                    format!("{} of {} installed", list.positions.len(), list.total)
                };
                d.text_band(GRID_TOP, GRID_END, |d| {
                    mid(
                        d,
                        x + 7.,
                        y + 212.,
                        size,
                        width - 14.,
                        if active { GREEN } else { WHITE },
                        &list.title,
                    );
                    mid(d, x + 7., y + 244., 20., width - 14., MUTED, &count);
                });
                if let Some(id) =
                    song.filter(|_| list.editable() && y + 12. >= GRID_TOP && y + 68. <= GRID_END)
                {
                    let member = list.positions.contains_key(&id);
                    b(
                        d,
                        x + width - 66.,
                        y + 12.,
                        52.,
                        56.,
                        if member { "−" } else { "+" },
                        member,
                        Action::Library(ToggleSong(i)),
                    );
                }
            }
            if let Some(id) = song.filter(|_| lists.iter().any(|p| p.editable())) {
                line(
                    d,
                    512.,
                    18.,
                    19.,
                    356.,
                    MUTED,
                    "Add or remove selected song",
                );
                line(d, 512., 44., 23., 356., WHITE, &self.songs[id].title);
            }
        }
        if let Some((center, list)) = tip {
            let w = (d.measure(&list.title, 23.) + 40.).min(553.);
            let x = (center - w * 0.5).min(1275. - w);
            d.menu_overlay(|d| {
                round(d, x, 94., w, 48., 10., 0., [0.10, 0.21, 0.29, 1.]);
                mid(d, x + 5., 104., 23., w - 10., WHITE, &list.title);
            });
        }
    }
}

fn draw_art(
    d: &mut Draw,
    cache: &crate::covers::Covers,
    list: &playlists::Playlist,
    x: f32,
    y: f32,
    size: f32,
) {
    let (top, bottom) = if size > 100. {
        (GRID_TOP, GRID_END)
    } else {
        (0., 100.)
    };
    let hi = y.max(top);
    let lo = (y + size).min(bottom);
    if lo <= hi {
        return;
    }
    if let Some(slot) = list.artwork.as_deref().and_then(|p| cache.slot(p)) {
        let part = [(hi - y) / size, (lo - y) / size];
        d.image_slice(slot, [x, y, size, size], part, corner(size));
    } else {
        d.band(top, bottom, |d| {
            gradient(
                d,
                [x, y, size, size],
                corner(size),
                0.008,
                [0.15, 0.21, 0.41, 1.],
                [0.04, 0.32, 0.38, 1.],
            );
            Icon::List.draw(d, x + size * 0.5, y + size * 0.5, size * 0.46, WHITE);
        });
    }
}
