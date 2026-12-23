//! Copy charts, covers and short previews out of the game's own files.
use super::vorbis::{Vorbis, RATE};
use crate::unity::{Asset, Bundle, Field, Opened};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

const DIFFICULTIES: [&str; 5] = ["Easy", "Normal", "Hard", "Expert", "ExpertPlus"];
const SCRIPT: i32 = 114;

fn open(path: &Path) -> Result<Opened> {
    Bundle::new(&fs::read(path)?)?.open()
}
/// The text of an asset, which newer songs keep compressed.
fn text(asset: &Asset, key: i64) -> Result<Vec<u8>> {
    let raw = asset.text(key)?;
    if !raw.starts_with(&[0x1f, 0x8b]) {
        return Ok(raw.into());
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(raw).read_to_end(&mut out)?;
    Ok(out)
}
fn scripts(asset: &Asset) -> impl Iterator<Item = Result<Field>> + '_ {
    let found = asset.objects().filter(|&(_, class)| class == SCRIPT);
    found.map(|(key, _)| asset.value(key))
}
fn song(asset: &Asset) -> Result<Field> {
    for value in scripts(asset) {
        let value = value?;
        let has = |name| value[name] != Field::Null;
        if has("_difficultyBeatmapSets") && has("_audioClip") {
            return Ok(value);
        }
    }
    anyhow::bail!("No song in this game file")
}
fn bank<'a>(file: &'a Opened, song: &Field) -> Result<&'a [u8]> {
    let clip = file.asset.value(song["_audioClip"].target())?;
    let at = &clip["m_Resource"];
    let (offset, size) = (at["m_Offset"].size(), at["m_Size"].size());
    file.slice(at["m_Source"].text(), offset, size)
}
/// The full song in a game file as an Ogg stream.
pub fn audio(source: &Path) -> Result<Vec<u8>> {
    let file = open(source)?;
    Ok(Vorbis::new(bank(&file, &song(&file.asset)?)?)?.all())
}

struct Picture {
    file: Rc<Opened>,
    texture: Field,
    rect: [usize; 4],
}
impl Picture {
    /// Keep the picture in the game's own compression, bottom row first.
    fn save(&self, path: &Path) -> Result<()> {
        let texture = &self.texture;
        let known = texture["m_TextureFormat"].whole() == 25;
        ensure!(known, "Unknown picture format");
        let mut data = texture["image data"].bytes();
        if data.is_empty() {
            let stream = &texture["m_StreamData"];
            let (offset, size) = (stream["offset"].size(), stream["size"].size());
            data = self.file.slice(stream["path"].text(), offset, size)?;
        }
        let [x, y, w, h] = self.rect;
        let across = texture["m_Width"].size().div_ceil(4);
        let (left, right) = (x / 4, (x + w).div_ceil(4));
        let mut out = Vec::new();
        for n in [right - left, x % 4, y % 4, w, h] {
            out.extend((n as u32).to_le_bytes());
        }
        for row in y / 4..(y + h).div_ceil(4) {
            let part = data.get((row * across + left) * 16..(row * across + right) * 16);
            out.extend(part.context("Damaged picture")?);
        }
        Ok(fs::write(path, out)?)
    }
}

/// The game's catalog of packs, levels and covers.
struct Game {
    folder: PathBuf,
    names: Vec<String>,
    places: HashMap<String, String>,
    opened: HashMap<String, Rc<Opened>>,
}
impl Game {
    fn new(assets: &Path) -> Result<Self> {
        let folder = assets.join("aa").join("StandaloneWindows64");
        let mut names = Vec::new();
        for entry in fs::read_dir(&folder)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.ends_with(".bundle") {
                names.push(name);
            }
        }
        names.sort();
        let (places, opened) = Default::default();
        Ok(Self {
            folder,
            names,
            places,
            opened,
        })
    }
    fn open(&mut self, name: &str) -> Result<Rc<Opened>> {
        if let Some(file) = self.opened.get(name) {
            return Ok(file.clone());
        }
        let file = Rc::new(open(&self.folder.join(name))?);
        self.opened.insert(name.into(), file.clone());
        Ok(file)
    }
    /// Find out which bundle holds each inner file.
    fn locate(&mut self) -> Result<()> {
        let inside = parallel(&self.names, |name| {
            let data = fs::read(self.folder.join(name))?;
            let bundle = Bundle::new(&data)?;
            Ok(bundle.names().map(str::to_lowercase).collect::<Vec<_>>())
        })?;
        for (name, inside) in self.names.iter().zip(inside) {
            let entries = inside.into_iter().map(|entry| (entry, name.clone()));
            self.places.extend(entries);
        }
        Ok(())
    }
    /// The object a reference in this bundle points to, and its own bundle.
    fn follow(&mut self, name: &str, reference: &Field) -> Result<(String, Field)> {
        let mut name = name.to_owned();
        if let Some(link) = reference["m_FileID"].size().checked_sub(1) {
            let file = self.open(&name)?;
            let link = file.asset.links.get(link).context("Damaged game file")?;
            let link = link.rsplit('/').next().unwrap_or(link).to_lowercase();
            if self.places.is_empty() {
                self.locate()?;
            }
            let place = self.places.get(&link);
            name.clone_from(place.context("Game file is incomplete")?);
        }
        let value = self.open(&name)?.asset.value(reference.target())?;
        Ok((name, value))
    }
    fn sprite(&mut self, name: &str, reference: &Field) -> Result<Picture> {
        let (mut at, sprite) = self.follow(name, reference)?;
        let mut atlas = Field::Null;
        if sprite["m_SpriteAtlas"].target() != 0 {
            (at, atlas) = self.follow(&at, &sprite["m_SpriteAtlas"])?;
        }
        let render = if atlas == Field::Null {
            &sprite["m_RD"]
        } else {
            let mut pictures = atlas["m_RenderDataMap"].list().iter();
            let found = pictures.find(|e| e["first"] == sprite["m_RenderDataKey"]);
            &found.context("Game file is incomplete")?["second"]
        };
        let (at, texture) = self.follow(&at, &render["texture"])?;
        let side = |name| render["textureRect"][name].real().round_ties_even() as usize;
        Ok(Picture {
            file: self.open(&at)?,
            texture,
            rect: ["x", "y", "width", "height"].map(side),
        })
    }
}
fn parallel<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { break out };
            out.push((i, work(item)));
        }
    };
    let mut out: Vec<_> = thread::scope(|s| {
        let threads: Vec<_> = (0..8).map(|_| s.spawn(run)).collect();
        let joined = threads
            .into_iter()
            .map(|t| t.join().expect("import thread"));
        joined.flatten().collect()
    });
    out.sort_by_key(|&(i, _)| i);
    out.into_iter().map(|(_, r)| r).collect()
}

struct Level {
    id: String,
    source: PathBuf,
    about: Field,
    /// The game mode of each group of charts.
    modes: Vec<String>,
}
impl Level {
    /// Beat Saber 1.44.1 names two of these songs differently.
    fn text(&self, field: &str) -> &str {
        match (&*self.id, field) {
            ("100BillsRemix", "_songSubName") => "Camellia Remix",
            ("100BillsRemix", "_songAuthorName") => "Jaroslav Beck",
            ("DragonSmashGoblin", "_levelAuthorName") => "",
            _ => self.about[field].text(),
        }
    }
    /// Returns false for the game's own test levels, which have no timing data.
    fn save(&self, folder: &Path) -> Result<bool> {
        let file = open(&self.source)?;
        let asset = &file.asset;
        let song = song(asset)?;
        let timing = song["_audioDataAsset"].target();
        if timing == 0 {
            return Ok(false);
        }
        fs::create_dir_all(folder)?;
        fs::write(folder.join("AudioData.dat"), text(asset, timing)?)?;

        let about = &self.about;
        let sets = about["_previewDifficultyBeatmapSets"].list();
        let mut shown = HashMap::new();
        for (mode, set) in self.modes.iter().zip(sets) {
            for chart in set["_previewDifficultyBeatmaps"].list() {
                shown.insert((&**mode, chart["_difficulty"].size()), chart);
            }
        }
        let credit = self.text("_levelAuthorName");
        let mappers: Vec<_> = match credit {
            "" => vec![],
            _ => credit.split([',', '&']).map(str::trim).collect(),
        };
        let stages = about["_environmentNames"].list();
        let mut charts = Vec::new();
        for set in song["_difficultyBeatmapSets"].list() {
            let mode = set["_beatmapCharacteristicSerializedName"].text();
            for chart in set["_difficultyBeatmaps"].list() {
                let level = chart["_difficulty"].size();
                let Some(about) = shown.get(&(mode, level)) else {
                    continue;
                };
                let name = DIFFICULTIES.get(level).context("Unknown difficulty")?;
                let copy = |field: &str, kind: &str| -> Result<String> {
                    let key = chart[field].target();
                    if key == 0 {
                        return Ok(String::new());
                    }
                    let file = format!("{name}{mode}.{kind}.dat");
                    fs::write(folder.join(&file), text(asset, key)?)?;
                    Ok(file)
                };
                let notes = copy("_beatmapAsset", "beatmap")?;
                ensure!(!notes.is_empty(), "Game file is incomplete");
                let lights = copy("_lightshowAsset", "lightshow")?;
                let stage = if stages.is_empty() {
                    matches!(mode, "360Degree" | "90Degree") as usize
                } else {
                    about["_environmentNameIdx"].size()
                };
                charts.push(json!({
                    "characteristic": mode,
                    "difficulty": name,
                    "beatmapAuthors": {"mappers": mappers, "lighters": []},
                    "environmentNameIdx": stage,
                    "noteJumpMovementSpeed": about["_noteJumpMovementSpeed"].real(),
                    "noteJumpStartBeatOffset": about["_noteJumpStartBeatOffset"].real(),
                    "beatmapDataFilename": notes,
                    "lightshowDataFilename": lights,
                }));
            }
        }

        let stream = Vorbis::new(bank(&file, &song)?)?;
        let start = about["_previewStartTime"].real();
        let length = about["_previewDuration"].real();
        // The last packet that begins by this time.
        let packet = |time: f64| {
            let by = |&s: &usize| s as f64 <= time * RATE as f64;
            stream.starts.iter().rposition(by).unwrap_or(0)
        };
        let first = packet(start).saturating_sub(1);
        let preview = stream.ogg(first, packet(start + length) + 3);
        fs::write(folder.join("preview.ogg"), preview)?;
        let stub = json!({
            "source": self.source,
            "previewStart": stream.starts[first] as f64 / RATE as f64,
        });
        fs::write(folder.join("song.ost"), stub.to_string())?;

        let names: Vec<_> = match stages {
            [] => ["_environmentName", "_allDirectionsEnvironmentName"]
                .map(|field| &about[field])
                .into(),
            _ => stages.iter().collect(),
        };
        let stage = |e: &&Field| e["_environmentName"].text().to_owned();
        let info = json!({
            "version": "4.0.1",
            "song": {
                "title": self.text("_songName"),
                "subTitle": self.text("_songSubName"),
                "author": self.text("_songAuthorName"),
            },
            "audio": {
                "songFilename": "song.ost",
                "songDuration": stream.samples as f64 / RATE as f64,
                "audioDataFilename": "AudioData.dat",
                "bpm": about["_beatsPerMinute"].real(),
                "previewStartTime": start,
                "previewDuration": length,
            },
            "coverImageFilename": "cover.bc7",
            "environmentNames": names.iter().map(stage).collect::<Vec<_>>(),
            "difficultyBeatmaps": charts,
            "builtIn": true,
        });
        fs::write(folder.join("Info.dat"), info.to_string())?;
        Ok(true)
    }
}

/// Fill the cache folder in one step, so a stopped import leaves no part behind.
pub fn run(assets: &Path, target: &Path, stamp: &str) -> Result<()> {
    let songs = assets.join("BeatmapLevelsData");
    let mut installed = HashSet::new();
    for entry in fs::read_dir(&songs)? {
        installed.insert(entry?.file_name().to_string_lossy().to_lowercase());
    }
    let mut fresh = target.as_os_str().to_owned();
    fresh.push(".new");
    let fresh = PathBuf::from(fresh);
    if fresh.exists() {
        fs::remove_dir_all(&fresh)?;
    }
    fs::create_dir_all(&fresh)?;

    let mut game = Game::new(assets)?;
    let (mut packs, mut covers, mut levels) = (vec![], vec![], vec![]);
    for name in game.names.clone() {
        if !name.contains("_pack_assets_all_") {
            continue;
        }
        let file = game.open(&name)?;
        for pack in scripts(&file.asset) {
            let pack = pack?;
            let pack_id = pack["_packID"].text();
            if matches!(pack_id, "" | "Debug") {
                continue;
            }
            let (at, listed) = game.follow(&name, &pack["_beatmapLevelCollection"])?;
            let mut entries = Vec::new();
            for level in listed["_beatmapLevels"].list() {
                let (at, about) = game.follow(&at, level)?;
                let id = about["_levelID"].text().to_owned();
                if !installed.contains(&id.to_lowercase()) {
                    continue;
                }
                let mut modes = Vec::new();
                for set in about["_previewDifficultyBeatmapSets"].list() {
                    let (_, mode) = game.follow(&at, &set["_beatmapCharacteristic"])?;
                    modes.push(mode["_serializedName"].text().into());
                }
                let cover = game.sprite(&at, &about["_coverImage"])?;
                covers.push((cover, fresh.join(&id).join("cover.bc7")));
                entries.push(id.clone());
                levels.push(Level {
                    source: songs.join(id.to_lowercase()),
                    id,
                    about,
                    modes,
                });
            }
            if !entries.is_empty() {
                let image = format!("{pack_id}.bc7");
                let cover = game.sprite(&name, &pack["_coverImage"])?;
                covers.push((cover, fresh.join(&image)));
                packs.push((pack["_packName"].text().to_owned(), image, entries));
            }
        }
    }

    let saved = parallel(&levels, |level| level.save(&fresh.join(&level.id)))?;
    let kept = levels.iter().zip(saved).filter(|(_, saved)| *saved);
    let kept: HashSet<_> = kept.map(|(level, _)| &level.id).collect();
    for (cover, path) in covers {
        if path.parent().is_some_and(Path::is_dir) {
            cover.save(&path)?;
        }
    }
    let list = |(title, image, mut songs): (String, String, Vec<String>)| {
        songs.retain(|id| kept.contains(id));
        (!songs.is_empty()).then(|| json!({"title": title, "image": image, "songs": songs}))
    };
    let packs: Vec<Value> = packs.into_iter().filter_map(list).collect();
    let index = json!({"stamp": stamp, "packs": packs});
    fs::write(fresh.join("index.json"), index.to_string())?;
    if target.exists() {
        fs::remove_dir_all(target)?;
    }
    Ok(fs::rename(fresh, target)?)
}
