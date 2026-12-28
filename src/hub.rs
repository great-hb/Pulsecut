//! Public leaderboards and replay requests.
use crate::{
    library::install,
    online,
    replay::{self, Movie},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};
pub const ACC: usize = 3;
pub const HB: usize = 4;
pub const REPLAYS: usize = 5;
pub const BOARD_ORDER: [usize; 5] = [1, 2, ACC, HB, 0];
pub const BOARD_NAMES: [&str; 5] = ["Local", "BeatLeader", "ScoreSaber", "AccSaber", "Hitbloq"];

pub fn chart_hash(folder: &Path) -> Result<String> {
    Ok(online::song_hash(folder)?.to_ascii_uppercase())
}
/// Download profile pictures. Each one is sent as soon as it is ready, without
/// pixels when it can't be shown.
pub fn avatars(urls: Vec<String>, done: &mpsc::Sender<(String, Vec<u8>)>) {
    const HOSTS: &[&str] = &[
        "cdn.scoresaber.com",
        "cdn.assets.beatleader.com",
        "cdn.beatleader.com",
        "cdn.beatleader.xyz",
        "assets.beatleader.com",
        "avatars.steamstatic.com",
        "avatars.akamai.steamstatic.com",
    ];
    let next = AtomicUsize::new(0);
    thread::scope(|s| {
        for _ in 0..urls.len().min(6) {
            s.spawn(|| {
                while let Some(url) = urls.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let image = crate::http::fetch(url, HOSTS, "", 3 * 1024 * 1024).ok();
                    let mut pixels = crate::covers::squares(&[image], 64);
                    if pixels.iter().all(|&p| p == 0) {
                        pixels.clear();
                    }
                    let _ = done.send((url.clone(), pixels));
                }
            });
        }
    });
}
pub fn board(
    provider: &str,
    dir: &Path,
    label: &str,
    page: usize,
    mut options: Value,
) -> Result<Value> {
    ensure!(
        matches!(provider, "ss" | "bl" | "acc" | "hb"),
        "Unknown provider"
    );
    if provider == "ss" && dir.join("song.ost").is_file() {
        // ScoreSaber has no maximum score for built-in songs.
        options["maxScore"] = built_in_maximum(dir, label)?.into();
    }
    let v = online::board(provider, dir, label, page, &options)?;
    ensure!(
        v["rows"].as_array().is_some_and(|rows| rows.len() <= 20),
        "Unexpected leaderboard response"
    );
    Ok(v)
}
fn built_in_maximum(dir: &Path, label: &str) -> Result<u64> {
    let song = crate::map::song(dir)?;
    let index = song.diffs.iter().position(|d| d.label == label);
    let chart = crate::map::load(&song, index.context("Difficulty not found")?)?;
    Ok(chart.max_score)
}
fn remote(provider: &str, key: &str) -> Result<Movie> {
    ensure!(!key.is_empty(), "No downloadable replay available");
    let data = online::replay(key)?;
    if data.starts_with(&0x442d3d69i32.to_le_bytes()) {
        return Movie::bl(&data);
    }
    ensure!(
        provider == "ss" && replay::scoresaber::recognized(&data),
        "Unexpected replay format"
    );
    let file = replay::scoresaber::File::read(&data)?;
    let meta = file.details();
    Movie::ss(file, meta)
}
pub enum Output {
    Rows(Value),
    Files(Vec<Value>, String),
    Watch(Movie),
}

// A slow service must not delay the other board or create a growing fleet
// of helper processes while the player is skipping through songs.
type BoardJob = Box<dyn FnOnce() + Send>;
#[derive(Default)]
pub struct BoardWorkers([Option<mpsc::Sender<BoardJob>>; HB]);
impl BoardWorkers {
    pub fn request(
        &mut self,
        hub: &mut Hub,
        tab: usize,
        dir: PathBuf,
        label: String,
        options: Value,
    ) {
        let worker = self.0[tab - 1].get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<BoardJob>();
            thread::spawn(move || {
                while let Ok(job) = rx.recv() {
                    rx.try_iter().last().unwrap_or(job)();
                }
            });
            tx
        });
        hub.reset();
        hub.tab = tab;
        hub.status = "Requesting public scores…".into();
        let key = hub.provider();
        let (tx, rx) = mpsc::channel();
        hub.pending = Some(rx);
        let _ = worker.send(Box::new(move || {
            let _ = tx.send(board(key, &dir, &label, 1, options).map(Output::Rows));
        }));
    }
}
pub fn has_replay(row: &Value) -> bool {
    ["localReplay", "replay"]
        .iter()
        .any(|key| row[*key].as_str().is_some_and(|s| !s.is_empty()))
}

/// Which optional columns are used anywhere on the loaded leaderboard.
/// Keep them aligned as more scores arrive, even when the first player
/// has no country, no points, or no replay.
#[derive(Default)]
pub struct ScoreColumns {
    pub country: bool,
    pub points: bool,
    pub replay: bool,
}
impl ScoreColumns {
    fn include(&mut self, row: &Value) {
        self.country |= row["country"].as_str().is_some_and(|s| !s.is_empty());
        self.points |= row.get("ap").is_some()
            || row["pp"].as_f64().is_some_and(|points| points > 0.)
            || (row["combo"].is_number() && row.get("pp").is_none());
        self.replay |= has_replay(row);
    }
}
#[derive(Default)]
pub struct Hub {
    pub board: Value,
    pub tab: usize,
    pub page: usize,
    pub rows: Vec<Value>,
    pub columns: ScoreColumns,
    pub files: Option<Vec<Value>>,
    pub more: bool,
    pub status: String,
    pending: Option<Receiver<Result<Output>>>,
    further: Option<Receiver<Result<Value>>>,
    failed: Option<Instant>,
}
/// What tells two rows apart. Not every service numbers its scores.
fn identity(row: &Value) -> Option<&Value> {
    ["id", "playerId", "clan"]
        .iter()
        .map(|key| &row[*key])
        .find(|v| !v.is_null())
        // Plays without a score ID may all have the same player.
        .filter(|v| *v != "")
}
impl Hub {
    // Retain the replay directory index when leaving a board. Refresh or a
    // new recording invalidates it. No board request can outlive its view.
    pub fn reset(&mut self) {
        *self = Self {
            files: self.files.take(),
            ..Self::default()
        };
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn task(&mut self, caption: &str, job: impl FnOnce() -> Result<Output> + Send + 'static) {
        if self.busy() {
            return;
        }
        self.status = caption.into();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(job());
        });
    }
    /// The scores after the last loaded ones can be requested.
    pub fn wants_more(&self) -> bool {
        let rested = self
            .failed
            .is_none_or(|at| at.elapsed() > Duration::from_secs(5));
        self.more && !self.busy() && self.further.is_none() && rested
    }
    /// The last request for more scores failed and the next one is still to come.
    pub fn stalled(&self) -> bool {
        self.failed.is_some() && self.further.is_none()
    }
    pub fn extend(&mut self, dir: PathBuf, label: String, options: Value) {
        // Pages count from zero here and from one at every service.
        let (key, page) = (self.provider(), self.page + 2);
        let (tx, rx) = mpsc::channel();
        self.further = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(board(key, &dir, &label, page, options));
        });
    }
    fn append(&mut self) {
        let answer = match self.further.as_ref().map(Receiver::try_recv) {
            None | Some(Err(mpsc::TryRecvError::Empty)) => return,
            Some(answer) => answer,
        };
        self.further = None;
        let Ok(Ok(mut data)) = answer else {
            self.failed = Some(Instant::now());
            return;
        };
        self.failed = None;
        let rows: Vec<Value> = serde_json::from_value(data["rows"].take()).unwrap_or_default();
        self.page += 1;
        let before = self.rows.len();
        for row in rows {
            // A new score can push a known one onto the next page.
            let id = identity(&row);
            if id.is_none() || self.rows.iter().all(|known| identity(known) != id) {
                self.columns.include(&row);
                self.rows.push(row);
            }
        }
        self.more = data["more"] == true && self.rows.len() > before;
    }
    pub fn poll(&mut self) -> Option<Movie> {
        self.append();
        let answer = match self.pending.as_ref()?.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err(anyhow::anyhow!("Background job ended")),
            Ok(v) => v,
        };
        self.pending = None;
        self.status.clear();
        match answer {
            Ok(Output::Watch(m)) => return Some(m),
            Ok(Output::Rows(mut data)) => {
                if let Some(page) = data["page"]
                    .as_u64()
                    .filter(|n| (1..=1_000_000).contains(n))
                {
                    self.page = page as usize - 1;
                }
                self.more = data["more"].as_bool().unwrap_or(false);
                self.rows = serde_json::from_value(data["rows"].take()).unwrap_or_default();
                self.columns = ScoreColumns::default();
                for row in &self.rows {
                    self.columns.include(row);
                }
                self.board = data;
                if self.rows.is_empty() {
                    self.status = self.board["message"]
                        .as_str()
                        .unwrap_or("No scores returned for this difficulty.")
                        .into()
                }
            }
            Ok(Output::Files(items, msg)) => {
                self.files = Some(items);
                self.status = msg
            }
            Err(e) => {
                let message = e.to_string();
                self.status = message
                    .lines()
                    .last()
                    .unwrap_or("Request failed")
                    .chars()
                    .take(138)
                    .collect()
            }
        }
        None
    }
    pub fn provider(&self) -> &'static str {
        match self.tab {
            1 => "bl",
            2 => "ss",
            ACC => "acc",
            HB => "hb",
            _ => "local",
        }
    }
    pub fn load(&mut self, tab: usize, page: usize, dir: PathBuf, label: String, options: Value) {
        if self.busy() {
            return;
        }
        self.reset();
        self.tab = tab;
        self.page = page;
        if tab == REPLAYS {
            if self.files.is_none() {
                self.task("Reading local replay folders…", || {
                    let (a, b) = replay::list()?;
                    Ok(Output::Files(a, b))
                });
            }
        } else if (1..=HB).contains(&tab) {
            let key = self.provider();
            self.task("Requesting public scores…", move || {
                Ok(Output::Rows(board(key, &dir, &label, page + 1, options)?))
            });
        }
    }
    pub fn cancel_view(&mut self) {
        self.pending = None;
        self.status.clear();
    }
    pub fn view(&mut self, index: usize) -> Result<()> {
        let key = self.provider();
        if self.tab == REPLAYS {
            let p = self
                .files
                .as_ref()
                .and_then(|items| items.get(index))
                .and_then(|v| v["file"].as_str())
                .context("Choose a replay")?
                .to_owned();
            self.task("Opening replay…", move || {
                Ok(Output::Watch(Movie::load(Path::new(&p))?))
            });
        } else {
            let row = self.row(index)?;
            if let Some(file) = row["localReplay"]
                .as_str()
                .filter(|f| key == "ss" && !f.is_empty())
            {
                let path = Path::new(file).canonicalize()?;
                let root = install()
                    .join(r"UserData\ScoreSaber\Replays")
                    .canonicalize()?;
                ensure!(
                    path.starts_with(root)
                        && path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("dat")),
                    "Invalid local replay path"
                );
                self.task("Opening local replay…", move || {
                    Ok(Output::Watch(Movie::load(&path)?))
                });
                return Ok(());
            }
            let value = row["replay"].as_str().unwrap_or_default().to_string();
            if value.is_empty() {
                bail!("Replay unavailable");
            }
            // AccSaber indexes scores whose replays are hosted by BL or SS.
            let key = if key == "acc" {
                match value.split_once(':') {
                    Some(("bl", _)) => "bl",
                    Some(("ss", _)) => "ss",
                    _ => bail!("Invalid AccSaber replay reference"),
                }
            } else {
                key
            };
            self.task("Downloading replay…", move || {
                Ok(Output::Watch(remote(key, &value)?))
            });
        }
        Ok(())
    }
    pub fn row(&self, index: usize) -> Result<&Value> {
        self.rows.get(index).context("Choose a score")
    }
}

#[test]
fn anonymous_plays_do_not_share_a_score_id() {
    use serde_json::json;
    assert_eq!(identity(&json!({"id":"","playerId":"7"})), None);
    assert_eq!(identity(&json!({"playerId":"7"})), Some(&json!("7")));
    assert_eq!(identity(&json!({"clan":"A"})), Some(&json!("A")));
}

#[test]
fn further_scores_continue_the_list() {
    use serde_json::json;
    let mut hub = Hub {
        tab: 1,
        more: true,
        rows: vec![json!({"id": "1"}), json!({"id": "2"})],
        ..Default::default()
    };
    let answer = |hub: &mut Hub, value: Result<Value>| {
        let (tx, rx) = mpsc::channel();
        hub.further = Some(rx);
        hub.poll();
        assert!(!hub.wants_more());
        tx.send(value).unwrap();
        hub.poll();
    };
    assert!(hub.wants_more());
    assert!(!hub.columns.points && !hub.columns.country && !hub.columns.replay);
    let next = json!({"more": true, "rows": [{"id": "2"},
        {"id": "3", "country": "CA", "pp": 68.1, "replay": "bl:3"}]});
    answer(&mut hub, Ok(next));
    assert!(hub.columns.points && hub.columns.country && hub.columns.replay);
    let ids: Vec<_> = hub.rows.iter().map(|v| v["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["1", "2", "3"]);
    assert!(hub.page == 1 && hub.wants_more());
    // A failure keeps the list and rests before the next try.
    answer(&mut hub, Err(anyhow::anyhow!("offline")));
    assert!(hub.more && hub.stalled() && !hub.wants_more());
    assert_eq!(hub.rows.len(), 3);
    // Stop when an endpoint repeats the same page instead of advancing.
    answer(
        &mut hub,
        Ok(json!({"more": true, "rows": [{"id":"2"},{"id":"3"}]})),
    );
    assert!(!hub.more && !hub.stalled() && hub.page == 2);
    assert_eq!(hub.rows.len(), 3);
    hub.reset();
    assert!(!hub.columns.points && !hub.columns.country && !hub.columns.replay);
}
