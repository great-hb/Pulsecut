use super::*;
use serde_json::json;
use std::time::SystemTime;

pub(super) struct Playlist {
    pub title: String,
    pub positions: HashMap<usize, (usize, Vec<usize>)>,
    pub total: usize,
    pub artwork: Option<PathBuf>,
    path: Option<PathBuf>,
}
impl Playlist {
    pub fn editable(&self) -> bool {
        self.path.is_some()
    }
}

fn files(dir: &Path, depth: u8, paths: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth < 5 {
            files(&path, depth + 1, paths);
        }
        if kind.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("bplist") || e.eq_ignore_ascii_case("json"))
        {
            paths.push(path);
        }
    }
}

fn hash(entry: &Value) -> Option<&str> {
    ["hash", "levelid", "levelId"].iter().find_map(|&key| {
        let s = entry[key].as_str()?.trim();
        let s = s.strip_prefix("custom_level_").unwrap_or(s);
        (s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())).then_some(s)
    })
}
fn normalized(s: &str) -> String {
    s.to_lowercase().replace("plus", "+").replace(' ', "")
}

struct Index<'a> {
    songs: &'a [Song],
    hashes: HashMap<String, usize>,
    folders: HashMap<String, usize>,
    keys: HashMap<String, usize>,
}
impl<'a> Index<'a> {
    fn new(songs: &'a [Song], keys: &[Key]) -> Self {
        let mut out = Self {
            songs,
            hashes: HashMap::new(),
            folders: HashMap::new(),
            keys: HashMap::new(),
        };
        for (i, k) in keys.iter().enumerate() {
            if let Some(hash) = &k.hash {
                out.hashes.insert(hash.to_ascii_lowercase(), i);
            }
            if let Some(folder) = folder_key(&songs[i].audio) {
                if let Some((key, _)) = folder.split_once(" (") {
                    out.keys.insert(key.to_owned(), i);
                }
                out.folders.insert(folder, i);
            }
        }
        out
    }
    fn locate(&self, entry: &Value) -> Option<usize> {
        if let Some(id) = hash(entry) {
            if let Some(i) = self.hashes.get(&id.to_ascii_lowercase()) {
                return Some(*i);
            }
            return None;
        }
        if let Some(folder) = entry["pulsecutFolder"].as_str() {
            return self.folders.get(&folder.to_lowercase()).copied();
        }
        self.keys
            .get(&entry["key"].as_str()?.to_ascii_lowercase())
            .copied()
    }
    fn read(&self, data: &Value, path: Option<PathBuf>) -> Option<Playlist> {
        let title = data["playlistTitle"].as_str()?.trim();
        if title.is_empty() {
            return None;
        }
        let entries = data["songs"].as_array()?;
        let mut positions = HashMap::new();
        for (n, e) in entries.iter().enumerate() {
            let Some(i) = self.locate(e) else { continue };
            let diff = e["difficulties"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| {
                    let label = normalized(&format!(
                        "{} {}",
                        v["characteristic"].as_str()?,
                        v["name"].as_str()?
                    ));
                    self.songs[i]
                        .diffs
                        .iter()
                        .position(|d| normalized(&d.label) == label)
                })
                .collect();
            positions.entry(i).or_insert((n, diff));
        }
        let artwork = positions
            .iter()
            .filter_map(|(&i, &(n, _))| self.songs[i].cover.as_ref().map(|path| (n, path)))
            .min_by_key(|&(n, _)| n)
            .map(|(_, path)| path.clone());
        Some(Playlist {
            artwork,
            title: title.to_string(),
            positions,
            total: entries.len(),
            path,
        })
    }
}
fn read(path: &Path) -> Result<Value> {
    let bytes = fs::read_to_string(path)?;
    Ok(serde_json::from_str(bytes.trim_start_matches('\u{feff}'))?)
}

pub(super) fn load(
    songs: &[Song],
    keys: &mut [Key],
    game: Option<&Path>,
    base: &Path,
) -> Vec<Playlist> {
    let mut paths = vec![];
    if let Some(root) = game {
        files(&root.join("Playlists"), 0, &mut paths);
    }
    files(&base.join("Playlists"), 0, &mut paths);
    let mine = base.join("PulsecutPlaylists");
    files(&mine, 0, &mut paths);
    paths.sort();
    paths.dedup();
    let packs = if songs.iter().any(|s| s.built_in) {
        crate::ost::packs()
    } else {
        vec![]
    };
    if paths.is_empty() && packs.is_empty() {
        return vec![];
    }
    let missing: Vec<_> = songs
        .iter()
        .zip(keys.iter())
        .enumerate()
        .filter(|(_, (s, k))| k.hash.is_none() && !s.built_in && !paths.is_empty())
        .filter_map(|(i, (s, _))| Some((i, s.audio.parent()?)))
        .collect();
    if !missing.is_empty() {
        let folders: Vec<_> = missing.iter().map(|&(_, p)| p).collect();
        if let Ok(ids) = crate::hub::playlist_hashes(&folders) {
            for ((i, _), hash) in missing.into_iter().zip(ids) {
                keys[i].hash = hash;
            }
        }
    }
    let index = Index::new(songs, keys);
    let mut lists: Vec<_> = paths
        .into_iter()
        .filter_map(|path| {
            let data = read(&path).ok()?;
            let own =
                path.parent() == Some(mine.as_path()) && data["customData"]["pulsecut"] == true;
            let mut list = index.read(&data, own.then(|| path.clone()))?;
            if data["image"]
                .as_str()
                .is_some_and(|img| !img.trim().is_empty())
            {
                list.artwork = Some(path);
            }
            Some(list)
        })
        .collect();
    lists.sort_by_cached_key(|p| (!p.editable(), p.title.to_lowercase()));
    // The game's own packs follow the player's lists.
    let positions: HashMap<_, _> = songs
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((s.built_in_id()?, i)))
        .collect();
    lists.extend(packs.into_iter().map(|pack| {
        let entries = pack.songs.iter().enumerate();
        Playlist {
            total: pack.songs.len(),
            positions: entries
                .filter_map(|(n, id)| Some((*positions.get(id.as_str())?, (n, vec![]))))
                .collect(),
            title: pack.title,
            artwork: Some(pack.cover),
            path: None,
        }
    }));
    lists
}
impl SortData {
    fn entry(&self, songs: &[Song], id: usize) -> Value {
        let mut entry =
            json!({"songName":songs[id].title,"pulsecutFolder":folder_key(&songs[id].audio)});
        if let Some(h) = self.hash(id) {
            entry["hash"] = h.to_ascii_uppercase().into();
            entry["levelid"] = format!("custom_level_{}", h.to_ascii_uppercase()).into();
        }
        entry
    }
    pub(super) fn add_list(
        &mut self,
        root: &Path,
        songs: &[Song],
        name: &str,
        id: Option<usize>,
    ) -> Result<()> {
        anyhow::ensure!(!name.trim().is_empty(), "Enter a playlist name.");
        anyhow::ensure!(
            !self
                .lists
                .iter()
                .any(|p| p.title.eq_ignore_ascii_case(name.trim())),
            "That playlist name is already taken."
        );
        fs::create_dir_all(root)?;
        let path = root.join(format!(
            "{}.bplist",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros()
        ));
        let entries: Vec<_> = id.into_iter().map(|i| self.entry(songs, i)).collect();
        let data = json!({"playlistTitle":name.trim(),"playlistAuthor":"Pulsecut","customData":{"pulsecut":true},"songs":entries});
        let list = Index::new(songs, &self.keys)
            .read(&data, Some(path.clone()))
            .unwrap();
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        serde_json::to_writer_pretty(&mut file, &data)?;
        self.lists.insert(0, list);
        Ok(())
    }
    pub(super) fn toggle(&mut self, songs: &[Song], list: usize, id: usize) -> Result<()> {
        let path = self.lists[list]
            .path
            .as_ref()
            .context("Imported playlist")?;
        let mut data = read(path)?;
        anyhow::ensure!(
            data["customData"]["pulsecut"] == true,
            "This playlist is read-only."
        );
        let entries = data["songs"].as_array_mut().context("Invalid playlist")?;
        let index = Index::new(songs, &self.keys);
        let count = entries.len();
        entries.retain(|e| index.locate(e) != Some(id));
        if entries.len() == count {
            entries.push(self.entry(songs, id));
        }
        let updated = index
            .read(&data, Some(path.clone()))
            .context("Invalid playlist")?;
        let temp = path.with_extension("partial");
        fs::write(&temp, serde_json::to_vec_pretty(&data)?)?;
        fs::rename(temp, path)?;
        self.lists[list] = updated;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_reload_and_match_an_import_without_songcore() -> Result<()> {
        let base = std::env::temp_dir().join(format!(
            "pulsecut-lists-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&base)?;
        let mut songs = vec![];
        for name in ["First", "Second"] {
            let dir = base.join(name);
            fs::create_dir(&dir)?;
            fs::write(
                dir.join("Info.dat"),
                serde_json::to_vec(&json!({
                    "_songName":name,"_songFilename":"song.ogg","_beatsPerMinute":120,
                    "_difficultyBeatmapSets":[{"_beatmapCharacteristicName":"Standard",
                        "_difficultyBeatmaps":[{"_difficulty":"ExpertPlus","_beatmapFilename":"map.dat"},{"_difficulty":"Easy","_beatmapFilename":"map.dat"}]}]
                }))?,
            )?;
            fs::write(dir.join("map.dat"), b"{}")?;
            songs.push(crate::map::song(&dir)?);
        }
        let id = crate::hub::chart_hash(&base.join("Second"))?;
        let imports = base.join("Playlists").join("Nested");
        fs::create_dir_all(&imports)?;
        let imported = imports.join("example.bplist");
        let bytes = serde_json::to_vec(&json!({"playlistTitle":"Imported","songs":[
            {"levelid":format!("custom_level_{id}"),"difficulties":[{"characteristic":"Standard","name":"Easy"}]},
            {"key":"missing"}
        ]}))?;
        fs::write(&imported, &bytes)?;
        let mut data = SortData::default();
        data.keys.resize_with(2, Key::default);
        data.lists = load(&songs, &mut data.keys, None, &base);
        assert_eq!(data.lists[0].positions.get(&1), Some(&(0, vec![1])));
        let mut filters = Filters {
            playlist: Some(0),
            ..Default::default()
        };
        let last = ("Standard".to_owned(), 4);
        assert_eq!(data.suggestions(1, &filters), &[1]);
        assert_eq!(SortData::preferred(&songs[1], &filters, &last), 0);
        filters.choices[0] = 1;
        assert_eq!(SortData::preferred(&songs[1], &filters, &last), 1);
        filters.choices[0] = 0;
        assert_eq!(SortData::preferred(&songs[0], &filters, &last), 0);
        assert_eq!(mode_charts(&songs[1], 0)[0].0, 1);
        assert_eq!(data.lists[0].total, 2);
        assert!(data.toggle(&songs, 0, 1).is_err());
        data.add_list(
            &base.join("PulsecutPlaylists"),
            &songs,
            "Favorites",
            Some(1),
        )?;
        data.toggle(&songs, 0, 0)?;
        data.toggle(&songs, 0, 1)?;
        for k in &mut data.keys {
            k.hash = None;
        }
        let reloaded = load(&songs, &mut data.keys, None, &base);
        assert_eq!(reloaded.len(), 2);
        assert!(reloaded[0].editable());
        assert_eq!(reloaded[0].positions, HashMap::from([(0, (0, vec![]))]));
        assert_eq!(reloaded[0].total, 1);
        assert_eq!(fs::read(imported)?, bytes);
        fs::remove_dir_all(base)?;
        Ok(())
    }
}
