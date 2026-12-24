//! Hitbloq boards.
use super::*;
use std::collections::HashMap;

const HOSTS: &[&str] = &["hitbloq.com"];
const MAPS: &[&str] = &["api.beatsaver.com"];

pub fn maximum(song: &str, mode: &str, level: &str) -> Option<f64> {
    let url = format!(
        "https://api.beatsaver.com/maps/hash/{}",
        song.to_lowercase()
    );
    let map = get(&url, MAPS).ok()?;
    let versions = map["versions"].as_array()?;
    let version = versions
        .iter()
        .find(|v| text(&v["hash"]).eq_ignore_ascii_case(song))?;
    let mut diffs = version["diffs"].as_array()?.iter();
    let diff = diffs.find(|d| d["characteristic"] == mode && d["difficulty"] == level)?;
    diff["maxScore"].as_f64()
}
/// Playlist names by ID, from the copy Discover also uses.
pub fn names() -> HashMap<String, String> {
    let list = cached(
        "https://hitbloq.com/api/map_pools_detailed",
        HOSTS,
        86400,
        16_000_000,
    );
    let list = list.ok().and_then(|b| serde_json::from_slice(&b).ok());
    let list: Vec<Value> = list.unwrap_or_default();
    list.iter()
        .map(|x| (text(&x["id"]), text(&x["title"])))
        .collect()
}

/// The accuracy in percent, from the score when its maximum is known.
/// Hitbloq sometimes divides by a placeholder maximum of 9,999,999.
pub fn accuracy(x: &Value, most: Option<f64>) -> Value {
    let score = number(&x["score"]);
    match most {
        Some(m) if m > 0. && (0. ..=m).contains(&score) => json!(round(100. * score / m, 2)),
        _ => x["accuracy"].clone(),
    }
}

pub fn board(song: &str, mode: &str, level: u64, page: usize, options: &Value) -> Result<Value> {
    let level = level_name(level);
    let spec = format!("{}|_{level}_Solo{mode}", song.to_uppercase());
    let url = format!(
        "https://hitbloq.com/api/leaderboard/{}/scores_extended/{}",
        http::quote(&spec),
        page - 1
    );
    let data = get(&url, HOSTS)?;
    let data = data
        .as_array()
        .context("No Hitbloq leaderboard for this chart")?;
    let (mut titles, mut most) = (HashMap::new(), finite(&options["maxScore"]));
    if !data.is_empty() {
        titles = names();
        most = most
            .filter(|m| *m > 0.)
            .or_else(|| maximum(song, mode, level));
    }
    let title = |id: &String| titles.get(id).unwrap_or(id).clone();
    let mut pools = Vec::new();
    let mut rows = Vec::new();
    for x in data {
        let device = text(&x["src"]).to_uppercase();
        let accuracy = accuracy(x, most);
        let mut info = vec![json!(["Source", device])];
        info.extend(pairs([
            ("Max combo", x["max_combo"].clone()),
            ("Missed notes", x["missed_notes"].clone()),
            ("Bad cuts", x["bad_cuts"].clone()),
        ]));
        for (pool, rating) in x["cr"].as_object().into_iter().flatten() {
            if !pools.contains(&title(pool)) {
                pools.push(title(pool));
            }
            if let Some(rating) = rating.as_f64() {
                info.push(json!([title(pool), grouped(rating, 2) + " CR"]));
            }
        }
        let user = text(&x["user"]);
        rows.push(json!({
            "rank": x["rank"],
            "name": or(&x["username"], &json!(user)),
            "playerId": user,
            "score": x["score"],
            "accuracy": accuracy,
            "avatar": x["profile_pic"],
            "date": x["date_set"],
            "mods": x["modifiers"],
            "mistakeCount": number(&x["missed_notes"]) as i64 + number(&x["bad_cuts"]) as i64,
            "combo": x["max_combo"],
            "device": device,
            "info": info,
        }));
    }
    pools.sort_by_key(|p| p.to_lowercase());
    let pools = if pools.is_empty() {
        "None".into()
    } else {
        pools.join(", ")
    };
    Ok(json!({
        "more": rows.len() == 10,
        "rows": rows,
        "page": page,
        "info": [
            ["Mode", mode],
            ["Difficulty", &level.replace("ExpertPlus", "Expert+")],
            ["Pools", &pools],
        ],
    }))
}
