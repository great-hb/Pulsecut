//! BeatLeader boards and score details.
use super::*;

pub const HOSTS: &[&str] = &["api.beatleader.com"];
const STATS: &[&str] = &[
    "api.beatleader.com",
    "scorestats.d0948d7b481a0ed6ef183a99a8434a2e.r2.cloudflarestorage.com",
];
const REPLAYS: &[&str] = &[
    "api.beatleader.com",
    "cdn.beatleader.com",
    "cdn.beatleader.xyz",
    "cdn.replays.beatleader.com",
    "generated-replays.cdn.dzramen.com",
    "replay.beatleader.com",
    "replay.beatleader.xyz",
];
const MISTAKES: [(&str, &str); 4] = [
    ("missedNotes", "misses"),
    ("badCuts", "bad cuts"),
    ("bombCuts", "bomb cuts"),
    ("wallsHit", "walls hit"),
];

fn moment(v: &Value) -> Option<(String, String)> {
    let mut seconds = whole(v).filter(|s| *s > 0)?;
    if seconds > 100_000_000_000 {
        seconds /= 1000;
    }
    utc(seconds)
}
fn date(v: &Value) -> String {
    moment(v).map(|t| t.0).unwrap_or_default()
}
fn timestamp(v: &Value) -> String {
    moment(v)
        .map(|t| format!("{} {}", t.0, t.1))
        .unwrap_or_default()
}
fn mods(score: &Value) -> String {
    let join = |v: Vec<&str>| v.join(", ");
    match pick(score, &["modifiers", "mods"]) {
        Value::String(s) => s.trim().into(),
        Value::Array(a) => join(
            a.iter()
                .filter_map(|v| Some(v.as_str()?.trim()).filter(|s| !s.is_empty()))
                .collect(),
        ),
        Value::Object(o) => join(
            o.iter()
                .filter(|(_, v)| **v == true)
                .map(|(k, _)| k.as_str())
                .collect(),
        ),
        _ => String::new(),
    }
}
fn clan(score: &Value, player: &Value) -> String {
    let tag = |v: &Value| match v {
        Value::Object(_) => text(pick(v, &["tag", "tagName", "name"])),
        Value::String(s) => s.trim().into(),
        _ => String::new(),
    };
    let names = &["clans", "clan"];
    let own = pick(player, names);
    match if own.is_null() {
        pick(score, names)
    } else {
        own
    } {
        Value::Array(a) => {
            let tags: Vec<_> = a.iter().map(tag).filter(|t| !t.is_empty()).collect();
            tags.join(", ")
        }
        v @ Value::Object(_) => tag(v),
        v => text(v),
    }
}
fn country(score: &Value, player: &Value) -> String {
    text(or(&score["country"], &player["country"])).to_uppercase()
}
/// Text made from a value, when there is one.
fn with(v: &Value, f: impl Fn(&Value) -> String) -> Value {
    if v.is_null() {
        Value::Null
    } else {
        f(v).into()
    }
}
fn full(v: &Value) -> Value {
    or(v, &Value::Null).clone()
}
fn ratio(v: &Value) -> String {
    format!("{:.2}%", number(v) * 100.)
}

pub fn row(score: &Value, index: usize) -> Result<Value> {
    let player = &score["player"];
    let score_id = id(&score["id"], SCORE, "")?;
    let modified =
        whole(pick(score, &["modifiedScore", "score"])).or_else(|| whole(&score["baseScore"]));
    let fc = score["fullCombo"] == true;
    let mods = mods(score);
    let time = pick(score, &["timeSet", "timeset"]);
    let clan = clan(score, player);
    let headset = text(pick(score, &["headsetName", "hmdName"]));
    let controller = text(&score["controllerName"]);
    let with_pp = &score["withPp"];
    let counts = MISTAKES.map(|(field, label)| (whole(&score[field]).map(|n| n.max(0)), label));
    let mistakes = if fc {
        "FC".into()
    } else {
        let parts = counts
            .iter()
            .filter_map(|(n, label)| Some(format!("{} {label}", (*n)?)));
        parts.collect::<Vec<_>>().join(", ")
    };
    let info = pairs([
        ("Modified score", json!(modified)),
        (
            "FC accuracy",
            with(pick(score, &["fcAccuracy", "fcAcc"]), |v| {
                format!("{:.2}%", percent(v))
            }),
        ),
        (
            "FC PP",
            with(pick(score, &["fcPp", "fcPP"]), |v| {
                format!("{:.2}", number(v))
            }),
        ),
        ("Modifiers", json!(mods)),
        (
            "With PP",
            if with_pp.is_boolean() {
                with_pp.clone()
            } else {
                Value::Null
            },
        ),
        ("Misses", score["missedNotes"].clone()),
        ("Bad cuts", score["badCuts"].clone()),
        ("Bomb cuts", score["bombCuts"].clone()),
        ("Walls hit", score["wallsHit"].clone()),
        ("Pauses", json!(whole(&score["pauses"]))),
        ("Headset", or(&json!(headset), &score["hmd"]).clone()),
        (
            "Controller",
            full(or(&json!(controller), &score["controller"])),
        ),
        ("Max combo", score["maxCombo"].clone()),
        ("115 streak", score["maxStreak"].clone()),
        ("Player rank", player["rank"].clone()),
        ("Country rank", player["countryRank"].clone()),
        ("Player PP", player["pp"].clone()),
        ("Prestige", player["prestige"].clone()),
        ("Level", player["level"].clone()),
        ("Experience", player["experience"].clone()),
        (
            "Roles",
            text(&player["role"]).trim_matches([',', ' ']).into(),
        ),
        (
            "Profile message",
            player["profileSettings"]["message"].clone(),
        ),
        ("Pass PP", score["passPP"].clone()),
        ("Accuracy PP", score["accPP"].clone()),
        ("Tech PP", score["techPP"].clone()),
        ("Bonus PP", score["bonusPp"].clone()),
        ("Weight", score["weight"].clone()),
        ("Replay views", score["replaysWatched"].clone()),
        ("Play count", score["playCount"].clone()),
        ("Platform", score["platform"].clone()),
        ("Clan", json!(clan)),
    ]);
    Ok(json!({
        "rank": whole(&score["rank"]).unwrap_or(index as i64).max(1),
        "name": or(&player["name"], &json!("Unknown")),
        "score": whole(pick(score, &["baseScore", "score"])).unwrap_or(0).max(0),
        "accuracy": percent(&score["accuracy"]),
        "pp": number(pick(score, &["pp", "PP"])).max(0.),
        "playerId": text(&player["id"]),
        "replay": format!("bl:{score_id}"),
        "id": score_id,
        "modified": modified.unwrap_or(0),
        "country": country(score, player),
        "mods": mods,
        "fc": fc,
        "mistakes": mistakes,
        "mistakeCount": counts.iter().filter_map(|c| c.0).sum::<i64>(),
        "date": date(time),
        "timestamp": timestamp(time),
        "clan": clan,
        "avatar": text(pick(player, &["avatar", "profilePicture", "avatarUrl"])),
        "pauses": whole(&score["pauses"]),
        "info": info,
    }))
}
fn clan_row(score: &Value, index: usize) -> Value {
    let clan = &score["clan"];
    json!({
        "rank": whole(&score["rank"]).filter(|r| *r != 0).unwrap_or(index as i64),
        "clan": text(&clan["tag"]),
        "name": text(&clan["name"]),
        "avatar": text(pick(clan, &["avatar", "icon"])),
        "modified": whole(&score["modifiedScore"]),
        "accuracy": percent(&score["accuracy"]),
        "pp": number(&score["pp"]),
        "date": date(&score["timepost"]),
        "timestamp": timestamp(&score["timepost"]),
        "clanRank": clan["rank"],
        "clanPP": clan["pp"],
        "captures": clan["captureLeaderboardsCount"],
        "info": pairs([
            ("Clan", clan["name"].clone()),
            ("Tag", clan["tag"].clone()),
            ("Global clan rank", clan["rank"].clone()),
            ("Total clan PP", clan["pp"].clone()),
            ("Captured maps", clan["captureLeaderboardsCount"].clone()),
            ("Ranked pool captured", with(&clan["rankedPoolPercentCaptured"], ratio)),
            ("Combined score", score["modifiedScore"].clone()),
            ("Map PP", score["pp"].clone()),
        ]),
    })
}
/// Leaderboard contexts such as "No modifiers", or null when unavailable.
fn contexts() -> Value {
    let Ok(data) = get("https://api.beatleader.com/mod/leaderboardContexts", HOSTS) else {
        return Value::Null;
    };
    let list = if data.is_object() {
        pick(&data, &["contexts", "data", "leaderboardContexts"])
    } else {
        &data
    };
    let Some(list) = list.as_array() else {
        return Value::Null;
    };
    let mut result: Vec<(String, String)> = Vec::new();
    for item in list {
        let (key, label) = match item {
            Value::String(s) => (s.trim().to_owned(), String::new()),
            Value::Array(a) if a.len() >= 2 => (text(&a[0]), text(&a[1])),
            Value::Object(_) => (
                text(pick(item, &["key", "context", "value", "id"])),
                text(pick(item, &["displayName", "display", "name", "label"])),
            ),
            _ => continue,
        };
        let label = if label.is_empty() { key.clone() } else { label };
        if id(&json!(key), 48, "_-").is_ok() && result.iter().all(|r| r.0 != key) {
            // Some names arrive joined, such as SlowerSong.
            let mut spaced = String::new();
            let mut last = ' ';
            for c in label.chars() {
                if last.is_ascii_lowercase() && c.is_ascii_uppercase() {
                    spaced.push(' ');
                }
                spaced.push(c);
                last = c;
            }
            result.push((key, spaced));
        }
    }
    json!(result)
}
fn leaderboards(song: &str) -> Result<Vec<Value>> {
    let url = format!("https://api.beatleader.com/leaderboards/hash/{song}");
    let mut data = get(&url, HOSTS)?;
    let shared = data["song"].take();
    let entries = match data {
        Value::Array(list) => list,
        Value::Object(mut o) => match o.get_mut("leaderboards").map(Value::take) {
            Some(Value::Array(mut list)) => {
                for entry in list.iter_mut().filter_map(Value::as_object_mut) {
                    if shared.is_object() && !entry.contains_key("song") {
                        entry.insert("song".into(), shared.clone());
                    }
                }
                list
            }
            _ => {
                o.insert("song".into(), shared);
                vec![Value::Object(o)]
            }
        },
        _ => bail!("invalid BeatLeader map response"),
    };
    ensure!(
        entries.iter().all(Value::is_object),
        "invalid BeatLeader map response"
    );
    Ok(entries)
}
pub fn rows(data: &Value) -> Result<&Vec<Value>> {
    let mut rows = &data["scores"];
    if rows.is_null() {
        rows = &data["data"];
    }
    if rows.is_object() {
        rows = &rows["data"];
    }
    rows.as_array()
        .filter(|r| r.iter().all(Value::is_object))
        .context("invalid BeatLeader scores response")
}

pub fn board(song: &str, mode: &str, level: u64, page: usize, options: &Value) -> Result<Value> {
    let scope = options["scope"].as_str().unwrap_or("global");
    ensure!(
        matches!(scope, "global" | "clan" | "clans"),
        "unsupported BeatLeader scope"
    );
    let clans = scope == "clans";
    let context = id(or(&options["context"], &json!("modifiers")), 48, "_-")?;
    let mut params = vec![
        ("count", Some("10".into())),
        ("page", Some(page.to_string())),
    ];
    let mut segment = scope.to_owned();
    if scope == "clan" {
        segment = format!("clan_{}", id(&options["clanTag"], 12, "_-")?);
        params.push(("primaryClan", Some("true".into())));
    }

    let entries = leaderboards(song)?;
    let entry = entries
        .iter()
        .find(|e| {
            let diff = &e["difficulty"];
            same_mode(&diff["modeName"], mode) && difficulty(&diff["value"]) == Some(level)
        })
        .context("chart is not ranked on BeatLeader")?;
    let (diff, details) = (&entry["difficulty"], &entry["song"]);
    let name = text(or(&diff["difficultyName"], &json!(level_name(level))));
    let (endpoint, parts) = if clans {
        ("v1/clanScores", vec![song, &name, mode, "page"])
    } else {
        (
            "v3/scores",
            vec![song, &name, mode, &context, &segment, "page"],
        )
    };
    let path: Vec<_> = parts.into_iter().map(http::quote).collect();
    let url = format!(
        "https://api.beatleader.com/{endpoint}/{}?{}",
        path.join("/"),
        http::query(&params)
    );
    let response = get(&url, HOSTS)?;
    let raw = rows(&response)?;
    let meta = &response["metadata"];
    let actual = match whole(&meta["page"]) {
        Some(n) if n != 0 => n.max(1) as usize,
        _ => page,
    };
    let total = whole(&meta["total"]);
    let pages = total.map(|t| (t + 9).div_euclid(10));
    let mut scores = Vec::new();
    for (i, score) in raw.iter().enumerate() {
        let index = (actual - 1) * 10 + i + 1;
        scores.push(if clans {
            clan_row(score, index)
        } else {
            row(score, index)?
        });
    }

    let statuses = [
        "Unranked",
        "Nominated",
        "Qualified",
        "Ranked",
        "Unrankable",
        "Outdated",
        "Event",
        "OST",
    ];
    let status = whole(&diff["status"]).and_then(|c| statuses.get(usize::try_from(c).ok()?));
    let contexts = if options["includeContexts"] == false {
        json!([])
    } else {
        contexts()
    };
    let label = if clans {
        "Clan standings"
    } else {
        let mut known = contexts.as_array().into_iter().flatten();
        let found = known.find(|c| c[0] == context.as_str());
        found.and_then(|c| c[1].as_str()).unwrap_or(&context)
    };
    let owner = &entry["clan"];
    let kind = if clans { "clans" } else { "scores" };
    let summary = [
        status.map(|s| s.to_string()),
        truthy(&diff["stars"]).then(|| format!("{:.2}★", number(&diff["stars"]))),
        truthy(&diff["maxScore"])
            .then(|| format!("Max {}", grouped(number(&diff["maxScore"]).trunc(), 0))),
        total.map(|t| format!("{} {kind}", grouped(t as f64, 0))),
        truthy(&owner["tag"]).then(|| format!("Captured by {}", text(&owner["tag"]))),
    ];
    let mask = whole(&diff["type"]).unwrap_or(0);
    let mut types: Vec<String> = [
        "Acc",
        "Tech",
        "Midspeed",
        "Speed",
        "Fitbeat",
        "Linear",
        "Bomb Avoidance",
    ]
    .iter()
    .enumerate()
    .filter(|(i, _)| mask & (1 << i) != 0)
    .map(|(_, t)| t.to_string())
    .collect();
    if mask >> 7 != 0 {
        types.push(format!("Other ({})", mask & !127));
    }
    let time = |v: &Value| Value::from(timestamp(v));
    let mut info = pairs([
        ("Song", details["name"].clone()),
        ("Mapper", details["mapper"].clone()),
        ("Mode", json!(mode)),
        ("Difficulty", json!(name.replace("ExpertPlus", "Expert+"))),
        ("Status", json!(status)),
        ("Context", json!(label)),
        ("Map types", json!(types.join(", "))),
        ("Ranked (UTC)", time(&diff["rankedTime"])),
        ("Qualified (UTC)", time(&diff["qualifiedTime"])),
        ("Nominated (UTC)", time(&diff["nominatedTime"])),
        ("Maximum score", diff["maxScore"].clone()),
        (if clans { "Clans" } else { "Scores" }, json!(total)),
        ("BPM", details["bpm"].clone()),
        ("Captor clan", owner["name"].clone()),
        ("Contested", entry["clanRankingContested"].clone()),
        (
            "Length",
            with(&full(&diff["duration"]), |v| {
                let seconds = number(v) as i64;
                format!("{}:{:02}", seconds / 60, seconds % 60)
            }),
        ),
        ("Stars", full(&diff["stars"])),
        (
            "Predicted accuracy",
            with(&full(&diff["predictedAcc"]), ratio),
        ),
        ("Pass rating", diff["passRating"].clone()),
        ("Accuracy rating", diff["accRating"].clone()),
        ("Tech rating", diff["techRating"].clone()),
        ("Notes per second", diff["nps"].clone()),
        ("Note jump speed", diff["njs"].clone()),
        ("Jump offset", diff["noteJumpStartBeatOffset"].clone()),
        ("Notes", diff["notes"].clone()),
        ("Chains", diff["chains"].clone()),
        ("Arcs", diff["sliders"].clone()),
        ("Bombs", diff["bombs"].clone()),
        ("Walls", diff["walls"].clone()),
        ("Peak sustained eBPM", diff["peakSustainedEBPM"].clone()),
        ("Linear swings", with(&diff["linearPercentage"], ratio)),
        (
            "Clan",
            if scope == "clan" {
                options["clanTag"].clone()
            } else {
                Value::Null
            },
        ),
    ]);
    let check = &entry["qualification"];
    if check.is_object() {
        let criteria = match whole(&check["criteriaMet"]) {
            Some(1) => "Passed",
            Some(2) => "Failed",
            Some(3) => "On hold",
            _ => "Awaiting check",
        };
        info.extend(pairs([
            ("Criteria", json!(criteria)),
            ("Qualification approved", check["approved"].clone()),
            ("Criteria notes", check["criteriaCommentary"].clone()),
            ("Criteria checked (UTC)", time(&check["criteriaTimeset"])),
            ("Approval (UTC)", time(&check["approvalTimeset"])),
        ]));
    }
    let changes: Vec<_> = diff["modifierValues"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| *k != "modifierId" && v.is_number())
        .map(|(k, v)| format!("{} {:+.1}%", k.to_uppercase(), number(v) * 100.))
        .collect();
    for group in changes.chunks(4) {
        info.push(json!(["Map modifier values", group.join(", ")]));
    }
    for (prefix, title) in [
        ("ss", "Slower"),
        ("fs", "Faster"),
        ("sf", "Super Fast"),
        ("bfs", "Better Faster"),
        ("bsf", "Better Super Fast"),
    ] {
        let values = ["Stars", "PassRating", "AccRating", "TechRating"]
            .map(|k| diff["modifiersRating"][format!("{prefix}{k}")].clone());
        if values.iter().all(|v| !v.is_null()) {
            let values = values.map(|v| format!("{:.2}", number(&v))).join(", ");
            let title = format!("{title} ratings (stars, pass, accuracy, tech)");
            info.push(json!([title, values]));
        }
    }
    let more = pages.map_or(scores.len() == 10, |p| (actual as i64) < p);
    Ok(json!({
        "rows": scores,
        "page": actual,
        "pages": pages,
        "contexts": contexts,
        "more": more,
        "summary": summary.into_iter().flatten().collect::<Vec<_>>().join(", "),
        "info": info,
    }))
}

fn numbers(v: &Value) -> Option<Vec<f64>> {
    let list: Vec<f64> = v.as_array()?.iter().filter_map(finite).collect();
    (!list.is_empty()).then_some(list)
}
/// "Left 1, right 2" for a pair of fields.
fn both(source: &Value, key: &str, scale: f64, unit: &str) -> Value {
    let side = |hand: &str| {
        let value = finite(&source[format!("{hand}{key}")])?;
        Some(short(round(value * scale, 3), 6) + unit)
    };
    match (side("left"), side("right")) {
        (Some(l), Some(r)) => format!("Left {l}, right {r}").into(),
        _ => Value::Null,
    }
}
fn statistics(stats: &Value, score: &Value, result: &mut Value) {
    let (accuracy, graphs) = (&stats["accuracyTracker"], &stats["scoreGraphTracker"]);
    for name in ["graph", "graphLeft", "graphRight"] {
        if let Some(list) = numbers(or(&graphs[name], &stats[name])) {
            result[name] = json!(list);
        }
    }
    if let Some(grid) = numbers(or(&accuracy["gridAcc"], &stats["grid"])).filter(|g| g.len() == 12)
    {
        // BeatLeader starts at floor level, ScoreSaber at the highest row.
        let rows = grid.chunks(4).rev().flatten().map(|x| x / 115.);
        result["grid"] = rows.collect::<Vec<_>>().into();
    }
    let (hit, win) = (&stats["hitTracker"], &stats["winTracker"]);
    result["endTime"] = win["endTime"].clone();
    result["jump"] = win["jumpDistance"].clone();
    result["mods"] = mods(score).into();
    let mut info = pairs([
        ("Max combo", hit["maxCombo"].clone()),
        ("115 streak", hit["maxStreak"].clone()),
    ]);
    for side in ["Left", "Right"] {
        let cuts = &accuracy[format!("{}AverageCut", side.to_lowercase())];
        let parts = cuts.as_array().filter(|c| c.len() == 3).map(|c| {
            let parts: Vec<_> = c.iter().map(|v| format!("{:.2}", number(v))).collect();
            parts.join(", ")
        });
        info.extend(pairs([
            (
                &*format!("{side} average cut"),
                accuracy[format!("acc{side}")].clone(),
            ),
            (&*format!("{side} average cut values"), json!(parts)),
        ]));
    }
    let head = &win["averageHeadPosition"];
    let head = head.is_object().then(|| {
        ["x", "y", "z"]
            .map(|k| format!("{} {:.3}", k.to_uppercase(), number(&head[k])))
            .join(", ")
    });
    info.extend(pairs([
        ("Timing", both(hit, "Timing", 1000., " ms")),
        ("Time dependence", both(accuracy, "TimeDependence", 1., "")),
        ("Pre-swing", both(accuracy, "Preswing", 100., "%")),
        ("Post-swing", both(accuracy, "Postswing", 100., "%")),
        ("Misses", both(hit, "Miss", 1., "")),
        ("Bad cuts", both(hit, "BadCuts", 1., "")),
        ("Bomb cuts", both(hit, "Bombs", 1., "")),
        ("Jump distance (m)", win["jumpDistance"].clone()),
        ("Average height (m)", win["averageHeight"].clone()),
        ("Paused (s)", win["totalPauseDuration"].clone()),
        ("End time (s)", win["endTime"].clone()),
        ("Maximum score", win["maxScore"].clone()),
        ("Passed", win["won"].clone()),
        ("Failure time (s)", full(&win["failTime"])),
        ("Average head position (m)", json!(head)),
    ]));
    if let Some(rest) = result["info"].as_array_mut() {
        info.append(rest);
    }
    result["info"] = info.into();
}
pub fn detail(score_id: &str) -> Result<Value> {
    let score_id = id(&json!(score_id), SCORE, "")?;
    let data = get(
        &format!("https://api.beatleader.com/score/{score_id}"),
        HOSTS,
    )?;
    let score = if data["score"].is_object() {
        &data["score"]
    } else {
        &data
    };
    ensure!(
        text(&score["id"]) == score_id,
        "invalid BeatLeader score response"
    );
    let player = &score["player"];
    let fc = &score["fullCombo"];
    let mut result = json!({"info": pairs([
        (
            "FC accuracy",
            with(pick(score, &["fcAccuracy", "fcAcc"]), |v| format!("{:.2}%", percent(v))),
        ),
        ("Modified score", json!(whole(pick(score, &["modifiedScore", "score"])))),
        ("Modifiers", json!(mods(score))),
        (
            "FC PP",
            with(pick(score, &["fcPp", "fcPP"]), |v| format!("{:.2}", number(v))),
        ),
        ("Full combo", if fc.is_boolean() { fc.clone() } else { Value::Null }),
        ("Misses", score["missedNotes"].clone()),
        ("Bad cuts", score["badCuts"].clone()),
        ("Bomb cuts", score["bombCuts"].clone()),
        ("Walls hit", score["wallsHit"].clone()),
        ("Pauses", score["pauses"].clone()),
        ("Headset", pick(score, &["headsetName", "hmdName", "hmd"]).clone()),
        ("Controller", full(or(&score["controllerName"], &score["controller"]))),
        ("Platform", score["platform"].clone()),
        ("Country", json!(country(score, player))),
        ("Date", json!(date(pick(score, &["timeSet", "timeset"])))),
        ("Clan", json!(clan(score, player))),
    ])});
    let url = format!("https://api.beatleader.com/score/statistic/{score_id}");
    match get(&url, STATS) {
        Ok(stats) if stats.is_object() => statistics(&stats, score, &mut result),
        Ok(_) => {}
        Err(_) => {
            result["message"] = "BeatLeader has no accessible statistics for this score.".into();
        }
    }
    Ok(result)
}
pub fn replay(score_id: &str) -> Result<Vec<u8>> {
    let data = get(
        &format!("https://api.beatleader.com/score/{score_id}"),
        HOSTS,
    )?;
    let url = data["replay"].as_str().unwrap_or_default();
    ensure!(
        text(&data["id"]) == score_id && !url.is_empty(),
        "public replay is unavailable"
    );
    http::fetch(url, REPLAYS, "", REPLAY_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn has(info: &Value, name: &str, value: &str) -> bool {
        info.as_array().unwrap().contains(&json!([name, value]))
    }
    #[test]
    fn scores_and_statistics_are_readable() {
        let score = json!({
            "id": 26267610, "rank": 1, "baseScore": 298999, "modifiedScore": 298999,
            "accuracy": 0.98, "modifiers": "FS", "badCuts": 0, "missedNotes": 0,
            "bombCuts": 0, "wallsHit": 0, "fullCombo": true, "headsetName": "Quest 3",
            "timeset": "1757015450",
            "player": {"id": "1", "name": "Player", "country": "ca", "clans": [{"tag": "CRAB"}]},
        });
        let row = row(&score, 1).unwrap();
        assert_eq!(row["score"], 298999);
        assert_eq!(row["accuracy"].as_f64(), Some(98.));
        for (key, value) in [
            ("country", "CA"),
            ("clan", "CRAB"),
            ("mods", "FS"),
            ("mistakes", "FC"),
            ("timestamp", "2025-09-04 19:50:50"),
        ] {
            assert_eq!(row[key], value, "{key}");
        }
        assert!(has(&row["info"], "Headset", "Quest 3"));

        let grid: Vec<_> = (100..112).collect();
        let stats = json!({
            "accuracyTracker": {"gridAcc": grid},
            "hitTracker": {"leftTiming": 0.12, "rightTiming": 0.15},
            "scoreGraphTracker": {"graph": [0.8, 0.9], "graphLeft": [0.7, 0.8]},
        });
        let mut result = json!({"info": []});
        statistics(&stats, &score, &mut result);
        assert_eq!(result["graphLeft"], json!([0.7, 0.8]));
        // BeatLeader counts rows from the bottom, the grid starts at the top.
        assert_eq!(result["grid"][0].as_f64(), Some(108. / 115.));
        assert_eq!(result["grid"][11].as_f64(), Some(103. / 115.));
        assert!(has(&result["info"], "Timing", "Left 120 ms, right 150 ms"));
    }
    #[test]
    fn unsafe_options_stop_before_the_network() {
        for options in [
            json!({"scope": "around"}),
            json!({"context": "../"}),
            json!({"scope": "clan", "clanTag": "a/b"}),
        ] {
            assert!(board(&"a".repeat(40), "Standard", 5, 1, &options).is_err());
        }
        assert!(detail("not-a-score").is_err());
    }
}
