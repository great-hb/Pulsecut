//! ScoreSaber boards and score details.
use super::*;

pub const HOSTS: &[&str] = &["scoresaber.com"];
const API: &str = "https://scoresaber.com/api/v2/";
const PAGE: usize = 10;

fn fetch(path: &str, params: &[(&str, Option<String>)]) -> Result<Value> {
    let query = http::query(params);
    let mark = match (query.is_empty(), path.contains('?')) {
        (true, _) => "",
        (_, true) => "&",
        _ => "?",
    };
    get(&format!("{API}{path}{mark}{query}"), HOSTS)
}
fn status(v: &Value) -> String {
    let text = text(v).replace('_', " ").to_lowercase();
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}
/// Split a raw name such as _ExpertPlus_SoloStandard into difficulty and mode.
fn chart(raw: &Value) -> (String, String) {
    let raw = text(raw);
    let raw = raw.trim_matches('_');
    let (name, mode) = raw.split_once("_Solo").unwrap_or((raw, ""));
    (name.replace("ExpertPlus", "Expert+"), mode.into())
}
fn day(v: &Value) -> String {
    let text = text(v);
    let date = text.get(..10).filter(|d| {
        d.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
    });
    date.unwrap_or(&text).into()
}
fn mods(v: &Value) -> String {
    match v {
        Value::Array(a) => {
            let names = a.iter().filter_map(Value::as_str).filter(|m| !m.is_empty());
            names.collect::<Vec<_>>().join("+")
        }
        Value::String(s) => s.trim().into(),
        _ => String::new(),
    }
}
fn count(v: &Value) -> i64 {
    whole(v).unwrap_or(0).max(0)
}
fn full(v: &Value) -> Value {
    or(v, &Value::Null).clone()
}

pub fn row(item: &Value, index: usize) -> Result<Value> {
    let score = if item["score"].is_object() {
        &item["score"]
    } else {
        item
    };
    let (player, device) = (&score["player"], &score["device"]);
    let score_id = id(&score["id"], SCORE, "")?;
    let modified = count(pick(score, &["modifiedScore", "unmodifiedScore"]));
    let outcome = text(or(&score["playOutcome"], &json!("CLEAR"))).to_uppercase();
    let fc = score["fullCombo"] == true && outcome == "CLEAR";
    let (cuts, misses) = (count(&score["badCuts"]), count(&score["missedNotes"]));
    let mods = mods(&score["mods"]);
    let fc_accuracy = pick(score, &["fcAcc", "fullComboAccuracy"]);
    let fc_accuracy = (!fc_accuracy.is_null()).then(|| percent(fc_accuracy));
    let pp = if score["PP"].is_null() {
        &score["pp"]
    } else {
        &score["PP"]
    };
    let clan = or(&player["clan"], or(&player["clanTag"], &player["clanName"]));
    let clan = if clan.is_object() || clan.is_array() {
        String::new()
    } else {
        text(clan)
    };
    let info = pairs([
        ("Modified score", json!(modified)),
        ("Mods", json!(mods)),
        ("Full combo", json!(fc)),
        (
            "Full combo accuracy",
            json!(fc_accuracy.map(|a| format!("{a:.2}%"))),
        ),
        ("Bad cuts", json!(cuts)),
        ("Misses", json!(misses)),
        ("Max combo", score["maxCombo"].clone()),
        ("Outcome", json!(status(&score["playOutcome"]))),
        ("Outcome time (s)", score["playOutcomeTime"].clone()),
        ("Personal best", score["personalBest"].clone()),
        ("Replay views", score["replayViewCount"].clone()),
        ("Game version", score["version"].clone()),
        ("Weight", score["weight"].clone()),
        ("Player name in game", player["playerNameInGame"].clone()),
        ("Player role", player["role"].clone()),
        ("Headset", device["hmd"].clone()),
        ("Left controller", device["controllerLeft"].clone()),
        ("Right controller", device["controllerRight"].clone()),
    ]);
    let replay = if score["hasReplay"] == true {
        format!("ss:{score_id}")
    } else {
        String::new()
    };
    let mut row = json!({
        "rank": whole(&score["rank"]).unwrap_or(index as i64).max(1),
        "name": or(&player["name"], &json!("Unknown")),
        "score": count(&score["unmodifiedScore"]),
        "accuracy": percent(&score["accuracy"]),
        "pp": number(pp).max(0.),
        "playerId": text(&player["id"]),
        "replay": replay,
        "id": score_id,
        "modified": modified,
        "country": text(&player["country"]),
        "mods": mods,
        "outcome": outcome,
        "fc": fc,
        "mistakeCount": cuts + misses,
        "mistakes": if fc { "FC".into() } else { format!("{cuts} bad cuts, {misses} misses") },
        "date": day(&score["createdAt"]),
        "timestamp": text(&score["createdAt"]),
        "clan": clan,
        "avatar": text(&player["avatar"]),
        "device": text(&device["hmd"]),
        "info": info,
    });
    if let Some(accuracy) = fc_accuracy {
        row["fcAccuracy"] = accuracy.into();
    }
    Ok(row)
}
fn describe(board: &Value, plays: &Value) -> (String, Vec<Value>) {
    let (map, realm) = (&board["map"], &board["realm"]);
    let (name, mode) = chart(&board["difficulty"]["rawDifficulty"]);
    let info = pairs([
        ("Song", map["songName"].clone()),
        ("Subtitle", map["songSubName"].clone()),
        ("Artist", map["songAuthorName"].clone()),
        ("Mapper", map["levelAuthorName"].clone()),
        ("BPM", map["bpm"].clone()),
        ("Mode", json!(mode)),
        ("Difficulty", json!(name)),
        ("Stars", full(&realm["stars"])),
        ("Realm", realm["realmName"].clone()),
        ("Ranked since", json!(day(&realm["rankedAt"]))),
        ("Positive modifiers", realm["positiveModifiers"].clone()),
        ("Status", json!(status(&realm["leaderboardStatus"]))),
        ("Max score", board["maxScore"].clone()),
        ("Legacy max score", board["legacyMaxScore"].clone()),
        ("Scores", board["totalScores"].clone()),
        ("Daily scores", board["dailyScores"].clone()),
        ("Plays", plays["totalPlays"].clone()),
        ("Clears", plays["clearPlays"].clone()),
        ("Fails", plays["failPlays"].clone()),
        ("Quits", plays["quitPlays"].clone()),
        ("Restarts", plays["restartPlays"].clone()),
    ]);
    let amount = |v: &Value| (!v.is_null()).then(|| grouped(count(v) as f64, 0));
    let summary = [
        truthy(&realm["stars"]).then(|| shown(&realm["stars"]) + "★"),
        truthy(&realm["leaderboardStatus"]).then(|| status(&realm["leaderboardStatus"])),
        amount(&board["maxScore"]).map(|n| format!("Max {n}")),
        amount(&board["totalScores"]).map(|n| n + " scores"),
        amount(&plays["totalPlays"]).map(|n| n + " plays"),
    ];
    let summary: Vec<_> = summary.into_iter().flatten().collect();
    (summary.join(", "), info)
}
pub fn rows(data: &Value) -> Result<&Vec<Value>> {
    data["data"]
        .as_array()
        .filter(|r| r.iter().all(Value::is_object))
        .context("invalid ScoreSaber scores response")
}

pub fn board(song: &str, mode: &str, level: u64, page: usize, options: &Value) -> Result<Value> {
    let scope = options["scope"].as_str().unwrap_or("global");
    ensure!(
        matches!(scope, "global" | "country"),
        "invalid ScoreSaber scope"
    );
    let country = options["country"].as_str().map(str::to_uppercase);
    ensure!(
        country.as_ref().map_or(true, |c| c.len() == 2
            && c.bytes().all(|b| b.is_ascii_uppercase())),
        "invalid country code"
    );
    ensure!(
        scope != "country" || country.is_some(),
        "Enter a two-letter country code in Filters."
    );
    let realm = match &options["realmId"] {
        Value::Null => None,
        v => Some(id(v, SCORE, "").map_err(|_| anyhow!("invalid realm id"))?),
    };
    let realm = [("realmId", realm)];
    let sort = options["sort"].as_str().unwrap_or("rank");
    let sort = if matches!(sort, "time" | "date" | "timeset") {
        "timeSet"
    } else {
        "score"
    };
    let direction = options["sortDirection"].as_str().unwrap_or("desc");
    ensure!(
        matches!(direction, "asc" | "desc"),
        "invalid ScoreSaber sort direction"
    );

    let entries = fetch(&format!("leaderboards/hash/{song}"), &realm)?;
    let entry = entries
        .as_array()
        .context("invalid ScoreSaber map response")?
        .iter()
        .find(|e| same_mode(&e["gameMode"], mode) && difficulty(&e["difficulty"]) == Some(level))
        .context("chart is not ranked on ScoreSaber")?;
    let root = format!("leaderboards/{}", id(&entry["id"], SCORE, "")?);
    let details = fetch(&root, &realm)?;
    let plays = fetch(&format!("{root}/play-stats"), &realm).unwrap_or_default();
    let (summary, info) = describe(&details, &plays);

    let mode = http::quote(&format!("Solo{mode}"));
    let [realm] = realm;
    let response = fetch(
        &format!("leaderboards/hash/{song}/{mode}/{level}/scores"),
        &[
            ("page", Some(page.to_string())),
            ("limit", Some(PAGE.to_string())),
            ("sort", Some(sort.into())),
            ("sortDirection", Some(direction.into())),
            ("scope", country.filter(|_| scope == "country")),
            ("hideNA", (options["hideNA"] == true).then(|| "true".into())),
            realm,
        ],
    )?;
    let raw = rows(&response)?;
    let meta = &response["metadata"];
    let actual = whole(&meta["page"]).map_or(page, |p| p.max(1) as usize);
    let pages = whole(pick(meta, &["totalPages", "totalPagesCount", "pages"])).filter(|p| *p >= 0);
    let mut scores = Vec::new();
    for (i, item) in raw.iter().enumerate() {
        scores.push(row(item, (actual - 1) * PAGE + i + 1)?);
    }
    Ok(json!({
        "page": actual,
        "more": pages.map_or(raw.len() == PAGE, |p| (actual as i64) < p),
        "rows": scores,
        "pages": pages,
        "summary": summary,
        "info": info,
    }))
}
/// ID and name of every realm, or null when unavailable.
pub fn realms() -> Value {
    let Ok(Value::Array(list)) = fetch("realms", &[]) else {
        return Value::Null;
    };
    let known = list
        .iter()
        .filter(|r| id(&r["id"], SCORE, "").is_ok() && truthy(&r["name"]));
    known
        .map(|r| json!([text(&r["id"]), text(&r["name"])]))
        .collect()
}

/// A field name as words, such as "Max combo" for maxCombo.
fn label(key: &str) -> String {
    let mut out = String::new();
    let mut last = ' ';
    for c in key.chars() {
        if (last.is_ascii_lowercase() || last.is_ascii_digit()) && c.is_ascii_uppercase() {
            out.push(' ');
        }
        if out.is_empty() {
            out.extend(c.to_uppercase());
        } else {
            out.push(if c == '_' { ' ' } else { c });
        }
        last = c;
    }
    out
}
fn listed(v: &Value) -> String {
    let parts: Vec<_> = match v {
        Value::Object(o) => {
            let items = o.iter().filter(|(_, v)| !v.is_null());
            items.map(|(k, v)| format!("{k}: {}", shown(v))).collect()
        }
        Value::Array(a) => a.iter().map(shown).collect(),
        _ => return shown(v),
    };
    parts.join(", ")
}
fn graph(v: &Value, scale: f64) -> Option<Vec<f64>> {
    let points = v.as_array()?.iter();
    points.map(|n| Some(finite(n)? / scale)).collect()
}
/// Graphs, grid and details from ScoreSaber's score statistics.
pub fn statistics(stats: &Value, mut info: Vec<Value>) -> Value {
    if !stats["fcAcc"].is_null() {
        let accuracy = format!("{:.2}%", percent(&stats["fcAcc"]));
        info.push(json!(["Full combo accuracy", accuracy]));
    }
    for (key, value) in stats.as_object().into_iter().flatten() {
        if matches!(
            key.as_str(),
            "scoreGraph"
                | "gridCutDetails"
                | "accuracyTimeline"
                | "totalScore"
                | "fcAcc"
                | "handSummary"
                | "accuracyDistribution"
                | "underswingStats"
        ) || value.is_null()
        {
            continue;
        }
        let mut title = label(key);
        let value = if matches!(key.as_str(), "leftTiming" | "rightTiming") {
            format!("{:.3} ms", number(value) * 1000.)
        } else if key.ends_with("Preswing") || key.ends_with("Postswing") {
            format!("{:.2}%", number(value) * 100.)
        } else {
            if key.ends_with("AverageCut") {
                title += " before, center, after";
            }
            listed(value)
        };
        info.extend(pairs([(&*title, value.into())]));
    }
    for stat in stats["handSummary"].as_array().into_iter().flatten() {
        for (side, title) in [("left", "Left"), ("right", "Right")] {
            let hand = &stat[side];
            if hand.is_object() {
                info.push(json!([
                    format!("{title} {}", text(&stat["label"])),
                    format!(
                        "{} cuts    {:.2} avg    {:.3} TD",
                        number(&hand["count"]),
                        number(&hand["avgScore"]),
                        number(&hand["avgTd"])
                    )
                ]));
            }
        }
    }
    for (key, value) in stats["underswingStats"].as_object().into_iter().flatten() {
        let title = format!("Underswing {}", label(key));
        info.extend(pairs([(&*title, value.clone())]));
    }

    let mut result = json!({
        "info": info,
        "endTime": stats["endTime"],
        "jump": stats["jumpDistance"],
    });
    if let Some(points) = graph(&stats["scoreGraph"], 1.) {
        result["graph"] = points.into();
    }
    for (side, name) in [("left", "graphLeft"), ("right", "graphRight")] {
        let counts = &stats["accuracyDistribution"][format!("{side}Count")];
        if counts.as_array().is_some_and(|c| c.len() == 16) {
            result[format!("{side}Distribution")] = counts.clone();
        }
        let hand = &stats["accuracyTimeline"][side];
        let line = if hand["actual"].is_null() {
            &hand["fullSwing"]
        } else {
            &hand["actual"]
        };
        if let Some(points) = graph(line, 115.) {
            result[name] = points.into();
        }
    }
    let grid = &stats["gridCutDetails"];
    if let Some(cells) = grid["grid"].as_array().filter(|c| c.len() == 12) {
        let scores: Option<Vec<_>> = cells
            .iter()
            .map(|c| Some(finite(&c["avgScore"])? / 115.))
            .collect();
        if let Some(scores) = scores {
            result["grid"] = scores.into();
            result["groups"] = match &grid["summaryGrids"] {
                Value::Null => json!([]),
                groups => groups.clone(),
            };
            let counts = cells.iter().map(|c| json!({"count": c["count"]}));
            result["cells"] = counts.collect();
        }
    }
    result
}
pub fn detail(score_id: &str) -> Result<Value> {
    let score_id = id(&json!(score_id), SCORE, "")?;
    let mut response = fetch(&format!("scores/{score_id}?includeScoreStats=true"), &[])?;
    let mut stats = response["scoreStats"].take();
    let score = &response["score"];
    ensure!(
        score.is_object() && text(&score["id"]) == score_id,
        "invalid ScoreSaber score response"
    );
    if !stats.is_object() {
        stats = fetch(&format!("scores/{score_id}/stats"), &[]).unwrap_or_default();
    }
    let board = &response["leaderboard"];
    let (map, realm) = (&board["map"], &board["realm"]);
    let mut info = Vec::new();
    if let Ok(player) = id(&score["player"]["id"], SCORE, "") {
        let realm = (!realm["realmId"].is_null()).then(|| text(&realm["realmId"]));
        let profile =
            fetch(&format!("players/{player}"), &[("realmId", realm)]).unwrap_or_default();
        if text(&profile["id"]) == player {
            let ranks = &profile["stats"];
            info.extend(pairs([
                ("Player rank", ranks["rank"].clone()),
                ("Country rank", ranks["countryRank"].clone()),
                ("Player PP", ranks["totalPP"].clone()),
                ("PP for +1", ranks["plusOnePP"].clone()),
                ("Average accuracy (%)", ranks["averageAccuracy"].clone()),
                (
                    "Ranked maps played",
                    ranks["totalPlayedRankedLeaderboards"].clone(),
                ),
                ("Submitted plays", ranks["totalSubmittedPlays"].clone()),
                ("Player realm", ranks["realmName"].clone()),
                ("Rank change", rank_change(&ranks["rankChange"])),
                ("Followers", profile["followers"].clone()),
            ]));
        }
    }
    let (name, mode) = chart(&board["difficulty"]["rawDifficulty"]);
    info.extend(pairs([
        ("Song", map["songName"].clone()),
        ("Artist", map["songAuthorName"].clone()),
        ("Mapper", map["levelAuthorName"].clone()),
        ("Mode", json!(mode)),
        ("Difficulty", json!(name)),
        ("BPM", map["bpm"].clone()),
        ("Stars", full(&realm["stars"])),
        (
            "Leaderboard status",
            json!(status(&realm["leaderboardStatus"])),
        ),
        ("Leaderboard max score", board["maxScore"].clone()),
        ("Leaderboard scores", board["totalScores"].clone()),
        ("PP weight", score["weight"].clone()),
        ("Replay views", score["replayViewCount"].clone()),
    ]));
    let mut result = statistics(&stats, info);
    result["mods"] = mods(&score["mods"]).into();
    Ok(result)
}
pub fn replay(score_id: &str) -> Result<Vec<u8>> {
    let data = fetch(&format!("scores/{score_id}?includeScoreStats=false"), &[])?;
    let score = &data["score"];
    ensure!(
        text(&score["id"]) == score_id && score["hasReplay"] == true,
        "public replay is unavailable"
    );
    let url = format!("{API}scores/{score_id}/replay");
    http::fetch(&url, HOSTS, "", REPLAY_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scores_boards_and_statistics_are_readable() {
        let score = json!({
            "id": 57636596, "rank": 1, "unmodifiedScore": 299554, "modifiedScore": 299554,
            "accuracy": 0.989296, "hasReplay": true, "fullCombo": true,
            "createdAt": "2025-09-04T19:53:27.000Z",
            "player": {"id": "1", "name": "Player", "country": "CA"}, "device": {"hmd": "Rift S"},
        });
        let row = row(&score, 1).unwrap();
        assert_eq!(
            (&row["id"], &row["score"]),
            (&json!("57636596"), &json!(299554))
        );
        assert_eq!(
            (&row["fc"], &row["mistakeCount"]),
            (&json!(true), &json!(0))
        );
        assert_eq!(
            (&row["device"], &row["date"]),
            (&json!("Rift S"), &json!("2025-09-04"))
        );

        let board = json!({
            "maxScore": 443555, "totalScores": 1200,
            "difficulty": {"rawDifficulty": "_ExpertPlus_SoloOneSaber"},
            "realm": {"stars": 0, "leaderboardStatus": "UNRANKED"},
        });
        let (summary, info) = describe(&board, &Value::Null);
        assert_eq!(summary, "Unranked, Max 443,555, 1,200 scores");
        let expected = [
            ["Mode", "OneSaber"],
            ["Difficulty", "Expert+"],
            ["Status", "Unranked"],
            ["Max score", "443,555"],
            ["Scores", "1,200"],
        ];
        assert_eq!(info, expected.map(|pair| json!(pair)));

        let stats = json!({
            "max115Streak": 5,
            "scoreGraph": [0.99, 0.98],
            "gridCutDetails": {"grid": vec![json!({"avgScore": 115.}); 12]},
            "accuracyTimeline": {"left": {"actual": [115., 100.]}, "right": {"actual": [110., 115.]}},
            "handSummary": [{"label": "Head", "left": {"count": 3, "avgScore": 110, "avgTd": 0.9}}],
            "underswingStats": {"leftRatio": 0.12},
        });
        let result = statistics(&stats, Vec::new());
        assert_eq!(result["graphLeft"], json!([1., 100. / 115.]));
        assert_eq!(result["grid"], json!(vec![1.; 12]));
        let info = result["info"].as_array().unwrap();
        for pair in [
            ["Left Head", "3 cuts    110.00 avg    0.900 TD"],
            ["Underswing Left Ratio", "0.12"],
            ["Max115 Streak", "5"],
        ] {
            assert!(info.contains(&json!(pair)), "{pair:?}");
        }
    }
    #[test]
    fn a_country_board_needs_a_country() {
        for scope in ["country", "around"] {
            let options = json!({"scope": scope});
            assert!(board(&"a".repeat(40), "Standard", 5, 1, &options).is_err());
        }
    }
}
