use super::*;
pub(super) const LILAC: C = library::LILAC;
pub(super) const SOFT: C = MUTED;
pub(super) const MINT: C = GREEN;
pub(super) const FIELD: C = SURFACE;
pub(super) const EDGE: C = HAIRLINE;
pub(super) fn card(d: &mut Draw, x: f32, w: f32, tint: C) {
    library::surface(d, x, -40., w, 890., tint);
}
pub(super) fn header(d: &mut Draw, b: &mut Button<'_>, a: &Discover) {
    wordmark(d, -390., -105., 36., "Discover");
    // A page opened from a song or a playlist belongs to the tab it came from.
    let home = a.history.first().map_or(a.mode, |page| page.0);
    for (j, (name, m)) in [
        ("Find songs", "search"),
        ("For you", "pick"),
        ("Hitbloq", "pools"),
        ("Updates", "updates"),
    ]
    .into_iter()
    .enumerate()
    {
        b(
            d,
            86. + 189. * j as f32,
            -137.,
            183.,
            64.,
            name,
            home == m,
            Action::Discover(m, 0),
        );
    }
    b(
        d,
        1400.,
        -137.,
        190.,
        64.,
        if a.history.is_empty() {
            "Library"
        } else {
            "Back"
        },
        false,
        Action::Discover("back", 0),
    );
}

pub(super) fn picker(
    d: &mut Draw,
    b: &mut Button<'_>,
    a: &Discover,
    i: usize,
    x: f32,
    y: f32,
    w: f32,
) {
    let name = match (i, a.chosen(i)) {
        (3, 0) => "Any leaderboard".into(),
        (5, 0) => "All difficulties".into(),
        (_, v) => filters::value(i, v),
    };
    let open = a.picker == Some(i);
    dropdown(
        d,
        b,
        [x, y, w, 64.],
        &name,
        open,
        Action::Discover("options", i),
    );
    if open {
        let step = 52.;
        let height = (filters::MAX[i] + 1) as f32 * step + 12.;
        // A field low on the page opens upward to stay on its card.
        let top = if y + 72. + height > 850. {
            y - 8. - height
        } else {
            y + 72.
        };
        d.menu_overlay(|d| {
            dropdown_surface(d, x, top, w, height);
            for j in 0..=filters::MAX[i] {
                let active = a.chosen(i) == j;
                let row = top + 7. + j as f32 * step;
                b(
                    d,
                    x + 6.,
                    row,
                    w - 12.,
                    step - 2.,
                    "",
                    active,
                    Action::Discover("choice", j),
                );
                line(
                    d,
                    x + 20.,
                    row + 12.,
                    24.,
                    w - 68.,
                    if active { GREEN } else { WHITE },
                    &filters::value(i, j),
                );
                if active {
                    Icon::Check.draw(d, x + w - 28., row + 25., 24., GREEN);
                }
            }
        });
    }
}
pub(super) fn sidebar(d: &mut Draw, b: &mut Button<'_>, a: &Discover) {
    card(d, -390., 446., LILAC);
    let act = Action::Discover;
    let title = match a.mode {
        "search" => "Filters",
        "pick" => "Preferences",
        "pools" => "Hitbloq",
        "updates" => "Updates",
        "maps" => "Playlist",
        _ => "Rankings",
    };
    line(d, -358., -8., 32., 248., LILAC, title);
    if a.mode == "search" {
        b(d, -108., -16., 132., 56., "Reset", false, act("reset", 0));
        for (j, name) in ["Charts", "Map", "Library"].iter().enumerate() {
            b(
                d,
                -353. + 125. * j as f32,
                62.,
                122.,
                52.,
                name,
                a.side == j,
                act("side", j),
            );
        }
        let keys: &[usize] = match a.side {
            0 => &[5, 3],
            1 => &[4, 21, 6, 9],
            _ => &[1, 2, 7, 8],
        };
        for (j, &i) in keys.iter().enumerate() {
            if matches!(i, 7 | 8) {
                let y = 423. + 78. * (i - 7) as f32;
                let on = a.chosen(i) == 1;
                let name = filters::LABELS[i];
                toggle(d, b, [-358., y, 382., 64.], name, on, act("toggle", i));
                continue;
            }
            let y = 145. + 132. * j as f32;
            line(d, -358., y, 23., 370., SOFT, filters::LABELS[i]);
            picker(d, b, a, i, -358., y + 39., 382.);
        }
        if a.side == 0 {
            for (j, (i, name)) in [
                (17, "Stars"),
                (13, "Note jump speed"),
                (15, "Notes per second"),
            ]
            .into_iter()
            .enumerate()
            {
                let y = 416. + 110. * j as f32;
                let v = a.advanced[i];
                let max = filters::MAX[i];
                let hi = if v == 0 { max } else { v };
                line(d, -358., y, 23., 214., WHITE, name);
                let lo = if a.advanced[i - 1] == 0 {
                    "0".into()
                } else {
                    filters::value(i - 1, a.advanced[i - 1])
                };
                mid(
                    d,
                    -160.,
                    y,
                    22.,
                    192.,
                    LILAC,
                    &format!("{} – {}", lo, filters::value(i, hi)),
                );
                b(
                    d,
                    -349.,
                    y + 34.,
                    364.,
                    54.,
                    "",
                    false,
                    Action::Track(Track::Catalog(i), hi as f32 / max as f32),
                );
            }
        }
        b(d, -358., 749., 183., 69., "Presets", false, act("panel", 3));
        b(
            d,
            -159.,
            749.,
            183.,
            69.,
            "All filters",
            a.filtered(),
            act("panel", 1),
        );
    } else if a.mode == "pick" {
        for (j, i) in (filters::PICKS..filters::MAX.len()).enumerate() {
            // Only BeatLeader rates tech and pass, which Style compares.
            if j == 3 && a.filters[3] != 0 {
                break;
            }
            let y = 94. + 132. * j as f32;
            line(d, -358., y, 23., 370., SOFT, filters::LABELS[i]);
            picker(d, b, a, i, -358., y + 39., 382.);
        }
        b(
            d,
            -358.,
            744.,
            382.,
            70.,
            "Refresh picks",
            false,
            act("go", 0),
        );
    } else {
        let (icon, desc) = match a.mode {
            "updates" => (Icon::Restart, "Previous versions stay in your library."),
            "maps" => {
                let about = field(&a.source, "note");
                let players = field(&a.source, "sub");
                (Icon::List, if about.is_empty() { players } else { about })
            }
            _ => (
                Icon::Trophy,
                "Browse community playlists and compare player rankings.",
            ),
        };
        icon.draw(d, -167., 240., 112., LILAC);
        label_lines(d, -350., 366., 26., 366., SOFT, desc, 6);
        b(d, -358., 744., 382., 70., "Refresh", false, act("go", 0));
    }
}

pub(super) fn rank(x: &Value) -> Option<u64> {
    x["rank"].as_u64()
}
/// The headings of the two values at the right of each row.
pub(super) fn columns(mode: Op) -> Option<[&'static str; 2]> {
    match mode {
        "search" | "updates" => Some(["TIME", "RATING"]),
        "pick" | "maps" => Some(["CHART", "STARS"]),
        "scores" => Some(["SCORE", "ACCURACY"]),
        _ => None,
    }
}
pub(super) fn cells(x: &Value) -> [&str; 2] {
    [0, 1].map(|i| x["cells"][i].as_str().unwrap_or(""))
}
pub(super) fn detail(
    d: &mut Draw,
    b: &mut Button<'_>,
    a: &Discover,
    x: &Value,
    slot: Option<usize>,
    shown: std::ops::Range<usize>,
) {
    let act = Action::Discover;
    gradient(
        d,
        [980., -28., 600., 254.],
        -0.016,
        [0.062, 0.184, 0.259, 1.],
        library::BG,
    );
    let rank = rank(x);
    if let Some(s) = slot {
        d.image(s, 1002., -8., 220., 220.);
    } else {
        round(d, 1002., -8., 220., 220., 18., 0., FIELD);
        let icon = if rank.is_some() {
            Icon::User
        } else {
            Icon::Music
        };
        icon.draw(d, 1112., 102., 82., LILAC);
    }
    let note = field(x, "note");
    let parts: Vec<_> = note.split_whitespace().collect();
    let metrics = parts.get(1) == Some(&"BPM") && parts.len() >= 5;
    let artist = field(x, "sub");
    let mapper = field(x, "mapper");
    let source = if metrics { parts[4] } else { "Hitbloq" };
    line(d, 1246., -4., 23., 310., GREEN, source);
    let title = field(x, "name");
    let single = d.measure(title, 36. * UNIT) <= 312. * UNIT;
    label_lines(
        d,
        1246.,
        if single { 56. } else { 34. },
        36.,
        312.,
        WHITE,
        title,
        2,
    );
    // The strip below repeats a player's CR, so only a date is left to show.
    let cr = artist.strip_suffix(" CR").filter(|_| rank.is_some());
    if rank.is_some() {
        if cr.is_none() {
            line(d, 1246., 135., 24., 312., MUTED, artist);
        }
    } else if !artist.is_empty() {
        let icon = if a.mode == "pools" {
            Icon::User
        } else {
            Icon::Music
        };
        icon.draw(d, 1257., 150., 22., GREEN);
        line(d, 1278., 135., 24., 280., GREEN, artist);
    }
    if !mapper.is_empty() {
        Icon::Edit.draw(d, 1257., 188., 22., MUTED);
        line(d, 1278., 174., 22., 280., MUTED, mapper);
    }
    let rows = x["lines"].as_array().map(Vec::as_slice).unwrap_or_default();
    rect(d, 1002., 238., 556., 2., 0., EDGE);
    let count = rows.len().to_string();
    let place = rank.map(|n| format!("#{n}")).unwrap_or_default();
    let facts = if metrics {
        vec![
            ("BPM", parts[0]),
            ("LENGTH", parts[2]),
            ("RATING", parts[3]),
            ("CHARTS", &count),
        ]
    } else if let Some(cr) = cr {
        vec![("RANK", &*place), ("CR", cr)]
    } else if rank.is_some() {
        let [score, accuracy] = cells(x);
        vec![("RANK", &*place), ("SCORE", score), ("ACCURACY", accuracy)]
    } else {
        Vec::new()
    };
    let w = 556. / facts.len().max(1) as f32;
    for (j, (name, v)) in facts.iter().enumerate() {
        let left = 1002. + j as f32 * w;
        mid(d, left, 257., 19., w, SOFT, name);
        mid(d, left, 286., 28., w, WHITE, v);
    }
    if facts.is_empty() {
        label_lines(
            d,
            1002.,
            256.,
            24.,
            556.,
            LILAC,
            note,
            if rows.is_empty() { 9 } else { 2 },
        );
    }
    if !rows.is_empty() {
        rect(d, 1002., 342., 556., 2., 0., EDGE);
    }
    let charts = x["labels"].is_array();
    // Numbers in a list of ratings line up at their last digit.
    let value = |d: &mut Draw, y: f32, h: f32, c: C, text: &str| {
        let left = 1542. - d.measure(text, h);
        label(d, left, y, h, 160., c, text);
    };
    if charts {
        line(d, 1018., 366., 22., 220., SOFT, "Difficulty");
        if rows
            .iter()
            .any(|x| x.as_str().is_some_and(|s| s.ends_with('★')))
        {
            mid(d, 1246., 366., 22., 98., SOFT, "Stars");
        }
        mid(d, 1352., 366., 22., 90., SOFT, "NPS");
        mid(d, 1460., 366., 22., 90., SOFT, "NJS");
    } else if !rows.is_empty() {
        line(d, 1018., 366., 22., 380., SOFT, "Playlist");
        value(d, 366., 22., SOFT, "CR");
    }
    for i in shown {
        let Some([y, high, height]) = a.charts.row(i, 52.) else {
            continue;
        };
        let raw = rows[i].as_str().unwrap_or("");
        if !charts {
            let (name, cr) = raw.rsplit_once("    ").unwrap_or((raw, ""));
            a.charts.clip(d, y, 52., |d| {
                line(d, 1018., y + 10., 24., 390., WHITE, name);
                value(d, y + 10., 24., GOLD, cr.trim_end_matches(" CR"));
            });
            continue;
        }
        let name = x["labels"][i].as_str().unwrap_or("");
        let active = field(x, "label") == name;
        b(d, 1002., high, 556., height, "", active, act("chart", i));
        let diff = name.strip_prefix("Standard ").unwrap_or(name);
        let color = match diff.split_whitespace().last().unwrap_or("") {
            "Easy" => MINT,
            "Normal" => ACCENT,
            "Hard" => GOLD,
            "Expert" => [1., 0.4, 0.53, 1.],
            _ => LILAC,
        };
        a.charts.clip(d, y, 52., |d| {
            round(d, 1020., y + 13., 6., 26., 3., 0.008, color);
            let mut v = raw.split_whitespace().rev();
            let star = v.next().filter(|t| t.ends_with('★')).unwrap_or("");
            let room = if star.is_empty() { 295. } else { 198. };
            line(d, 1046., y + 10., 23., room, WHITE, diff);
            mid(d, 1246., y + 10., 23., 98., GOLD, star);
            for (left, key) in [(1352., "NPS"), (1460., "NJS")] {
                let n = raw
                    .split_once(key)
                    .and_then(|(s, _)| s.split_whitespace().last())
                    .unwrap_or("");
                mid(d, left, y + 10., 23., 90., WHITE, n);
            }
        });
    }
    a.charts.bar_at(d, b, 1552., Action::ChartRail);
    if a.mode == "pools" {
        for (j, (op, name)) in [
            ("maps", "Browse maps"),
            ("ladder", "Leaderboard"),
            ("playlist", "Save playlist"),
            ("pack", "Get all songs"),
        ]
        .into_iter()
        .enumerate()
        {
            b(
                d,
                1002. + (j % 2) as f32 * 286.,
                631. + (j / 2) as f32 * 92.,
                270.,
                76.,
                name,
                j == 2,
                act(op, 0),
            );
        }
    } else if x["h"].is_string() {
        let has = x["path"].is_string();
        let pick = a.mode == "pick";
        b(
            d,
            1002.,
            701.,
            556.,
            76.,
            if has { "Open in library" } else { "Download" },
            true,
            act(if has { "open" } else { "download" }, 0),
        );

        if !pick {
            // Installed songs already have a full Hitbloq board in the library.
            if !has {
                let w = if a.status.is_empty() && a.pack.is_none() {
                    556.
                } else {
                    162.
                };
                b(
                    d,
                    1002.,
                    784.,
                    w,
                    56.,
                    if w > 200. {
                        "Hitbloq scores"
                    } else {
                        "Hitbloq"
                    },
                    false,
                    act("scores", 0),
                );
            }
        }
    }
    if a.pack.is_some() || !a.status.is_empty() {
        let has_shortcut = x["h"].is_string() && !x["path"].is_string() && a.mode != "pick";
        mid(
            d,
            if has_shortcut { 1176. } else { 1002. },
            801.,
            20.,
            if has_shortcut { 382. } else { 556. },
            MINT,
            if a.pack.is_some() {
                "Downloading playlist…"
            } else {
                &a.status
            },
        );
    }
}
