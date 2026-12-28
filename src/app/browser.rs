//! Curved song browser. The panel coordinates are shared with hit testing and the mirror.
use super::*;
use keyboard::Button;
mod options;
pub(super) use options::{snap_beat, AudioList, Preferences, Section, Setting};

pub(super) mod discover;
mod folders;
mod library;
mod panels;
mod pause;
mod ranking;
mod recordings;
mod scroll;
pub(super) use folders::Folders;
pub(super) use recordings::{play_button, recording_path, Recordings};
pub(super) use scroll::Scroll;
mod sabers;
pub(super) use library::{Library, Wing, BG};
pub(in crate::app) use sabers::Adjust;
pub(super) const ROWS: usize = 6;
pub(super) const INK: C = [0.018, 0.06, 0.105, 1.];
pub(super) const SURFACE: C = [0.063, 0.096, 0.178, 1.];
const ACCENT: C = [0.22, 0.80, 1., 1.];
const GOLD: C = [1., 0.8, 0.37, 1.];
const QUIET: C = [0.49, 0.56, 0.70, 1.];
const WARN: C = [1., 0.62, 0.53, 1.];
pub(super) const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A rounded shape that fades from one color on the left to another on the right.
fn gradient(d: &mut Draw, [x, y, w, h]: [f32; 4], r: f32, z: f32, a: C, b: C) {
    if w <= 0. || h <= 0. {
        return;
    }
    let r = r.min(w * 0.5).min(h * 0.5).max(0.);
    let mut last = None;
    for (at, inset) in crate::draw::rounded(w, r) {
        let top = panel(x + at, y + inset, z);
        let bottom = panel(x + at, y + h - inset, z);
        let tint: C = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * at / w);
        if let Some((high, low, before)) = last.replace((top, bottom, tint)) {
            d.tri_colors([high, top, bottom], [before, tint, tint]);
            d.tri_colors([high, bottom, low], [before, tint, before]);
        }
    }
}
pub(in crate::app) fn round(d: &mut Draw, x: f32, y: f32, w: f32, h: f32, r: f32, z: f32, c: C) {
    gradient(d, [x, y, w, h], r, z, c, c);
}
/// The corner radius that suits a square picture of this size.
pub(in crate::app) fn corner(size: f32) -> f32 {
    (0.15 * size).min(4. + 0.065 * size)
}
fn fit(d: &mut Draw, text: &str, h: f32, w: f32) -> String {
    if d.measure(text, h) <= w {
        return text.to_owned();
    }
    let mut used = d.measure("…", h);
    let mut out = String::new();
    for ch in text.chars() {
        used += d.measure(ch.encode_utf8(&mut [0; 4]), h);
        if used > w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}
pub(super) fn line(d: &mut Draw, x: f32, y: f32, h: f32, w: f32, c: C, text: &str) {
    let s = fit(d, text, h, w - 1.);
    label(d, x, y, h, w, c, &s);
}
pub(super) fn mid(d: &mut Draw, x: f32, y: f32, h: f32, w: f32, c: C, text: &str) {
    let s = fit(d, text, h, w - 2.);
    let left = x + (w - d.measure(&s, h)) * 0.5;
    label(d, left, y, h, w, c, &s);
}
/// Text that ends at the right edge of its column.
pub(super) fn ending(d: &mut Draw, right: f32, y: f32, h: f32, w: f32, c: C, text: &str) {
    let s = fit(d, text, h, w - 2.);
    let left = right - d.measure(&s, h);
    label(d, left, y, h, w, c, &s);
}
pub(super) fn brand(d: &mut Draw) {
    wordmark(d, 26., 38., 29., "PULSECUT");
}
fn wordmark(d: &mut Draw, left: f32, cy: f32, size: f32, name: &str) {
    for (i, color) in [GREEN, ACCENT, HANDS[0]].into_iter().enumerate() {
        let x = left + i as f32 * 13.;
        let y = cy - 6. - i as f32 * 6.;
        d.quad(
            [
                panel(x, y + 24., 0.004),
                panel(x + 8., y, 0.004),
                panel(x + 16., y, 0.004),
                panel(x + 8., y + 24., 0.004),
            ],
            color,
        );
    }
    line(d, left + 58., cy - size * 0.54, size, 300., WHITE, name);
}
fn dropdown(
    d: &mut Draw,
    b: &mut Button<'_>,
    [x, y, w, h]: [f32; 4],
    name: &str,
    open: bool,
    action: Action,
) {
    b(d, x, y, w, h, "", open, action);
    let size = (h * 0.4)
        .min(25.)
        .min((w - 65.) / d.measure(name, 1.).max(1.))
        .max(18.);
    let cy = y + h * 0.5;
    let tint = if open { GREEN } else { WHITE };
    line(d, x + 18., cy - size * 0.54, size, w - 62., tint, name);
    let icon = if open { Icon::Up } else { Icon::Down };
    icon.draw(d, x + w - 26., cy, 23., tint);
}
fn dropdown_surface(d: &mut Draw, x: f32, y: f32, w: f32, h: f32) {
    round(d, x, y, w, h, 14., -0.002, [0.16, 0.46, 0.56, 1.]);
    round(d, x + 2., y + 2., w - 4., h - 4., 12., -0.001, library::BG);
}
/// A titled group of controls inside a panel.
fn group(d: &mut Draw, [x, y, w, h]: [f32; 4], title: &str) {
    round(d, x, y, w, h, 18., -0.016, HAIRLINE);
    round(
        d,
        x + 1.5,
        y + 1.5,
        w - 3.,
        h - 3.,
        16.5,
        -0.010,
        library::BG,
    );
    line(d, x + 24., y + 20., 27., w - 48., WHITE, title);
}
mod icons;
pub(super) use icons::Icon;
pub(super) const HAIRLINE: C = [0.125, 0.183, 0.269, 1.];
pub(super) const SLAB: C = [0.051, 0.079, 0.141, 1.];
pub(super) const SELECT: C = [0.054, 0.213, 0.266, 1.];

pub(super) fn backdrop(d: &mut Draw) {
    round(d, 6., 6., 1188., 688., 25., -0.033, HAIRLINE);
    round(
        d,
        8.,
        8.,
        1184.,
        684.,
        24.,
        -0.026,
        [0.032, 0.052, 0.102, 1.],
    );
    gradient(
        d,
        [30., 79., 1140., 2.],
        1.,
        -0.018,
        HAIRLINE,
        [0.078, 0.112, 0.196, 1.],
    );
}
pub(super) fn header(d: &mut Draw, b: &mut Button<'_>, title: &str, back: &str) {
    brand(d);
    mid(d, 275., 24., 31., 650., WHITE, title);
    b(d, 953., 15., 216., 53., back, false, Action::Back);
}
const SETTINGS_TAB_Y: f32 = 12.;
/// The settings pages share one header with a tab for each page.
fn settings_header(d: &mut Draw, b: &mut Button<'_>, current: usize) {
    header(d, b, "", "Back");
    for (x, title, tab, action) in [
        (300., "Audio", 0, Action::Options(Section::Audio)),
        (507., "Display", 1, Action::Options(Section::Display)),
        (714., "Songs", 2, Action::SongFolders),
    ] {
        b(
            d,
            x,
            SETTINGS_TAB_Y,
            197.,
            58.,
            title,
            tab == current,
            action,
        );
    }
}
pub(super) fn pill(d: &mut Draw, x: f32, y: f32, w: f32, h: f32, color: C, value: &str) {
    round(d, x, y, w, h, h * 0.28, 0.006, SLAB);
    let size = (h * 0.57).min(22.);
    mid(
        d,
        x + 4.,
        y + h * 0.5 - size * 0.54,
        size,
        w - 8.,
        color,
        value,
    );
}
pub(super) fn switch(d: &mut Draw, x: f32, y: f32, on: bool) {
    round(
        d,
        x,
        y,
        58.,
        31.,
        15.5,
        0.008,
        if on { GREEN } else { [0.256, 0.32, 0.427, 1.] },
    );
    round(
        d,
        x + if on { 31. } else { 4. },
        y + 4.,
        23.,
        23.,
        11.5,
        0.010,
        if on { INK } else { WHITE },
    );
}
pub(super) fn toggle(
    d: &mut Draw,
    b: &mut Button<'_>,
    [x, y, w, h]: [f32; 4],
    title: &str,
    on: bool,
    a: Action,
) {
    b(d, x, y, w, h, "", false, a);
    let size = if w > 365. { 25. } else { 21. };
    line(
        d,
        x + 19.,
        y + h * 0.5 - size * 0.54,
        size,
        w - 112.,
        WHITE,
        title,
    );
    switch(d, x + w - 76., y + (h - 31.) * 0.5, on);
}

/// A switch the selected chart keeps on. It is gray and cannot be pressed.
pub(super) fn locked_toggle(d: &mut Draw, b: &mut Button<'_>, [x, y, w, h]: [f32; 4], title: &str) {
    toggle(d, b, [x, y, w, h], "", true, Action::None);
    line(d, x + 19., y + h * 0.5 - 11., 21., w - 112., MUTED, title);
    let (x, y) = (x + w - 76., y + (h - 31.) * 0.5);
    round(d, x, y, 58., 31., 15.5, 0.012, HAIRLINE);
    round(d, x + 31., y + 4., 23., 23., 11.5, 0.014, MUTED);
}

/// Half the width of a slider's handle.
fn knob(kind: Track) -> f32 {
    if matches!(kind, Track::Practice) {
        13.
    } else {
        10.
    }
}
/// The middle of a slider's handle, which stays inside the track.
fn handle(kind: Track, x: f32, w: f32, position: f32) -> f32 {
    let r = knob(kind);
    x + r + (w - 2. * r) * position.clamp(0., 1.)
}
/// The slider position whose handle is under a pointer.
pub(super) fn track_at(kind: Track, x: f32, w: f32, pointer: f32) -> f32 {
    let r = knob(kind);
    ((pointer - x - r) / (w - 2. * r)).clamp(0., 1.)
}
/// The slider a press moves. In a range that is the nearer handle.
pub(super) fn grabbed(kind: Track, high: f32, at: f32) -> Track {
    let Track::Range(lower, low) = kind else {
        return kind;
    };
    // At the right end only the lower handle can move.
    let below = at < (low + high) * 0.5 || low >= 1.;
    Track::Catalog(lower + !below as usize)
}
#[test]
fn a_range_moves_the_nearer_handle() {
    let moved = |low, high, at| match grabbed(Track::Range(16, low), high, at) {
        Track::Catalog(i) => i,
        _ => unreachable!(),
    };
    assert_eq!(
        [0.1, 0.4, 0.6, 1.].map(|at| moved(0.2, 0.8, at)),
        [16, 16, 17, 17]
    );
    // Where the handles meet, the side of the pointer decides.
    assert_eq!([0.4, 0.6].map(|at| moved(0.5, 0.5, at)), [16, 17]);
    assert_eq!(moved(1., 1., 1.), 16);
}
#[test]
fn sliders_take_the_value_under_the_handle() {
    for kind in [Track::Practice, Track::Njs] {
        for position in [0., 0.25, 0.7, 1.] {
            let at = handle(kind, 40., 300., position);
            assert!((track_at(kind, 40., 300., at) - position).abs() < 1e-5);
        }
        assert_eq!(track_at(kind, 40., 300., 40.), 0.);
        assert_eq!(track_at(kind, 40., 300., 340.), 1.);
    }
}
pub(super) fn track(
    d: &mut Draw,
    [x, y, w, h]: [f32; 4],
    kind: Track,
    position: f32,
    hover: Option<f32>,
) {
    let cy = y + h * 0.5;
    let r = knob(kind);
    let at = handle(kind, x, w, position);
    round(
        d,
        x,
        cy - 5.,
        w,
        10.,
        5.,
        0.,
        if hover.is_some() { HAIRLINE } else { SURFACE },
    );
    let low = match kind {
        Track::Range(_, low) => Some(handle(kind, x, w, low)),
        _ => None,
    };
    let from = low.unwrap_or(x);
    if at - from > 10. {
        round(d, from, cy - 5., at - from, 10., 5., 0.004, GREEN);
    }
    for at in low.into_iter().chain([at]) {
        round(d, at - r, cy - r, 2. * r, 2. * r, r, 0.009, WHITE);
    }
    if let Some(pointer) = hover {
        let at = pointer.max(x + r).min(x + w - r);
        round(d, at - 3., cy - 15., 6., 30., 3., 0.012, GOLD);
    }
}
/// Titles that show as an icon.
pub(super) fn symbol(title: &str) -> Option<Icon> {
    Some(match title {
        "−" => Icon::Minus,
        "+" => Icon::Plus,
        "‹" => Icon::Left,
        "›" => Icon::Right,
        _ => return None,
    })
}
pub(super) fn button(
    d: &mut Draw,
    over: bool,
    [x, y, w, h]: [f32; 4],
    title: &str,
    active: bool,
    a: Action,
) {
    if let Action::Rail(fraction)
    | Action::SortRail(fraction)
    | Action::ChartRail(fraction)
    | Action::BoardRail(fraction) = a
    {
        let cx = x + w * 0.5;
        // Dragging counts on this length.
        let thumb = 50.;
        let bar = if over || active { 12. } else { 7. };
        round(d, cx - 3., y, 6., h, 3., 0.000, HAIRLINE);
        round(
            d,
            cx - bar * 0.5,
            y + (h - thumb) * fraction,
            bar,
            thumb,
            bar * 0.5,
            0.006,
            if active || over { GREEN } else { MUTED },
        );
        return;
    }
    if matches!(a, Action::Song(_) | Action::Discover("select" | "chart", _)) {
        if over || active {
            round(
                d,
                x,
                y,
                w,
                h,
                9.,
                0.003,
                if over {
                    [0.125, 0.25, 0.344, 1.]
                } else {
                    SELECT
                },
            );
            // A chart has the color of its difficulty there.
            if h > 26. && !matches!(a, Action::Discover("chart", _)) {
                let mark = if active { GREEN } else { WHITE };
                round(d, x + 4., y + 10., 5., h - 20., 2.5, 0.008, mark);
            }
        }
        return;
    }
    if matches!(a, Action::Preview) && title.is_empty() {
        // The cover stays clear until a pointer is on it. Covers draw above
        // the panel, so lift the shade and icon over the artwork.
        if over {
            let r = corner(w);
            round(d, x - 3., y - 3., w + 6., h + 6., r + 3., 0.008, GREEN);
            d.menu_overlay(|d| {
                let (cx, cy) = (x + w * 0.5, y + h * 0.5);
                round(d, x, y, w, h, r, 0., [0., 0., 0., 0.6]);
                let icon = if active { Icon::Stop } else { Icon::Play };
                icon.draw(d, cx, cy, 76., WHITE);
            });
        }
        return;
    }
    let usable = !matches!(a, Action::None);
    let primary = active
        && matches!(
            a,
            Action::Discover(
                "open" | "download" | "playlist" | "go" | "reset" | "clear" | "loadpreset",
                _
            ) | Action::Start
                | Action::Pause
                | Action::Quit
                | Action::Key(Key::Submit)
                | Action::Tweak(Edit::Save)
        );
    let tab = match a {
        Action::Discover("search" | "pick" | "updates" | "pools" | "side" | "scope", _) => {
            title != "Discover"
        }
        Action::Library(BrowseAction::List(None)) | Action::OnlyFavorites => true,
        Action::Wing(_) | Action::Board(_) => !title.is_empty(),
        Action::ReplaySource(_)
        | Action::Score(ScoreAction::View(_))
        | Action::Adjust(Adjust::Page(_)) => y >= 0.,
        Action::Options(Section::Audio | Section::Display) => y >= 0.,
        Action::SongFolders => y == SETTINGS_TAB_Y,
        Action::Mode(_) => true,
        _ => false,
    };
    let row = matches!(
        a,
        Action::Score(ScoreAction::Row(_))
            | Action::Library(BrowseAction::Original)
            | Action::Discover("choice", _)
            | Action::ChooseSort(_)
            | Action::ChooseFile(_)
            | Action::ChooseFolder(_)
            | Action::Set(Setting::Output(_) | Setting::Sound(_))
    );
    let bg = if primary {
        if over {
            WHITE
        } else {
            GREEN
        }
    } else if over {
        [0.135, 0.254, 0.359, 1.]
    } else if active {
        SELECT
    } else if row {
        SLAB
    } else if usable {
        SURFACE
    } else {
        [0.048, 0.07, 0.123, 1.]
    };
    let radius = (h * 0.21).min(14.);
    let inset = if over && !primary {
        2.5
    } else if active && !primary && !row && !tab {
        1.6
    } else {
        0.
    };
    if inset > 0. {
        round(
            d,
            x,
            y,
            w,
            h,
            radius,
            0.001,
            if over { WHITE } else { [0.11, 0.56, 0.62, 1.] },
        );
    }
    if !tab || over || active {
        round(
            d,
            x + inset,
            y + inset,
            w - 2. * inset,
            h - 2. * inset,
            (radius - inset).max(0.),
            0.004,
            bg,
        );
    }
    if tab {
        // Between the round corners. A narrow tab keeps most of its line.
        let gap = (radius + 4.).min(w * 0.2);
        let (thick, tint) = if active { (4., GREEN) } else { (2., HAIRLINE) };
        let top = y + h - 5. - thick * 0.5;
        round(
            d,
            x + gap,
            top,
            w - 2. * gap,
            thick,
            thick * 0.5,
            0.007,
            tint,
        );
    }
    if title.is_empty() {
        return;
    }
    let color = if primary {
        INK
    } else if !usable && !active {
        QUIET
    } else if active {
        GREEN
    } else if tab && !over {
        MUTED
    } else {
        WHITE
    };
    let icon = match a {
        Action::Start if !primary => Some(Icon::Restart),
        Action::Start | Action::Pause | Action::Watch(_) => Some(Icon::Play),
        Action::Input(Input::Search | Input::Replay) => Some(Icon::Search),
        Action::Library(BrowseAction::Open(Drawer::Playlists)) => Some(Icon::List),
        Action::Library(BrowseAction::NewList) => Some(Icon::Plus),
        Action::Library(BrowseAction::Open(Drawer::Filters)) => Some(Icon::Filter),
        Action::Shuffle => Some(Icon::Shuffle),
        Action::Locate | Action::ResetView => Some(Icon::Locate),
        Action::Quit | Action::ExitMenu => Some(Icon::Exit),
        Action::Tab(hub::REPLAYS) | Action::ChartReplays | Action::WatchLast => Some(Icon::Replay),
        Action::Options(Section::Audio) if y < 0. => Some(Icon::Sliders),
        Action::Options(Section::Audio) => Some(Icon::Music),
        Action::Options(Section::Display) => Some(Icon::Monitor),
        Action::SongFolders => Some(Icon::Folder),
        Action::BrowseFolder => Some(Icon::Search),
        Action::Options(Section::Practice) | Action::PracticeHere => Some(Icon::Practice),
        Action::Preview => Some(if active { Icon::Stop } else { Icon::Play }),
        Action::Back if title == "Cancel" => Some(Icon::Close),
        Action::Back => Some(Icon::Left),
        Action::Score(ScoreAction::GridMode) => Some(Icon::Grid),
        Action::Score(ScoreAction::Filters) => Some(Icon::Filter),
        Action::ResetMods
        | Action::Adjust(Adjust::Reset)
        | Action::Refresh
        | Action::RefreshBoard => Some(Icon::Reset),
        Action::Wing(Wing::Player) => Some(Icon::User),
        Action::Wing(Wing::Mods) => Some(Icon::Sliders),
        Action::Wing(Wing::Sabers) => Some(Icon::Sabers),
        Action::OnlyFavorites => Some(Icon::Star(active)),
        Action::Discover("search", _) if title == "Discover" => Some(Icon::Search),
        Action::Discover("back", _) => Some(Icon::Left),
        Action::Discover("reset", _) => Some(Icon::Reset),
        Action::Discover("download", _) => Some(Icon::Download),
        Action::Discover("open", _) => Some(Icon::List),
        Action::Discover("ladder", _) => Some(Icon::Trophy),
        Action::ChooseSort(_) | Action::ChooseFile(_) if active => Some(Icon::Check),
        Action::Wing(Wing::Colors) => Some(Icon::Grid),
        Action::Options(Section::Hud) => Some(Icon::Edit),
        _ => None,
    };
    let max_size: f32 = if primary {
        31.
    } else if h >= 60. {
        25.
    } else if h >= 54. {
        23.
    } else if h >= 44. {
        20.
    } else if h >= 34. {
        18.
    } else {
        16.
    };
    if let Some(symbol) = symbol(title) {
        symbol.draw(d, x + w * 0.5, y + h * 0.5, max_size * 1.2, color);
        return;
    }
    let margin = if matches!(a, Action::Library(BrowseAction::Filter(1, _))) {
        4.
    } else {
        14.
    };
    let mut badge = if icon.is_some() { max_size + 10. } else { 0. };
    let em = d.measure(title, 1.).max(0.01);
    if em * 17. + badge > w - 14. {
        badge = 0.;
    }
    let size = max_size.min((w - margin - badge) / em).max(16.);
    let cy = y + h * 0.5;
    if let Some(symbol) = icon.filter(|_| badge > 0.) {
        let l = x + (w - badge - em * size) * 0.5;
        symbol.draw(
            d,
            l + max_size * 0.5,
            cy,
            max_size,
            if matches!(a, Action::OnlyFavorites) && active {
                GOLD
            } else {
                color
            },
        );
    }
    mid(
        d,
        x + badge,
        cy - size * 0.54 - if tab { 1. } else { 0. },
        size,
        w - badge,
        color,
        title,
    );
}
pub(super) fn mirror(d: &mut Draw, b: &mut Button<'_>, x: f32, y: f32, w: f32, h: f32, on: bool) {
    b(d, x, y, w, h, "", false, Action::Mirror);
    let cy = y + h * 0.5;
    Icon::Monitor.draw(d, x + 31., cy, 26., if on { GREEN } else { MUTED });
    line(d, x + 57., cy - 12.5, 23., w - 140., WHITE, "Mirror");
    switch(d, x + w - 72., cy - 15.5, on);
}
fn cover(d: &mut Draw, cache: &crate::covers::Covers, s: &Song, x: f32, y: f32, size: f32) {
    if let Some(slot) = s.cover.as_deref().and_then(|p| cache.slot(p)) {
        d.image(slot, [x, y, size, size], corner(size));
    } else {
        gradient(
            d,
            [x, y, size, size],
            corner(size),
            0.010,
            [0.19, 0.19, 0.39, 1.],
            [0.05, 0.36, 0.48, 1.],
        );
        let half = size * 0.5;
        Icon::Music.draw(d, x + half, y + half, size * 0.46, WHITE);
    }
}
/// A change written with its sign. Zero has none.
pub(in crate::app) fn signed(value: f32, decimals: usize) -> String {
    let text = format!("{:.decimals$}", value.abs());
    if text.bytes().all(|c| matches!(c, b'0' | b'.')) {
        text
    } else {
        format!("{}{text}", if value < 0. { "−" } else { "+" })
    }
}
#[test]
fn signs_follow_the_shown_number() {
    for (value, decimals, shown) in [
        (0., 0, "0"),
        (-0.04, 1, "0.0"),
        (0.05, 2, "+0.05"),
        (-10., 0, "−10"),
    ] {
        assert_eq!(signed(value, decimals), shown);
    }
}
pub(super) fn clock(seconds: f32) -> String {
    let t = seconds.max(0.) as i32;
    format!("{}:{:02}", t / 60, t % 60)
}
fn mode(label: &str) -> &str {
    label.rsplit_once(' ').map_or("", |p| p.0)
}
/// The name shown for a mode.
pub(super) fn mode_name(mode: &str) -> &str {
    match mode {
        "OneSaber" => "One saber",
        "NoArrows" => "No arrows",
        "90Degree" => "90°",
        "360Degree" => "360°",
        "" => "Custom",
        other => other,
    }
}
fn difficulty(label: &str) -> &str {
    label.rsplit_once(' ').map_or(label, |p| p.1)
}
mod sorting;
pub(super) use sorting::{sort_named, BrowseAction, Drawer, Filters, SortData, SORTS};
impl App {
    pub(super) fn equipment_menu(&mut self, b: &mut Button<'_>, kind: Equipment) {
        let (files, title) = match kind {
            Equipment::Saber => (&self.saber, "Saber models"),
            Equipment::Hsv => (&self.hsv, "Hit score profiles"),
        };
        let d = &mut self.draw;
        header(d, b, title, "Back");
        let count = files.files.len();
        let lines = self.picker_list.fit(count.div_ceil(2), 7, 149., 70.);
        let list = &self.picker_list;
        let mut listed = false;
        for (line, i) in lines.flat_map(|line| [(line, 2 * line), (line, 2 * line + 1)]) {
            let Some([y, high, height]) = list.row(line, 59.).filter(|_| i < count) else {
                continue;
            };
            let x = 76. + 530. * (i % 2) as f32;
            let active = files.index == i;
            listed |= active;
            b(d, x, high, 515., height, "", active, Action::ChooseFile(i));
            list.clip(d, y, 59., |d| {
                let badge = if active { 33. } else { 0. };
                let name = fit(d, files.label(i), 23., 487. - badge);
                let left = x + (515. - badge - d.measure(&name, 23.)) * 0.5;
                if active {
                    Icon::Check.draw(d, left + 11.5, y + 29.5, 23., GREEN);
                }
                let color = if active { GREEN } else { WHITE };
                label(d, left + badge, y + 17., 23., 487., color, &name);
            });
        }
        // Name the current choice while its row is out of view.
        if !listed {
            pill(d, 160., 94., 880., 42., GREEN, files.name());
        }
        list.bar(d, b);
        line(d, 64., 662., 17., 1072., HANDS[0], &self.error);
    }
    pub(super) fn step_chart(&self, step: i32) -> Option<usize> {
        let song = &self.songs[*self.filter.get(self.sel)?];
        let charts = sorting::mode_charts(song, self.diff);
        let at = charts.iter().position(|(i, _)| *i == self.diff)?;
        let next = at.checked_add_signed(step.signum() as isize)?;
        charts.get(next).map(|v| v.0).filter(|&i| i != self.diff)
    }
    pub(super) fn choose_chart(&mut self, next: usize) {
        let label = &self.songs[self.filter[self.sel]].diffs[next].label;
        if let Some(rank) = sorting::rank(label) {
            if self.prefs.last_chart.0 != mode(label) || self.prefs.last_chart.1 != rank {
                self.prefs.last_chart = (mode(label).to_owned(), rank);
                self.save_prefs();
            }
        }
        if next != self.diff {
            self.diff = next;
            self.read_chart();
        }
    }
    /// Open the mode that chart "other" belongs to, near the current difficulty.
    pub(super) fn change_mode(&mut self, other: usize) {
        let Some(&id) = self.filter.get(self.sel) else {
            return;
        };
        let diffs = &self.songs[id].diffs;
        let Some(target) = diffs.get(other).map(|d| mode(&d.label)) else {
            return;
        };
        if target == mode(&diffs[self.diff].label) {
            return;
        }
        let choices = diffs
            .iter()
            .enumerate()
            .filter(|(_, d)| mode(&d.label) == target)
            .map(|(i, d)| (i, d.label.as_str()));
        let wanted = sorting::rank(&diffs[self.diff].label).unwrap_or(self.prefs.last_chart.1);
        self.choose_chart(sorting::closest(choices, wanted).unwrap_or(other));
    }
    pub(super) fn toggle_favorite(&mut self) {
        if let Some(&idx) = self.filter.get(self.sel) {
            let path = &self.songs[idx].audio;
            if !self.prefs.favorites.remove(path) {
                self.prefs.favorites.insert(path.clone());
            } else if self.favorites_only {
                self.filter.retain(|&id| id != idx);
                self.sort_songs();
                self.select(self.sel.min(self.filter.len().saturating_sub(1)));
            }
            self.save_prefs();
        }
    }
}
