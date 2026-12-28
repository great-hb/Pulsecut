use super::*;
const SORT: &[&str] = &[
    "Newest upload",
    "Oldest upload",
    "Ranked date",
    "Most stars",
    "Least stars",
    "Best rated",
    "Worst rated",
];
/// BeatSaver's tags with the names its site shows.
const GENRES: &[(&str, &str)] = &[
    ("electronic", "Electronic"),
    ("pop", "Pop"),
    ("rock", "Rock"),
    ("j-pop", "J-Pop"),
    ("video-game-soundtrack", "Video Game"),
    ("dance", "Dance"),
    ("anime", "Anime"),
    ("hip-hop-rap", "Hip Hop & Rap"),
    ("comedy-meme", "Comedy & Meme"),
    ("alternative", "Alternative"),
    ("metal", "Metal"),
    ("hardcore", "Hardcore"),
    ("dubstep", "Dubstep"),
    ("k-pop", "K-Pop"),
    ("indie", "Indie"),
    ("tv-movie-soundtrack", "TV & Film"),
    ("vocaloid", "Vocaloid"),
    ("speedcore", "Speedcore"),
    ("techno", "Techno"),
    ("house", "House"),
    ("instrumental", "Instrumental"),
    ("drum-and-bass", "Drum and Bass"),
    ("j-rock", "J-Rock"),
    ("classical-orchestral", "Classical & Orchestral"),
    ("ambient", "Ambient"),
    ("folk-acoustic", "Folk & Acoustic"),
    ("funk-disco", "Funk & Disco"),
    ("punk", "Punk"),
    ("kids-family", "Kids & Family"),
    ("rb", "R&B"),
    ("soul", "Soul"),
    ("trance", "Trance"),
    ("swing", "Swing"),
    ("poodle", "Poodle"),
    ("nightcore", "Nightcore"),
    ("jazz", "Jazz"),
    ("holiday", "Holiday"),
    ("ai", "AI"),
];
/// Choices from here on belong to For you and are not sent with a search.
pub(super) const PICKS: usize = 22;
pub(super) const LABELS: [&str; PICKS + 4] = [
    "Sort by",
    "Downloaded",
    "Local score",
    "Ranked status",
    "Characteristic",
    "Difficulty",
    "Requires",
    "Curated only",
    "Verified only",
    "Stars from",
    "Length min",
    "Length max",
    "NJS min",
    "NJS max",
    "NPS min",
    "NPS max",
    "Stars min",
    "Stars max",
    "Rating min",
    "Votes min",
    "Since",
    "Map style",
    "Leaderboard",
    "Challenge",
    "History",
    "Style",
];
pub(super) const MAX: [usize; PICKS + 4] = [
    6, 2, 2, 6, 8, 5, 5, 1, 1, 1, 80, 80, 80, 80, 60, 60, 125, 125, 100, 200, 107, 7, 1, 4, 1, 2,
];
/// Lower limits, each followed by the upper limit of the same range.
pub(super) const RANGES: [(usize, &str); 4] = [
    (16, "Stars"),
    (14, "Notes per second"),
    (12, "Note jump speed"),
    (10, "Length"),
];
/// Whether a choice is an upper limit. Zero leaves it open.
fn upper(i: usize) -> bool {
    matches!(i, 11 | 13 | 15 | 17)
}
/// A range in words, or nothing while both ends are open.
pub(super) fn range(v: &[usize; 22], lo: usize) -> Option<String> {
    let hi = lo + 1;
    Some(match (v[lo], v[hi]) {
        (0, 0) => return None,
        (a, 0) => format!("From {}", value(lo, a)),
        (0, b) => format!("Up to {}", value(hi, b)),
        (a, b) => format!("{} to {}", value(lo, a), value(hi, b)),
    })
}
/// A slider with a handle for each end of a range.
pub(super) fn span(b: &mut Button<'_>, d: &mut Draw, v: &[usize; 22], lo: usize, at: [f32; 4]) {
    let place = |i: usize| v[i] as f32 / MAX[i] as f32;
    let high = if v[lo + 1] == 0 { 1. } else { place(lo + 1) };
    let slide = Action::Track(Track::Range(lo, place(lo)), high);
    b(d, at[0], at[1], at[2], at[3], "", false, slide);
}
pub(super) fn value(i: usize, v: usize) -> String {
    let opts: &[&str] = match i {
        0 => SORT,
        1 => &["All", "Hide saved", "Only saved"],
        2 => &["All", "Hide passed", "Only passed"],
        3 => &[
            "All maps",
            "SS ranked",
            "BL ranked",
            "SS qualified",
            "BL qualified",
            "SS or BL ranked",
            "SS or BL qualified",
        ],
        4 => &[
            "Any",
            "Custom",
            "Standard",
            "One saber",
            "No arrows",
            "90 degree",
            "360 degree",
            "Lightshow",
            "Lawless",
        ],
        5 => &["Any", "Easy", "Normal", "Hard", "Expert", "Expert+"],
        6 => &[
            "Any",
            "Noodle Extensions",
            "Mapping Extensions",
            "Chroma",
            "Cinema",
            "Vivify",
        ],
        7 | 8 => &["Off", "On"],
        9 => &["ScoreSaber", "BeatLeader"],
        21 => &[
            "Any",
            "Accuracy",
            "Balanced",
            "Challenge",
            "Dance",
            "Fitness",
            "Speed",
            "Tech",
        ],
        22 => &["BeatLeader", "ScoreSaber"],
        23 => &["2 stars", "4 stars", "6 stars", "8 stars", "10 stars"],
        24 => &["All maps", "New to me"],
        25 => &["Balanced", "Tech", "Pass"],
        _ => {
            return match i {
                _ if v == 0 => "Any".into(),
                10 | 11 => format!("{}:{:02}", v / 4, v % 4 * 15),
                12..=15 => format!("{:.1}", v as f32 / 2.),
                16 | 17 => format!("{:.1}", v as f32 / 5.),
                18 => format!("{v}%"),
                19 => v.to_string(),
                _ => format!("{} {}", MONTHS[v % 12], 2018 + v / 12),
            }
        }
    };
    opts[v].into()
}
/// Everything a saved preset restores. The choices, the genres and the uploaders.
pub(super) type Preset = (
    [usize; 22],
    std::collections::BTreeMap<String, usize>,
    String,
);
/// What a preset asks for, as a name and a value for each line.
fn summary((v, genres, uploader): &Preset) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for i in [3, 5, 4, 21, 6, 1, 2] {
        if v[i] > 0 {
            out.push((LABELS[i], value(i, v[i])));
        }
    }
    for (lo, name) in RANGES {
        if let Some(text) = range(v, lo) {
            out.push((name, text));
        }
    }
    for (i, name) in [(18, "Rating"), (19, "Votes")] {
        if v[i] > 0 {
            out.push((name, format!("From {}", value(i, v[i]))));
        }
    }
    if v[20] > 0 {
        out.push(("Uploaded since", value(20, v[20])));
    }
    for i in [7, 8] {
        if v[i] > 0 {
            out.push((LABELS[i], value(i, v[i])));
        }
    }
    for (state, name) in [(1, "Genres"), (2, "Without genres")] {
        let names: Vec<_> = GENRES
            .iter()
            .filter(|(tag, _)| genres.get(*tag) == Some(&state))
            .map(|&(_, name)| name)
            .collect();
        if !names.is_empty() {
            out.push((name, names.join(", ")));
        }
    }
    let names = uploader.trim();
    if let Some(names) = names.strip_prefix('!') {
        out.push(("Without uploader", names.trim().into()));
    } else if !names.is_empty() {
        out.push(("Uploader", names.into()));
    }
    for i in [9, 0] {
        if v[i] > 0 {
            out.push((LABELS[i], value(i, v[i])));
        }
    }
    out
}
#[test]
fn range_limits_stop_at_each_other() {
    let mut a = Discover {
        panel: 1,
        ..Default::default()
    };
    a.slide(17, 0.4);
    a.slide(16, 0.9);
    assert_eq!(a.advanced[16..18], [50, 50]);
    a.slide(17, 0.);
    assert_eq!(a.advanced[16..18], [50, 50]);
    // The right end takes the upper limit away, and so does one step past it.
    a.slide(17, 1.);
    assert_eq!(a.advanced[16..18], [50, 0]);
    for (op, limit) in [
        ("inc", 0),
        ("dec", 125),
        ("dec", 124),
        ("inc", 125),
        ("inc", 0),
    ] {
        a.filter_action(op, 17);
        assert_eq!(a.advanced[16..18], [50, limit]);
    }
    a.slide(16, 0.);
    a.filter_action("dec", 16);
    assert_eq!(a.advanced, [0; 22]);
}
impl Discover {
    /// Whether anything narrows the search. The order of the songs and the
    /// source of their stars do not.
    pub(super) fn filtered(&self) -> bool {
        let narrows = |(i, &v): (usize, &usize)| v != 0 && !matches!(i, 0 | 9);
        self.advanced.iter().enumerate().any(narrows)
            || !self.genres.is_empty()
            || !self.uploader.trim().is_empty()
    }
    /// The position of a choice in its list.
    pub(super) fn chosen(&self, i: usize) -> usize {
        if i < PICKS {
            self.advanced[i]
        } else {
            self.filters[i - PICKS + 3]
        }
    }
    pub(in crate::app) fn slide(&mut self, i: usize, f: f32) {
        let shown = match self.panel {
            0 => 12..18,
            1 => 10..21,
            _ => return,
        };
        if !shown.contains(&i) {
            return;
        }
        let v = &mut self.advanced;
        let n = (f * MAX[i] as f32).round() as usize;
        // A handle stops at the other one, and the right end means no limit.
        v[i] = if upper(i) {
            let n = n.max(v[i - 1]).max(1);
            if n < MAX[i] {
                n
            } else {
                0
            }
        } else if i < 18 && v[i + 1] != 0 {
            n.min(v[i + 1])
        } else {
            n
        };
        if self.panel == 0 {
            self.delay();
        }
    }
    fn limit_range(&mut self, i: usize) {
        if (10..18).contains(&i) {
            let lo = i & !1;
            if self.advanced[lo + 1] != 0 && self.advanced[lo] > self.advanced[lo + 1] {
                self.advanced[i ^ 1] = self.advanced[i];
            }
        }
    }
    pub(in crate::app) fn input(&mut self) -> &mut String {
        if self.panel == 1 {
            &mut self.uploader
        } else {
            &mut self.query
        }
    }
    fn preset(i: usize) -> PathBuf {
        base().join(format!("discover-preset-{}.json", i + 1))
    }
    fn read_preset(i: usize) -> Option<Preset> {
        let saved: Preset = serde_json::from_slice(&std::fs::read(Self::preset(i)).ok()?).ok()?;
        let known = saved.0.iter().zip(MAX).all(|(&v, max)| v <= max);
        known.then_some(saved)
    }
    pub(super) fn filter_action(&mut self, op: Op, i: usize) -> bool {
        match op {
            "options" => {
                self.picker = if self.picker == Some(i) {
                    None
                } else {
                    Some(i)
                }
            }
            "dismiss" => self.picker = None,
            "side" => self.side = i,
            "choice" => {
                if let Some(k) = self.picker.take() {
                    if k >= PICKS {
                        self.filters[k - PICKS + 3] = i;
                        self.due = Some(Instant::now());
                        return true;
                    }
                    self.advanced[k] = i;
                    if k == 3 && (1..=4).contains(&i) {
                        self.advanced[9] = (i - 1) % 2;
                    }
                    if k == 9 && self.advanced[3] <= 4 {
                        self.advanced[3] = 0;
                    }
                    self.delay();
                }
            }
            "panel" => {
                if i == 3 {
                    self.origin = self.panel;
                    self.presets = std::array::from_fn(Self::read_preset);
                }
                self.panel = i;
            }
            "back" if self.panel == 3 => self.panel = self.origin,
            "back" if self.panel == 2 => self.panel = 1,
            "back" | "go" if self.panel == 1 => {
                self.panel = 0;
                self.delay();
            }
            "reset" => {
                self.advanced = [0; 22];
                self.genres.clear();
                self.uploader.clear();
                if self.panel == 0 {
                    self.delay();
                }
            }
            "genre" => {
                let key = GENRES[i].0;
                let v = self.genres.get(key).copied().unwrap_or(0);
                if v == 2 {
                    self.genres.remove(key);
                } else {
                    self.genres.insert(key.into(), v + 1);
                }
            }
            "inc" | "dec" => {
                // Above the highest limit there is none, and nothing wraps around.
                self.advanced[i] = match (self.advanced[i], op == "inc", upper(i)) {
                    (0, true, true) => 0,
                    (0, false, true) => MAX[i],
                    (v, true, true) => (v + 1) % (MAX[i] + 1),
                    (v, false, true) => (v - 1).max(1),
                    (v, true, false) => (v + 1).min(MAX[i]),
                    (v, false, false) => v.saturating_sub(1),
                };
                self.limit_range(i);
            }
            "toggle" => {
                self.advanced[i] ^= 1;
                self.delay();
            }
            "savepreset" => {
                let data = json!([self.advanced, self.genres, self.uploader]);
                if std::fs::write(Self::preset(i), data.to_string()).is_ok() {
                    self.presets[i] = Self::read_preset(i);
                }
            }
            "loadpreset" => {
                if let Some((v, genres, uploader)) = self.presets[i].clone() {
                    self.advanced = v;
                    self.genres = genres;
                    self.uploader = uploader;
                    self.panel = self.origin;
                    if self.panel == 0 {
                        self.delay();
                    }
                }
            }
            _ => return false,
        }
        true
    }
    pub(super) fn filter_menu(&self, d: &mut Draw, b: &mut Button<'_>) {
        let act = Action::Discover;
        let title = match self.panel {
            2 => "Song genres",
            3 => "Filter presets",
            _ => "Search filters",
        };
        line(d, -390., -129., 40., 430., WHITE, title);
        if self.panel != 1 {
            b(d, 1400., -137., 190., 64., "Back", false, act("back", 0));
        }
        if self.panel == 2 {
            line(
                d,
                305.,
                -120.,
                23.,
                680.,
                MUTED,
                "Press once to include, twice to exclude, a third time to clear",
            );
            card(d, -390., 1980., GREEN);
            for (i, &(tag, name)) in GENRES.iter().enumerate() {
                let (w, h) = (370., 76.);
                let x = -354. + (i % 5) as f32 * 384.5;
                let y = 17. + (i / 5) as f32 * 100.;
                let (icon, c) = match self.genres.get(tag) {
                    Some(1) => (Some(Icon::Check), GREEN),
                    Some(_) => (Some(Icon::Close), WARN),
                    None => (None, WHITE),
                };
                let included = matches!(icon, Some(Icon::Check));
                b(d, x, y, w, h, "", included, act("genre", i));
                let badge = if icon.is_some() { 36. } else { 0. };
                let left = x + (w - badge - d.measure(name, 26.)) * 0.5;
                if let Some(icon) = icon {
                    icon.draw(d, left + 13., y + h * 0.5, 26., c);
                }
                let top = y + h * 0.5 - 14.;
                line(d, left + badge, top, 26., w - 28. - badge, c, name);
            }
            return;
        }
        if self.panel == 3 {
            let any = self.filtered() || self.advanced != [0; 22];
            let save = |i| {
                if any {
                    act("savepreset", i)
                } else {
                    Action::None
                }
            };
            for (i, preset) in self.presets.iter().enumerate() {
                let x = -390. + (i % 3) as f32 * 668.;
                let y = -40. + (i / 3) as f32 * 454.;
                let tint = [LILAC, GREEN, ACCENT][i % 3];
                library::surface(d, x, y, 644., 436., tint);
                let (x, w) = (x + 36., 572.);
                line(d, x, y + 31., 29., w, tint, &format!("Preset {}", i + 1));
                rect(d, x, y + 82., w, 2., 0., layout::EDGE);
                let Some(preset) = preset else {
                    mid(d, x, y + 193., 25., w, SOFT, "Nothing saved yet");
                    b(
                        d,
                        x,
                        y + 336.,
                        w,
                        64.,
                        "Save current filters",
                        false,
                        save(i),
                    );
                    continue;
                };
                let mut lines = summary(preset);
                let hidden = lines.len().saturating_sub(6);
                if hidden > 0 {
                    lines.truncate(5);
                }
                for (j, (name, text)) in lines.iter().enumerate() {
                    let y = y + 100. + j as f32 * 37.;
                    line(d, x, y, 23., 200., SOFT, name);
                    line(d, x + 205., y, 23., 367., WHITE, text);
                }
                if hidden > 0 {
                    let rest = format!("{} more filters", hidden + 1);
                    line(d, x, y + 285., 23., w, SOFT, &rest);
                }
                b(
                    d,
                    x,
                    y + 336.,
                    280.,
                    64.,
                    "Load",
                    true,
                    act("loadpreset", i),
                );
                b(d, x + 292., y + 336., 280., 64., "Replace", false, save(i));
            }
            return;
        }
        for (x, w, name, on, action) in [
            (818., 172., "Reset", false, act("reset", 0)),
            (1002., 172., "Presets", false, act("panel", 3)),
            (
                1186.,
                172.,
                "Genres",
                !self.genres.is_empty(),
                act("panel", 2),
            ),
            (1370., 220., "Apply filters", true, act("go", 0)),
        ] {
            b(d, x, -137., w, 64., name, on, action);
        }
        for (j, title) in ["Search & charts", "Chart ranges", "Map details"]
            .iter()
            .enumerate()
        {
            let x = -390. + j as f32 * 668.;
            let tint = [LILAC, GREEN, ACCENT][j];
            card(d, x, 644., tint);
            line(d, x + 36., -9., 29., 540., tint, title);
            rect(d, x + 36., 49., 572., 2., 0., layout::EDGE);
        }
        for (j, (lo, name)) in RANGES.into_iter().enumerate() {
            let (x, y) = (314., 78. + j as f32 * 188.);
            line(d, x, y, 24., 572., SOFT, name);
            span(b, d, &self.advanced, lo, [x, y + 32., 572., 54.]);
            for (i, x, open, limit) in [
                (lo, x, "No minimum", "From"),
                (lo + 1, x + 294., "No maximum", "Up to"),
            ] {
                let (text, c) = match self.advanced[i] {
                    0 => (open.into(), SOFT),
                    v => (format!("{limit} {}", value(i, v)), LILAC),
                };
                b(d, x, y + 94., 62., 64., "−", false, act("dec", i));
                mid(d, x + 64., y + 113., 23., 150., c, &text);
                b(d, x + 216., y + 94., 62., 64., "+", false, act("inc", i));
            }
        }
        let columns: [&[usize]; 3] = [&[0, 1, 2, 3, 9, 4, 5, 6], &[], &[21, 7, 8, 18, 19, 20]];
        for (col, items) in columns.into_iter().enumerate() {
            let x = -354. + col as f32 * 668.;
            for (j, &i) in items.iter().enumerate() {
                let y = 78. + j as f32 * 94.;
                line(d, x, y + 19., 24., 199., SOFT, LABELS[i]);
                let v = self.advanced[i];
                if matches!(i, 7 | 8) {
                    let at = [x + 205., y, 367., 64.];
                    toggle(d, b, at, &value(i, v), v == 1, act("toggle", i));
                    continue;
                }
                if !(18..=20).contains(&i) {
                    picker(d, b, self, i, x + 205., y, 367.);
                    continue;
                }
                b(d, x + 205., y, 62., 64., "−", false, act("dec", i));
                b(
                    d,
                    x + 285.,
                    y + 32.,
                    205.,
                    34.,
                    "",
                    false,
                    Action::Track(Track::Catalog(i), v as f32 / MAX[i] as f32),
                );
                let c = if v > 0 { LILAC } else { WHITE };
                mid(d, x + 270., y + 1., 24., 235., c, &value(i, v));
                b(d, x + 510., y, 62., 64., "+", false, act("inc", i));
            }
        }
        line(
            d,
            982.,
            642.,
            20.,
            572.,
            SOFT,
            "Uploaders (comma separated, ! to exclude)",
        );
        b(
            d,
            982.,
            700.,
            572.,
            76.,
            if self.uploader.is_empty() {
                "Any uploader"
            } else {
                &self.uploader
            },
            false,
            Action::Input(keyboard::Input::Search),
        );
    }
}
