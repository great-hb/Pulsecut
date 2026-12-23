//! AccSaber boards.
use super::*;
use std::time::Duration;

const HOSTS: &[&str] = &["api.accsaber.com"];
const PAGE: usize = 10;
const CATALOG_AGE: Duration = Duration::from_secs(30 * 60);

/// None when the item does not exist.
fn fetch(path: &str) -> Result<Option<Value>> {
    let url = format!("https://api.accsaber.com/v1/{path}");
    let body = match http::fetch(&url, HOSTS, "", http::JSON_LIMIT) {
        Ok(body) if body.is_empty() => return Ok(None),
        Ok(body) => body,
        Err(e) => {
            let message = e.to_string();
            if message == http::problem(404) {
                return Ok(None);
            }
            if message == http::problem(429) {
                bail!("AccSaber is rate limiting requests. Try again later.");
            }
            if let Some(rest) = message.strip_prefix("The service returned") {
                bail!("AccSaber returned{rest}");
            }
            bail!("Could not reach AccSaber. Check your connection.");
        }
    };
    let data = serde_json::from_slice(&body);
    Ok(Some(
        data.map_err(|_| anyhow!("Unexpected AccSaber response."))?,
    ))
}
fn rounded(v: &Value, places: usize) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => json!(round(number(v), places)),
        Value::Number(_) => v.clone(),
        _ => Value::Null,
    }
}
fn fields<const N: usize>(items: [(&str, Value); N]) -> Vec<Value> {
    let text = |v: &Value| match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) if n.is_f64() => {
            let s = grouped(number(v), 2);
            Some(s.trim_end_matches('0').trim_end_matches('.').into())
        }
        Value::Number(_) => Some(shown(v)),
        _ => None,
    };
    let known = items.iter().filter_map(|(k, v)| Some(json!([k, text(v)?])));
    known.collect()
}
/// "True Acc" from TRUE_ACC.
fn title(name: &str) -> String {
    let words = name.split([' ', '_']).map(|w| {
        let first = w.chars().next().map(|c| c.to_uppercase().to_string());
        let rest: String = w.chars().skip(1).collect();
        first.unwrap_or_default() + &rest.to_lowercase()
    });
    words.collect::<Vec<_>>().join(" ")
}
fn row(score: &Value, chart: &Value, song: &str) -> Result<Value> {
    ensure!(
        score["mapDifficultyId"] == chart["id"]
            && text(&score["songHash"]).eq_ignore_ascii_case(song)
            && score["rank"].as_u64().is_some_and(|r| r > 0),
        "Unexpected score for this AccSaber chart."
    );
    let player =
        id(&score["userId"], SCORE, "").map_err(|_| anyhow!("Invalid AccSaber player."))?;
    let misses =
        ["misses", "badCuts", "bombHits", "wallHits"].map(|k| or(&score[k], &json!(0)).clone());
    let mistakes: i64 = misses.iter().filter_map(whole).sum();
    let accuracy = finite(&score["accuracy"])
        .filter(|a| (0. ..=1.).contains(a))
        .context("Invalid AccSaber accuracy.")?;
    let replay = [("bl", "blScoreId"), ("ss", "ssScoreId")]
        .into_iter()
        .find_map(|(source, field)| {
            let id = id(&score[field], SCORE, "").ok()?;
            (!id.starts_with('0')).then(|| format!("{source}:{id}"))
        });
    let date = text(&score["timeSet"]);
    let [missed, cuts, bombs, walls] = misses;
    let info = fields([
        ("AP when weighted", rounded(&score["weightedAp"], 2)),
        ("Rank when set", score["rankWhenSet"].clone()),
        ("Max combo", score["maxCombo"].clone()),
        (
            "Best 115 streak",
            pick(score, &["maxStreak115", "streak115"]).clone(),
        ),
        ("Misses", missed),
        ("Bad cuts", cuts),
        ("Bomb hits", bombs),
        ("Wall hits", walls),
        ("Pauses", score["pauses"].clone()),
        ("Headset", score["hmd"].clone()),
        ("Plays", score["playCount"].clone()),
        ("XP earned", rounded(&score["xpGained"], 2)),
    ]);
    Ok(json!({
        "id": score["id"],
        "rank": score["rank"],
        "name": or(&score["userName"], &json!(player)),
        "playerId": player,
        "country": score["country"],
        "avatar": score["avatarUrl"],
        "clan": score["clan"]["tag"],
        "score": pick(score, &["scoreNoMods", "score"]),
        "modified": score["score"],
        "accuracy": round(accuracy * 100., 6),
        "ap": rounded(&score["ap"], 2),
        "fc": mistakes == 0 && !truthy(&score["partial"]),
        "mistakeCount": mistakes,
        "device": score["hmd"],
        "streak": score["maxStreak115"],
        "date": date.get(..10).unwrap_or(&date),
        "timestamp": date,
        "replay": replay,
        "info": info,
    }))
}
/// Every AccSaber chart, from a copy that is at most half an hour old.
fn catalog() -> Result<Vec<Value>> {
    let path = std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Pulsecut/accsaber-difficulties.json"));
    let valid = |items: &Vec<Value>| {
        !items.is_empty()
            && items
                .iter()
                .all(|d| truthy(&d["songHash"]) && truthy(&d["id"]))
    };
    if let Some(path) = &path {
        let fresh = fs::metadata(path)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < CATALOG_AGE));
        let saved = fresh.then(|| fs::read(path).ok()).flatten();
        let saved = saved.and_then(|raw| serde_json::from_slice(&raw).ok());
        if let Some(items) = saved.filter(valid) {
            return Ok(items);
        }
    }
    let items = match fetch("maps/difficulties/all")? {
        Some(Value::Array(items)) if valid(&items) => items,
        _ => bail!("Unexpected AccSaber map list."),
    };
    if let Some(path) = path {
        // A copy that cannot be saved only costs another download.
        let part = path.with_extension(format!("{}.tmp", std::process::id()));
        let _ = fs::create_dir_all(path.parent().unwrap_or(&path))
            .and_then(|()| fs::write(&part, json!(items).to_string()))
            .and_then(|()| fs::rename(&part, &path));
    }
    Ok(items)
}
fn chart(song: &str, mode: &str, level: &str) -> Result<Option<Value>> {
    let same = |v: &Value| text(v).to_lowercase() == mode.to_lowercase();
    // Like the plugin, rule out other charts with the public catalog. Its
    // entries can omit the mode, which only the detailed map then confirms.
    // A catalog outage does not prevent the individual lookup.
    if let Ok(items) = catalog() {
        let found = items.into_iter().filter(|d| {
            text(&d["songHash"]).eq_ignore_ascii_case(song) && d["difficulty"] == level
        });
        let mut unsure = false;
        for d in found {
            if same(or(&d["characteristic"], &json!("Standard"))) {
                return Ok(Some(d));
            }
            unsure |= !truthy(&d["characteristic"]);
        }
        if !unsure {
            return Ok(None);
        }
    }
    let Some(map) = fetch(&format!("maps/hash/{song}?difficulty={level}"))? else {
        return Ok(None);
    };
    ensure!(
        text(&map["songHash"]).eq_ignore_ascii_case(song),
        "AccSaber returned a different map."
    );
    let mut charts = map["difficulties"].as_array().into_iter().flatten();
    let found = charts.find(|d| d["difficulty"] == level && same(&d["characteristic"]));
    Ok(found.cloned())
}

pub fn board(song: &str, mode: &str, level: u64, page: usize, options: &Value) -> Result<Value> {
    let song = &song.to_lowercase();
    let level = level_name(level)
        .to_uppercase()
        .replace("EXPERTPLUS", "EXPERT_PLUS");
    let Some(chart) = chart(song, mode, &level)? else {
        return Ok(json!({
            "rows": [],
            "page": page,
            "more": false,
            "message": "This difficulty is not on AccSaber.",
        }));
    };
    let chart_id = id(&chart["id"], 36, "-")
        .ok()
        .filter(|i| i.len() == 36)
        .context("Invalid AccSaber difficulty.")?;
    let category =
        match text(&chart["categoryId"]).strip_prefix("b0000000-0000-0000-0000-00000000000") {
            Some("1") => "True Acc".into(),
            Some("2") => "Standard Acc".into(),
            Some("3") => "Tech Acc".into(),
            Some("5") => "Overall".into(),
            _ => title(&text(or(&chart["categoryCode"], &json!("AccSaber")))),
        };
    let category = category.replace("Accsaber", "AccSaber");
    let status = title(&text(or(&chart["status"], &json!("Ranked"))));
    let complexity = rounded(&chart["complexity"], 2);
    let stats = &chart["statistics"];
    let ranked = text(&chart["rankedAt"]);
    let mut info = fields([
        ("Song", chart["songName"].clone()),
        ("Difficulty", json!(title(&level.replace("_PLUS", "+")))),
        ("Category", json!(category)),
        ("Status", json!(status)),
        ("Complexity", complexity.clone()),
        ("Mapper", chart["mapAuthor"].clone()),
        ("Ranked", json!(ranked.get(..10).unwrap_or(&ranked))),
        ("Notes per second", chart["nps"].clone()),
        ("Max score", chart["maxScore"].clone()),
        ("Max combo", chart["maxCombo"].clone()),
        ("Scores", stats["totalScores"].clone()),
        ("Average AP", rounded(&stats["averageAp"], 2)),
        ("Top AP", rounded(&stats["maxAp"], 2)),
    ]);
    let mut summary = vec![category];
    if truthy(&complexity) {
        summary.push(format!("{} complexity", short(number(&complexity), 6)));
    }
    summary.push(status);

    let scope = options["scope"].as_str().unwrap_or("global");
    let country = match scope {
        "global" => None,
        "country" => {
            let code = options["country"].as_str().unwrap_or_default();
            ensure!(
                code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()),
                "Choose a country in Filters."
            );
            Some(code.to_uppercase())
        }
        _ => bail!("Unknown AccSaber filter."),
    };
    let query = http::query(&[
        ("country", country),
        ("page", Some((page - 1).to_string())),
        ("size", Some(PAGE.to_string())),
    ]);
    let data = fetch(&format!("maps/difficulties/{chart_id}/scores?{query}"))?;
    let data = data.context("AccSaber returned HTTP 404.")?;
    let items = data["content"]
        .as_array()
        .filter(|i| i.len() <= PAGE && data["number"] == page - 1)
        .context("Unexpected AccSaber leaderboard page.")?;
    if stats["totalScores"].is_null() && scope == "global" {
        info.extend(fields([("Scores", data["totalElements"].clone())]));
    }
    if !items.is_empty() && !truthy(&chart["mapAuthor"]) {
        info.extend(fields([("Mapper", items[0]["mapAuthor"].clone())]));
    }
    let pages = whole(&data["totalPages"]).unwrap_or(0);
    let rows: Result<Vec<_>> = items.iter().map(|s| row(s, &chart, song)).collect();
    Ok(json!({
        "rows": rows?,
        "page": page,
        "pages": pages,
        "more": (page as i64) < pages,
        "summary": summary.join(", "),
        "info": info,
    }))
}
