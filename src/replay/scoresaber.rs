//! Reads the replay files of the ScoreSaber mod.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const HEADER: &[u8] = "ScoreSaber Replay 👌🤠\r\n".as_bytes();
const OLD_HEADER: &[u8] = b"ScoreSaber Replay\r\n";
const LEGACY: &[u8] = &[0x5d, 0, 0, 0x80];
const EXTENSIONS: i32 = 0x3158_5353;
const LIMIT: usize = 128 * 1024 * 1024;
const MAX_ITEMS: usize = 500_000;

pub fn recognized(data: &[u8]) -> bool {
    [HEADER, OLD_HEADER, LEGACY]
        .iter()
        .any(|start| data.starts_with(start))
}

pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let rest = &self.data[self.pos..];
        ensure!(size <= rest.len(), "truncated replay data");
        self.pos += size;
        Ok(&rest[..size])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into()?)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }
    fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32> {
        let value = f32::from_le_bytes(self.array()?);
        ensure!(value.is_finite(), "replay contains a non-finite number");
        Ok(value)
    }
    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut out = [0.; N];
        for value in &mut out {
            *value = self.f32()?;
        }
        Ok(out)
    }
    fn words(&mut self, size: usize) -> Result<String> {
        ensure!(size <= 1024 * 1024, "invalid replay string length");
        let bytes = self.take(size)?.to_vec();
        String::from_utf8(bytes).context("replay contains invalid UTF-8")
    }
    fn string(&mut self) -> Result<String> {
        let size = self.i32()?;
        self.words(usize::try_from(size).context("invalid replay string length")?)
    }
    /// The number of items in a list whose items take at least "size" bytes.
    fn count(&mut self, size: usize) -> Result<usize> {
        let count = usize::try_from(self.i32()?).unwrap_or(usize::MAX);
        ensure!(count <= MAX_ITEMS, "invalid replay item count");
        ensure!(
            count * size <= self.data.len() - self.pos,
            "truncated replay list"
        );
        Ok(count)
    }
}

struct Limited(Vec<u8>);
impl Write for Limited {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + data.len() > LIMIT {
            return Err(std::io::Error::other(
                "replay expands beyond the size limit",
            ));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn decompress(mut data: &[u8]) -> Result<Vec<u8>> {
    let size = data.get(5..13).context("truncated LZMA stream")?;
    let size = u64::from_le_bytes(size.try_into()?);
    ensure!(
        size == u64::MAX || size <= LIMIT as u64,
        "replay expands beyond the size limit"
    );
    let options = lzma_rs::decompress::Options {
        memlimit: Some(96 * 1024 * 1024),
        ..Default::default()
    };
    let mut out = Limited(vec![]);
    lzma_rs::lzma_decompress_with_options(&mut data, &mut out, &options)
        .ok()
        .context("invalid or over-limit LZMA stream")?;
    ensure!(
        size == u64::MAX || size == out.0.len() as u64,
        "LZMA size does not match replay payload"
    );
    Ok(out.0)
}

/// Decodes the compact form of a HitScoreVisualizer profile.
fn hsv(payload: &[u8]) -> Result<Value> {
    ensure!((7..=8192).contains(&payload.len()), "invalid HSV size");
    type Item = fn(&mut Reader) -> Result<Value>;
    fn text(r: &mut Reader) -> Result<Value> {
        let size = r.u16()? as usize;
        ensure!(size <= 512, "HSV string too long");
        Ok(r.words(size)?.into())
    }
    fn colored(r: &mut Reader) -> Result<Value> {
        let text = text(r)?;
        let [red, green, blue, alpha] = r.array()?.map(|v| v as f64 / 255.);
        Ok(json!({"text":text,"color":{"r":red,"g":green,"b":blue,"a":alpha}}))
    }
    fn judgment(r: &mut Reader) -> Result<Value> {
        let threshold = r.u16()?;
        let mut value = colored(r)?;
        value["threshold"] = threshold.into();
        value["fade"] = (r.u8()? != 0).into();
        Ok(value)
    }
    fn list(r: &mut Reader, item: Item) -> Result<Value> {
        let count = r.u8()?;
        ensure!(count <= 32, "too many HSV entries");
        (0..count).map(|_| item(r)).collect()
    }
    let r = &mut Reader::new(payload);
    let mut out = Map::new();
    for key in [
        "majorVersion",
        "minorVersion",
        "patchVersion",
        "displayMode",
    ] {
        out.insert(key.into(), r.u8()?.into());
    }
    let flags = r.u8()?;
    for (mask, key) in [(1, "fixedPosition"), (2, "targetPositionOffset")] {
        if flags & mask != 0 {
            let [x, y, z] = r.floats()?;
            out.insert(key.into(), json!({"x":x,"y":y,"z":z}));
        }
    }
    for (mask, key) in [
        (4, "doIntermediateUpdates"),
        (8, "assumeMaxPostSwing"),
        (32, "randomizeBadCutDisplays"),
        (64, "randomizeMissDisplays"),
    ] {
        out.insert(key.into(), (flags & mask != 0).into());
    }
    for key in [
        "timeDependenceDecimalPrecision",
        "timeDependenceDecimalOffset",
    ] {
        out.insert(key.into(), r.u8()?.into());
    }
    for key in ["judgments", "chainHeadJudgments"] {
        out.insert(key.into(), list(r, judgment)?);
    }
    if flags & 16 != 0 {
        out.insert("chainLinkDisplay".into(), colored(r)?);
    }
    let segment: Item = |r| Ok(json!({"threshold":r.u16()?,"text":text(r)?}));
    let timing: Item = |r| Ok(json!({"threshold":r.f32()?,"text":text(r)?}));
    let bad: Item = |r| {
        let mut value = colored(r)?;
        value["type"] = r.u8()?.into();
        Ok(value)
    };
    for (key, item) in [
        ("beforeCutAngleJudgments", segment),
        ("accuracyJudgments", segment),
        ("afterCutAngleJudgments", segment),
        ("timeDependenceJudgments", timing),
        ("badCutDisplays", bad),
        ("missDisplays", colored),
    ] {
        out.insert(key.into(), list(r, item)?);
    }
    ensure!(r.pos == payload.len(), "unexpected bytes in HSV");
    Ok(out.into())
}

/// Entry times that cost combo, given (enter, exit) for every wall.
/// Walls entered before the head left the previous ones share a penalty.
pub fn wall_penalties(mut contacts: Vec<(f32, f32)>) -> Vec<f32> {
    contacts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out = vec![];
    let mut last: Option<(f32, f32)> = None;
    for (enter, leave) in contacts {
        match &mut last {
            Some(last) if enter < last.1 || enter == last.0 => last.1 = last.1.max(leave),
            _ => {
                out.push(enter);
                last = Some((enter, leave));
            }
        }
    }
    out
}

/// A judged note. The fields follow the names and values of the mod.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    pub time: f32,
    pub kind: i32,
    pub event: i32,
    pub distance: f32,
    pub before: f32,
    pub after: f32,
    pub beat: f32,
    pub hand: i32,
}
/// Kept in file order, including stacks whose swings finish in different frames.
pub fn judgments(r: &mut Reader) -> Result<Vec<Cut>> {
    (0..r.count(177)?)
        .map(|_| {
            let mut id = Reader::new(r.take(32)?);
            let mut row = Reader::new(r.take(145)?);
            let beat = id.f32()?;
            id.take(8)?;
            let hand = id.i32()?;
            id.take(8)?;
            let kind = id.i32()?;
            let event = row.i32()?;
            ensure!((1..=4).contains(&event), "unsupported ScoreSaber judgment");
            row.take(49)?;
            let [distance, _, before, after] = if event == 1 {
                row.floats()?
            } else {
                row.take(16)?;
                [0.; 4]
            };
            Ok(Cut {
                time: row.f32()?,
                kind,
                event,
                distance,
                before,
                after,
                beat,
                hand,
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planned {
    pub beat: f32,
    pub grid: [i32; 2],
    pub color: i32,
    pub gameplay: i32,
}
fn schedule(r: &mut Reader, version3: bool) -> Result<Vec<Planned>> {
    let size = if version3 { 177 } else { 101 };
    (0..r.count(size)?)
        .map(|_| {
            let mut row = Reader::new(r.take(size)?);
            let beat = row.f32()?;
            let (y, x, color) = (row.i32()?, row.i32()?, row.i32()?);
            row.i32()?;
            Ok(Planned {
                beat,
                grid: [x, y],
                color,
                gameplay: if version3 { row.i32()? } else { 0 },
            })
        })
        .collect()
}

#[derive(Default)]
pub struct File {
    pub version: String,
    pub level: String,
    pub difficulty: i32,
    pub mode: String,
    pub mods: Vec<String>,
    pub height: f32,
    /// Either a fixed duration or a beat offset. The jump distance tells which.
    pub spawn: Option<f32>,
    pub left_handed: bool,
    pub fail_time: f32,
    pub jump: f32,
    pub hsv: bool,
    pub profile: Option<Value>,
    pub pauses: Vec<(f32, f32)>,
    pub walls: Vec<f32>,
    /// Time, then position and rotation of the head, left and right hand.
    pub frames: Vec<[f32; 22]>,
    pub heights: Vec<(f32, f32)>,
    pub schedule: Vec<Planned>,
    pub cuts: Vec<Cut>,
    pub scores: Vec<(f32, i32)>,
}
impl File {
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(
            fs::metadata(path)?.len() <= LIMIT as u64,
            "replay file exceeds the size limit"
        );
        Self::read(&fs::read(path)?)
    }
    pub fn read(data: &[u8]) -> Result<Self> {
        for header in [HEADER, OLD_HEADER] {
            if let Some(data) = data.strip_prefix(header) {
                return Self::structured(&decompress(data)?);
            }
        }
        ensure!(
            data.starts_with(LEGACY),
            "unsupported ScoreSaber replay format"
        );
        legacy(&decompress(data)?)
    }
    pub fn structured(data: &[u8]) -> Result<Self> {
        let mut table = Reader::new(data);
        let mut at = [0; 9];
        for value in &mut at {
            *value = usize::try_from(table.i32()?).context("replay pointer is out of bounds")?;
        }
        ensure!(
            at[0] >= 36
                && at[..8].windows(2).all(|p| p[0] <= p[1])
                && at[7] <= data.len()
                && (at[8] == 0 || (at[7]..data.len()).contains(&at[8])),
            "replay pointer is out of bounds"
        );
        let section = |i: usize| Reader::new(&data[at[i]..at[i + 1]]);

        let mut r = section(0);
        let version = r.string()?;
        let mut parts = version.split('.').map(|p| {
            Some(p)
                .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|p| p.parse::<u32>().ok())
                .context("invalid ScoreSaber replay version")
        });
        let mut part = || parts.next().context("invalid ScoreSaber replay version")?;
        let parts = (part()?, part()?, part()?);
        ensure!(parts <= (3, 1, 0), "unsupported ScoreSaber replay version");
        let version3 = parts != (2, 0, 0);
        let mut file = Self {
            version,
            level: r.string()?,
            difficulty: r.i32()?,
            mode: r.string()?,
            ..Self::default()
        };
        r.string()?; // Environment
        file.mods = (0..r.count(4)?)
            .map(|_| r.string())
            .collect::<Result<_>>()?;
        file.spawn = Some(r.f32()?);
        file.left_handed = r.u8()? != 0;
        file.height = r.f32()?;
        r.floats::<4>()?; // Room rotation and center
        file.fail_time = r.f32()?;

        let mut r = section(1);
        for _ in 0..r.count(92)? {
            let mut frame = [0.; 22];
            frame[1..].copy_from_slice(&r.floats::<21>()?);
            r.i32()?;
            frame[0] = r.f32()?;
            file.frames.push(frame);
        }
        let mut r = section(2);
        for _ in 0..r.count(8)? {
            let [height, time] = r.floats()?;
            file.heights.push((time, height));
        }
        // Built-in level IDs lack a custom chart hash. A schedule can resolve
        // duplicate titles against conversions of the same level.
        if version3 || !custom(&file.level) {
            file.schedule = schedule(&mut section(3), version3)?;
        }
        if version3 {
            file.cuts = judgments(&mut section(3))?;
        }
        let mut r = section(4);
        for _ in 0..r.count(if version3 { 12 } else { 8 })? {
            let score = r.i32()?;
            file.scores.push((r.f32()?, score));
            if version3 {
                r.i32()?;
            }
        }
        if at[8] != 0 {
            file.extensions(&data[at[8]..])?;
        }
        Ok(file)
    }
    pub fn extensions(&mut self, data: &[u8]) -> Result<()> {
        let mut r = Reader::new(data);
        if r.i32()? != EXTENSIONS || r.i32()? != 1 {
            return Ok(());
        }
        let count = r.count(12)?;
        ensure!(count <= 128, "too many replay extensions");
        for _ in 0..count {
            let name = r.string()?;
            let version = r.i32()?;
            let size = usize::try_from(r.i32()?).context("invalid replay extension length")?;
            let payload = r.take(size)?;
            if version != 1 {
                continue;
            }
            let mut r = Reader::new(payload);
            match name.as_str() {
                "scoresaber.play-settings" if size >= 8 => {
                    r.take(4)?;
                    self.jump = r.f32().unwrap_or(self.jump);
                }
                "scoresaber.wall-events" => {
                    let mut contacts = vec![];
                    for _ in 0..r.count(36)? {
                        contacts.push((r.f32()?, r.f32()?));
                        r.take(28)?;
                    }
                    self.walls = wall_penalties(contacts);
                }
                "scoresaber.pause-events" if size >= 4 => {
                    self.pauses.clear();
                    for _ in 0..r.count(28)? {
                        let time = f32::from_le_bytes(r.array()?);
                        let length = r.i64()?;
                        r.take(16)?;
                        if time.is_finite() && (1..=86_400_000).contains(&length) {
                            self.pauses.push((time, (length as f64 / 1000.) as f32));
                        }
                    }
                    self.pauses
                        .sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
                }
                "scoresaber.hsv-config" => {
                    self.hsv = true;
                    let profile = if payload.trim_ascii_start().starts_with(b"{") {
                        serde_json::from_slice(payload).ok()
                    } else {
                        hsv(payload).ok()
                    };
                    if size <= 32 * 1024 && profile.is_some() {
                        self.profile = profile;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// The details every recording shows, before its title is known.
    pub fn details(&self) -> Value {
        let hash = if custom(&self.level) {
            &self.level[PREFIX.len()..]
        } else {
            &self.level
        };
        let difficulty = match self.difficulty {
            1 => "Easy",
            3 => "Normal",
            5 => "Hard",
            7 => "Expert",
            9 => "Expert+",
            _ => "",
        };
        let mut start = self.frames.first().map_or(0., |f| f[0]) as f64;
        if self.version == "ScoreSaberLegacy" {
            // The first keyframe has a score, but no pose when its time is zero.
            start = self.scores.first().map_or(start, |s| s.0 as f64);
        }
        let times = self.frames.iter().map(|f| f[0]);
        let times = times.chain(self.heights.iter().map(|h| h.0));
        let end = times
            .chain(self.scores.iter().map(|s| s.0))
            .reduce(f32::max)
            .map_or(start, f64::from);
        json!({
            "title": hash,
            "hash": hash,
            "label": format!("{} {difficulty}", self.mode).trim(),
            "score": self.scores.last().map_or(0, |s| s.1),
            "mods": self.mods.join(","),
            "start": start,
            "duration": (end - start).max(0.),
            "hsv": self.hsv,
            "leftHanded": self.left_handed,
        })
    }
}

const PREFIX: &str = "custom_level_";
fn custom(level: &str) -> bool {
    level
        .get(..PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(PREFIX))
}

fn short_string(r: &mut Reader) -> Result<String> {
    let mut size = 0;
    for shift in (0..35).step_by(7) {
        let byte = r.u8()? as usize;
        size |= (byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return r.words(size);
        }
    }
    bail!("invalid legacy replay string length")
}
fn skip_type(r: &mut Reader, kind: u8) -> Result<()> {
    match kind {
        0 | 7 => drop(r.u8()?),
        3 => drop(short_string(r)?),
        4 => {
            short_string(r)?;
            r.i32()?;
        }
        _ => {}
    }
    Ok(())
}
/// The first recordings are a serialized .NET list of key frames.
fn legacy(data: &[u8]) -> Result<File> {
    let r = &mut Reader::new(data);
    let mut file = File {
        version: "ScoreSaberLegacy".into(),
        difficulty: -1,
        ..File::default()
    };
    let mut class = None;
    let mut keys: Vec<([f32; 22], i32)> = vec![];
    let key = |r: &mut Reader| -> Result<([f32; 22], i32)> {
        let v = r.floats::<22>()?;
        r.i32()?; // Combo
        let mut frame = [0.; 22];
        frame[0] = v[21];
        // Stored as three positions, then three rotations, right hand first.
        for (part, (position, rotation)) in [(6, 17), (3, 13), (0, 9)].into_iter().enumerate() {
            frame[1 + part * 7..4 + part * 7].copy_from_slice(&v[position..position + 3]);
            frame[4 + part * 7..8 + part * 7].copy_from_slice(&v[rotation..rotation + 4]);
        }
        Ok((frame, r.i32()?))
    };
    while r.pos < data.len() {
        match r.u8()? {
            0 => drop(r.take(16)?),
            1 => {
                r.i32()?;
                if class == Some(r.i32()?) {
                    keys.push(key(r)?);
                }
            }
            5 => {
                let id = r.i32()?;
                let name = short_string(r)?;
                let members = r.i32()?;
                ensure!((0..=256).contains(&members), "invalid legacy replay class");
                for _ in 0..members {
                    short_string(r)?;
                }
                for &kind in r.take(members as usize)? {
                    skip_type(r, kind)?;
                }
                r.i32()?;
                if name.contains("KeyframeSerializable") {
                    ensure!(members == 24, "unsupported legacy replay keyframe");
                    class = Some(id);
                    keys.push(key(r)?);
                }
            }
            6 | 12 => {
                r.i32()?;
                short_string(r)?;
            }
            7 => {
                r.i32()?;
                let kind = r.u8()?;
                let rank = r.i32()?;
                ensure!((1..=32).contains(&rank), "invalid legacy replay array");
                for _ in 0..rank {
                    let size = r.i32()?;
                    ensure!(
                        (0..=MAX_ITEMS as i32).contains(&size),
                        "invalid legacy replay array"
                    );
                }
                if (3..=5).contains(&kind) {
                    r.take(rank as usize * 4)?;
                }
                let kind = r.u8()?;
                skip_type(r, kind)?;
            }
            9 | 14 => drop(r.i32()?),
            10 => {}
            11 => {
                ensure!(!keys.is_empty(), "legacy replay has no keyframes");
                break;
            }
            13 => drop(r.u8()?),
            16 => {
                r.i32()?;
                let size = r.i32()?;
                ensure!(
                    (0..=MAX_ITEMS as i32).contains(&size),
                    "invalid legacy replay array"
                );
            }
            _ => bail!("unsupported legacy replay record"),
        }
        ensure!(
            keys.len() <= MAX_ITEMS,
            "legacy replay has too many keyframes"
        );
    }
    file.height = keys.first().map_or(0., |k| k.0[2]);
    for (frame, score) in keys {
        let time = frame[0];
        if time != 0. && file.frames.last().is_none_or(|f| f[0] != time) {
            file.frames.push(frame);
        }
        if file.scores.last().is_none_or(|s| s.1 != score) {
            file.scores.push((time, score));
        }
    }
    Ok(file)
}

fn json_file(path: &Path, limit: u64) -> Option<Value> {
    let size = fs::metadata(path).ok().filter(|m| m.is_file())?.len();
    let data = fs::read(path).ok().filter(|_| size <= limit)?;
    serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data)).ok()
}
/// Song folders by hash, from the cache SongCore keeps in the game folder.
pub struct Titles(HashMap<String, PathBuf>);
impl Titles {
    pub fn near(folder: &Path) -> Self {
        for base in folder.ancestors() {
            let file = base.join("SongCore").join("SongHashData.dat");
            let Some(Value::Object(songs)) = json_file(&file, 32 * 1024 * 1024) else {
                continue;
            };
            let mut out = HashMap::new();
            for (path, song) in &songs {
                let hash = song.as_object().and_then(|song| {
                    song.iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case("songHash"))?
                        .1
                        .as_str()
                });
                let Some(hash) = hash.filter(|h| !h.is_empty()) else {
                    continue;
                };
                // Relative paths start at the game folder.
                let path = [base.parent(), Some(base)]
                    .into_iter()
                    .flatten()
                    .map(|root| root.join(path))
                    .find(|path| path.exists());
                if let Some(path) = path {
                    out.entry(hash.to_ascii_lowercase()).or_insert(path);
                }
            }
            return Self(out);
        }
        Self(HashMap::new())
    }
    fn find(&self, hash: &str) -> Option<String> {
        let folder = self.0.get(&hash.to_ascii_lowercase())?;
        let info = json_file(&folder.join("Info.dat"), 4 * 1024 * 1024)?;
        let title = [
            &info["_songName"],
            &info["songName"],
            &info["song"]["title"],
        ]
        .into_iter()
        .filter_map(|title| title.as_str())
        .map(|title| title.trim().to_owned())
        .find(|title| !title.is_empty());
        title
    }
    /// Shared details with the title and the path of the recording.
    pub fn describe(&self, file: &File, path: &Path) -> Value {
        let mut out = file.details();
        if let Some(title) = self.find(out["hash"].as_str().unwrap_or("")) {
            out["title"] = title.into();
        }
        let path = fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let path = path.to_string_lossy();
        out["file"] = match path.strip_prefix(r"\\?\") {
            Some(plain) if !plain.starts_with("UNC") => plain.into(),
            _ => path.into(),
        };
        out
    }
}

/// Every readable recording in a folder, by file name.
pub fn list(folder: &Path) -> Result<Vec<Value>> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .context("cannot read replay folder")?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("dat"))
        })
        .collect();
    ensure!(files.len() <= 10_000, "too many replay files in folder");
    files.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
    let titles = Titles::near(folder);
    let mut out = vec![Value::Null; files.len()];
    let share = files.len().div_ceil(4).max(1);
    std::thread::scope(|s| {
        for (files, out) in files.chunks(share).zip(out.chunks_mut(share)) {
            let titles = &titles;
            s.spawn(move || {
                for (path, out) in files.iter().zip(out) {
                    if let Ok(file) = File::open(path) {
                        *out = titles.describe(&file, path);
                    }
                }
            });
        }
    });
    out.retain(|row| !row.is_null());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(event: i32) -> Vec<u8> {
        let mut row = vec![0; 177];
        let mut set = |at: usize, value: [u8; 4]| row[at..at + 4].copy_from_slice(&value);
        set(0, 4f32.to_le_bytes());
        set(4, 2i32.to_le_bytes());
        set(8, 3i32.to_le_bytes());
        set(12, 1i32.to_le_bytes());
        set(20, 5i32.to_le_bytes());
        set(24, 6i32.to_le_bytes());
        set(32, event.to_le_bytes());
        for (i, value) in [0.1f32, 9., 0.7, 0.8, 12.5].into_iter().enumerate() {
            set(85 + i * 4, value.to_le_bytes());
        }
        row
    }
    #[test]
    fn notes_keep_their_judgment_and_plan() {
        let mut data = 2i32.to_le_bytes().to_vec();
        data.extend(row(1));
        data.extend(row(3));
        let cuts = judgments(&mut Reader::new(&data)).unwrap();
        let good = Cut {
            time: 12.5,
            kind: 6,
            event: 1,
            distance: 0.1,
            before: 0.7,
            after: 0.8,
            beat: 4.,
            hand: 1,
        };
        assert_eq!(cuts[0], good);
        let missed = Cut {
            event: 3,
            distance: 0.,
            before: 0.,
            after: 0.,
            ..good
        };
        assert_eq!(cuts[1], missed);
        let plan = schedule(&mut Reader::new(&data), true).unwrap();
        assert_eq!(plan[0].grid, [3, 2]);
        assert_eq!((plan[0].color, plan[0].gameplay), (1, 5));
        assert!(judgments(&mut Reader::new(&data[..data.len() - 1])).is_err());
        data[4 + 32] = 9;
        assert!(judgments(&mut Reader::new(&data)).is_err());
    }
    #[test]
    fn overlapping_walls_share_one_penalty() {
        let contacts = vec![(8.5, 9.), (2., 4.), (3., 6.), (5., 5.5), (2., 3.)];
        assert_eq!(wall_penalties(contacts), [2., 8.5]);
    }
    #[test]
    fn damaged_files_are_rejected() {
        assert!(File::read(b"nothing").is_err());
        assert!(File::read(&[HEADER, &[0x5d, 0, 0, 0x80, 0]].concat()).is_err());
        assert!(File::structured(&[0; 36]).is_err());
        assert!(!recognized(b"PCUT"));
    }
}
