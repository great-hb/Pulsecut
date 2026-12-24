//! The Songs page in Settings. Finds installed song folders and opens another one.
use super::*;
use crate::library::{self, Folder};
use std::sync::mpsc::TryRecvError;

const TOP: f32 = 104.;
const STEP: f32 = 88.;
const SHOWN: usize = 5;

#[derive(Default)]
pub(in crate::app) struct Folders {
    pub(in crate::app) scroll: Scroll,
    /// The folder being read. The current songs stay until it succeeds.
    pub(in crate::app) opening: Option<PathBuf>,
    pub(in crate::app) list: Vec<Folder>,
    note: String,
    find: Option<Receiver<Vec<Folder>>>,
    pick: Option<Receiver<Option<PathBuf>>>,
}
impl App {
    pub(in crate::app) fn show_folders(&mut self) {
        self.page = Page::Songs;
        self.folders.note.clear();
        let current = self.discover.root.clone();
        let (send, recv) = mpsc::channel();
        // A sleeping drive can take seconds to answer.
        thread::spawn(move || send.send(library::folders(&current)));
        self.folders.find = Some(recv);
    }
    pub(in crate::app) fn browse_folder(&mut self) {
        if self.folders.pick.is_some() {
            return;
        }
        self.folders.note.clear();
        let (send, recv) = mpsc::channel();
        thread::spawn(move || send.send(library::pick_folder()));
        self.folders.pick = Some(recv);
    }
    pub(in crate::app) fn choose_folder(&mut self, i: usize) {
        if let Some(folder) = self.folders.list.get(i) {
            self.open_folder(folder.path.clone());
        }
    }
    fn open_folder(&mut self, path: PathBuf) {
        self.folders.note.clear();
        self.loading = Some(Self::scan_levels(path.clone()));
        self.folders.opening = Some(path);
    }
    pub(in crate::app) fn folder_tasks(&mut self) {
        if let Some(list) = self.folders.find.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.folders.find = None;
            self.folders.list = list;
        }
        match self.folders.pick.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(path)) => {
                self.folders.pick = None;
                if let Some(path) = path {
                    self.open_folder(library::levels_in(path));
                }
            }
            Some(Err(TryRecvError::Disconnected)) => self.folders.pick = None,
            _ => {}
        }
    }
    /// A new folder waits for a run or a download to finish.
    pub(in crate::app) fn folder_waits(&self) -> bool {
        self.folders.opening.is_some()
            && (!matches!(self.page, Page::Library | Page::Songs) || self.discover.busy())
    }
    pub(in crate::app) fn folder_opened(&mut self) {
        let Some(path) = self.folders.opening.take() else {
            return;
        };
        self.discover = discover::Discover::new(path.clone());
        self.prefs.levels = Some(path);
        self.save_prefs();
        self.query.clear();
        self.favorites_only = false;
        self.library.filters = Default::default();
        self.library.drawer = None;
        if self.page == Page::Songs {
            self.page = Page::Library;
        }
    }
    /// Returns false when the failed folder was not a new choice.
    pub(in crate::app) fn folder_failed(&mut self) -> bool {
        let Some(path) = self.folders.opening.take() else {
            return false;
        };
        self.folders.note = format!("No songs found in {}", path.display());
        true
    }
    pub(in crate::app) fn folders_menu(&mut self, b: &mut Button<'_>) {
        let f = &mut self.folders;
        let d = &mut self.draw;
        settings_header(d, b, 2);
        let current = f.opening.as_ref().unwrap_or(&self.discover.root);
        for i in f.scroll.fit(f.list.len(), SHOWN, TOP, STEP) {
            let Some([y, high, height]) = f.scroll.row(i, 76.) else {
                continue;
            };
            let folder = &f.list[i];
            let active = folder.path == *current;
            b(
                d,
                76.,
                high,
                1044.,
                height,
                "",
                active,
                Action::ChooseFolder(i),
            );
            f.scroll.clip(d, y, 76., |d| {
                let color = if active { GREEN } else { WHITE };
                line(d, 100., y + 12., 25., 900., color, &folder.name);
                let path = folder.path.display().to_string();
                line(d, 100., y + 45., 18., 900., MUTED, &path);
                if active {
                    Icon::Check.draw(d, 1084., y + 38., 27., GREEN);
                }
            });
        }
        f.scroll.bar(d, b);
        let picking = f.pick.is_some();
        let (note, color) = if picking {
            ("Choose a folder in the window on your desktop", WHITE)
        } else if f.opening.is_some() {
            ("Loading songs…", WHITE)
        } else if f.note.is_empty() {
            (
                "Pick a CustomLevels folder, a Beat Saber folder or any folder of songs",
                MUTED,
            )
        } else {
            (f.note.as_str(), WARN)
        };
        line(d, 76., 598., 20., 720., color, note);
        let action = if picking {
            Action::None
        } else {
            Action::BrowseFolder
        };
        b(d, 820., 578., 300., 64., "Browse", false, action);
    }
}
