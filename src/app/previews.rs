//! Keep up to 12 short preview clips and one full track for the hovered row.
use super::*;
use std::collections::HashMap;

type DecodeJob = (PathBuf, Sender<Result<Vec<u8>>>);

// A selection can take over the hover job without restarting the decoder. Each
// request owns its reply channel so superseded results cannot reach Play.
pub(super) struct Decoder {
    jobs: Sender<DecodeJob>,
    active: Option<(PathBuf, Receiver<Result<Vec<u8>>>)>,
    warm: Option<(PathBuf, Vec<u8>)>,
    hover: Option<(usize, Option<Instant>)>,
}

impl Decoder {
    pub(super) fn new() -> Self {
        let (jobs, rx) = mpsc::channel::<DecodeJob>();
        thread::spawn(move || {
            let mut next = None;
            while let Some(mut job) = next.take().or_else(|| rx.recv().ok()) {
                for newer in rx.try_iter() {
                    job = newer;
                }
                let (path, reply) = job;
                let result = audio::decode_cancellable(
                    &path,
                    Some(&mut || {
                        next = rx.try_recv().ok();
                        next.is_some()
                    }),
                );
                let _ = reply.send(result);
            }
        });
        Self {
            jobs,
            active: None,
            warm: None,
            hover: None,
        }
    }

    pub(super) fn loading(&self) -> bool {
        self.active.is_some()
    }
    fn request(&mut self, path: &Path) {
        if self.active.as_ref().is_some_and(|(p, _)| p == path) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let _ = self.jobs.send((path.to_owned(), tx));
        self.active = Some((path.to_owned(), rx));
    }

    pub(super) fn is_warm(&self, path: &Path) -> bool {
        self.warm.as_ref().is_some_and(|(p, _)| p == path)
    }
    pub(super) fn select(&mut self, path: &Path) -> Option<Vec<u8>> {
        self.hover = None;
        if self.is_warm(path) {
            return self.warm.take().map(|(_, pcm)| pcm);
        }
        self.request(path);
        None
    }

    pub(super) fn poll(&mut self, selected: Option<&Path>) -> Option<Result<Vec<u8>>> {
        let (path, rx) = self.active.as_ref()?;
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err(anyhow::anyhow!("Audio worker stopped")),
        };
        let selected = Some(path.as_path()) == selected;
        let (path, _) = self.active.take()?;
        if selected {
            return Some(result);
        }
        if let Ok(bytes) = result {
            if bytes.capacity() <= 96 * 1024 * 1024 {
                self.warm = Some((path, bytes));
            }
        }
        None
    }
}

impl App {
    pub(super) fn warm_hovered_song(&mut self, hover: Action) {
        let decoder = &mut self.decoder;
        let Action::Song(pos) = hover else {
            decoder.hover = None;
            return;
        };
        if !self.interactive || pos == self.sel || self.pcm.is_none() || self.start_pending {
            decoder.hover = None;
            return;
        }
        let id = self.filter[pos];
        let path = &self.songs[id].audio;
        match decoder.hover {
            Some((prev, since)) if prev == id => {
                if since.is_some_and(|t| t.elapsed() >= Duration::from_millis(110))
                    && !decoder.is_warm(path)
                {
                    decoder.request(path);
                    decoder.hover = Some((id, None));
                }
            }
            _ => decoder.hover = Some((id, Some(Instant::now()))),
        }
    }
}

pub(super) fn range(song: &Song) -> (f32, f32) {
    let (at, len) = song.preview;
    (at, if len > 0. { len.min(30.) } else { 12. })
}

#[derive(Default)]
pub(super) struct Cache {
    clips: HashMap<PathBuf, Option<Vec<u8>>>,
    wanted: Vec<PathBuf>,
    start: Option<(usize, usize, usize)>,
    focus: usize,
    request: Option<Sender<(PathBuf, f32, f32)>>,
    result: Option<Receiver<(PathBuf, Option<Vec<u8>>)>>,
    active: bool,
    next: Option<Instant>,
    pub(super) tail: Option<(usize, f32, f32)>,
}

impl Cache {
    pub(super) fn get(&self, song: &Song) -> Option<&[u8]> {
        self.clips.get(&song.audio)?.as_deref()
    }
    pub(super) fn invalidate(&mut self) {
        self.start = None;
    }

    fn request(&mut self, song: &Song) {
        if self.request.is_none() {
            let (tx, rx) = mpsc::channel::<(PathBuf, f32, f32)>();
            let (send, recv) = mpsc::channel();
            thread::spawn(move || {
                while let Ok((path, at, duration)) = rx.recv() {
                    let pcm = audio::preview_clip(&path, at, duration);
                    if send.send((path, pcm)).is_err() {
                        break;
                    }
                }
            });
            self.request = Some(tx);
            self.result = Some(recv);
        }
        let (at, len) = range(song);
        self.active = self
            .request
            .as_ref()
            .unwrap()
            .send((song.audio.clone(), at, len.min(3.)))
            .is_ok();
        self.next = Some(Instant::now() + Duration::from_millis(80));
    }
}

impl App {
    pub(super) fn warm_previews(&mut self) {
        let cache = &mut self.preview_cache;
        if let Some((path, clip)) = cache.result.as_ref().and_then(|rx| rx.try_recv().ok()) {
            cache.active = false;
            if cache.wanted.contains(&path) {
                cache.clips.insert(path, clip);
            }
        }
        if !self.interactive
            || !self.prefs.previews
            || self.filter.is_empty()
            || self.page != Page::Library
        {
            if !cache.clips.is_empty() || !cache.wanted.is_empty() {
                cache.clips.clear();
                cache.wanted.clear();
                cache.invalidate();
            }
            return;
        }
        if self.library.drawer == Some(browser::Drawer::Playlists)
            || self.library.drag.is_some()
            || self.keyboard.is_some()
            || self.reset_view.is_some()
            || self.library.setup_open
        {
            return;
        }
        let top = self.library.top.floor() as usize;
        let range = top.saturating_sub(2)..(top + browser::ROWS + 3).min(self.filter.len());
        let key = (range.start, range.end, top);
        if cache.start != Some(key) {
            // At full scroll the list moves several rows between decodes.
            // Warm the incoming edge first, then fill the rest of the window.
            cache.focus = match cache.start {
                Some((_, _, old)) if old < top => top + browser::ROWS - 1,
                Some((_, _, old)) if old > top => top,
                _ => top + browser::ROWS / 2,
            };
            cache.start = Some(key);
            cache.wanted = self.filter[range.clone()]
                .iter()
                .map(|&i| self.songs[i].audio.clone())
                .collect();
            cache.clips.retain(|p, _| cache.wanted.contains(p));
        }
        if cache.active {
            return;
        }
        // A click can interrupt the throttle between speculative decodes.
        if self.preview_pending
            && !self.start_pending
            && self.pcm.is_none()
            && range.contains(&self.sel)
        {
            let song = &self.songs[self.filter[self.sel]];
            if !cache.clips.contains_key(&song.audio) {
                cache.request(song);
                return;
            }
        }
        if cache.next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let candidate = range
            .filter(|&pos| {
                pos != self.sel
                    && !cache
                        .clips
                        .contains_key(&self.songs[self.filter[pos]].audio)
            })
            .min_by_key(|&pos| {
                (
                    pos < top || pos >= top + browser::ROWS,
                    pos.abs_diff(cache.focus),
                )
            });
        if let Some(pos) = candidate {
            cache.request(&self.songs[self.filter[pos]]);
        }
    }
}
