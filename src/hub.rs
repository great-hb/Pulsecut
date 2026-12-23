//! Public leaderboards and replay requests.
use crate::{
    library::install,
    replay::{self, Movie},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};
pub const ACC: usize = 3;
pub const HB: usize = 4;
pub const REPLAYS: usize = 5;
pub const BOARD_ORDER: [usize; 5] = [1, 2, ACC, HB, 0];
pub const BOARD_NAMES: [&str; 5] = ["Local", "BeatLeader", "ScoreSaber", "AccSaber", "Hitbloq"];

const SS: &str = include_str!("../python/scoresaber.py");
const BOARDS: &str = concat!(
    include_str!("../python/online.py"),
    "\n",
    include_str!("../python/bl_board.py"),
    "\n",
    include_str!("../python/ss_board.py"),
    "\n",
    "import types\n",
    "def _install(name,source):\n    m=sys.modules[name]=types.ModuleType(name)\n    exec(source, vars(m))\n",
    "_install('accsaber',r'''",
    include_str!("../python/accsaber.py"),
    "\n''')\nraise SystemExit(main())\n"
);
pub(crate) fn script(source: &str) -> Command {
    let mut c = Command::new("python");
    c.creation_flags(0x08000000)
        .args(["-I", "-X", "utf8", "-c", source]);
    c
}
pub fn ss(action: &str, path: &Path) -> Result<Vec<u8>> {
    crate::process::binary(script(SS).arg(action).arg(path))
}
pub fn chart_hash(folder: &Path) -> Result<String> {
    let raw = request(&["hash".as_ref(), folder.as_os_str()])?;
    let hash = std::str::from_utf8(&raw)?.trim();
    ensure!(
        hash.len() == 40 && hash.bytes().all(|v| v.is_ascii_hexdigit()),
        "Invalid level identifier"
    );
    Ok(hash.to_ascii_uppercase())
}
// A standalone levels folder may have no SongCore cache. Reuse the same
// level ID calculation for every uncached map in one offline helper.
pub fn playlist_hashes(folders: &[&Path]) -> Result<Vec<Option<String>>> {
    let input = serde_json::to_vec(&(include_str!("../python/online.py"), folders))?;
    let mut child = script(
        r#"
import json, sys
source, folders = json.load(sys.stdin)
module = {"__name__": "online"}
exec(source, module)
def level_id(folder):
    try:
        return module["compute_song_hash"](folder).lower()
    except (module["OnlineError"], OSError, ValueError, TypeError, OverflowError):
        return None
json.dump([level_id(folder) for folder in folders], sys.stdout)
"#,
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .spawn()?;
    let sent = child.stdin.take().unwrap().write_all(&input);
    let output = child.wait_with_output()?;
    sent?;
    ensure!(output.status.success(), "Could not identify playlist songs");
    Ok(serde_json::from_slice(&output.stdout)?)
}
// Pipe source to the isolated interpreter so it fits beyond Windows' argv limit.
fn request(args: &[&std::ffi::OsStr]) -> Result<Vec<u8>> {
    let mut cmd = Command::new("python");
    if let Some(dir) = std::env::current_exe()?.parent() {
        cmd.env("PULSECUT_WORKER_ROOT", dir);
    }
    let mut child = cmd
        .creation_flags(0x08000000)
        .args(["-I", "-X", "utf8", "-"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = child.stdin.take().unwrap().write_all(BOARDS.as_bytes());
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    sent?;
    Ok(output.stdout)
}
pub fn details(provider: &str, id: &str, local_stats: &str) -> Result<Value> {
    if provider == "ss" && !local_stats.is_empty() {
        return Ok(serde_json::from_slice(&request(&[
            "ss-local-stats".as_ref(),
            local_stats.as_ref(),
            id.as_ref(),
        ])?)?);
    }
    Ok(serde_json::from_slice(&request(&[
        "detail".as_ref(),
        provider.as_ref(),
        id.as_ref(),
    ])?)?)
}
pub fn avatars(urls: Vec<String>) -> Result<Vec<u8>> {
    let encoded = serde_json::to_string(&urls)?;
    Ok(request(&["avatars".as_ref(), encoded.as_ref()])?)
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
    let b = request(&[
        "board".as_ref(),
        provider.as_ref(),
        dir.as_os_str(),
        label.as_ref(),
        page.to_string().as_ref(),
        options.to_string().as_ref(),
    ])?;
    let v: Value = serde_json::from_slice(&b)?;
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
    ensure!(
        !key.is_empty() && key.len() < 4096,
        "No downloadable replay available"
    );
    let data = request(&["download".as_ref(), provider.as_ref(), key.as_ref()])?;
    ensure!(data.len() <= 128 * 1024 * 1024, "Replay too large");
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
pub fn launch() -> Result<()> {
    let dir = install();
    ensure!(
        dir.join("Beat Saber.exe").is_file(),
        "Set PULSECUT_GAME to the game folder first."
    );
    Command::new(dir.join("Beat Saber.exe"))
        .current_dir(dir)
        .spawn()
        .context("Starting installed Beat Saber")?;
    Ok(())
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
                    .trim_start_matches("online: ")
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
