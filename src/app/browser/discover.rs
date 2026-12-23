use super::*;
use serde_json::json;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

mod filters;
pub(super) mod layout;
use layout::{card, detail, picker, sidebar, FIELD, LILAC, MINT, SOFT};
const SIZE: usize = 7;
fn artwork(x: &Value) -> &str {
    x["art"].as_str().unwrap_or(field(x, "h"))
}
type Op = &'static str;
#[derive(Default)]
pub(in crate::app) struct Discover {
    pub(in crate::app) open: bool,
    pub(in crate::app) query: String,
    root: PathBuf,
    mode: Op,
    page: usize,
    start: usize,
    top: f32,
    pub(in crate::app) drag: Option<(usize, f32)>,
    art_due: Option<Instant>,
    panel: usize,
    /// The page that opened the presets, which they return to.
    origin: usize,
    presets: [Option<filters::Preset>; 6],
    side: usize,
    pub(in crate::app) picker: Option<usize>,
    advanced: [usize; 22],
    genres: std::collections::BTreeMap<String, usize>,
    uploader: String,
    pub(in crate::app) charts: Scroll,
    sel: usize,
    rows: Vec<Value>,
    more: bool,
    pool: String,
    source: Value,
    status: String,
    seen: Vec<String>,
    filters: [usize; 7],
    due: Option<Instant>,
    pending: Option<(Op, Receiver<Value>)>,
    reload: bool,
    pack: Option<Receiver<Value>>,
    history: Vec<(Op, usize, usize, usize, Vec<Value>, bool, String)>,
}
fn base() -> PathBuf {
    if cfg!(test) {
        return PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    }
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}
fn worker(data: Value) -> Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let run = || -> Option<Value> {
            let mut child = Command::new("python")
                .args(["-I", "-X", "utf8"])
                .arg(base().join("python/discover.py"))
                .creation_flags(0x08000000)
                .stdout(Stdio::piped())
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            child
                .stdin
                .take()?
                .write_all(data.to_string().as_bytes())
                .ok()?;
            let output = child.wait_with_output().ok()?;
            serde_json::from_str(String::from_utf8_lossy(&output.stdout).lines().last()?).ok()
        };
        let _ = tx.send(run().unwrap_or(json!({"error":"Discover worker unavailable"})));
    });
    rx
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
impl Discover {
    pub(in crate::app) fn new(root: PathBuf) -> Self {
        Self {
            root,
            filters: [0, 0, 0, 0, 2, 0, 0],
            ..Default::default()
        }
    }
    pub(in crate::app) fn delay(&mut self) {
        if matches!(self.mode, "pools" | "search") {
            self.due = Some(Instant::now() + Duration::from_millis(350));
        }
    }
    /// The left edge of the clock, clear of the buttons beside it.
    pub(in crate::app) fn clock_left(&self) -> Option<f32> {
        self.open
            .then_some(if self.panel == 1 { 560. } else { 1140. })
    }
    pub(in crate::app) fn quick_filters(&self) -> bool {
        self.open && self.panel == 0
    }
    fn position(&mut self, top: f32) {
        self.top = top.clamp(0., self.rows.len().saturating_sub(SIZE) as f32);
        if self.start != self.top.floor() as usize {
            self.start = self.top.floor() as usize;
            self.art_due = Some(Instant::now() + Duration::from_millis(100));
        }
    }
    pub(in crate::app) fn scroll(&mut self, axis: f32, dt: f32, step: i32) {
        if self.panel != 0 || self.picker.is_some() {
            return;
        }
        let strength = ((axis.abs() - 0.22) / 0.78).clamp(0., 1.);
        let delta = if strength > 0. {
            -axis.signum()
                * dt.min(0.06)
                * (1.5 + 12. * strength * strength + 18.5 * strength.powi(3))
        } else {
            (self.top.round() - self.top) * (1. - (-22. * dt).exp())
        };
        self.position(self.top + delta + step as f32);
    }
    pub(in crate::app) fn begin_drag(&mut self, hand: usize, y: f32) {
        let max = self.rows.len().saturating_sub(SIZE) as f32;
        if max <= 0. {
            return;
        }
        let diff = 131. + 678. * self.top / max - y;
        self.drag = Some((hand, if diff.abs() < 25. { diff } else { 0. }));
        self.drag_to(y)
    }
    pub(in crate::app) fn drag_to(&mut self, y: f32) {
        if let Some((_, offset)) = self.drag {
            self.position((y + offset - 131.) / 678. * self.rows.len().saturating_sub(SIZE) as f32)
        }
    }
    /// Show the charts of the selected song with the chosen one in view.
    fn show_charts(&mut self) {
        let chosen = self.rows.get(self.sel).and_then(|x| {
            let labels = x["labels"].as_array()?;
            labels.iter().position(|label| *label == x["label"])
        });
        self.charts.reveal(chosen.unwrap_or(0));
    }
    pub(in crate::app) fn over_charts(&self, (x, y): (f32, f32)) -> bool {
        self.open && self.panel == 0 && (970. ..1590.).contains(&x) && self.charts.spans(y)
    }
    fn art(&self) {
        let mut icons = json!({});
        let mut hashes = Vec::new();
        for x in self
            .rows
            .iter()
            .skip(self.start)
            .take(SIZE + 1)
            .chain(self.rows.get(self.sel))
        {
            let h = artwork(x);
            if h.is_empty()
                || base()
                    .join("target/discover")
                    .join(format!("{h}.jpg"))
                    .exists()
            {
                continue;
            }
            hashes.push(h);
            if x["icon"].is_string() {
                icons[h] = x["icon"].clone();
            }
        }
        if !hashes.is_empty() {
            worker(json!({"op":"covers","root":self.root,"hashes":hashes,"icons":icons}));
        }
    }
    fn writing(&self) -> bool {
        matches!(self.pending, Some(("download" | "playlist" | "pack", _)))
    }
}
impl App {
    pub(in crate::app) fn discover_poll(&mut self) {
        let a = &mut self.discover;
        if let Some(rx) = &a.pack {
            if let Ok(out) = rx.try_recv() {
                a.pack = None;
                a.reload = out["changed"] == true;
                a.status = out["message"]
                    .as_str()
                    .unwrap_or(field(&out, "error"))
                    .into();
            }
        }
        if a.open && a.art_due.is_some_and(|t| Instant::now() >= t) {
            a.art_due = None;
            a.art();
        }
        if a.open
            && a.panel == 0
            && a.more
            && a.start + SIZE + 18 >= a.rows.len()
            && a.pending.is_none()
            && a.due.is_none()
        {
            self.discover_action("append", 0);
            return;
        }
        if a.open && a.panel == 0 && a.due.is_some_and(|t| Instant::now() >= t) && !a.writing() {
            a.due = None;
            self.discover_action("go", 0);
            return;
        }
        if let Some((op, rx)) = &a.pending {
            let Ok(out) = rx.try_recv() else { return };
            let op = *op;
            let write = a.writing();
            a.pending = None;
            a.status = field(&out, "error").to_owned();
            if op == "append" && !a.status.is_empty() {
                a.more = false;
            }
            if !a.status.is_empty() {
                return;
            }
            a.status = field(&out, "message").to_owned();
            if write {
                if out["path"].is_string() {
                    let hash = a.rows[a.sel]["h"].clone();
                    for x in &mut a.rows {
                        if x["h"] == hash {
                            x["path"] = out["path"].clone();
                        }
                    }
                }
                if out["changed"] == true || out["path"].is_string() {
                    a.reload = true;
                }
            } else {
                let mut rows = out["rows"].as_array().cloned().unwrap_or_default();
                if op == "append" {
                    if rows.is_empty() || a.rows.ends_with(&rows) {
                        a.more = false;
                        return;
                    }
                    a.rows.append(&mut rows);
                    a.page += 1;
                } else {
                    a.rows = rows;
                    a.show_charts();
                }
                a.more = out["more"] == true;
                if op == "pick" && !a.rows.is_empty() {
                    a.seen
                        .extend(a.rows.iter().map(|x| field(x, "h").to_owned()));
                }
                a.art();
            }
        }
        if a.reload && self.loading.is_none() && self.page == Page::Library && a.open {
            a.reload = false;
            self.loading = Some(Self::scan_levels(a.root.clone()));
        }
    }
    pub(in crate::app) fn discover_action(&mut self, mut op: Op, i: usize) {
        let a = &mut self.discover;
        if a.writing()
            || (a.open && op == a.mode && matches!(op, "search" | "pick" | "pools" | "updates"))
        {
            return;
        }
        if op == "back" && a.picker.take().is_some() {
            return;
        }
        if !matches!(op, "choice" | "options" | "append" | "go") {
            a.picker = None;
        }
        if a.filter_action(op, i) {
            return;
        }
        if !matches!(op, "go" | "clear" | "select" | "chart") {
            a.due = None;
        }
        if op == "search" && !a.open {
            self.preview_audio = None;
        }
        let selected = a.rows.get(a.sel).cloned().unwrap_or_default();
        let mut page = 0;
        if a.pending.is_some() && a.rows.is_empty() && op == "select" {
            return;
        }
        match op {
            "back" => {
                a.pending = None;
                a.due = None;
                a.status.clear();
                if let Some((m, p, s, j, v, b, q)) = a.history.pop() {
                    a.mode = m;
                    a.page = p;
                    a.start = s;
                    a.top = s as f32;
                    a.sel = j;
                    a.rows = v;
                    a.more = b;
                    a.query = q;
                    a.show_charts();
                    a.art();
                } else {
                    a.open = false;
                    a.query.clear();
                }
                return;
            }
            "chart" => {
                if let Some(x) = a.rows.get_mut(a.sel) {
                    if x["labels"][i].is_string() {
                        x["label"] = x["labels"][i].clone();
                    }
                }
                return;
            }
            "select" => {
                a.sel = i;
                a.show_charts();
                return;
            }
            "open" => {
                let dir = Path::new(field(&selected, "path"));
                if self.loading.is_some() {
                    a.status = "Refreshing library…".into();
                    return;
                }
                let Some(id) = self
                    .songs
                    .iter()
                    .position(|s| s.audio.parent() == Some(dir))
                else {
                    a.status = "Chart unavailable in library".into();
                    return;
                };
                a.open = false;
                a.history.clear();
                self.query.clear();
                self.favorites_only = false;
                self.library.filters = Default::default();
                if self.sort == 16 {
                    self.sort = 6;
                }
                self.build_filter();
                if let Some(j) = self.filter.iter().position(|&k| k == id) {
                    self.select(j);
                    if let Some(n) = self.songs[id]
                        .diffs
                        .iter()
                        .position(|d| d.label == field(&selected, "label"))
                    {
                        self.diff = n;
                        self.read_chart();
                    }
                }
                return;
            }
            "append" => {
                page = a.page + 1;
            }
            "clear" => {
                a.query.clear();
                op = a.mode;
            }
            "go" => op = a.mode,
            "scores" | "maps" | "ladder" => {
                a.history.push((
                    a.mode,
                    a.page,
                    a.start,
                    a.sel,
                    std::mem::take(&mut a.rows),
                    a.more,
                    a.query.clone(),
                ));
                a.source = selected.clone();
                if op != "scores" {
                    a.pool = field(&selected, "pool").into();
                }
            }
            "download" | "playlist" | "pack" => {}
            _ => {
                a.history.clear();
                a.query.clear();
                if !a.open && op == "search" {
                    a.query = self.query.clone();
                }
                a.open = true;
            }
        }
        a.due = None;
        let [sort, rank, nps, provider, level, fresh, style] = a.filters;
        let mut data = json!({"op":op,"q":a.query,"root":a.root,"page":page,"item":if op=="scores"{&a.source}else{&selected},
"pool":selected["pool"].as_str().unwrap_or(&a.pool),"seen":a.seen,
 "sort":sort,"rank":rank,"nps":nps,"provider":provider,"level":level,"fresh":fresh==1,"style":style});
        if op == "append" {
            data["op"] = json!(a.mode);
            if a.mode == "scores" {
                data["item"] = a.source.clone();
            }
        }
        data["advanced"] = json!(a.advanced);
        data["genres"] = json!(a.genres);
        data["uploader"] = json!(a.uploader);
        if op == "pack" {
            if a.pack.is_none() {
                a.pack = Some(worker(data));
            }
            a.status = "Downloading in background…".into();
            return;
        }
        if a.pack.is_some() && matches!(op, "download" | "playlist") {
            a.status = "Playlist download in progress".into();
            return;
        }
        a.pending = Some((op, worker(data)));
        if op == "append" {
            return;
        }
        if !a.writing() {
            a.top = 0.;
            a.drag = None;
            a.charts.reset();
            a.mode = op;
            a.page = page;
            a.start = 0;
            a.sel = 0;
            a.rows.clear();
            a.more = false;
        }
        a.status = match op {
            "download" => "Downloading…",
            "updates" => "Checking installed maps…",
            "pack" => "Downloading missing songs…",
            "pick" => "Finding songs for you…",
            _ => "Loading…",
        }
        .into();
    }
    pub(super) fn discover_menu(&mut self, b: &mut Button<'_>) {
        let a = &mut self.discover;
        let lines = a.rows.get(a.sel).and_then(|x| x["lines"].as_array());
        let charts = a.charts.fit(lines.map_or(0, Vec::len), 5, 411., 54.);
        let a = &self.discover;
        let d = &mut self.draw;
        if a.panel != 0 {
            a.filter_menu(d, b);
            return;
        }
        let paths: Vec<_> = a
            .rows
            .iter()
            .skip(a.start)
            .take(SIZE + 1)
            .chain(a.rows.get(a.sel))
            .map(|x| {
                base()
                    .join("target/discover")
                    .join(format!("{}.jpg", artwork(x)))
            })
            .collect();
        self.covers.update(
            d,
            &paths
                .iter()
                .filter(|p| p.exists())
                .map(|p| p.as_path())
                .collect::<Vec<_>>(),
        );
        let act = |op, i| {
            if a.writing() {
                Action::None
            } else {
                Action::Discover(op, i)
            }
        };
        layout::header(d, b, a);
        sidebar(d, b, a);
        card(d, 80., 866., GREEN);
        card(d, 970., 620., ACCENT);
        if matches!(a.mode, "search" | "pools") {
            let w = if a.mode == "search" { 520. } else { 818. };
            b(
                d,
                104.,
                -16.,
                w,
                64.,
                "",
                false,
                if a.writing() {
                    Action::None
                } else {
                    Action::Input(keyboard::Input::Search)
                },
            );
            Icon::Search.draw(d, 136., 16., 28., MUTED);
            let hint = if a.mode == "search" {
                "Search song, artist, mapper or #ID"
            } else {
                "Search Hitbloq playlists"
            };
            line(
                d,
                164.,
                2.,
                25.,
                w - 116.,
                if a.query.is_empty() { SOFT } else { WHITE },
                if a.query.is_empty() { hint } else { &a.query },
            );
            if !a.query.is_empty() {
                b(
                    d,
                    104. + w - 54.,
                    -12.,
                    52.,
                    56.,
                    "",
                    false,
                    act("clear", 0),
                );
                Icon::Close.draw(d, 104. + w - 28., 16., 22., SOFT);
            }
            if a.mode == "search" {
                picker(d, b, a, 0, 640., -16., 282.);
            }
        } else {
            let title = match a.mode {
                "scores" | "maps" | "ladder" => field(&a.source, "name"),
                "pick" => "For you",
                _ => "Available updates",
            };
            let target = a.rows.first().map_or("", |x| field(x, "target"));
            let mut room = 780.;
            if !target.is_empty() {
                let text = format!("Target {target}");
                let w = d.measure(&text, 25.);
                label(d, 900. - w, 1., 25., w + 2., GOLD, &text);
                room -= w + 20.;
            }
            line(d, 122., -6., 34., room, WHITE, title);
        }
        let kind = match a.mode {
            "pools" => "PLAYLISTS",
            "ladder" | "scores" => "PLAYERS",
            _ => "SONGS",
        };
        let count = match (a.rows.len(), a.more) {
            (0, _) => String::new(),
            (1, false) => format!("1  {}", kind.trim_end_matches('S')),
            (n, more) => format!("{n}{}  {kind}", if more { "+" } else { "" }),
        };
        line(d, 122., 65., 20., 500., SOFT, &count);
        let columns = layout::columns(a.mode);
        if let Some([first, second]) = columns.filter(|_| !a.rows.is_empty()) {
            mid(d, 672., 65., 19., 124., SOFT, first);
            mid(d, 791., 65., 19., 112., SOFT, second);
        }
        for (j, x) in a.rows.iter().skip(a.start).take(SIZE + 1).enumerate() {
            let y = 106. + (j as f32 - a.top.fract()) * 104.;
            let idx = a.start + j;
            let high = y.max(106.);
            let low = (y + 102.).min(834.);
            if low - high < 3. {
                continue;
            }
            b(
                d,
                104.,
                high,
                796.,
                low - high,
                "",
                idx == a.sel,
                act("select", idx),
            );
            if let Some(slot) = self.covers.slot(&paths[j]) {
                let bounds = [
                    ((106. - y - 13.) / 78.).max(0.),
                    ((834. - y - 13.) / 78.).min(1.),
                ];
                if bounds[0] < bounds[1] {
                    d.image_slice(slot, 122., y + 13., 78., 78., bounds);
                }
            } else if y >= 106. && y + 102. <= 834. {
                round(d, 122., y + 13., 78., 78., 12., 0.007, FIELD);
                if let Some(rank) = layout::rank(x) {
                    let place = rank.to_string();
                    let h = if place.len() > 5 { 19. } else { 24. };
                    mid(d, 122., y + 52. - h * 0.75, h, 78., LILAC, &place);
                } else {
                    Icon::Music.draw(d, 161., y + 52., 34., LILAC);
                }
            }
            d.text_band(106., 834., |d| {
                let saved = x["path"].is_string();
                let width = if columns.is_some() { 446. } else { 660. };
                let artist = field(x, "sub");
                let mapper = field(x, "mapper");
                let byline = if mapper.is_empty() || artist == mapper {
                    artist.to_owned()
                } else if a.mode == "pools" {
                    format!("{artist}    By {mapper}")
                } else {
                    format!("{artist}    Mapped by {mapper}")
                };
                // A name without a second line sits in the middle of its row.
                let top = y + if byline.is_empty() { 34. } else { 15. };
                let c = if idx == a.sel { GREEN } else { WHITE };
                let room = width - if saved { 85. } else { 0. };
                line(d, 221., top, 28., room, c, field(x, "name"));
                line(d, 221., y + 55., 22., width, SOFT, &byline);
                if saved {
                    line(d, 221. + width - 77., top + 6., 19., 75., MINT, "Saved");
                }
                if columns.is_some() {
                    let [first, second] = layout::cells(x);
                    // Only the name of a special chart needs smaller text.
                    let h = 24f32.min(24. * 118. / d.measure(first, 24.).max(1.));
                    mid(d, 672., y + 50. - h * 0.6, h, 124., WHITE, first);
                    let c = match second {
                        "–" => SOFT,
                        s if s.ends_with('★') => GOLD,
                        _ => MINT,
                    };
                    mid(d, 798., y + 36., 24., 98., c, second);
                }
            });
        }
        if a.rows.len() > SIZE {
            b(
                d,
                901.,
                106.,
                43.,
                728.,
                "",
                a.drag.is_some(),
                Action::Rail(a.top / (a.rows.len() - SIZE) as f32),
            );
        }
        let Some(x) = a.rows.get(a.sel) else {
            let filtered = a.mode == "search" && a.filtered();
            let message = match a.mode {
                _ if !a.status.is_empty() => &a.status,
                "search" if filtered && a.query.is_empty() => "No songs match these filters",
                "search" if filtered => "No songs match this search and these filters",
                "pools" => "No playlists match this search",
                "scores" | "ladder" => "No players found",
                _ => "No songs found",
            };
            mid(d, 125., 395., 27., 766., SOFT, message);
            Icon::Music.draw(d, 1280., 322., 80., LILAC);
            if a.pending.is_none() {
                let mut ways = Vec::new();
                if a.status.is_empty() {
                    if filtered {
                        ways.push(("Reset filters", "reset"));
                    }
                    if !a.query.is_empty() {
                        ways.push(("Clear search", "clear"));
                    }
                }
                if ways.is_empty() {
                    let again = if a.mode == "updates" {
                        "Check again"
                    } else {
                        "Try again"
                    };
                    ways.push((again, "go"));
                }
                for (j, (name, op)) in ways.into_iter().enumerate() {
                    let y = 420. + 86. * j as f32;
                    b(d, 1070., y, 420., 70., name, j == 0, act(op, 0));
                }
            }
            return;
        };
        let slot = self.covers.slot(paths.last().unwrap());
        detail(d, b, a, x, slot, charts);
    }
}

#[cfg(test)]
impl App {
    /// Fill one Discover page with saved results.
    pub(in crate::app) fn discover_snapshot(&mut self, mode: Op) {
        let a = &mut self.discover;
        if matches!(a.mode, "search" | "pools") {
            a.source = a.rows.get(a.sel).cloned().unwrap_or_default();
        }
        a.open = true;
        a.mode = mode;
        a.query.clear();
        a.history.clear();
        let from = match mode {
            "scores" => Some("search"),
            "maps" | "ladder" => Some("pools"),
            _ => None,
        };
        if let Some(from) = from {
            a.history
                .push((from, 0, 0, 0, Vec::new(), false, String::new()));
        }
        a.position(0.);
        a.sel = 0;
        a.status.clear();
        let own = format!("target/discover-demo-{mode}.json");
        let file = if Path::new(&own).exists() {
            &own
        } else {
            "target/discover-demo.json"
        };
        a.rows = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        a.show_charts();
    }
}

#[cfg(test)]
impl Discover {
    /// Show presets without reading or writing the player's own files.
    pub(in crate::app) fn check_presets(&mut self) {
        self.origin = 0;
        self.presets = Default::default();
        self.presets[0] = Some(self.sample());
        let mut full = self.sample();
        for i in [4, 6, 7, 8, 18, 20, 21] {
            full.0[i] = 3.min(filters::MAX[i]);
        }
        full.2 = "!someone, someone else".into();
        self.presets[2] = Some(full);
    }
    fn sample(&self) -> filters::Preset {
        let mut v = [0; 22];
        (v[3], v[5], v[14], v[16], v[17]) = (2, 5, 12, 25, 40);
        (v, self.genres.clone(), String::new())
    }
    pub(in crate::app) fn top(&self) -> f32 {
        self.top
    }
    /// Select the song with the most charts and return the position of the songs.
    pub(in crate::app) fn check_charts(&mut self) -> f32 {
        let charts = |x: &Value| x["lines"].as_array().map_or(0, Vec::len);
        self.sel = (0..self.rows.len())
            .max_by_key(|&i| charts(&self.rows[i]))
            .unwrap();
        assert!(charts(&self.rows[self.sel]) > 5);
        self.top = self.top.round();
        self.charts.reset();
        self.top
    }
    /// A search that found nothing, or failed with a message.
    pub(in crate::app) fn check_empty(&mut self, status: &str) {
        self.rows.clear();
        self.more = false;
        self.position(0.);
        self.query = "no such song".into();
        self.status = status.into();
    }
    pub(in crate::app) fn check_scroll(&mut self) {
        assert_eq!((self.start, self.sel), (1, 0));
        self.scroll(-1., 0.01, 0);
        assert!(self.top > 1. && self.top < 2.);
        self.begin_drag(0, 834.);
        assert_eq!(self.start, self.rows.len() - SIZE);
        assert_eq!(self.sel, 0);
        self.drag = None;
    }
}
