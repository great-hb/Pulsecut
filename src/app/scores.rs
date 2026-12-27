//! Leaderboards share a panel and navigation. Provider data is kept per request.
use super::*;
use keyboard::Button;
use serde_json::json;

/// Overview shows this many fields and Stats lists the rest.
const FIELDS: usize = 12;
const FIELD_TOP: f32 = 219.;
const FIELD_STEP: f32 = 64.;
const VIEWS: [&str; 4] = ["Overview", "Stats", "Grid", "Graph"];
const FLAG_SLOT: usize = 23;
const FLAGS: &[u8] = include_bytes!("../../assets/flags.bin");
const FLAG_SIZE: usize = 2 + 32 * 20 * 4;
const GOLD: C = [1., 0.79, 0.37, 1.];
#[derive(Clone, Copy)]
pub(super) enum ScoreAction {
    Filters,
    Map,
    Row(usize),
    Scope(usize),
    Context(usize),
    HideNa,
    View(usize),
    Hands,
    GridMode,
    Distribution,
    Members(usize),
}

#[derive(Default)]
struct Filter {
    scope: usize,
    country: String,
    clan: String,
    context: String,
    hide_na: bool,
    contexts: Vec<(String, String)>,
}
const SCOPES: [(&str, &str); 4] = [
    ("global", "Global"),
    ("country", "Country"),
    ("clan", "Clan"),
    ("clans", "Clan standings"),
];
#[derive(Clone, Copy)]
enum Panel {
    Filters,
    Map,
    Row(usize),
}
#[derive(Default)]
pub(super) struct Boards {
    pub(super) second_set: bool,
    filters: [Filter; hub::HB],
    provider: usize,
    panel: Option<Panel>,
    view: usize,
    views: [bool; 4],
    pub(super) scroll: browser::Scroll,
    hands: bool,
    data: Value,
    detail: Option<Receiver<Result<Value>>>,
    score_njs: Option<f32>,
    message: String,
    pictures: Option<Receiver<Result<Vec<u8>>>>,
    started: bool,
    avatars: Vec<bool>,
    flags: Vec<Option<usize>>,
    loaded_flags: std::collections::HashSet<usize>,
    grid_mode: usize,
    distribution: bool,
}

fn display(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_f64() => format!("{:.3}", n.as_f64().unwrap())
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Value::Array(a) => a.iter().map(display).collect::<Vec<_>>().join(", "),
        _ => value.to_string(),
    }
}
pub(super) fn summary(d: &mut Draw, board: &Value, x: f32, y: f32, w: f32) {
    let mut left = x;
    for text in board["summary"]
        .as_str()
        .unwrap_or("")
        .split(", ")
        .filter(|t| !t.is_empty())
    {
        let width = (d.measure(text, 20.) + 27.).min(w);
        if left + width > x + w + 1. {
            break;
        }
        browser::pill(d, left, y, width, 35., MUTED, text);
        left += width + 9.;
    }
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
/// Separates the thousands of a written number.
fn grouped(text: &str) -> String {
    let whole = text.find('.').unwrap_or(text.len());
    let mut out = String::new();
    for (i, c) in text.char_indices() {
        if i < whole && (whole - i) % 3 == 0 && out.ends_with(|c: char| c.is_ascii_digit()) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
fn stat(v: &Value, precision: usize, suffix: &str) -> String {
    v.as_f64().map_or_else(
        || "–".into(),
        |x| format!("{}{suffix}", grouped(&format!("{x:.precision$}"))),
    )
}
#[test]
fn numbers_separate_their_thousands() {
    for (raw, precision, shown) in [
        (0., 2, "0.00"),
        (999.996, 2, "1,000.00"),
        (20078.117, 2, "20,078.12"),
        (-123.4, 1, "-123.4"),
        (1234567., 0, "1,234,567"),
    ] {
        assert_eq!(stat(&json!(raw), precision, ""), shown);
    }
    assert_eq!(digits(&json!(443555)), "443,555");
    assert_eq!(stat(&Value::Null, 2, " AP"), "–");
}
/// Every service writes dates as year, month and day, some with a time.
fn date_text(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let number = |from: usize, to: usize| -> Option<usize> {
        let part = text.get(from..to)?;
        part.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
        part.parse().ok()
    };
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let month = browser::MONTHS.get(number(5, 7)?.checked_sub(1)?)?;
    let date = format!("{month} {}, {}", number(8, 10)?, number(0, 4)?);
    match bytes.get(10) {
        None => Some(date),
        Some(b'T' | b' ') if bytes.get(13) == Some(&b':') => Some(format!(
            "{date} at {:02}:{:02}",
            number(11, 13)?,
            number(14, 16)?
        )),
        _ => None,
    }
}
fn dated(value: &Value) -> String {
    let text = display(value);
    date_text(&text).unwrap_or(text)
}
#[test]
fn dates_read_the_same_for_every_service() {
    for (raw, shown) in [
        ("2025-09-04", "Sep 4, 2025"),
        ("2025-09-04T19:53:27.000Z", "Sep 4, 2025 at 19:53"),
        ("2025-12-14 09:05:50", "Dec 14, 2025 at 09:05"),
    ] {
        assert_eq!(dated(&json!(raw)), shown);
    }
    for raw in ["", "1984", "2025-13-04", "2025-09-xx", "2 days ago"] {
        assert_eq!(dated(&json!(raw)), raw);
    }
}
pub(super) fn points(v: &Value) -> String {
    if v["combo"].is_number() && v.get("pp").is_none() && v.get("ap").is_none() {
        format!("{} combo", v["combo"])
    } else if v.get("ap").is_some() {
        stat(&v["ap"], 2, " AP")
    } else if v["pp"].as_f64().is_some_and(|p| p > 0.) {
        stat(&v["pp"], 2, " pp")
    } else {
        String::new()
    }
}
pub(super) fn digits(n: &Value) -> String {
    n.as_u64()
        .map_or_else(|| display(n), |n| grouped(&n.to_string()))
}
fn action(a: ScoreAction) -> Action {
    Action::Score(a)
}
fn spawn<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Receiver<Result<T>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx
}

impl App {
    pub(super) fn score_action(&mut self, a: ScoreAction) {
        use ScoreAction::*;
        let b = &mut self.boards;
        match a {
            Filters => {
                b.close();
                b.panel = Some(Panel::Filters);
            }
            Map => {
                b.close();
                b.panel = Some(Panel::Map);
            }
            Row(i) => {
                let Ok(row) = self.hub.row(i) else { return };
                b.close();
                b.panel = Some(Panel::Row(i));
                if self.hub.tab == hub::HB {
                    return;
                }
                // AccSaber references the source score for replay and detailed statistics.
                let (provider, id) = if self.hub.tab == hub::ACC {
                    match row["replay"].as_str().and_then(|key| key.split_once(':')) {
                        Some(("ss", id)) => ("ss", id.to_owned()),
                        Some(("bl", id)) => ("bl", id.to_owned()),
                        _ => return,
                    }
                } else {
                    (self.hub.provider(), display(&row["id"]))
                };
                if !id.is_empty() {
                    b.score_njs = self
                        .filter
                        .get(self.sel)
                        .and_then(|&s| self.songs[s].diffs.get(self.diff))
                        .map(|d| d.speed);
                    b.detail = Some(spawn(move || crate::online::detail(provider, &id)));
                }
            }
            View(i) => b.view = i,
            Hands => {
                b.hands = !b.hands;
                b.distribution = false;
            }
            GridMode => b.grid_mode = (b.grid_mode + 1) % 6,
            Distribution => b.distribution = !b.distribution,
            _ => {
                if self.hub.busy() {
                    return;
                }
                let f = &mut b.filters[b.provider];
                match a {
                    Scope(i) => f.scope = i,
                    Context(i) => {
                        f.context = f.contexts[i].0.clone();
                        if f.scope == 3 {
                            f.scope = 0;
                        }
                    }
                    Members(i) => {
                        let Ok(row) = self.hub.row(i) else { return };
                        f.clan = display(&row["clan"]);
                        f.scope = 2;
                        f.context.clear();
                    }
                    HideNa => f.hide_na = !f.hide_na,
                    _ => unreachable!(),
                }
                self.apply_score_filter();
            }
        }
    }
    pub(super) fn apply_score_filter(&mut self) {
        self.boards.close();
        self.page = Page::Library;
        if self.library.pending.is_none() && self.prefs.board != 0 {
            self.request_side_board(self.prefs.board);
        }
    }
}

/// Shown while a profile picture loads and for players without one.
fn no_avatar(d: &mut Draw, x: f32, y: f32, size: f32) {
    let radius = browser::corner(size);
    browser::round(d, x, y, size, size, radius, 0.008, browser::SURFACE);
    let (cx, cy) = (x + size * 0.5, y + size * 0.5);
    browser::Icon::User.draw(d, cx, cy, size * 0.62, MUTED);
}

impl Boards {
    // A provider page has ten scores. Keep the whole response, so moving
    // between the two larger sets in VR needs no additional request.
    pub(super) fn turn(&mut self, h: &Hub, step: i32) -> bool {
        let second = self.second_set && h.rows.len() > 5;
        if step < 0 && second || step > 0 && !second && h.rows.len() > 5 {
            self.second_set = !second;
            return true;
        }
        false
    }
    pub(super) fn last_set(&mut self) {
        self.second_set = true;
    }
    pub(super) fn field(&self, k: Input) -> String {
        let f = &self.filters[self.provider];
        match k {
            Input::Country => f.country.clone(),
            Input::Clan => f.clan.clone(),
            _ => String::new(),
        }
    }
    pub(super) fn set_field(&mut self, k: Input, s: &str) -> std::result::Result<(), &'static str> {
        let f = &mut self.filters[self.provider];
        let s = s.trim();
        if k == Input::Clan {
            if s.len() > 12
                || !s
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || matches!(x, b'-' | b'_'))
            {
                return Err("Use letters, digits, a hyphen or underscore for the clan tag.");
            }
            f.clan = s.to_ascii_uppercase();
            f.scope = if s.is_empty() { 0 } else { 2 };
        } else if k == Input::Country {
            if !s.is_empty() && (s.len() != 2 || !s.bytes().all(|c| c.is_ascii_alphabetic())) {
                return Err("Use a two-letter country code or clear the field.");
            }
            f.country = s.to_ascii_uppercase();
            f.scope = if s.is_empty() { 0 } else { 1 };
        }
        Ok(())
    }
    pub(super) fn in_detail(&self) -> bool {
        self.panel.is_some()
    }
    pub(super) fn close(&mut self) {
        self.panel = None;
        self.score_njs = None;
        self.view = 0;
        self.views = [true, false, false, false];
        self.scroll.reset();
        self.hands = false;
        self.grid_mode = 0;
        self.distribution = false;
        self.data = Value::Null;
        self.detail = None;
        self.message.clear();
    }
    /// Move to the next tab this score has.
    pub(super) fn step(&mut self, n: i32) {
        let mut tabs = 0..VIEWS.len();
        let next = match n.signum() {
            -1 => tabs.rfind(|&i| i < self.view && self.views[i]),
            1 => tabs.find(|&i| i > self.view && self.views[i]),
            _ => None,
        };
        self.view = next.unwrap_or(self.view);
    }
    pub(super) fn loading_images(&self) -> bool {
        self.pictures.is_some()
    }
    #[cfg(test)]
    pub(super) fn fetching_stats(&self) -> bool {
        self.detail.is_some()
    }
    pub(super) fn prepare(&mut self, tab: usize, seek: bool) -> Value {
        self.close();
        self.second_set = false;
        self.pictures = None;
        self.avatars.clear();
        self.flags.clear();
        self.started = false;
        if !matches!(tab, 1..=hub::HB) {
            return Value::Null;
        }
        self.provider = tab - 1;
        let options = self.options(tab, seek);
        options
    }
    pub(super) fn options(&self, tab: usize, seek: bool) -> Value {
        let f = &self.filters[tab - 1];
        let mut options = json!({"scope":SCOPES[f.scope].0,"seek":seek});
        if !f.country.is_empty() {
            options["country"] = json!(f.country);
        }
        if tab == 1 {
            if f.scope == 2 {
                options["clanTag"] = json!(f.clan);
            }
            if !f.context.is_empty() {
                options["context"] = json!(f.context);
            }
        } else if tab == 2 {
            options["hideNA"] = json!(f.hide_na);
            if !f.context.is_empty() {
                options["realmId"] = json!(f.context);
            }
            options["includeRealms"] = json!(f.contexts.is_empty());
        }
        options
    }
    pub(super) fn poll(&mut self, h: &Hub, d: &mut Draw) {
        if !matches!(h.tab, 1..=hub::HB) {
            return;
        }
        if !self.started && h.board.is_object() {
            self.started = true;
            let f = &mut self.filters[self.provider];
            let choices = rows(&h.board[if h.tab == 1 { "contexts" } else { "realms" }]);
            if !choices.is_empty() {
                f.contexts = choices
                    .iter()
                    .map(|c| (display(&c[0]), display(&c[1])))
                    .collect();
            }
            let players = h.rows.iter();
            self.flags = players
                .clone()
                .map(|row| {
                    let country = row["country"].as_str()?.to_ascii_uppercase();
                    let (i, flag) = FLAGS
                        .chunks_exact(FLAG_SIZE)
                        .enumerate()
                        .find(|(_, p)| &p[..2] == country.as_bytes())?;
                    if self.loaded_flags.insert(i) {
                        d.upload_image(FLAG_SLOT + i, 32, 20, &flag[2..]);
                    }
                    Some(FLAG_SLOT + i)
                })
                .collect();
            let urls: Vec<_> = players.map(|v| display(&v["avatar"])).collect();
            if urls.iter().any(|u| !u.is_empty()) {
                self.pictures = Some(spawn(move || Ok(hub::avatars(urls))));
            }
        }
        if let Some(rx) = &self.pictures {
            match rx.try_recv() {
                Ok(Ok(pixels)) => {
                    self.avatars = pixels
                        .chunks_exact(64 * 64 * 4)
                        .enumerate()
                        .map(|(i, p)| {
                            let ok = p.iter().any(|&x| x != 0);
                            if ok {
                                d.upload_image(1 + i, 64, 64, p);
                            }
                            ok
                        })
                        .collect();
                    self.pictures = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                _ => self.pictures = None,
            }
        }
        if let Some(rx) = &self.detail {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Ok(v)) => {
                    self.message = display(&v["message"]);
                    self.data = v;
                }
                _ => self.message = "Detailed statistics unavailable for this score.".into(),
            }
            self.detail = None;
        }
    }
    pub(super) fn scope(&self) -> &'static str {
        SCOPES[self.filters[self.provider].scope].1
    }
    pub(super) fn avatar(&self, d: &mut Draw, index: usize, x: f32, y: f32, size: f32) {
        if self.avatars.get(index) == Some(&true) {
            d.image(1 + index, [x, y, size, size], browser::corner(size));
        } else {
            no_avatar(d, x, y, size);
        }
    }
    /// Draw the flag of a row. Returns false when there is none.
    pub(super) fn flag(&self, d: &mut Draw, index: usize, x: f32, y: f32) -> bool {
        let Some(Some(slot)) = self.flags.get(index) else {
            return false;
        };
        d.image(*slot, [x, y, 32., 20.], 3.);
        true
    }
}

impl Boards {
    pub(super) fn draw_detail(
        &mut self,
        d: &mut Draw,
        h: &Hub,
        b: &mut Button<'_>,
        pointer: (f32, f32),
    ) {
        let Some(panel) = self.panel else { return };
        let bl = h.tab == 1;
        let service = hub::BOARD_NAMES[h.tab];
        browser::mid(
            d,
            268.,
            19.,
            30.,
            664.,
            WHITE,
            match panel {
                Panel::Row(_) => "Score details",
                Panel::Filters | Panel::Map => service,
            },
        );
        b(
            d,
            953.,
            15.,
            216.,
            53.,
            "Back to songs",
            false,
            Action::Back,
        );
        match panel {
            Panel::Filters => {
                let f = &self.filters[self.provider];
                let scopes: &[usize] = match h.tab {
                    hub::HB => &[0],
                    1 => &[0, 3],
                    _ => &[0, 1],
                };
                let pitch = 1138. / scopes.len() as f32;
                for (i, &scope) in scopes.iter().enumerate() {
                    b(
                        d,
                        36. + i as f32 * pitch,
                        94.,
                        pitch - 10.,
                        56.,
                        SCOPES[scope].1,
                        scope == f.scope,
                        action(ScoreAction::Scope(scope)),
                    );
                }
                if h.tab == hub::HB {
                    return;
                }
                if h.tab == hub::ACC {
                    let country = if f.country.is_empty() {
                        "Choose country"
                    } else {
                        &f.country
                    };
                    label(d, 36., 202., 21., 550., GREEN, "Country");
                    b(
                        d,
                        36.,
                        242.,
                        550.,
                        60.,
                        country,
                        f.scope == 1,
                        Action::Input(Input::Country),
                    );
                    return;
                }
                label(
                    d,
                    36.,
                    176.,
                    18.,
                    1080.,
                    GREEN,
                    if bl { "Leaderboard context" } else { "Realm" },
                );
                // Every filter stays in view, with more in each row when needed.
                let columns = f.contexts.len().div_ceil(if bl { 4 } else { 1 }).max(3);
                let pitch = 1140. / columns as f32;
                for (k, (id, name)) in f.contexts.iter().enumerate() {
                    b(
                        d,
                        36. + (k % columns) as f32 * pitch,
                        210. + (k / columns) as f32 * 56.,
                        pitch - 14.,
                        46.,
                        name,
                        id == &f.context || (k == 0 && f.context.is_empty()),
                        action(ScoreAction::Context(k)),
                    );
                }
                if f.contexts.is_empty() {
                    label(d, 36., 225., 19., 1060., WHITE, "No filters available");
                }
                if bl {
                    b(
                        d,
                        416.,
                        486.,
                        366.,
                        47.,
                        &format!(
                            "Clan    {}",
                            if f.clan.is_empty() {
                                "Enter tag"
                            } else {
                                &f.clan
                            }
                        ),
                        f.scope == 2,
                        Action::Input(Input::Clan),
                    );
                } else {
                    b(
                        d,
                        416.,
                        486.,
                        366.,
                        47.,
                        &format!(
                            "Country    {}",
                            if f.country.is_empty() {
                                "Choose"
                            } else {
                                &f.country
                            }
                        ),
                        !f.country.is_empty(),
                        Action::Input(Input::Country),
                    );
                    b(
                        d,
                        796.,
                        486.,
                        366.,
                        47.,
                        "Hide No Arrows",
                        f.hide_na,
                        action(ScoreAction::HideNa),
                    );
                }
            }
            Panel::Map => {
                label(d, 36., 98., 27., 900., WHITE, "Map details");
                summary(d, &h.board, 36., 147., 1120.);
                show_fields(d, b, &mut self.scroll, rows(&h.board["info"]), false);
            }
            Panel::Row(i) => {
                let Ok(v) = h.row(i) else { return };
                self.avatar(d, i, 36., 90., 64.);
                let rank = format!("#{}", display(&v["rank"]));
                browser::line(d, 114., 92., 26., 130., GOLD, &rank);
                let x = 128. + d.measure(&rank, 26.).min(130.);
                browser::line(d, x, 92., 26., 806. - x, WHITE, &display(&v["name"]));
                let flag = self.flag(d, i, 817., 95.);
                let at = if flag { 858. } else { 817. };
                browser::line(d, at, 96., 18., 105., MUTED, &display(&v["country"]));
                for (x, w, text, color) in [
                    (114., 185., digits(&v["modified"]), WHITE),
                    (309., 150., stat(&v["accuracy"], 3, "%"), GREEN),
                    (469., 155., points(v), GOLD),
                    (634., 173., display(&v["mods"]), WHITE),
                    (817., 265., dated(&v["date"]), MUTED),
                ] {
                    if !text.is_empty() {
                        browser::round(d, x, 128., w, 35., 9., 0.001, browser::SLAB);
                        browser::mid(d, x, 135., 18., w, color, &text);
                    }
                }
                if self.filters[self.provider].scope == 3 {
                    show_fields(d, b, &mut self.scroll, rows(&v["info"]), false);
                    label(
                        d,
                        36.,
                        635.,
                        17.,
                        750.,
                        MUTED,
                        &format!("Updated {} UTC", dated(&v["timestamp"])),
                    );
                    b(
                        d,
                        863.,
                        618.,
                        305.,
                        46.,
                        "View member scores",
                        true,
                        action(ScoreAction::Members(i)),
                    );
                    return;
                }
                let fields = self.score_fields(v, &self.data);
                let linked = !matches!(h.tab, hub::HB | hub::ACC) || v["replay"].is_string();
                self.views = [true, fields.len() > FIELDS, linked, linked];
                if !self.views[self.view] {
                    self.view = 0;
                }
                for (k, title) in VIEWS.into_iter().enumerate() {
                    if self.views[k] {
                        b(
                            d,
                            36. + k as f32 * 285.,
                            170.,
                            if k == 3 { 277. } else { 271. },
                            44.,
                            title,
                            self.view == k,
                            action(ScoreAction::View(k)),
                        );
                    }
                }
                let first = fields.len().min(FIELDS);
                match self.view {
                    0 => show_fields(d, b, &mut self.scroll, &fields[..first], false),
                    1 => show_fields(d, b, &mut self.scroll, &fields[first..], true),
                    view => {
                        self.scroll.fit(0, FIELDS / 2, FIELD_TOP, FIELD_STEP);
                        if self.detail.is_some() {
                            label(d, 40., 293., 22., 980., GREEN, "Loading score statistics…");
                        } else if view == 2 {
                            draw_grid(d, b, &self.data, self.grid_mode);
                        } else {
                            draw_graph(d, b, &self.data, self.hands, self.distribution, pointer);
                        }
                    }
                }
                let watchable = browser::has_replay(v);
                b(
                    d,
                    909.,
                    618.,
                    259.,
                    46.,
                    if h.busy() {
                        "Opening replay…"
                    } else if watchable {
                        "Watch replay"
                    } else {
                        "No replay available"
                    },
                    watchable,
                    if watchable && !h.busy() {
                        Action::Watch(i)
                    } else {
                        Action::None
                    },
                );
                let status = if !h.status.is_empty() {
                    &h.status[..]
                } else if self.detail.is_some() {
                    "Loading statistics…"
                } else {
                    &self.message[..]
                };
                label_lines(d, 36., 632., 17., 850., MUTED, status, 2);
            }
        }
    }
}
fn reaction_ms(row: &Value, data: &Value, speed: f32) -> Option<u32> {
    let distance = data["jump"].as_f64()? as f32;
    if distance <= 0. || speed <= 0. {
        return None;
    }
    let mods = data["mods"]
        .as_str()
        .or_else(|| row["mods"].as_str())
        .unwrap_or("");
    let rate = mods
        .split([',', '+'])
        .map(str::trim)
        .find(|token| matches!(*token, "FS" | "SS" | "SF"))
        .and_then(crate::game::verify::playback_mods)
        .map_or(1., |m| m.rate());
    let ms = 500. * distance / (speed * rate);
    (ms.is_finite() && ms >= 0.5).then(|| ms.round() as u32)
}

#[test]
fn score_reaction_time_uses_recorded_distance_and_player_speed() {
    let row = json!({"mods":"NF+FS"});
    let mut data = json!({"jump":21.600000381469727});
    assert_eq!(reaction_ms(&row, &data, 18.), Some(500));
    for (mods, ms) in [("", 600), ("GN, SF", 400), ("SS", 706)] {
        data["mods"] = json!(mods);
        assert_eq!(reaction_ms(&row, &data, 18.), Some(ms));
    }
    assert_eq!(reaction_ms(&row, &json!({}), 18.), None);
    assert_eq!(reaction_ms(&row, &json!({"jump":0}), 18.), None);
}

#[test]
fn loading_reaction_time_keeps_existing_stats_in_place() {
    let mut b = Boards {
        score_njs: Some(15.),
        ..Default::default()
    };
    let info: Vec<_> = (0..15).map(|i| json!(["Stat", i])).collect();
    let row = json!({"id":"42","info":info,"replay":"ss:42"});
    let (_tx, rx) = mpsc::channel();
    b.detail = Some(rx);
    let before = b.score_fields(&row, &Value::Null);
    assert_eq!(before[FIELDS], json!(["Jump distance (JD)", "…"]));
    assert_eq!(before[FIELDS + 1], json!(["Reaction time (JD)", "…"]));
    b.detail = None;
    let detail = json!({"jump":24., "info":[["Jump distance (m)", "24"],["Jump distance","24"],["New data",5]]});
    let after = b.score_fields(&row, &detail);
    assert_eq!(after[FIELDS], json!(["Jump distance (JD)", "24 m"]));
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after[FIELDS + 1], json!(["Reaction time (JD)", "800 ms"]));
    assert_eq!(&before[..FIELDS], &after[..FIELDS]);
    assert_eq!(&before[FIELDS + 2..], &after[FIELDS + 2..before.len()]);
    let missing = b.score_fields(&row, &Value::Null);
    assert_eq!(missing[FIELDS][1], "Unavailable");
    assert_eq!(missing.len(), before.len());
}

impl Boards {
    fn score_fields(&self, v: &Value, data: &Value) -> Vec<Value> {
        let mut fields = vec![
            json!(["Base score", digits(&v["score"])]),
            json!(["Player ID", v["playerId"]]),
        ];
        if let Some(stamp) = v["timestamp"].as_str().filter(|s| !s.is_empty()) {
            fields.push(json!(["Played (UTC)", stamp]));
        }
        for entry in rows(&v["info"]).iter().chain(rows(&data["info"])) {
            if self.score_njs.is_some()
                && matches!(
                    entry[0].as_str(),
                    Some("Jump distance (m)" | "Jump distance")
                )
            {
                continue;
            }
            if entry.is_array() && !fields.contains(entry) {
                fields.push(entry.clone());
            }
        }
        // Reserve both cells together so the rest of Stats stays put as details arrive.
        if let Some(speed) = self.score_njs {
            let pending = if self.detail.is_some() {
                "…"
            } else {
                "Unavailable"
            };
            let distance = data["jump"]
                .as_f64()
                .filter(|x| *x > 0.)
                .map(|x| {
                    format!(
                        "{} m",
                        format!("{x:.3}")
                            .trim_end_matches('0')
                            .trim_end_matches('.')
                    )
                })
                .unwrap_or_else(|| pending.into());
            let value = reaction_ms(v, data, speed)
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_else(|| pending.into());
            if fields.len() < FIELDS {
                fields.resize(FIELDS, Value::Null);
            }
            fields.insert(FIELDS, json!(["Jump distance (JD)", distance]));
            fields.insert(FIELDS + 1, json!(["Reaction time (JD)", value]));
        }
        fields
    }
}
/// Labelled values in two columns of one continuous list. Stats keeps room
/// for the scroll bar, so its columns stay put while more values arrive.
fn show_fields(
    d: &mut Draw,
    b: &mut Button<'_>,
    scroll: &mut browser::Scroll,
    entries: &[Value],
    room: bool,
) {
    let lines = scroll.fit(entries.len().div_ceil(2), FIELDS / 2, FIELD_TOP, FIELD_STEP);
    let w = if room || scroll.moves() { 540. } else { 560. };
    for i in lines {
        let Some([y, high, height]) = scroll.row(i, 59.) else {
            continue;
        };
        for (column, pair) in entries.iter().skip(i * 2).take(2).enumerate() {
            if pair.is_null() {
                continue;
            }
            let x = 36. + column as f32 * (w + 12.);
            browser::round(d, x, high, w, height, 10., 0., browser::SLAB);
            scroll.clip(d, y, 59., |d| {
                let name = display(&pair[0]);
                let text = if name.ends_with("(UTC)")
                    || matches!(name.as_str(), "Date" | "Ranked" | "Ranked since")
                {
                    dated(&pair[1])
                } else {
                    display(&pair[1])
                };
                let size = if d.measure(&text, 20. * UNIT) > (w - 30.) * UNIT {
                    15.
                } else {
                    20.
                };
                // Two lines fill the card, one stands in its middle.
                let two = d.measure(&text, size * UNIT) > (w - 24.) * UNIT;
                let top = if two { y } else { y + 5. };
                label(d, x + 12., top + 5., 15., w - 24., MUTED, &name);
                label_lines(d, x + 12., top + 23., size, w - 24., WHITE, &text, 2);
            });
        }
    }
    scroll.bar(d, b);
}
fn draw_grid(d: &mut Draw, b: &mut Button<'_>, data: &Value, mode: usize) {
    label(d, 36., 232., 18., 990., MUTED, "Cut accuracy");
    let grid = &data["grid"];
    if rows(grid).len() != 12 {
        label(
            d,
            36.,
            300.,
            20.,
            900.,
            WHITE,
            "No grid data for this score.",
        );
        return;
    }
    let mut cells = &data["cells"];
    if rows(&data["groups"]).len() == 5 {
        let name = [
            "All cuts",
            "Middle lanes",
            "Outer lanes",
            "Crossovers",
            "Forehands",
            "Backhands",
        ][mode];
        b(
            d,
            907.,
            220.,
            260.,
            38.,
            name,
            true,
            action(ScoreAction::GridMode),
        );
        if mode > 0 {
            cells = &data["groups"][mode - 1];
        }
    }
    let values: Vec<_> = rows(grid)
        .iter()
        .enumerate()
        .map(|(i, g)| {
            if mode > 0 {
                cells[i]["avgScore"].as_f64().unwrap_or_default() / 115.
            } else {
                g.as_f64().unwrap_or_default()
            }
        })
        .collect();
    let low = values
        .iter()
        .copied()
        .filter(|&x| x > 0.)
        .fold(1., f64::min);
    let high = values.iter().copied().fold(0., f64::max);
    for (i, v) in values.into_iter().enumerate() {
        let x = 36. + (i % 4) as f32 * 285.;
        let y = 272. + (i / 4) as f32 * 110.;
        let weight = ((v - low) / (high - low).max(0.0001)).clamp(0., 1.) as f32;
        browser::round(
            d,
            x,
            y,
            276.,
            102.,
            14.,
            0.,
            if v > 0. {
                [
                    0.23 - 0.18 * weight,
                    0.085 + 0.23 * weight,
                    0.12 + 0.16 * weight,
                    1.,
                ]
            } else {
                browser::SLAB
            },
        );
        let s = if v > 0. {
            format!("{:.2}%", v * 100.)
        } else {
            "–".into()
        };
        label(d, x + 24., y + 20., 27., 226., WHITE, &s);
        if v > 0. {
            let cuts = cells[i]["count"]
                .as_u64()
                .map_or(String::new(), |n| format!("    {n} cuts"));
            label(
                d,
                x + 24.,
                y + 60.,
                18.,
                226.,
                WHITE,
                &format!("{:.2} pts{cuts}", v * 115.),
            );
        }
    }
}
fn draw_graph(
    d: &mut Draw,
    b: &mut Button<'_>,
    data: &Value,
    hands: bool,
    distribution: bool,
    pointer: (f32, f32),
) {
    if rows(&data["leftDistribution"]).len() == 16 {
        b(
            d,
            688.,
            220.,
            237.,
            36.,
            if distribution {
                "Show timeline"
            } else {
                "Center distribution"
            },
            distribution,
            action(ScoreAction::Distribution),
        );
        if distribution {
            label(d, 36., 232., 19., 490., WHITE, "Center score distribution");
            for (j, (key, name)) in [("leftDistribution", "Left"), ("rightDistribution", "Right")]
                .into_iter()
                .enumerate()
            {
                label(d, 511. + j as f32 * 78., 232., 18., 70., HANDS[j], name);
                for (i, val) in rows(&data[key]).iter().enumerate().take(16) {
                    let x = 38. + i as f32 * 70.;
                    let y = 547. - val.as_f64().unwrap_or_default().clamp(0., 1.) as f32 * 230.;
                    rect(d, x + 6. + j as f32 * 28., y, 24., 547. - y, 0., HANDS[j]);
                    label(
                        d,
                        x + 8.,
                        y - 41. + j as f32 * 18.,
                        14.,
                        62.,
                        HANDS[j],
                        &format!("{:.1}%", val.as_f64().unwrap_or_default() * 100.),
                    );
                    if j == 0 {
                        label(d, x + 20., 561., 17., 56., WHITE, &i.to_string());
                    }
                }
            }
            return;
        }
    }
    let separate = !rows(&data["graphLeft"]).is_empty() || !rows(&data["graphRight"]).is_empty();
    let hands = separate && (hands || rows(&data["graph"]).is_empty());
    if separate {
        b(
            d,
            935.,
            220.,
            233.,
            36.,
            if hands {
                "Show overall"
            } else {
                "Show per hand"
            },
            hands,
            action(ScoreAction::Hands),
        );
    }
    let series = if hands {
        vec![("graphLeft", HANDS[0]), ("graphRight", HANDS[1])]
    } else {
        vec![("graph", GREEN)]
    };
    let values = series
        .iter()
        .flat_map(|(k, _)| rows(&data[k]).iter().filter_map(Value::as_f64));
    let lo = values.clone().fold(1.0, f64::min).min(0.99);
    if values.count() == 0 {
        label(
            d,
            36.,
            300.,
            20.,
            900.,
            WHITE,
            "No timeline data for this score.",
        );
        return;
    }
    if hands {
        label(d, 36., 232., 18., 130., HANDS[0], "Left hand");
        label(d, 172., 232., 18., 130., HANDS[1], "Right hand");
    } else {
        label(d, 36., 232., 18., 580., GREEN, "Accuracy over the song");
    }
    let low = (lo * 100.).floor() / 100.;
    for i in 0..=4 {
        let t = i as f32 * 0.25;
        label(
            d,
            36.,
            268. + t * 286.,
            15.,
            69.,
            MUTED,
            &format!("{:.1}%", 100. - t as f64 * (1. - low) * 100.),
        );
        rect(
            d,
            110.,
            274. + t * 286.,
            1040.,
            2.,
            0.,
            [0.13, 0.18, 0.25, 1.],
        );
    }
    let time = |fraction: f32| {
        let seconds = (data["endTime"].as_f64().unwrap_or(0.) * fraction as f64).round() as u32;
        if data["endTime"].as_f64().unwrap_or(0.) > 0. {
            format!("{}:{:02}", seconds / 60, seconds % 60)
        } else {
            format!("{:.0}%", fraction * 100.)
        }
    };
    let hover = (110.0..=1150.).contains(&pointer.0) && (275.0..=561.).contains(&pointer.1);
    let fraction = ((pointer.0 - 110.) / 1040.).clamp(0., 1.);
    let (start, end) = (time(0.), time(1.));
    let end_x = 1150. - d.measure(&end, 16.);
    label(d, 110., 574., 16., 180., MUTED, &start);
    label(d, end_x, 574., 16., 90., MUTED, &end);
    if hover {
        rect(d, pointer.0 - 1., 275., 2., 286., 0.009, WHITE);
        // The values follow the line and stay clear of the times at both ends.
        let mut shown = vec![(time(fraction), WHITE)];
        for (key, color) in &series {
            let samples = rows(&data[*key]);
            let index = (fraction * samples.len().saturating_sub(1) as f32).round() as usize;
            if let Some(n) = samples.get(index).and_then(Value::as_f64) {
                shown.push((format!("{:.3}%", n * 100.), *color));
            }
        }
        let widths: Vec<_> = shown.iter().map(|(text, _)| d.measure(text, 18.)).collect();
        let total = widths.iter().sum::<f32>() + 18. * (shown.len() - 1) as f32;
        let first = 134. + d.measure(&start, 16.);
        let mut x = (pointer.0 - total / 2.).clamp(first, (end_x - 24. - total).max(first));
        for ((text, color), w) in shown.iter().zip(widths) {
            label(d, x, 572., 18., w + 4., *color, text);
            x += w + 18.;
        }
    }
    for (key, color) in series {
        let samples = rows(&data[key]);
        let mut prev = None;
        for (i, v) in samples.iter().enumerate() {
            let Some(n) = v.as_f64() else {
                prev = None;
                continue;
            };
            let x = 110. + i as f32 / samples.len().saturating_sub(1).max(1) as f32 * 1040.;
            let y = 275. + ((1. - n) / (1. - low)).clamp(0., 1.) as f32 * 286.;
            let pt = panel(x, y, 0.007);
            if let Some(last) = prev {
                d.bar(last, pt, 2.5 * UNIT, color);
            }
            prev = Some(pt);
        }
    }
}
