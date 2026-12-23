//! Public leaderboards and replay requests.
use crate::{
    library::install,
    online,
    replay::{self, Movie},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver},
    thread,
};
pub const ACC: usize = 3;
pub const HB: usize = 4;
pub const REPLAYS: usize = 5;
pub const BOARD_ORDER: [usize; 5] = [1, 2, ACC, HB, 0];
pub const BOARD_NAMES: [&str; 5] = ["Local", "BeatLeader", "ScoreSaber", "AccSaber", "Hitbloq"];

const SS: &str = include_str!("../python/scoresaber.py");
pub(crate) fn script(source: &str) -> Command {
    let mut c = crate::process::python();
    c.args(["-I", "-X", "utf8", "-c", source]);
    c
}
pub fn ss(action: &str, path: &Path) -> Result<Vec<u8>> {
    crate::process::binary(script(SS).arg(action).arg(path))
}
pub fn chart_hash(folder: &Path) -> Result<String> {
    Ok(online::song_hash(folder)?.to_ascii_uppercase())
}
pub fn avatars(urls: Vec<String>) -> Vec<u8> {
    const HOSTS: &[&str] = &[
        "cdn.scoresaber.com",
        "cdn.assets.beatleader.com",
        "cdn.beatleader.com",
        "cdn.beatleader.xyz",
        "assets.beatleader.com",
        "avatars.steamstatic.com",
        "avatars.akamai.steamstatic.com",
    ];
    let mut images = vec![None; urls.len()];
    let share = urls.len().div_ceil(6).max(1);
    thread::scope(|s| {
        for (urls, images) in urls.chunks(share).zip(images.chunks_mut(share)) {
            s.spawn(move || {
                for (url, image) in urls.iter().zip(images) {
                    *image = crate::http::fetch(url, HOSTS, "", 3 * 1024 * 1024).ok();
                }
            });
        }
    });
    crate::covers::squares(&images, 64)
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
        provider == "ss"
            && (data.starts_with(b"ScoreSaber Replay") || data.starts_with(&[0x5d, 0, 0, 0x80])),
        "Unexpected replay format"
    );
    let tmp = std::env::temp_dir().join(format!(
        "pulsecut-ss-{}-{}.dat",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| {
        std::io::Write::write_all(&mut f, &data)?;
        drop(f);
        Movie::load(&tmp)
    })();
    let _ = fs::remove_file(&tmp);
    result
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
#[derive(Default)]
pub struct Hub {
    pub board: Value,
    pub tab: usize,
    pub page: usize,
    pub rows: Vec<Value>,
    pub files: Option<Vec<Value>>,
    pub more: bool,
    pub status: String,
    pending: Option<Receiver<Result<Output>>>,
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
    pub fn poll(&mut self) -> Option<Movie> {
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
                    .trim_start_matches("\"python\": ")
                    .trim_start_matches("scoresaber: ")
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
        self.tab = tab;
        self.page = page;
        self.rows.clear();
        self.board = Value::Null;
        self.more = false;
        self.status.clear();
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
