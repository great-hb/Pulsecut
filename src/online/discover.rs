//! Song search, recommendations, playlists and downloads for Discover.
use super::{
    catalog::{self, Owned},
    *,
};
use crate::process::parallel;
use std::{
    collections::HashSet,
    hash::{BuildHasher, Hasher, RandomState},
    time::UNIX_EPOCH,
};

const BS: &str = "https://api.beatsaver.com/";
const CDN: &str = "https://cdn.beatsaver.com/";
const HB: &str = "https://hitbloq.com/";
const BL: &str = "https://api.beatleader.xyz/";
const SS: &str = "https://scoresaber.com/api/";
const HOSTS: &[&str] = &[
    "api.beatsaver.com",
    "cdn.beatsaver.com",
    "na.cdn.beatsaver.com",
    "eu.cdn.beatsaver.com",
    "as.cdn.beatsaver.com",
    "r2cdn.beatsaver.com",
    "hitbloq.com",
    "i.imgur.com",
    "api.beatleader.xyz",
    "api.beatleader.com",
    "scoresaber.com",
    "cdn.jsdelivr.net",
];
const WRONG: &str = "Something went wrong. Try again.";

pub fn cache() -> PathBuf {
    base().join("target/discover")
}
pub fn read(url: &str, limit: usize) -> Result<Vec<u8>> {
    http::fetch(url, HOSTS, "", limit)
}
/// JSON from a service, or a copy younger than the given number of seconds.
fn get(url: &str, keep: u64) -> Result<Value> {
    const LIMIT: usize = 16_000_000;
    let body = match keep {
        0 => read(url, LIMIT)?,
        _ => cached(url, HOSTS, keep, LIMIT)?,
    };
    Ok(serde_json::from_slice(&body)?)
}
fn list(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().context(WRONG)
}

fn valid(s: &str) -> Result<&str> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    ensure!(
        (1..=90).contains(&s.len()) && s.bytes().all(plain),
        "Invalid identifier"
    );
    Ok(s)
}
fn digest(hash: &Value) -> Result<String> {
    let hash = text(hash).to_lowercase();
    ensure!(
        hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid identifier"
    );
    Ok(hash)
}

/// Installed songs by hash. Unchanged folders are not read again.
fn inventory(root: &Path) -> Result<Owned> {
    let name = format!("{:x}", sha2::Sha256::digest(text(&json!(root))));
    let file = cache().join(format!("levels-{}.json", &name[..12]));
    let old: Value = fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut folders = Vec::new();
    for item in fs::read_dir(root)?.flatten() {
        let folder = item.path();
        if !folder.join("Info.dat").is_file() {
            continue;
        }
        let files = fs::read_dir(&folder).into_iter().flatten().flatten();
        let stamp = files
            .filter(|f| {
                f.path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("dat"))
            })
            .filter_map(|f| f.metadata().ok()?.modified().ok())
            .filter_map(|t| t.duration_since(UNIX_EPOCH).ok())
            .max();
        folders.push((folder, stamp.map_or(0, |t| t.as_nanos() as u64)));
    }
    let hashes = parallel(&folders, 4, |(folder, stamp)| {
        let known = &old[folder.to_string_lossy().as_ref()];
        if known[0].as_u64() == Some(*stamp) {
            return known[1].as_str().map(String::from);
        }
        song_hash(folder).ok()
    });
    let mut new = serde_json::Map::new();
    let mut owned = Owned::new();
    for ((folder, stamp), hash) in folders.iter().zip(hashes) {
        let Some(hash) = hash else { continue };
        let folder = folder.to_string_lossy().into_owned();
        new.insert(folder.clone(), json!([stamp, hash]));
        owned.insert(hash, folder);
    }
    let new = Value::Object(new);
    if new != old {
        // Without the list, the folders are only read again.
        let _ = store(&file, new.to_string().as_bytes());
    }
    Ok(owned)
}

/// A folder that disappears again, unless its content was moved away.
struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let stem = stem.to_uppercase();
    let numbered = |s: &str| {
        let rest = stem.strip_prefix(s);
        rest.is_some_and(|n| {
            matches!(n.chars().next(), Some('0'..='9' | '¹' | '²' | '³')) && n.chars().count() == 1
        })
    };
    name.ends_with(['.', ' '])
        || matches!(
            &*stem,
            "" | "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || numbered("COM")
        || numbered("LPT")
}
/// Reject maps that name files outside their own folder.
fn check_names(v: &Value) -> Result<()> {
    match v {
        Value::Object(items) => {
            for (key, x) in items {
                if key.to_lowercase().ends_with("filename") {
                    let name = x.as_str().unwrap_or("");
                    ensure!(
                        !name.contains(['/', '\\', ':']) && !name.contains(".."),
                        "Invalid map file reference"
                    );
                }
                check_names(x)?;
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(check_names),
        _ => Ok(()),
    }
}
fn install(root: &Path, hash: &str, title: &str) -> Result<String> {
    let raw = read(&format!("{CDN}{hash}.zip"), 150_000_000)?;
    unpack(root, hash, title, &raw)
}
fn unpack(root: &Path, hash: &str, title: &str, raw: &[u8]) -> Result<String> {
    const TYPES: [&str; 11] = [
        "dat", "ogg", "egg", "wav", "mp3", "jpg", "jpeg", "png", "webp", "json", "bpm",
    ];
    const MOST: u64 = 400_000_000;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(raw))
        .ok()
        .context(WRONG)?;
    ensure!(zip.len() <= 500, "Map too large");
    let parent = root.parent().context(WRONG)?;
    let temp = Temporary(parent.join(format!(".pulsecut-{}", unique())));
    let folder = temp.0.join("song");
    fs::create_dir_all(&folder)?;
    let mut size = 0;
    for i in 0..zip.len() {
        let file = zip.by_index(i).ok().context(WRONG)?;
        let name = file.name().ok().context(WRONG)?.into_owned();
        if name.ends_with('/') {
            continue;
        }
        let bad = |c: char| c < ' ' || r#"/\:*?"<>|"#.contains(c);
        ensure!(!name.contains(bad) && !reserved(&name), "Unsafe map path");
        let kind = name.rsplit_once('.').map_or("", |n| n.1).to_lowercase();
        if !TYPES.contains(&kind.as_str()) {
            continue;
        }
        let mut data = Vec::new();
        file.take(MOST - size + 1).read_to_end(&mut data)?;
        size += data.len() as u64;
        ensure!(size <= MOST, "Map too large");
        let mut out = fs::File::create_new(folder.join(&name))?;
        std::io::Write::write_all(&mut out, &data)?;
    }
    let info = fs::read(folder.join("Info.dat"))?;
    let info = info.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&info);
    check_names(&serde_json::from_slice(info)?)?;
    ensure!(
        song_hash(&folder).is_ok_and(|h| h == hash),
        "Map hash mismatch"
    );
    let keep = |c: &char| c.is_alphanumeric() || "_ .()-".contains(*c);
    let title: String = title.chars().filter(keep).take(65).collect();
    let title = title.trim_matches([' ', '.']);
    let title = if title.is_empty() { "Map" } else { title };
    let dest = root.join(format!("PC {} {title}", &hash[..10]));
    fs::rename(&folder, &dest)?;
    Ok(dest.to_string_lossy().into_owned())
}

fn amount(n: usize, noun: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{} {noun}{s}", grouped(n as f64, 0))
}
fn plus(v: &Value) -> String {
    text(v).replace("Plus", "+")
}
/// A row for a map from BeatSaver, or None when it is not published.
fn song(m: &Value, owned: &Owned) -> Option<Value> {
    let v = m["versions"].as_array()?.iter();
    let v = v.clone().find(|v| v["state"] == "Published")?;
    let hash = digest(&v["hash"]).ok()?;
    let a = &m["metadata"];
    let stats = &m["stats"];
    let seconds = number(&a["duration"]) as u64;
    let length = format!("{}:{:02}", seconds / 60, seconds % 60);
    let liked = if number(&stats["upvotes"]) + number(&stats["downvotes"]) > 0. {
        format!("{:.0}%", number(&stats["score"]) * 100.)
    } else {
        "–".into()
    };
    let all: Vec<_> = v["diffs"].as_array()?.iter().collect();
    let mut diffs = all.clone();
    diffs.retain(|d| d["characteristic"] == "Standard");
    if diffs.is_empty() {
        diffs = all;
    }
    let labels = diffs
        .iter()
        .map(|d| format!("{} {}", text(&d["characteristic"]), plus(&d["difficulty"])));
    let labels: Vec<_> = labels.collect();
    let lines = diffs.iter().map(|d| {
        let (nps, njs) = (number(&d["nps"]), short(number(&d["njs"]), 6));
        format!("{}    {nps:.1} NPS    {njs} NJS", plus(&d["difficulty"]))
    });
    let bpm = number(&a["bpm"]).round_ties_even();
    Some(json!({
        "name": a["songName"],
        "sub": a["songAuthorName"],
        "mapper": a["levelAuthorName"],
        "path": owned.get(&hash),
        "h": hash,
        "note": format!("{bpm} BPM    {length}    {liked}    #{}", text(&m["id"])),
        "cells": [length, liked],
        "lines": lines.collect::<Vec<_>>(),
        "label": labels.last()?,
        "labels": labels,
    }))
}

/// How well a chart suits the chosen style, from its BeatLeader ratings.
fn suitability(d: &Value, style: u64, proximity: f64) -> f64 {
    let (tech, pass) = (number(&d["techRating"]), number(&d["passRating"]));
    if tech == 0. || pass == 0. {
        return 0.;
    }
    let balance = (tech - pass) / (tech + pass);
    let weight = if style == 0 {
        (1. - balance.abs() / 0.15).max(0.)
    } else {
        let s = if style == 1 { balance } else { -balance };
        if s >= 0. {
            (0.5 + s / 0.6).min(1.)
        } else {
            (0.5 + 5. * s).max(0.)
        }
    };
    if weight == 0. {
        return 0.;
    }
    0.6 * weight + 0.4 * proximity
}

struct Choice {
    hash: String,
    stars: f64,
    level: String,
    weight: f64,
}
/// Take up to twelve charts at random. Heavier ones are more likely.
fn draw(mut pool: Vec<Choice>) -> Vec<Choice> {
    let mut batch = Vec::new();
    while !pool.is_empty() && batch.len() < 12 {
        let total: f64 = pool.iter().map(|c| c.weight).sum();
        let random = RandomState::new().build_hasher().finish();
        let mut left = random as f64 / u64::MAX as f64 * total;
        let i = pool.iter().position(|c| {
            left -= c.weight;
            left <= 0.
        });
        batch.push(pool.swap_remove(i.unwrap_or(pool.len() - 1)));
    }
    batch
}
fn pick(r: &Value, owned: &Owned) -> Result<Vec<Value>> {
    let bl = r["provider"] == 0;
    let target = [2., 4., 6., 8., 10.][(r["level"].as_u64().unwrap_or(0) as usize).min(4)];
    let mut skip: HashSet<_> = r["seen"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
        .collect();
    if r["fresh"] == true {
        skip.extend(owned.keys().cloned());
    }
    let mut pool: Vec<Choice> = Vec::new();
    for width in [0.45, 1., 2.] {
        let (low, high) = (f64::max(0., target - width), target + width);
        let url = if bl {
            format!("{BL}leaderboards?type=ranked&count=100&stars_from={low}&stars_to={high}&sortBy=plays")
        } else {
            format!("{SS}leaderboards?ranked=true&minStar={low}&maxStar={high}&limit=100")
        };
        let data = get(&url, 120)?;
        for l in list(&data[if bl { "data" } else { "leaderboards" }])? {
            let d = &l["difficulty"];
            let hash = if bl {
                &l["song"]["hash"]
            } else {
                &l["songHash"]
            };
            let hash = text(hash).to_lowercase();
            let stars = number(if bl { &d["stars"] } else { &l["stars"] });
            let standard = if bl {
                d["modeName"] == "Standard"
            } else {
                d["gameMode"] == "SoloStandard"
            };
            if stars == 0. || !(low..=high).contains(&stars) || !standard || skip.contains(&hash) {
                continue;
            }
            let level = if bl {
                text(&d["difficultyName"])
            } else {
                level_name(d["difficulty"].as_u64().unwrap_or(0)).into()
            };
            let mut weight = 1. - (stars - target).abs() / (stars + target) / 1.5;
            if bl {
                weight = suitability(d, r["style"].as_u64().unwrap_or(0), weight);
            }
            if weight > 0. {
                // Only the first chart of a song can be chosen.
                skip.insert(hash.clone());
                pool.push(Choice {
                    hash,
                    stars,
                    level,
                    weight,
                });
            }
        }
        if pool.len() >= 12 {
            break;
        }
    }
    let rows = parallel(&draw(pool), 4, |c| {
        let hash = digest(&json!(c.hash)).ok()?;
        let map = get(&format!("{BS}maps/hash/{hash}"), 3600).ok()?;
        let mut row = song(&map, owned)?;
        let level = c.level.replace("Plus", "+");
        let chart = format!("Standard {level}");
        let stars = format!("{:.2}★", c.stars);
        let names = row["labels"].as_array().cloned().unwrap_or_default();
        for (name, line) in names.iter().zip(row["lines"].as_array_mut()?) {
            if *name == chart {
                *line = json!(format!("{}    {stars}", text(line)));
            }
        }
        row["h"] = json!(hash);
        row["path"] = json!(owned.get(&hash));
        row["label"] = json!(chart);
        row["target"] = json!(format!("{target:.2}★"));
        row["cells"] = json!([level, stars]);
        Some(row)
    });
    let rows: Vec<_> = rows.into_iter().flatten().collect();
    ensure!(
        !rows.is_empty(),
        "No matches. Try another challenge or set history to All maps."
    );
    Ok(rows)
}

/// Save missing cover and playlist images.
fn covers(r: &Value) -> Result<Value> {
    let hashes: HashSet<_> = list(&r["hashes"])?.iter().map(text).collect();
    let hashes: Vec<_> = hashes.into_iter().collect();
    parallel(&hashes, 5, |name| -> Result<()> {
        let icon = r["icons"][name.as_str()].as_str();
        let url = match icon {
            Some(url) => {
                let known = ["https://hitbloq.com/", "https://i.imgur.com/"];
                ensure!(known.iter().any(|k| url.starts_with(k)), "blocked URL");
                valid(name)?;
                url.to_owned()
            }
            None => format!("{CDN}{}.jpg", digest(&json!(name))?),
        };
        let file = cache().join(format!("{name}.jpg"));
        if !file.exists() {
            store(&file, &read(&url, 4_000_000)?)?;
        }
        Ok(())
    });
    Ok(json!({}))
}
fn pools(q: &str) -> Result<Value> {
    let data = get(&format!("{HB}api/map_pools_detailed"), 900)?;
    let mut pools: Vec<_> = list(&data)?.iter().collect();
    pools.sort_by(|a, b| number(&b["player_count"]).total_cmp(&number(&a["player_count"])));
    let q = q.to_lowercase();
    pools.retain(|x| {
        let words = [&x["title"], &x["id"], &x["author"]].map(text);
        words.join(" ").to_lowercase().contains(&q)
    });
    let rows = pools.iter().map(|x| {
        json!({
            "name": x["title"],
            "sub": amount(number(&x["player_count"]) as usize, "player"),
            "mapper": text(&x["author"]),
            "pool": x["id"],
            "art": format!("pool-{:x}", Sha1::digest(text(&x["image"]))),
            "icon": x["image"],
            "note": text(&x["short_description"]),
        })
    });
    Ok(json!({"rows": rows.collect::<Vec<_>>()}))
}
fn ladder(r: &Value) -> Result<Value> {
    let pool = text(&r["pool"]);
    let url = format!("{HB}api/ladder/{}/players/{}", valid(&pool)?, page(r));
    let data = get(&url, 0)?;
    let rows = list(&data["ladder"])?.iter().map(|x| {
        let sub = format!("{} CR", grouped(number(&x["cr"]), 2));
        json!({"name": x["username"], "sub": sub, "rank": x["rank"]})
    });
    let rows: Vec<_> = rows.collect();
    Ok(json!({"more": !rows.is_empty(), "rows": rows}))
}
fn scores(r: &Value) -> Result<Value> {
    let item = &r["item"];
    let label = text(&item["label"]);
    let (mode, level) = label.rsplit_once(' ').context("Invalid identifier")?;
    let level = level.replace('+', "Plus");
    let hash = digest(&item["h"])?;
    let spec = format!("{}|_{level}_Solo{mode}", hash.to_uppercase());
    let url = format!(
        "{HB}api/leaderboard/{}/scores_extended/{}",
        http::quote(&spec),
        page(r)
    );
    let data = get(&url, 0)?;
    let data = list(&data)?;
    let mut most = None;
    let mut names = HashMap::new();
    if !data.is_empty() {
        most = hitbloq::maximum(&hash, mode, &level);
        names = hitbloq::names();
    }
    Ok(json!({"rows": players(data, most, &names), "more": !data.is_empty()}))
}
fn players(data: &[Value], most: Option<f64>, names: &HashMap<String, String>) -> Vec<Value> {
    let rows = data.iter().map(|x| {
        let user = if x["username"].is_null() {
            &x["user"]
        } else {
            &x["username"]
        };
        let accuracy = finite(&hitbloq::accuracy(x, most));
        let accuracy = accuracy.map_or("–".into(), |a| format!("{a:.2}%"));
        let ratings = x["cr"].as_object().into_iter().flatten().map(|(pool, v)| {
            let name = names.get(pool).unwrap_or(pool);
            format!("{name}    {} CR", grouped(number(v), 2))
        });
        json!({
            "name": text(user),
            "sub": x["date_set"],
            "rank": x["rank"],
            "cells": [grouped(number(&x["score"]), 0), accuracy],
            "lines": ratings.collect::<Vec<_>>(),
        })
    });
    rows.collect()
}
fn page(r: &Value) -> u64 {
    r["page"].as_u64().unwrap_or(0)
}

fn search(r: &Value, q: &str, root: &Path) -> Result<Value> {
    let owned = inventory(root)?;
    let error = match catalog::search(r, root, &owned) {
        Ok(found) => return Ok(found),
        Err(e) => e,
    };
    // BeatSaver answers a search without filters when there is no catalog.
    let filters = r["advanced"].as_array().into_iter().flatten();
    if filters.into_iter().any(truthy) || truthy(&r["genres"]) || truthy(&r["uploader"]) {
        return Err(error);
    }
    let id = q.strip_prefix('#').unwrap_or("");
    let maps = if !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        vec![get(&format!("{BS}maps/id/{id}"), 0)?]
    } else {
        let order = if q.is_empty() { "Latest" } else { "Relevance" };
        let args = http::query(&[("q", Some(q.into())), ("sortOrder", Some(order.into()))]);
        let args = args.trim_start_matches('?');
        let data = get(&format!("{BS}search/text/{}?{args}", page(r)), 90)?;
        list(&data["docs"])?.clone()
    };
    let rows: Vec<_> = maps.iter().filter_map(|m| song(m, &owned)).collect();
    Ok(json!({"rows": rows, "more": maps.len() >= 20}))
}

/// The ranked charts of a Hitbloq playlist.
fn maps(r: &Value, root: &Path, owned: &Owned) -> Result<Value> {
    let pool = text(&r["pool"]);
    let url = format!("{HB}api/ranked_list_detailed/{}/{}", valid(&pool)?, page(r));
    let rows = ranked(&get(&url, 300)?, root, owned)?;
    Ok(json!({"more": !rows.is_empty(), "rows": rows}))
}
fn ranked(data: &Value, root: &Path, owned: &Owned) -> Result<Vec<Value>> {
    let data = list(data)?;
    let mut charts = Vec::new();
    for x in data {
        let id = text(&x["song_id"]);
        let mut parts = id.splitn(3, '_');
        let hash = digest(&json!(parts.next()))?;
        // The ending of the ID tells the mode.
        let mode = match parts.nth(1) {
            Some("sll") => "Lawless",
            Some("sna") => "NoArrows",
            _ => "Standard",
        };
        let label = format!("{mode} {}", plus(&x["song_difficulty"]));
        charts.push((hash, label, number(&x["song_stars"])));
    }
    let songs = catalog::known(root, &charts, owned);
    let rows = data.iter().zip(&charts).zip(songs);
    let rows = rows.map(|((x, (hash, label, stars)), found)| {
        let stars = format!("{stars:.2}★");
        let mut row = found.unwrap_or_else(|| {
            json!({
                "name": x["song_name"],
                "sub": "",
                "h": hash,
                "path": owned.get(hash),
                "note": format!("{label}    {stars}"),
            })
        });
        row["label"] = json!(label);
        row["cells"] = json!([label.strip_prefix("Standard ").unwrap_or(label), stars]);
        row
    });
    Ok(rows.collect())
}

/// Save a Hitbloq playlist, and with "pack" also download its missing songs.
fn playlist(r: &Value, root: &Path, owned: &Owned) -> Result<Value> {
    let pool = text(&r["pool"]);
    let url = format!("{HB}static/hashlists/{}.bplist", valid(&pool)?);
    let data = get(&url, 600)?;
    let missing = missing(&data, &pool, owned)?;
    let folder = base().join("Playlists");
    fs::create_dir_all(&folder)?;
    let file = folder.join(format!("Pulsecut-Hitbloq-{pool}.bplist"));
    store(&file, data.to_string().as_bytes())?;
    let added = (r["op"] == "pack").then(|| {
        let done = parallel(&missing, 3, |(hash, title)| {
            install(root, hash, title).is_ok()
        });
        done.into_iter().filter(|ok| *ok).count()
    });
    Ok(json!({"message": outcome(missing.len(), added), "changed": true}))
}
fn missing(data: &Value, pool: &str, owned: &Owned) -> Result<Vec<(String, String)>> {
    let mut missing: Vec<(String, String)> = Vec::new();
    for x in list(&data["songs"])?.iter().filter(|x| truthy(&x["hash"])) {
        let hash = digest(&x["hash"])?;
        if !owned.contains_key(&hash) && missing.iter().all(|m| m.0 != hash) {
            missing.push((hash, text(or(&x["songName"], &json!(pool)))));
        }
    }
    Ok(missing)
}
/// What happened to a playlist. Nothing was added when only saving it.
fn outcome(missing: usize, added: Option<usize>) -> String {
    match added {
        None if missing == 0 => "Playlist saved".into(),
        None => format!(
            "Playlist saved. {} not downloaded yet",
            amount(missing, "song")
        ),
        Some(_) if missing == 0 => "You already have every song".into(),
        Some(added) => {
            let mut message = format!("Added {}", amount(added, "song"));
            if added < missing {
                let left = grouped((missing - added) as f64, 0);
                message += &format!(". {left} could not be downloaded");
            }
            message
        }
    }
}

/// Installed maps with a newer version on BeatSaver.
fn updates(owned: &Owned) -> Result<Value> {
    let hashes: Vec<_> = owned.keys().map(String::as_str).collect();
    let mut rows: Vec<Value> = Vec::new();
    for batch in hashes.chunks(50) {
        let data = get(&format!("{BS}maps/hash/{}", batch.join(",")), 1800)?;
        let maps: Vec<_> = if data["versions"].is_array() {
            vec![&data]
        } else {
            data.as_object()
                .into_iter()
                .flatten()
                .map(|m| m.1)
                .collect()
        };
        for row in maps.iter().filter_map(|m| song(m, owned)) {
            if row["path"].is_null() && rows.iter().all(|x| x["h"] != row["h"]) {
                rows.push(row);
            }
        }
    }
    let mut message = format!("Checked {}", amount(hashes.len(), "song"));
    if rows.is_empty() {
        message += ". Everything is up to date";
    }
    Ok(json!({"rows": rows, "message": message}))
}

fn answer(r: &Value) -> Result<Value> {
    let q = text(&r["q"]);
    let q = q.trim();
    let root = PathBuf::from(text(&r["root"]));
    let op = r["op"].as_str().unwrap_or("");
    match op {
        "covers" => return covers(r),
        "pools" => return pools(q),
        "ladder" => return ladder(r),
        "scores" => return scores(r),
        "search" => return search(r, q, &root),
        _ => {}
    }
    let owned = inventory(&root)?;
    match op {
        "pick" => Ok(json!({"rows": pick(r, &owned)?})),
        "maps" => maps(r, &root, &owned),
        "download" => {
            let hash = digest(&r["item"]["h"])?;
            let path = match owned.get(&hash) {
                Some(path) => path.clone(),
                None => install(&root, &hash, &text(&r["item"]["name"]))?,
            };
            Ok(json!({"path": path, "message": "In library"}))
        }
        "playlist" | "pack" => playlist(r, &root, &owned),
        "updates" => updates(&owned),
        _ => bail!(WRONG),
    }
}
/// The answer to one request, or an "error" to show to the player.
pub fn run(r: &Value) -> Value {
    let error = match answer(r) {
        Ok(answer) => return answer,
        Err(e) => e,
    };
    let message = match error.downcast_ref::<http::Status>() {
        Some(http::Status(404)) if r["op"] == "scores" => "No Hitbloq scores for this chart".into(),
        Some(http::Status(404)) => "Nothing found".into(),
        Some(http::Status(429)) => "Too many requests. Try again shortly.".into(),
        Some(http::Status(code)) => format!("The service had a problem ({code}). Try again later."),
        // These texts are written for developers.
        None if error.is::<serde_json::Error>() || error.is::<std::io::Error>() => WRONG.into(),
        None => error.to_string().chars().take(85).collect(),
    };
    json!({"error": message})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_safe_and_matching_maps_are_installed() {
        let temp = Temporary(std::env::temp_dir().join(format!("pulsecut-{}", unique())));
        let root = temp.0.join("levels");
        fs::create_dir_all(&root).unwrap();
        let info = br#"{"_difficultyBeatmapSets":[]}"#;
        let pack = |name: &str| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("Info.dat", options).unwrap();
            zip.write_all(info).unwrap();
            zip.start_file(name, options).unwrap();
            zip.write_all(b"data").unwrap();
            zip.finish().unwrap().into_inner()
        };
        let hash = format!("{:x}", Sha1::digest(info));
        for name in [
            "../escape.dat",
            "D:music.dat",
            "a\\b.dat",
            "NUL.dat",
            "com1.ogg",
            "a.dat.",
        ] {
            let error = unpack(&root, &hash, "song", &pack(name)).unwrap_err();
            assert_eq!(error.to_string(), "Unsafe map path", "{name}");
        }
        let error = unpack(&root, &"b".repeat(40), "song", &pack("a.dat")).unwrap_err();
        assert_eq!(error.to_string(), "Map hash mismatch");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        let path = unpack(&root, &hash, " A/B: song. ", &pack("a.dat")).unwrap();
        assert!(path.ends_with(&format!("PC {} AB song", &hash[..10])));
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
        let bad = json!({"_difficultyBeatmaps": [{"_beatmapFilename": "..\\x.dat"}]});
        assert!(check_names(&bad).is_err());
    }
    #[test]
    fn hitbloq_playlists_open_the_ranked_chart() {
        let chart = |song: &str, mode: &str, level: &str| {
            json!({
                "song_id": format!("{}_ep_{mode}", song.repeat(20)),
                "song_difficulty": level,
                "song_stars": 5.5,
                "song_name": "Named by Hitbloq",
            })
        };
        let data = json!([
            chart("AB", "s", "Hard"),
            chart("AB", "sll", "Hard"),
            chart("CD", "sna", "ExpertPlus")
        ]);
        let temp = Temporary(std::env::temp_dir().join(format!("pulsecut-{}", unique())));
        let user = temp.0.join("UserData");
        fs::create_dir_all(&user).unwrap();
        let root = temp.0.join("Beat Saber_Data/CustomLevels");
        store(
            &user.join("SongDetailsCache.proto"),
            &catalog::tests::blob(),
        )
        .unwrap();
        // The game's own copy is used when it is newer than the download.
        let rows = ranked(&data, &root, &Owned::new()).unwrap();
        let all = |key: &str| rows.iter().map(|x| x[key].clone()).collect::<Vec<_>>();
        assert_eq!(
            all("label"),
            ["Standard Hard", "Lawless Hard", "NoArrows Expert+"]
        );
        assert_eq!(rows[0]["cells"], json!(["Hard", "5.50★"]));
        assert_eq!(rows[2]["cells"], json!(["NoArrows Expert+", "5.50★"]));
        // Only the chart that the catalog knows gets its details.
        assert_eq!(all("name"), ["A", "Named by Hitbloq", "Named by Hitbloq"]);
        assert_eq!(
            rows[0]["lines"],
            json!([
                "Standard Hard   0.0 NPS   10 NJS   5.50★",
                "Standard Expert+   6.5 NPS   20 NJS",
            ])
        );
    }
    #[test]
    fn players_keep_their_rank_apart_from_their_name() {
        let score = json!({
            "username": "#1 fan", "user": 7, "score": 441511, "accuracy": 4.42,
            "rank": 3, "date_set": "2 days ago", "cr": {"ace": 1100.25},
        });
        let names = HashMap::from([("ace".into(), "Ace".into())]);
        assert_eq!(
            players(&[score], Some(443555.), &names),
            [json!({
                "name": "#1 fan", "sub": "2 days ago", "rank": 3,
                "cells": ["441,511", "99.54%"], "lines": ["Ace    1,100.25 CR"],
            })]
        );
    }
    #[test]
    fn recommendations_follow_the_style() {
        let chart = json!({"techRating": 6, "passRating": 3});
        assert!(suitability(&chart, 1, 0.9) > suitability(&chart, 2, 0.9));
        assert_eq!(suitability(&json!({}), 0, 0.9), 0.);
        let choice = |i: usize| Choice {
            hash: i.to_string(),
            stars: 1.,
            level: String::new(),
            weight: 0.5,
        };
        let batch = draw((0..30).map(choice).collect());
        let hashes: HashSet<_> = batch.iter().map(|c| &c.hash).collect();
        assert_eq!((batch.len(), hashes.len()), (12, 12));
    }
    #[test]
    fn playlists_count_songs_once() {
        let songs = ["a", "b", "b"].map(|v| json!({"hash": v.repeat(40)}));
        let owned = Owned::from([("a".repeat(40), "existing".into())]);
        let left = missing(&json!({"songs": songs}), "test", &owned).unwrap();
        assert_eq!(left, [("b".repeat(40), "test".into())]);
        for (missing, added, message) in [
            (1, None, "Playlist saved. 1 song not downloaded yet"),
            (0, None, "Playlist saved"),
            (2, Some(2), "Added 2 songs"),
            (2, Some(0), "Added 0 songs. 2 could not be downloaded"),
            (0, Some(0), "You already have every song"),
        ] {
            assert_eq!(outcome(missing, added), message);
        }
    }
}
