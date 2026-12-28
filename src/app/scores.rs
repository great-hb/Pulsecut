//! Leaderboards share a panel and navigation. Provider data is kept per request.
use super::*;
use keyboard::Button;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

/// Values stand in three columns. A score shows five rows of them at a time.
const COLUMNS: usize = 3;
const LINES: usize = 5;
const FIELD_STEP: f32 = 72.;
/// Where the pages of a score start, below its head and tabs.
const TOP: f32 = 246.;
const VIEWS: [&str; 4] = ["Overview", "Stats", "Grid", "Graph"];
/// What describes a run, in the order Overview shows it. Stats lists the rest.
const OVERVIEW: &[&str] = &[
    "Misses",
    "Missed notes",
    "Bad cuts",
    "Bomb cuts",
    "Bomb hits",
    "Walls hit",
    "Wall hits",
    "Max combo",
    "115 streak",
    "Best 115 streak",
    "Full combo",
    "FC accuracy",
    "Full combo accuracy",
    "FC PP",
    "AP when weighted",
    "Pauses",
    "Headset",
    "Controller",
    "Left controller",
    "Right controller",
    "Player rank",
    "Rank when set",
    "Personal best",
    "Plays",
    "Play count",
    "XP earned",
    "Outcome",
];
/// Left, top, width and height of the graph.
const PLOT: [f32; 4] = [110., 300., 1054., 266.];
const FLAG_SLOT: usize = 23;
const FLAGS: &[u8] = include_bytes!("../../assets/flags.bin");
const FLAG_SIZE: usize = 2 + 32 * 20 * 4;
static COUNTRIES: LazyLock<HashMap<[u8; 2], usize>> = LazyLock::new(|| {
    let flags = FLAGS.chunks_exact(FLAG_SIZE).enumerate();
    flags.map(|(i, flag)| ([flag[0], flag[1]], i)).collect()
});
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
/// The scopes a service offers on its filter page.
pub(super) fn scopes(tab: usize) -> &'static [usize] {
    match tab {
        hub::HB => &[0],
        1 => &[0, 3],
        _ => &[0, 1],
    }
}
enum Panel {
    Filters,
    Map(MapDetails),
    Row(usize),
}
#[derive(Default)]
pub(super) struct Boards {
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
    portraits: Portraits,
    /// How many scores had their pictures requested.
    asked: usize,
    started: bool,
    loaded_flags: HashSet<usize>,
    grid_mode: usize,
    distribution: bool,
}

/// Profile pictures. They stay in memory and take one of the image slots
/// while they are in view.
#[derive(Default)]
struct Portraits {
    /// Without pixels while a picture loads and when it can't be shown.
    known: HashMap<String, Vec<u8>>,
    wanted: Vec<String>,
    arriving: Option<Receiver<(String, Vec<u8>)>>,
    /// The picture in each slot and when it was last drawn.
    slots: [(String, u64); FLAG_SLOT - 1],
    clock: u64,
}
impl Portraits {
    fn request(&mut self, url: &str) {
        if !url.is_empty() && !self.known.contains_key(url) {
            self.known.insert(url.to_owned(), Vec::new());
            self.wanted.push(url.to_owned());
        }
    }
    /// A new board comes first, and failed pictures get another try.
    fn next_board(&mut self) {
        self.wanted.clear();
        self.known.retain(|_, pixels| !pixels.is_empty());
    }
    fn loading(&self) -> bool {
        self.arriving.is_some() || !self.wanted.is_empty()
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.arriving {
            loop {
                match rx.try_recv() {
                    Ok((url, pixels)) => self.known.insert(url, pixels),
                    Err(mpsc::TryRecvError::Empty) => return,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                };
            }
            self.arriving = None;
        }
        // The latest requests are the ones in view.
        let mut batch = Vec::new();
        while batch.len() < 12 {
            let Some(url) = self.wanted.pop() else { break };
            if self.known.get(&url).is_none_or(Vec::is_empty) {
                batch.push(url);
            }
        }
        if batch.is_empty() {
            return;
        }
        if self.known.len() > 256 {
            // Drawing asks again for a picture that comes back into view.
            let held: HashSet<_> = self.slots.iter().map(|(url, _)| url).collect();
            self.known
                .retain(|url, pixels| pixels.is_empty() || held.contains(url));
        }
        let (tx, rx) = mpsc::channel();
        self.arriving = Some(rx);
        thread::spawn(move || hub::avatars(batch, &tx));
    }
    /// The image slot with this picture, once it is loaded.
    fn slot(&mut self, d: &mut Draw, url: &str) -> Option<usize> {
        if url.is_empty() {
            return None;
        }
        self.request(url);
        let at = match self.slots.iter().position(|(held, _)| held == url) {
            Some(at) => at,
            None => {
                let pixels = self.known.get(url).filter(|p| !p.is_empty())?;
                // The picture drawn longest ago makes room.
                let at = (0..self.slots.len()).min_by_key(|&i| self.slots[i].1)?;
                d.upload_image(1 + at, 64, 64, pixels);
                self.slots[at].0 = url.to_owned();
                at
            }
        };
        self.clock += 1;
        self.slots[at].1 = self.clock;
        Some(1 + at)
    }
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
/// What a score earned and in which points.
fn worth(v: &Value) -> Option<(String, &'static str)> {
    if v.get("ap").is_some() {
        Some((stat(&v["ap"], 2, ""), "AP"))
    } else {
        v["pp"].as_f64().filter(|&p| p > 0.)?;
        Some((stat(&v["pp"], 2, ""), "pp"))
    }
}
pub(super) fn points(v: &Value) -> String {
    if v["combo"].is_number() && v.get("pp").is_none() && v.get("ap").is_none() {
        format!("{} combo", v["combo"])
    } else {
        worth(v).map_or_else(String::new, |(value, unit)| format!("{value} {unit}"))
    }
}
/// The result with modifiers, where a service has one.
pub(super) fn result(v: &Value) -> &Value {
    if v["modified"].is_number() {
        &v["modified"]
    } else {
        &v["score"]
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
                let song = self
                    .filter
                    .get(self.sel)
                    .map_or("", |&i| self.songs[i].title.as_str());
                b.panel = Some(Panel::Map(MapDetails::new(&self.hub.board["info"], song)));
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

/// A filter to type, with its name on the left and its value on the right.
fn entry(
    d: &mut Draw,
    b: &mut Button<'_>,
    [x, y, w, h]: [f32; 4],
    name: &str,
    value: &str,
    on: bool,
    input: Input,
) {
    b(d, x, y, w, h, "", on, Action::Input(input));
    let top = y + h * 0.5 - 25. * 0.54;
    browser::line(d, x + 19., top, 25., w * 0.5, WHITE, name);
    let (value, tint) = if value.is_empty() {
        ("Not set", MUTED)
    } else {
        (value, GREEN)
    };
    browser::ending(d, x + w - 19., top, 25., w * 0.5 - 38., tint, value);
}

/// Shown while a profile picture loads and for players without one.
pub(super) fn no_avatar(d: &mut Draw, [x, y, size]: [f32; 3]) {
    let radius = browser::corner(size);
    browser::round(d, x, y, size, size, radius, 0.008, browser::SURFACE);
    let (cx, cy) = (x + size * 0.5, y + size * 0.5);
    browser::Icon::User.draw(d, cx, cy, size * 0.62, MUTED);
}

impl Boards {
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
        self.portraits.loading()
    }
    #[cfg(test)]
    pub(super) fn fetching_stats(&self) -> bool {
        self.detail.is_some()
    }
    /// Get ready for the scores of another chart or service.
    pub(super) fn prepare(&mut self, tab: usize) {
        self.close();
        self.portraits.next_board();
        self.asked = 0;
        self.started = false;
        if matches!(tab, 1..=hub::HB) {
            self.provider = tab - 1;
        }
    }
    pub(super) fn options(&self, tab: usize) -> Value {
        let f = &self.filters[tab - 1];
        let mut options = json!({"scope":SCOPES[f.scope].0});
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
    pub(super) fn poll(&mut self, h: &Hub) {
        if !matches!(h.tab, 1..=hub::HB) {
            return;
        }
        if !self.started && h.board.is_object() {
            self.started = true;
            let choices = rows(&h.board[if h.tab == 1 { "contexts" } else { "realms" }]);
            if !choices.is_empty() {
                self.filters[self.provider].contexts = choices
                    .iter()
                    .map(|c| (display(&c[0]), display(&c[1])))
                    .collect();
            }
        }
        if self.asked != h.rows.len() {
            self.asked = h.rows.len();
            // The last request is served first, so ask from the bottom up.
            for row in h.rows.iter().rev() {
                self.portraits.request(row["avatar"].as_str().unwrap_or(""));
            }
        }
        self.portraits.poll();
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
    pub(super) fn scope(&self, tab: usize) -> &'static str {
        SCOPES[self.filters[tab - 1].scope].1
    }
    /// Draw the part of a profile picture in view. Returns false while there is none.
    pub(super) fn avatar(
        &mut self,
        d: &mut Draw,
        v: &Value,
        [x, y, size]: [f32; 3],
        part: [f32; 2],
    ) -> bool {
        let url = v["avatar"].as_str().unwrap_or("");
        let Some(slot) = self.portraits.slot(d, url) else {
            return false;
        };
        if part[0] < part[1] {
            d.image_slice(slot, [x, y, size, size], part, browser::corner(size));
        }
        true
    }
    /// Draw the part of a player's flag in view. Returns false when there is none.
    pub(super) fn flag(
        &mut self,
        d: &mut Draw,
        v: &Value,
        [x, y]: [f32; 2],
        part: [f32; 2],
    ) -> bool {
        let country = v["country"].as_str().unwrap_or("").to_ascii_uppercase();
        let Some(&i) = <[u8; 2]>::try_from(country.as_bytes())
            .ok()
            .and_then(|code| COUNTRIES.get(&code))
        else {
            return false;
        };
        if self.loaded_flags.insert(i) {
            let pixels = &FLAGS[i * FLAG_SIZE + 2..(i + 1) * FLAG_SIZE];
            d.upload_image(FLAG_SLOT + i, 32, 20, pixels);
        }
        if part[0] < part[1] {
            d.image_slice(FLAG_SLOT + i, [x, y, 32., 20.], part, 3.);
        }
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
        let Some(panel) = &self.panel else { return };
        let title = match panel {
            Panel::Row(_) => "Score details".to_owned(),
            Panel::Map(_) => format!("{} map details", hub::BOARD_NAMES[h.tab]),
            Panel::Filters => format!("{} filters", hub::BOARD_NAMES[h.tab]),
        };
        browser::header(d, b, &title, "Back to songs");
        match panel {
            Panel::Filters => self.draw_filters(d, h, b),
            Panel::Map(map) => {
                map.heading(d);
                show_fields(d, b, &mut self.scroll, &map.fields, 154., 7, false);
            }
            Panel::Row(i) => self.draw_score(d, h, b, *i, pointer),
        }
    }
    fn draw_filters(&self, d: &mut Draw, h: &Hub, b: &mut Button<'_>) {
        let bl = h.tab == 1;
        let f = &self.filters[self.provider];
        let scopes = scopes(h.tab);
        let pitch = 1138. / scopes.len() as f32;
        for (i, &scope) in scopes.iter().enumerate() {
            // Scores of a country need a country first.
            let pick = if scope == 1 && f.country.is_empty() {
                Action::Input(Input::Country)
            } else {
                action(ScoreAction::Scope(scope))
            };
            b(
                d,
                36. + i as f32 * pitch,
                94.,
                pitch - 10.,
                56.,
                SCOPES[scope].1,
                scope == f.scope,
                pick,
            );
        }
        if h.tab == hub::HB {
            return;
        }
        let mut y = 176.;
        if h.tab != hub::ACC {
            let title = if bl { "Leaderboard context" } else { "Realm" };
            label(d, 36., y, 18., 1080., GREEN, title);
            // Every filter stays in view, with more in each row when needed.
            let columns = f.contexts.len().div_ceil(if bl { 4 } else { 1 }).max(3);
            let pitch = 1142. / columns as f32;
            y += 34.;
            for (k, (id, name)) in f.contexts.iter().enumerate() {
                b(
                    d,
                    36. + (k % columns) as f32 * pitch,
                    y + (k / columns) as f32 * 56.,
                    pitch - 14.,
                    46.,
                    name,
                    id == &f.context || (k == 0 && f.context.is_empty()),
                    action(ScoreAction::Context(k)),
                );
            }
            if f.contexts.is_empty() {
                label(d, 36., y + 15., 19., 1060., WHITE, "No filters available");
            }
            y += 56. * f.contexts.len().div_ceil(columns).max(1) as f32 + 16.;
        }
        label(d, 36., y, 18., 1080., GREEN, "More filters");
        let (y, pitch) = (y + 34., 1142. / 3.);
        let place = [36., y, pitch - 14., 60.];
        if bl {
            entry(d, b, place, "Clan", &f.clan, f.scope == 2, Input::Clan);
            return;
        }
        entry(
            d,
            b,
            place,
            "Country",
            &f.country,
            f.scope == 1,
            Input::Country,
        );
        if h.tab != hub::ACC {
            let place = [36. + pitch, y, pitch - 14., 60.];
            let hide = action(ScoreAction::HideNa);
            browser::toggle(d, b, place, "Hide No Arrows", f.hide_na, hide);
        }
    }
    /// The player on the left and the result on the right.
    fn draw_head(&mut self, d: &mut Draw, v: &Value) {
        let picture = [36., 92., 76.];
        if !self.avatar(d, v, picture, [0., 1.]) {
            no_avatar(d, picture);
        }
        let mut figures = vec![("Score".to_owned(), digits(result(v)), WHITE)];
        if v["accuracy"].is_number() {
            figures.push(("Accuracy".into(), stat(&v["accuracy"], 3, "%"), GREEN));
        }
        if let Some((value, unit)) = worth(v) {
            figures.push((unit.to_uppercase(), value, GOLD));
        }
        const FIGURE: f32 = 176.;
        let right = 1164. - FIGURE * figures.len() as f32;
        for (i, (name, value, color)) in figures.iter().enumerate() {
            let x = right + FIGURE * i as f32;
            if i > 0 {
                rect(d, x - 1., 102., 2., 56., 0., browser::HAIRLINE);
            }
            browser::mid(d, x, 98., 18., FIGURE, MUTED, name);
            browser::mid(d, x, 123., 32., FIGURE, *color, value);
        }
        let left = 130.;
        let name = display(&v["name"]);
        let mods = display(&v["mods"]);
        let tag = if mods.is_empty() {
            0.
        } else {
            (d.measure(&mods, 16.) + 24.).min(230.)
        };
        let room = right - left - 24. - if tag > 0. { tag + 14. } else { 0. };
        let w = (d.measure(&name, 30.) + 2.).min(room);
        browser::line(d, left, 96., 30., w, WHITE, &name);
        if tag > 0. {
            browser::pill(d, left + w + 14., 98., tag, 28., MUTED, &mods);
        }
        let rank = format!("#{}", digits(&v["rank"]));
        browser::line(d, left, 138., 23., 150., GOLD, &rank);
        let mut x = left + d.measure(&rank, 23.) + 18.;
        if self.flag(d, v, [x, 141.], [0., 1.]) {
            x += 42.;
        }
        for text in [display(&v["country"]), dated(&v["date"])] {
            if !text.is_empty() {
                let w = d.measure(&text, 20.);
                browser::line(d, x, 140., 20., w + 3., MUTED, &text);
                x += w + 22.;
            }
        }
    }
    fn draw_score(
        &mut self,
        d: &mut Draw,
        h: &Hub,
        b: &mut Button<'_>,
        i: usize,
        pointer: (f32, f32),
    ) {
        let Ok(v) = h.row(i) else { return };
        self.draw_head(d, v);
        if self.filters[self.provider].scope == 3 {
            show_fields(d, b, &mut self.scroll, rows(&v["info"]), 194., LINES, false);
            footnote(d, &format!("Updated {} UTC", dated(&v["timestamp"])));
            b(
                d,
                859.,
                618.,
                305.,
                54.,
                "View member scores",
                true,
                action(ScoreAction::Members(i)),
            );
            return;
        }
        let [run, more] = self.score_fields(v, &self.data);
        let linked = !matches!(h.tab, hub::HB | hub::ACC) || v["replay"].is_string();
        self.views = [true, !more.is_empty(), linked, linked];
        if !self.views[self.view] {
            self.view = 0;
        }
        for (k, title) in VIEWS.into_iter().enumerate() {
            if self.views[k] {
                b(
                    d,
                    36. + k as f32 * 285.,
                    186.,
                    273.,
                    48.,
                    title,
                    self.view == k,
                    action(ScoreAction::View(k)),
                );
            }
        }
        match self.view {
            0 => show_fields(d, b, &mut self.scroll, &run, TOP, LINES, false),
            1 => show_fields(d, b, &mut self.scroll, &more, TOP, LINES, true),
            view => {
                self.scroll.fit(0, LINES, TOP, FIELD_STEP);
                if self.detail.is_some() {
                    message(d, "Loading score statistics…");
                } else if view == 2 {
                    draw_grid(d, b, &self.data, self.grid_mode);
                } else {
                    draw_graph(d, b, &self.data, self.hands, self.distribution, pointer);
                }
            }
        }
        let watchable = hub::has_replay(v);
        b(
            d,
            905.,
            618.,
            259.,
            54.,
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
        footnote(
            d,
            if !h.status.is_empty() {
                &h.status
            } else if self.detail.is_some() {
                "Loading statistics…"
            } else {
                &self.message
            },
        );
    }
}
/// A note beside the button at the bottom of a score.
fn footnote(d: &mut Draw, text: &str) {
    if d.measure(text, 19.) <= 790. {
        browser::line(d, 36., 634.5, 19., 800., MUTED, text);
    } else {
        label_lines(d, 36., 625., 17., 800., MUTED, text, 2);
    }
}
/// Fills a page of a score that has nothing else to show.
fn message(d: &mut Draw, text: &str) {
    browser::mid(d, 36., 410., 25., 1128., MUTED, text);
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
    let row = json!({"id":"42","playerId":"7","score":90,"modified":99,"replay":"ss:42","info":[
        ["Weight",1],["Headset","Quest 2"],["Modifiers","FS"],["Misses",2],["Platform","steam"]]});
    let (_tx, rx) = mpsc::channel();
    b.detail = Some(rx);
    let [run, before] = b.score_fields(&row, &Value::Null);
    let expected = json!([["Base score", "90"], ["Misses", 2], ["Headset", "Quest 2"]]);
    assert_eq!(json!(run), expected);
    let pending = json!([["Jump distance (JD)", "…"], ["Reaction time (JD)", "…"]]);
    assert_eq!(json!(before[..2]), pending);
    b.detail = None;
    let detail = json!({"jump":24., "info":[["Jump distance (m)","24"],["Jump distance","24"],["Misses",2],["New data",5]]});
    let [same, after] = b.score_fields(&row, &detail);
    assert_eq!(same, run);
    let loaded = json!([
        ["Jump distance (JD)", "24 m"],
        ["Reaction time (JD)", "800 ms"]
    ]);
    assert_eq!(json!(after[..2]), loaded);
    assert_eq!(after[2..before.len()], before[2..]);
    assert_eq!(json!(after[before.len()..]), json!([["New data", 5]]));
    let [_, missing] = b.score_fields(&row, &Value::Null);
    assert_eq!(missing[0][1], "Unavailable");
    assert_eq!(missing.len(), before.len());
}

impl Boards {
    /// The values for Overview and for Stats. Overview only uses what came with
    /// the leaderboard, so it stays put while the details load.
    fn score_fields(&self, v: &Value, data: &Value) -> [Vec<Value>; 2] {
        let info = rows(&v["info"]);
        let mut run = Vec::new();
        if result(v) != &v["score"] {
            run.push(json!(["Base score", digits(&v["score"])]));
        }
        if self.provider + 1 == hub::HB {
            run.extend(info.iter().cloned());
        } else {
            let find = |name: &&str| info.iter().find(|entry| entry[0] == **name);
            let shown = OVERVIEW.iter().filter_map(find);
            run.extend(shown.filter(|entry| !worthless(entry)).cloned());
        }
        let mut more = Vec::new();
        // Both cells are there from the start, so the rest of Stats stays put.
        if let Some(speed) = self.score_njs {
            let pending = if self.detail.is_some() {
                "…"
            } else {
                "Unavailable"
            };
            let distance = data["jump"]
                .as_f64()
                .filter(|x| *x > 0.)
                .map_or_else(|| pending.into(), |x| format!("{} m", display(&json!(x))));
            let reaction = reaction_ms(v, data, speed)
                .map_or_else(|| pending.into(), |ms: u32| format!("{ms} ms"));
            more.push(json!(["Jump distance (JD)", distance]));
            more.push(json!(["Reaction time (JD)", reaction]));
        }
        for (name, value) in [
            ("Player ID", &v["playerId"]),
            ("Played (UTC)", &v["timestamp"]),
        ] {
            if !display(value).is_empty() {
                more.push(json!([name, value]));
            }
        }
        for entry in info.iter().chain(rows(&data["info"])) {
            let shown = match entry[0].as_str() {
                // The head of the page has these.
                Some("Modified score" | "Modifiers" | "Mods" | "Country" | "Date") => true,
                Some("Jump distance (m)" | "Jump distance") => self.score_njs.is_some(),
                Some(_) => worthless(entry),
                None => true,
            };
            let known = |list: &[Value]| list.iter().any(|e| e[0] == entry[0]);
            if !shown && !known(&run) && !known(&more) {
                more.push(entry.clone());
            }
        }
        [run, more]
    }
}
/// A map without points has none for a full combo either.
fn worthless(entry: &Value) -> bool {
    entry[0] == "FC PP" && entry[1] == "0.00"
}
/// Separate the chart identity from the provider's remaining fields once,
/// when opening Map details. Hitbloq omits the song title.
struct MapDetails {
    song: String,
    mode: String,
    difficulty: String,
    fields: Vec<Value>,
}
impl MapDetails {
    fn new(info: &Value, fallback: &str) -> Self {
        let mut map = Self {
            song: fallback.to_owned(),
            mode: String::new(),
            difficulty: String::new(),
            fields: Vec::new(),
        };
        for pair in rows(info) {
            let text = pair[1].as_str().unwrap_or("").trim();
            match pair[0].as_str() {
                Some("Song") => {
                    if !text.is_empty() {
                        map.song = text.to_owned();
                    }
                }
                Some("Mode") if !text.is_empty() => map.mode = browser::mode_name(text).into(),
                Some("Difficulty") => map.difficulty = text.replace("ExpertPlus", "Expert+"),
                _ => map.fields.push(pair.clone()),
            }
        }
        map
    }
    fn heading(&self, d: &mut Draw) {
        let mut right = 1164.;
        for (text, color) in [(&self.difficulty, GREEN), (&self.mode, MUTED)] {
            if !text.is_empty() {
                let w = (d.measure(text, 22.) + 30.).min(248.);
                browser::pill(d, right - w, 97., w, 40., color, text);
                right -= w + 12.;
            }
        }
        browser::Icon::Music.draw(d, 51., 117., 26., GREEN);
        let w = right - 86.;
        let size = ((w - 3.) / d.measure(&self.song, 1.).max(1.)).clamp(20., 30.);
        browser::line(d, 79., 117. - size * 0.54, size, w, WHITE, &self.song);
    }
}
#[test]
fn map_details_keep_the_chart_in_the_heading_once() {
    let info = json!([
        ["Mode", "OneSaber"],
        ["Difficulty", "ExpertPlus"],
        ["Pools", "Tech"]
    ]);
    let map = MapDetails::new(&info, "Local title");
    assert_eq!(map.song, "Local title");
    assert_eq!(map.mode, "One saber");
    assert_eq!(map.difficulty, "Expert+");
    assert_eq!(map.fields, [json!(["Pools", "Tech"])]);
    let info = json!([
        ["Song", "Online title"],
        ["Artist", "A"],
        ["Scores", "1,200"]
    ]);
    let map = MapDetails::new(&info, "Local title");
    assert_eq!(map.song, "Online title");
    assert_eq!(
        map.fields,
        [json!(["Artist", "A"]), json!(["Scores", "1,200"])]
    );
}
/// Labelled values in three columns of one continuous list. Stats keeps room
/// for the scroll bar, so its columns stay put while more values arrive.
fn show_fields(
    d: &mut Draw,
    b: &mut Button<'_>,
    scroll: &mut browser::Scroll,
    entries: &[Value],
    top: f32,
    lines: usize,
    room: bool,
) {
    let height = FIELD_STEP - 8.;
    let visible = scroll.fit(entries.len().div_ceil(COLUMNS), lines, top, FIELD_STEP);
    let w = if room || scroll.moves() { 354. } else { 368. };
    for i in visible {
        let Some([y, high, part]) = scroll.row(i, height) else {
            continue;
        };
        let cells = entries.iter().skip(i * COLUMNS).take(COLUMNS);
        for (column, pair) in cells.enumerate() {
            let x = 36. + column as f32 * (w + 12.);
            browser::round(d, x, high, w, part, 12., 0., browser::SLAB);
            scroll.clip(d, y, height, |d| {
                let name = display(&pair[0]);
                let text = if name.ends_with("(UTC)")
                    || matches!(name.as_str(), "Date" | "Ranked" | "Ranked since")
                {
                    dated(&pair[1])
                } else {
                    display(&pair[1])
                };
                let inner = w - 36.;
                let size = [23., 19.]
                    .into_iter()
                    .find(|&size| d.measure(&text, size) <= inner);
                if let Some(size) = size {
                    browser::line(d, x + 18., y + 10., 17., inner, MUTED, &name);
                    let below = y + 43. - size * 0.54;
                    browser::line(d, x + 18., below, size, inner + 3., WHITE, &text);
                } else {
                    browser::line(d, x + 18., y + 5., 15., inner, MUTED, &name);
                    label_lines(d, x + 18., y + 23., 15., inner, WHITE, &text, 2);
                }
            });
        }
    }
    scroll.bar(d, b);
}
fn draw_grid(d: &mut Draw, b: &mut Button<'_>, data: &Value, mode: usize) {
    let grid = &data["grid"];
    if rows(grid).len() != 12 {
        message(d, "No grid data for this score.");
        return;
    }
    label(d, 36., 256., 19., 800., MUTED, "Cut accuracy");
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
            904.,
            246.,
            260.,
            40.,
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
        let x = 36. + (i % 4) as f32 * 284.;
        let y = 298. + (i / 4) as f32 * 104.;
        let weight = ((v - low) / (high - low).max(0.0001)).clamp(0., 1.) as f32;
        browser::round(
            d,
            x,
            y,
            276.,
            96.,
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
        if v > 0. {
            label(
                d,
                x + 24.,
                y + 18.,
                28.,
                226.,
                WHITE,
                &format!("{:.2}%", v * 100.),
            );
            let cuts = cells[i]["count"]
                .as_u64()
                .map_or(String::new(), |n| format!("    {n} cuts"));
            label(
                d,
                x + 24.,
                y + 57.,
                18.,
                236.,
                WHITE,
                &format!("{:.2} pts{cuts}", v * 115.),
            );
        } else {
            browser::mid(d, x, y + 33., 28., 276., MUTED, "–");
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
            684.,
            246.,
            237.,
            40.,
            if distribution {
                "Show timeline"
            } else {
                "Center distribution"
            },
            distribution,
            action(ScoreAction::Distribution),
        );
        if distribution {
            const BASE: f32 = 562.;
            label(d, 36., 256., 19., 460., MUTED, "Center score distribution");
            for (j, (key, name)) in [("leftDistribution", "Left"), ("rightDistribution", "Right")]
                .into_iter()
                .enumerate()
            {
                label(d, 511. + j as f32 * 78., 256., 19., 70., HANDS[j], name);
                for (i, val) in rows(&data[key]).iter().enumerate().take(16) {
                    let x = 38. + i as f32 * 71.;
                    let y = BASE - val.as_f64().unwrap_or_default().clamp(0., 1.) as f32 * 225.;
                    rect(d, x + 6. + j as f32 * 28., y, 24., BASE - y, 0., HANDS[j]);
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
                        browser::mid(d, x + 6., 574., 17., 52., WHITE, &i.to_string());
                    }
                }
            }
            return;
        }
    }
    let separate = !rows(&data["graphLeft"]).is_empty() || !rows(&data["graphRight"]).is_empty();
    let hands = separate && (hands || rows(&data["graph"]).is_empty());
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
        message(d, "No timeline data for this score.");
        return;
    }
    if separate {
        b(
            d,
            931.,
            246.,
            233.,
            40.,
            if hands {
                "Show overall"
            } else {
                "Show per hand"
            },
            hands,
            action(ScoreAction::Hands),
        );
    }
    if hands {
        label(d, 36., 256., 19., 130., HANDS[0], "Left hand");
        label(d, 172., 256., 19., 130., HANDS[1], "Right hand");
    } else {
        label(d, 36., 256., 19., 580., MUTED, "Accuracy over the song");
    }
    let [left, top, w, h] = PLOT;
    let low = (lo * 100.).floor() / 100.;
    for i in 0..=4 {
        let t = i as f32 * 0.25;
        label(
            d,
            36.,
            top + t * h - 8.6,
            16.,
            69.,
            MUTED,
            &format!("{:.1}%", 100. - t as f64 * (1. - low) * 100.),
        );
        rect(d, left, top + t * h - 1., w, 2., 0., [0.13, 0.18, 0.25, 1.]);
    }
    let time = |fraction: f32| {
        let seconds = (data["endTime"].as_f64().unwrap_or(0.) * fraction as f64).round() as u32;
        if data["endTime"].as_f64().unwrap_or(0.) > 0. {
            format!("{}:{:02}", seconds / 60, seconds % 60)
        } else {
            format!("{:.0}%", fraction * 100.)
        }
    };
    let hover = (left..=left + w).contains(&pointer.0) && (top..=top + h).contains(&pointer.1);
    let fraction = ((pointer.0 - left) / w).clamp(0., 1.);
    let (start, end) = (time(0.), time(1.));
    let end_x = left + w - d.measure(&end, 17.);
    let below = top + h + 11.;
    label(d, left, below + 0.5, 17., 180., MUTED, &start);
    label(d, end_x, below + 0.5, 17., 90., MUTED, &end);
    if hover {
        rect(d, pointer.0 - 1., top, 2., h, 0.009, WHITE);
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
        let first = left + 24. + d.measure(&start, 17.);
        let mut x = (pointer.0 - total / 2.).clamp(first, (end_x - 24. - total).max(first));
        for ((text, color), w) in shown.iter().zip(widths) {
            label(d, x, below, 18., w + 4., *color, text);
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
            let x = left + i as f32 / samples.len().saturating_sub(1).max(1) as f32 * w;
            let y = top + ((1. - n) / (1. - low)).clamp(0., 1.) as f32 * h;
            let pt = panel(x, y, 0.007);
            if let Some(last) = prev {
                d.bar(last, pt, 2.5 * UNIT, color);
            }
            prev = Some(pt);
        }
    }
}
