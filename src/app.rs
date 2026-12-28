use crate::{
    audio::{self, Audio},
    camera::{self, Camera},
    controllers::{self, Edit, Editor},
    draw::*,
    game::{Game, Mods},
    hsv::Profile,
    library::{self, Board, Picker},
    map::{self, Chart, Song},
    math::{Pose, V},
    scene::*,
};
use crate::{
    hub::{self, Hub},
    replay::Outcome,
    replay::{self, Capture, Movie},
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant, SystemTime},
};
use winapi::um::winuser::*;
mod browser;
mod feedback;
mod hud_editor;
mod keyboard;
mod lanes;
mod previews;
mod scores;
mod view;
#[derive(Clone, Copy, PartialEq)]
enum Equipment {
    Saber,
    Hsv,
}
use browser::{recording_path, Preferences, Section, Setting};
use keyboard::{Input, Key, Keyboard};
use scores::ScoreAction;

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Library,
    Options,
    Equipment(Equipment),
    Songs,
    Controllers,
    Hub,
    Exit,
    Playing,
    Paused,
    Results,
}
#[derive(Clone, Copy)]
enum Track {
    /// The lower limit of a range and the place of its handle.
    Range(usize, f32),
    Catalog(usize),
    Color(usize),
    Music,
    Hits,
    Practice,
    Bpm,
    Njs,
    Jump,
    Replay,
}
/// A slider held by the pointer.
#[derive(Clone, Copy)]
struct Slider {
    track: Track,
    page: Page,
    x: f32,
    width: f32,
    /// It changed a setting that is not in the settings file yet.
    unsaved: bool,
}
#[derive(Clone, Copy)]
enum Action {
    /// Open practice settings at the position of the paused run.
    PracticeHere,
    Discover(&'static str, usize),
    Track(Track, f32),
    Adjust(browser::Adjust),
    Wing(browser::Wing),
    Scroll(i32),
    Locate,
    Board(usize),
    RefreshBoard,
    BoardRail(f32),
    Options(Section),
    Set(Setting),
    ResetView,
    Calibrate(view::Axis),
    RestoreView,
    ResetMods,
    Favorite,
    OnlyFavorites,
    Library(browser::BrowseAction),
    Sort(usize),
    SortMenu,
    ChooseSort(usize),
    CloseSort,
    Reverse,
    Rail(f32),
    SortRail(f32),
    ChartRail(f32),
    Shuffle,
    Mode(usize),
    Preview,
    Input(Input),
    Key(Key),
    ClearSearch,
    Score(ScoreAction),
    None,
    Controllers,
    Tweak(Edit),
    Tab(usize),
    Refresh,
    ReplayScope(bool),
    ReplaySource(usize),
    ReplayOrder(bool),
    ClearReplaySearch,
    ChartReplays,
    Watch(usize),
    WatchLocal(usize),
    WatchLast,
    ExitMenu,

    Record,
    Scrub(i32),
    Rate,
    View,
    Style,
    Song(usize),
    Diff(usize),
    Mod(usize),
    ModChoice(usize, usize),
    Start,
    Back,
    Pause,
    Equipment(Equipment),
    ChooseFile(usize),
    SongFolders,
    ChooseFolder(usize),
    BrowseFolder,
    Seek(i32),
    Smooth,
    Smoothing(u8),
    Mirror,
    Offset(i32),
    Step(i32),
    Quit,
}
#[derive(Default)]
pub struct Control {
    pub touch: [bool; 2],
    pub held: [bool; 2],
    pub grips: [Option<Pose>; 2],
    pub grip_tracked: [bool; 2],
    pub head_tracked: bool,
    pub stick_hand: usize,
    pub stick: [f32; 2],
    pub select: [bool; 2],
    pub back: bool,
    pub dx: i32,
    pub dy: i32,
    pub scroll: f32,
}
// One missing controller keeps its previous pose while the other is
// active. Preserve the tracking origin and do not invent an initial pose.
// Both unavailable still triggers the existing VR safety pause.
#[derive(Default)]
struct LastBlades([Option<Pose>; 2]);

impl LastBlades {
    fn update(&mut self, current: [Option<Pose>; 2]) -> Option<[Option<Pose>; 2]> {
        if current.iter().all(Option::is_none) {
            return None;
        }
        for (last, active) in self.0.iter_mut().zip(current) {
            if active.is_some() {
                *last = active;
            }
        }
        Some(self.0)
    }
}

#[test]
fn vr_single_hand_tracking_gap_respects_previous_pose_and_pause() {
    let mut saved = LastBlades::default();
    let left = Some(Pose {
        p: V(-0.2, 1.3, 0.),
        ..Pose::default()
    });
    let right = Some(Pose {
        p: V(0.3, 1.1, 0.),
        ..Pose::default()
    });
    assert!(saved.update([None, None]).is_none());
    assert!(saved.update([left, None]).unwrap()[1].is_none());
    let both = saved.update([None, right]).unwrap();
    assert_eq!(both[0].unwrap().p, left.unwrap().p);
    assert_eq!(both[1].unwrap().p, right.unwrap().p);
    assert!(saved.update([None, None]).is_none());
    assert!(LastBlades::default().update([None, right]).unwrap()[0].is_none());
}

type ChartTask = (
    Song,
    usize,
    Option<f32>,
    map::lanes::Rules,
    Sender<Result<(Chart, f32)>>,
);
pub struct App {
    device: crate::xr::Device,
    pub interactive: bool,
    pub feedback: feedback::Feedback,
    prefs: Preferences,
    section: Section,
    from_options: bool,
    menu_height: Option<f32>,
    menu_eye: f32,
    reset_view: Option<view::Reset>,
    tip_capture: view::TipCapture,
    pub restore_floor: bool,
    covers: crate::covers::Covers,
    favorites_only: bool,
    sort: usize,
    sort_data: browser::SortData,
    descending: bool,
    library: browser::Library,
    wide_frame: bool,
    resume_at: Option<Instant>,
    trails: trails::Trails,
    preview_audio: Option<Audio>,
    /// Library clips stay quieter than a music test, even while its slider moves.
    preview_scale: f32,
    preview_cache: previews::Cache,
    preview_pending: bool,
    hits: Option<audio::HitFeedback>,
    sound_status: String,
    peak: f32,
    keyboard: Option<Keyboard>,
    pointer_hand: usize,
    /// Which hands point at something in the menu.
    pointing: [bool; 2],
    held_control: Option<(usize, [f32; 4], Instant)>,
    menu_frame: bool,
    boards: scores::Boards,
    pub draw: Draw,
    page: Page,
    controllers: Editor,
    last_blades: LastBlades,
    songs: Vec<Song>,
    filter: Vec<usize>,
    discover: browser::discover::Discover,
    query: String,
    sel: usize,
    diff: usize,
    loading: Option<Receiver<Result<(Vec<Song>, browser::SortData, Board)>>>,
    decoder: previews::Decoder,
    start_pending: bool,
    charts: Sender<ChartTask>,
    loading_chart: Option<Receiver<Result<(Chart, f32)>>>,
    // Shown on the Play button when the selected chart cannot be played.
    chart_issue: &'static str,
    pcm: Option<std::sync::Arc<Vec<u8>>>,
    chart: Option<Chart>,
    placement: (Option<f32>, f32, bool),
    height_tracker: Option<crate::map::HeightTracker>,
    /// Updates left before the song starts.
    opening: u8,
    profile: Profile,
    saber: Picker,
    hsv: Picker,
    picker_list: browser::Scroll,
    open_list: Option<browser::AudioList>,
    folders: browser::Folders,
    board: Board,
    rows: Vec<Value>,
    error: String,
    audio: Option<Audio>,
    game: Option<Game>,
    duration: f32,
    time: f32,
    start: i32,
    training: bool,
    original: Option<Chart>,
    practice: std::collections::HashMap<(usize, usize), (i32, f32, f32)>,
    preview_after: Option<Instant>,
    hud_editor: Option<Box<hud_editor::Session>>,
    editor_frame: bool,
    lanes: Option<lanes::Lanes>,
    lanes_frame: bool,
    skip_ready: bool,
    slider: Option<Slider>,
    cam: Camera,
    pub running: bool,
    vr: bool,
    view: Pose,
    last: Instant,

    paused_at: Option<(Instant, SystemTime)>,
    hub: Hub,
    record: bool,
    recording_dir: PathBuf,
    capture: Option<Capture>,
    recordings: browser::Recordings,
    last_recording: Option<PathBuf>,
    replay_origin: Option<Page>,
    // Keep the original score and chart intact across seeks and replay restarts.
    before_movie: Option<(Chart, Option<Game>, Value)>,
    movie: Option<Movie>,
    pending_movie: Option<Movie>,
    embedded: bool,
    review: Value,
}
// Solo ResumeFromPause finishes one 60 Hz frame after the ring empties.
const RESUME_SECONDS: f32 = 61. / 60.;
/// Beat Saber spends a few updates at time zero before the song starts. On
/// 1.44.1 there are usually five.
const OPENING: u8 = 5;
impl App {
    /// The scrolling list on pages outside the song browser.
    fn list(&mut self) -> Option<&mut browser::Scroll> {
        match self.page {
            Page::Equipment(_) => Some(&mut self.picker_list),
            Page::Songs => Some(&mut self.folders.scroll),
            Page::Options if self.open_list.is_some() => Some(&mut self.picker_list),
            Page::Hub if self.boards.in_detail() => Some(&mut self.boards.scroll),
            Page::Hub if self.hub.tab == hub::REPLAYS => Some(&mut self.recordings.scroll),
            _ => None,
        }
    }
    fn picker(&self, kind: Equipment) -> &Picker {
        match kind {
            Equipment::Saber => &self.saber,
            Equipment::Hsv => &self.hsv,
        }
    }
    pub fn new(
        root: PathBuf,
        saber: Option<PathBuf>,
        hsv: Option<PathBuf>,
        vr: bool,
    ) -> Result<Self> {
        let placement = library::placement();
        let (charts, jobs) = mpsc::channel::<ChartTask>();
        thread::spawn(move || {
            while let Ok(mut job) = jobs.recv() {
                // Skip intermediate difficulties when a stick is held. Each
                // request has its own receiver, so stale charts cannot win.
                for newer in jobs.try_iter() {
                    job = newer;
                }
                let (song, diff, half, rules, reply) = job;
                let chart = map::load_for(&song, diff, rules).map(|mut c| {
                    c.place(half, |_| placement.1);
                    let peak = c.peak_nps(1.);
                    (c, peak)
                });
                let _ = reply.send(chart);
            }
        });
        let prefs = Preferences::load(vr);
        let fixed = std::env::args_os().any(|arg| arg == "--levels");
        let saved = prefs.levels.clone().filter(|p| !fixed && p.is_dir());
        let root = saved.unwrap_or(root);
        let discover = browser::discover::Discover::new(root.clone());
        let recv = Self::scan_levels(root);
        let saber = Picker::open(
            saber,
            prefs.saber_folder.as_deref(),
            library::SABERS,
            "saber",
            prefs.saber_file.as_deref(),
        );
        let hsv = Picker::open(
            hsv,
            prefs.hsv_folder.as_deref(),
            library::PROFILES,
            "json",
            prefs.hsv_file.as_deref(),
        );
        let mut a = Self {
            interactive: true,
            feedback: Default::default(),
            prefs,
            section: Section::Audio,
            from_options: false,
            menu_height: None,
            menu_eye: 1.62,
            reset_view: None,
            tip_capture: Default::default(),
            restore_floor: false,
            covers: Default::default(),
            favorites_only: false,
            sort: 0,
            sort_data: Default::default(),
            descending: false,
            library: Default::default(),
            wide_frame: false,
            resume_at: None,
            trails: Default::default(),
            preview_audio: None,
            preview_scale: 1.,
            preview_cache: Default::default(),
            preview_pending: false,
            hits: None,
            sound_status: String::new(),
            peak: 0.,
            keyboard: None,
            pointer_hand: 1,
            pointing: [false; 2],
            held_control: None,
            menu_frame: true,
            boards: Default::default(),
            draw: Draw::new()?,
            page: Page::Library,
            last_blades: LastBlades::default(),
            controllers: Editor::new(controllers::destination()?),
            songs: vec![],
            filter: vec![],
            query: String::new(),
            sel: 0,
            diff: 0,
            discover,
            loading: Some(recv),
            decoder: previews::Decoder::new(),
            start_pending: false,
            pcm: None,
            chart: None,
            charts,
            loading_chart: None,
            chart_issue: "",
            placement,
            height_tracker: None,
            opening: 0,
            profile: Profile::default(),
            saber,
            hsv,
            board: Board::default(),
            rows: vec![],
            error: String::new(),
            audio: None,
            game: None,
            duration: 0.,
            time: 0.,
            start: 0,
            training: false,
            original: None,
            practice: Default::default(),
            preview_after: None,
            hud_editor: None,
            editor_frame: false,
            lanes: None,
            lanes_frame: false,
            skip_ready: false,
            slider: None,
            cam: Camera::default(),
            running: true,
            vr,
            device: Default::default(),
            view: Pose::default(),
            last: Instant::now(),

            paused_at: None,
            hub: Hub::default(),
            record: true,
            recording_dir: PathBuf::from(replay::STORE),
            capture: None,
            recordings: Default::default(),
            picker_list: Default::default(),
            open_list: None,
            folders: Default::default(),
            last_recording: None,
            replay_origin: None,
            before_movie: None,
            movie: None,
            pending_movie: None,
            embedded: true,
            review: Value::Null,
        };
        a.draw.hud.apply(&a.prefs.hud);
        a.draw.note_scale = a.prefs.note_size as f32 * 0.01;
        a.prefs.colors.apply(&mut a.draw);
        a.draw.samples = a.prefs.samples;
        a.import_saber();
        if !a.prefs.trail_override
            || a.prefs
                .saber_file
                .as_deref()
                .filter(|p| !p.as_os_str().is_empty())
                != a.saber.current()
        {
            a.apply_model_trail();
        }
        a.import_hsv();
        Ok(a)
    }
    fn import_saber(&mut self) {
        if let Err(e) = self
            .draw
            .saber(self.saber.current(), &self.prefs.model.saber)
        {
            self.error = format!("Saber import failed. {e:#}");
            eprintln!("{}", self.error);
            self.saber.index = 0;
        }
    }
    fn apply_model_trail(&mut self) {
        let t = &mut self.prefs.model.trail;
        let d = crate::saber_settings::TrailSettings::default();
        (t.length, t.width) = self.draw.model_trail.unwrap_or((d.length, d.width));
        self.trails.clear();
    }
    fn import_hsv(&mut self) {
        self.profile = Profile::default();
        if let Some(path) = self.hsv.current() {
            match Profile::load(path) {
                Ok(p) => self.profile = p,
                Err(e) => {
                    self.error = format!("HSV import failed. {e:#}");
                    eprintln!("{}", self.error);
                    self.hsv.index = 0;
                }
            }
        }
    }
    fn build_filter(&mut self) {
        let q = self.query.to_lowercase();
        self.filter = self
            .songs
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                if !self.sort_data.accepts(i, s, &self.library.filters) {
                    return None;
                }
                if self.favorites_only && !self.prefs.favorites.contains(&s.audio) {
                    return None;
                }
                if q.is_empty() {
                    return Some(i);
                }
                let title = format!(
                    "{} {} {} {}",
                    s.title,
                    s.artist,
                    s.diffs
                        .iter()
                        .map(|d| d.mapper.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                    s.audio.parent()?.file_name()?.to_string_lossy()
                )
                .to_lowercase();
                q.split_whitespace()
                    .all(|word| title.contains(word))
                    .then_some(i)
            })
            .collect();
        self.sort_songs();
    }
    fn refilter(&mut self) {
        self.build_filter();
        self.library.top = 0.;
        self.select(0);
    }
    fn select(&mut self, sel: usize) {
        self.start_pending = false;
        self.preview_audio = None;
        self.preview_cache.tail = None;
        self.preview_pending = self.prefs.previews;
        self.sel = sel;
        self.library.reveal(sel, self.filter.len());
        self.start = 0;
        self.chart = None;
        self.loading_chart = None;
        self.pcm = None;
        self.duration = 0.;
        self.rows.clear();
        if !self.error.starts_with("Saber") && !self.error.starts_with("HSV") {
            self.error.clear();
        }
        let Some(&idx) = self.filter.get(sel) else {
            return;
        };
        let song = &self.songs[idx];
        self.diff =
            browser::SortData::preferred(song, &self.library.filters, &self.prefs.last_chart);
        if let Some((j, _)) = self.sort_data.accuracy_row(sel) {
            self.diff = j;
        }
        if let Some(pcm) = self.decoder.select(&song.audio) {
            self.duration = audio::seconds(&pcm);
            self.pcm = Some(pcm.into());
        }
        self.read_chart();
    }
    fn read_chart(&mut self) {
        self.training = false;
        self.original = None;
        self.start = 0;
        self.start_pending = false;
        self.library.changed();
        self.chart = None;
        self.loading_chart = None;
        self.peak = 0.;
        if self.error.starts_with("Chart: ") {
            self.error.clear();
        }
        let Some(&idx) = self.filter.get(self.sel) else {
            return;
        };
        let song = &self.songs[idx];
        self.rows = self.board.top(&song.diffs[self.diff].file);
        self.request_chart();
    }
    fn request_chart(&mut self) {
        self.original = None;
        self.chart = None;
        self.loading_chart = None;
        let Some(&idx) = self.filter.get(self.sel) else {
            return;
        };
        let song = &self.songs[idx];
        let (tx, rx) = mpsc::channel();
        self.loading_chart = Some(rx);
        let half = self.prefs.jump_half(
            self.prefs.mods.rate(),
            song.diffs[self.diff].speed,
            self.placement.0,
        );
        let _ = self.charts.send((
            song.clone(),
            self.diff,
            half,
            self.prefs.rules(song, self.diff),
            tx,
        ));
    }
    fn scan_levels(root: PathBuf) -> Receiver<Result<(Vec<Song>, browser::SortData, Board)>> {
        let (send, recv) = mpsc::channel();
        thread::spawn(move || {
            let _ = send.send(library::songs(&root).map(|songs| {
                let mut data = browser::SortData::load(&songs);
                let board = Board::load(
                    &songs,
                    "pulsecut-scores.jsonl".into(),
                    Path::new(replay::STORE),
                );
                data.local_history(&songs, &board);
                (songs, data, board)
            }));
        });
        recv
    }
    fn tasks(&mut self) {
        self.discover_poll();
        self.folder_tasks();
        let loading = self.loading.as_ref().filter(|_| !self.folder_waits());
        if let Some(result) = loading.and_then(|rx| rx.try_recv().ok()) {
            self.loading = None;
            match result {
                Ok((songs, data, board)) => {
                    self.board = board;
                    (self.sort, self.descending) =
                        self.prefs.order.or(data.initial).unwrap_or((6, false));
                    self.sort_data = data;
                    self.songs = songs;
                    self.practice.clear();
                    self.folder_opened();
                    self.refilter()
                }
                Err(_) if self.folder_failed() => {}
                Err(e) => self.error = format!("{e:#}"),
            }
        }
        if let Some(rx) = &self.loading_chart {
            let result = match rx.try_recv() {
                Ok(v) => Some(v),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("Chart worker stopped")))
                }
            };
            if let Some(result) = result {
                self.loading_chart = None;
                match result {
                    Ok((c, peak)) => {
                        self.chart = Some(c);
                        self.peak = peak;
                    }
                    Err(e) => {
                        self.error = format!("Chart: {e:#}");
                        self.chart_issue = ["Light show", "Empty chart", "Unsupported chart"]
                            .into_iter()
                            .find(|k| e.to_string().starts_with(k))
                            .unwrap_or("Chart error");
                        if self.pending_movie.take().is_some() {
                            self.hub.status = self.error.clone();
                        }
                    }
                }
            }
        }
        let selected = self.filter.get(self.sel).copied();
        if let Some(result) = self
            .decoder
            .poll(selected.map(|idx| self.songs[idx].audio.as_path()))
        {
            match result {
                Ok(bytes) => {
                    if let Some((id, at, len)) = self.preview_cache.tail.take() {
                        if Some(id) == selected {
                            if let Some(a) = self.preview_audio.as_mut() {
                                a.extend_preview(&bytes, at, len);
                            }
                        }
                    }
                    self.duration = audio::seconds(&bytes);
                    self.pcm = Some(bytes.into())
                }
                Err(e) => {
                    self.error = format!("{e:#}");
                    if self.pending_movie.take().is_some() {
                        self.hub.status = self.error.clone()
                    }
                }
            }
        }
    }
    fn can_start(&self) -> bool {
        (self.chart.is_some() || self.loading_chart.is_some())
            && (self.pcm.is_some() || self.decoder.loading())
    }
    pub fn ready(&self) -> bool {
        self.pcm.is_some() && self.chart.is_some()
    }
    pub fn status(&self) -> &str {
        &self.error
    }
    pub fn preview(&mut self, time: f32) {
        self.menu_frame = false;
        let c = self.chart.as_ref().unwrap();
        let mut m = self.prefs.mods;
        m.auto = true;
        let mut g = Game::new(c, m, 0.).with_visuals();
        let t = if time < 0. {
            c.notes.first().map_or(0., |n| n.t + 0.2)
        } else {
            time
        };
        for frame in (0..=125).rev() {
            g.tick(
                c,
                (t - frame as f32 / 120.).max(0.),
                [None; 2],
                V(0., 1.5, 0.47),
            );
        }
        self.draw.clear();
        play(
            &mut self.draw,
            c,
            &g,
            t,
            self.duration,
            [None; 2],
            &self.profile,
            false,
        );
        self.page = Page::Playing;
        let front = Pose {
            p: V(0., 1.5, 0.47),
            ..Pose::default()
        };
        self.view = camera::turned(front, g.heading.angle);
    }
    // Time a repeatable workload independently of decoding, v-sync and device refresh.
    pub fn benchmark(&mut self, w: &Window, preview: Option<f32>) {
        self.menu_frame = false;
        self.page = Page::Playing;
        let c = self.chart.as_ref().unwrap();
        let begin = preview.unwrap_or_else(|| c.notes.first().map_or(0., |n| n.t));
        // Headset eyes at a Quest 3's default per-eye resolution and field of
        // view. The second pass renders both eyes and the desktop mirror, as
        // the XR loop does with the mirror enabled.
        let (eye_w, eye_h) = (2064, 2208);
        let fovs = [[-0.94, 0.70, -0.87, 0.77], [-0.70, 0.94, -0.87, 0.77]];
        let mut stereo = crate::draw::msaa::StereoBench::new(eye_w, eye_h);
        println!(
            "{} at {}x{} | {} | {} notes, MSAA {} | no present, audio or XR runtime",
            w.renderer(),
            w.w,
            w.h,
            self.songs[self.filter[self.sel]].title,
            if self.draw.notes.enabled() {
                "GPU"
            } else {
                "CPU"
            },
            self.draw.samples
        );
        for vr in [false, true] {
            if vr && stereo.is_none() {
                println!("Headset pass skipped: offscreen eye targets are unavailable");
                break;
            }
            let mut g = Game::new(
                c,
                Mods {
                    auto: true,
                    ..self.prefs.mods
                },
                preview.unwrap_or(0.),
            )
            .with_visuals();
            let mut start = Instant::now();
            let (mut scene, mut submit) = (Duration::ZERO, Duration::ZERO);
            let mut counts = [0usize; 5];
            for i in 0..660 {
                if i == 60 {
                    w.finish();
                    if let Some(s) = stereo.as_mut() {
                        s.take_gpu_ms();
                    }
                    start = Instant::now();
                    (scene, submit) = (Duration::ZERO, Duration::ZERO);
                    counts = [0; 5];
                }
                let time = begin + i as f32 / 120.;
                let (head, hands) = camera::desktop(
                    (
                        600. + 300. * (time * 5.).sin(),
                        350. + 250. * (time * 4.).cos(),
                    ),
                    [true, true],
                );
                self.view = self.cam.sample(head, time, 1. / 120., 4.);
                g.tick(c, time, hands, head.p);
                let built = Instant::now();
                self.draw.clear();
                play(
                    &mut self.draw,
                    c,
                    &g,
                    time,
                    self.duration,
                    hands,
                    &self.profile,
                    false,
                );
                if self.prefs.trails {
                    self.trails.draw_with(
                        &mut self.draw,
                        hands,
                        time,
                        self.prefs.mods.rate(),
                        &self.prefs.model,
                    );
                }
                let submitted = Instant::now();
                scene += submitted - built;
                if let Some(s) = stereo.as_mut() {
                    s.begin_frame();
                }
                if let (true, Some(s)) = (vr, stereo.as_ref()) {
                    for (eye, fov) in fovs.into_iter().enumerate() {
                        s.bind_eye(eye);
                        let pose = Pose {
                            p: head.point(V(if eye == 0 { -0.032 } else { 0.032 }, 0., 0.)),
                            ..head
                        };
                        self.draw
                            .render_to(pose, fov, eye_w, eye_h, s.destination(eye));
                    }
                    s.unbind();
                }
                self.desktop(w);
                if let Some(s) = stereo.as_mut() {
                    s.end_frame();
                }
                submit += submitted.elapsed();
                for (total, n) in counts.iter_mut().zip(self.draw.vertex_counts()) {
                    *total += n;
                }
            }
            w.finish();
            let seconds = start.elapsed().as_secs_f64();
            let gpu = stereo.as_mut().map_or(f64::NAN, |s| s.take_gpu_ms());
            println!(
                "{}: {:.3} ms/frame, {:.0} frames/s | CPU scene {:.3} ms, CPU GL submit {:.3} ms, GPU {:.3} ms",
                if vr {
                    format!("Headset 2x{eye_w}x{eye_h} + mirror")
                } else {
                    "Desktop window".to_string()
                },
                seconds * 1000. / 600.,
                600. / seconds,
                scene.as_secs_f64() * 1000. / 600.,
                submit.as_secs_f64() * 1000. / 600.,
                gpu,
            );
            if !vr {
                println!(
                    "Vertices per frame: solid {}, wall faces {}, dots {}, additive {}, text {}",
                    counts[0] / 600,
                    counts[1] / 600,
                    counts[2] / 600,
                    counts[3] / 600,
                    counts[4] / 600,
                );
            }
        }
    }
    fn review_run(&mut self, end: Outcome) {
        let Some(g) = self.game.as_ref() else { return };
        let song = &self.songs[self.filter[self.sel]];
        let d = &song.diffs[self.diff];
        let hash = if let Some(id) = song.built_in_id() {
            id.to_owned()
        } else if self.capture.is_some() {
            d.file
                .parent()
                .and_then(|p| hub::chart_hash(p).ok())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut bsor = None;
        let file = self.capture.take().and_then(|mut c| {
            c.set_hash(&hash);
            if self.vr && self.movie.is_none() && !self.prefs.mods.auto {
                if let Some((at, start)) = self.paused_at {
                    c.record_pause(self.time, at.elapsed(), start);
                }
                if matches!(end, Outcome::Clear | Outcome::Fail) {
                    if let Some(run) = c.local_run(g, self.chart.as_ref().unwrap(), end, self.time)
                    {
                        if !run.notes.is_empty() && !hash.is_empty() {
                            bsor = Some(run.bsor());
                        }
                    }
                }
            }
            match c.save(&self.recording_dir, g.score.raw, g.failed()) {
                Ok(path) => {
                    if let Some(result) = bsor {
                        let dest = path.with_extension("bsor");
                        if let Err(error) = result.and_then(|bytes| {
                            std::fs::write(&dest, bytes)?;
                            Ok(())
                        }) {
                            self.error = format!("Saved PCUT only. BSOR export failed. {error}");
                        }
                    }
                    self.hub.files = None;
                    Some(path)
                }
                Err(e) => {
                    self.error = format!("Recording failed. {e}");
                    None
                }
            }
        });
        self.review = serde_json::json!({
"format":"pulsecut.review.1","base":g.score.raw,"adjusted":g.score.adjusted(g.m),"combo":g.score.best,
"badCuts":g.score.bad,"misses":g.score.missed,"bombs":g.score.hazards,"walls":g.score.walls,
"practice":self.training || self.start!=0,"playback":self.movie.is_some(),"autoplay":g.m.auto,"vr":self.vr,
"hash":hash,"label":d.label,"endSongTime":self.time,"modifiers":g.m.labels(),
"energy":g.score.energy,"end":format!("{end:?}")});
        if self.movie.is_some() {
            return;
        }
        self.last_recording = file.clone();
        if let Some(p) = file {
            if let Err(e) = std::fs::write(p.with_extension("review.json"), self.review.to_string())
            {
                self.error = format!("Could not save local results. {e}");
            }
        }
    }
    pub fn show_hub(&mut self, tab: usize, page: usize) {
        if tab <= hub::HB {
            // Command-line board requests select the same library panel as a click.
            self.page = Page::Library;
            self.boards.close();
            self.prefs.board = tab;
            self.library.changed();
            if tab > 0 && !self.filter.is_empty() {
                self.request_side_board(tab);
                self.library.keep_board();
            }
        } else {
            self.load_page(tab, page, true)
        }
    }
    fn load_page(&mut self, tab: usize, page: usize, seek: bool) {
        // Changing views must never block on a background score request.
        if matches!(self.page, Page::Library | Page::Results | Page::Options) {
            self.hub.reset();
        }
        if self.pending_movie.is_some() || self.hub.busy() {
            return;
        }
        let diff = self
            .filter
            .get(self.sel)
            .map(|&i| &self.songs[i].diffs[self.diff]);
        if tab == hub::REPLAYS && seek {
            self.recordings = Default::default();
        }
        self.boards.prepare(tab);
        self.page = Page::Hub;
        self.hub.load(
            tab,
            page,
            diff.and_then(|d| d.file.parent())
                .unwrap_or(Path::new("."))
                .to_owned(),
            diff.map_or_else(String::new, |d| d.label.clone()),
            Value::Null,
        );
    }
    pub fn hub_ready(&self) -> bool {
        (self.page == Page::Hub
            || self.page == Page::Library
                && self.library.pending.is_none()
                && self.hub.tab == self.prefs.board)
            && self.pending_movie.is_none()
            && !self.hub.busy()
            && !self.boards.loading_images()
    }
    pub fn loading_covers(&self) -> bool {
        self.covers.loading()
    }
    pub fn board_status(&self) -> &str {
        &self.hub.status
    }
    fn begin_watch(&mut self) {
        self.replay_origin = Some(self.page);
        self.preview_audio = None;
        self.preview_pending = false;
        self.page = Page::Hub;
    }
    fn watch_file(&mut self, path: PathBuf) {
        // A public board may still be loading when a short song ends.
        if self.hub.busy() {
            self.hub.cancel_view();
            self.library.changed();
        }
        self.begin_watch();
        self.hub.task("Opening replay…", move || {
            Ok(hub::Output::Watch(Movie::load(&path)?))
        });
    }
    fn close_replay(&mut self) {
        self.hub.cancel_view();
        self.pending_movie = None;
        if let Some((chart, game, review)) = self.before_movie.take() {
            self.chart = Some(chart);
            self.game = game;
            self.review = review;
        }
        self.restore_selection();
        self.page = match self.replay_origin.take() {
            Some(Page::Hub) => Page::Hub,
            Some(Page::Results) if self.game.is_some() => Page::Results,
            _ => Page::Library,
        };
        if self.page == Page::Library
            && self.hub.tab == self.prefs.board
            && self.hub.board.is_object()
        {
            self.library.keep_board();
        }
    }
    pub fn queue_movie(&mut self, movie: Movie) -> Result<()> {
        let selected = self.filter.get(self.sel).map(|i| (*i, self.diff));
        let (i, j) = movie.locate(&self.songs, selected)?;
        if selected != Some((i, j)) {
            self.recordings.bookmark(
                self.sel,
                self.diff,
                self.library.top,
                self.start,
                &self.query,
                self.favorites_only,
            );
            self.query.clear();
            self.favorites_only = false;
            self.filter = (0..self.songs.len()).collect();
            self.sort_songs();
            let position = self
                .filter
                .iter()
                .position(|&id| id == i)
                .context("Replay song unavailable")?;
            self.select(position);
            self.preview_pending = false;
            self.diff = j;
            self.read_chart();
        }
        if self.loading_chart.is_none() {
            self.chart.as_ref().context("This chart cannot be played")?;
        }
        self.hub.status = "Loading chart and audio…".into();
        self.pending_movie = Some(movie);
        self.page = Page::Hub;
        Ok(())
    }
    fn play_movie(&mut self, m: Movie) -> Result<()> {
        let idx = *self.filter.get(self.sel).context("Missing replay chart")?;
        let replay_chart = m.load_chart(&self.songs[idx], self.diff)?;
        let original = self
            .chart
            .replace(replay_chart)
            .context("Missing original chart")?;
        self.before_movie = Some((original, self.game.take(), self.review.take()));
        self.capture = None;
        self.height_tracker = None;
        self.movie = Some(m);
        self.embedded = true;
        if let Err(e) = self.start() {
            self.movie = None;
            return Err(e);
        }
        self.hub.status.clear();
        self.keyboard = None;
        Ok(())
    }
    fn seek_movie(&mut self, target: f32) -> Result<()> {
        let m = self.movie.as_mut().context("No replay selected")?;
        let c = self.chart.as_mut().context("Missing chart")?;
        let data = self.pcm.as_ref().context("Waiting for song")?;
        let t = target.clamp(
            m.start,
            (m.end() - 0.1).min(self.duration - 0.1).max(m.start),
        );
        let mut game = m.viewer(c)?;
        let offset = if target == m.start {
            m.start
        } else {
            (t - m.offset).max(0.)
        };
        let t = offset + m.offset;
        m.view_step(c, &mut game, t);
        self.audio = None;
        self.preview_audio = None;
        self.preview_pending = false;
        self.trails.clear();
        self.feedback.skip(&game);
        let a = match Audio::play_with_settings(
            data.clone(),
            offset,
            m.mods.rate() * m.speed,
            &self.prefs.sound,
        ) {
            Ok(a) => a,
            Err(e) => {
                if self.page == Page::Playing || self.page == Page::Paused {
                    self.page = Page::Results;
                }
                return Err(e);
            }
        };
        self.sound_status = a.route_name().to_owned();
        self.audio = Some(a);
        self.game = Some(game);
        self.time = t;
        self.page = Page::Playing;
        self.paused_at = None;
        self.cam.reset();
        self.error.clear();
        Ok(())
    }
    pub fn watching(&self) -> bool {
        self.movie.is_some() && self.page == Page::Playing
    }
    pub fn movie_snapshot(&mut self, t: f32) -> Result<()> {
        let m = self.movie.as_mut().context("No replay")?;
        let t = t.clamp(m.start, m.end().max(m.start));
        self.game = Some(m.viewer(self.chart.as_mut().unwrap())?);
        self.trails.clear();
        self.feedback.skip(self.game.as_ref().unwrap());
        self.cam.reset();
        self.draw.clear();
        self.menu_frame = false;
        self.draw_movie(t, 0.);
        Ok(())
    }
    fn draw_movie(&mut self, t: f32, dt: f32) {
        let m = self.movie.as_mut().unwrap();
        let c = self.chart.as_mut().unwrap();
        let g = self.game.as_mut().unwrap();
        let frame = m.view_step(c, g, t);
        if let Some(audio) = &self.audio {
            audio.set_in_wall(g.inside_wall);
        }
        if self.interactive {
            self.feedback.events(g, self.hits.as_ref(), false);
            self.feedback
                .beats(g, c, dt, self.audio.as_ref(), self.hits.as_ref());
        }
        self.time = t;
        let head = if m.fixed {
            let front = Pose {
                p: V(0., 1.6, 0.65),
                ..Pose::default()
            };
            camera::turned(front, g.heading.angle)
        } else {
            frame.head
        };
        self.view = self
            .cam
            .sample(head, t, dt, self.prefs.camera_smoothing as f32);
        let profile = if self.embedded {
            m.profile.as_ref().unwrap_or(&self.profile)
        } else {
            &self.profile
        };
        play(
            &mut self.draw,
            c,
            g,
            t,
            m.end().max(0.1),
            frame.hands,
            profile,
            true,
        );
        if self.prefs.trails {
            self.trails.replay_with(
                &mut self.draw,
                &m.frames[..m.cursor],
                t,
                m.mods.rate() * m.speed,
                &self.prefs.model,
            );
        }
        // Between the clock and the peak difficulty message.
        centered(&mut self.draw, V(0., 2.45, -3.4), 0.079, GREEN, &m.label(t));
    }
    fn start(&mut self) -> Result<()> {
        self.start_run(None)
    }
    /// Start a run. A position rebuilds the practice run there and leaves it paused.
    fn start_run(&mut self, held: Option<f32>) -> Result<()> {
        self.resume_at = None;
        self.opening = 0;
        self.preview_audio = None;
        self.preview_pending = false;
        self.trails.clear();
        self.feedback.reset();
        if self.interactive && self.hits.is_none() {
            self.open_mixer();
        }
        if let Some(&i) = self.filter.get(self.sel) {
            let song = &self.songs[i];
            let movie = self.movie.as_ref();
            self.draw.hud.begin(
                &song.title,
                &song.diffs[self.diff].label,
                self.sort_data.hash(i),
                &self.rows,
                movie.map_or(self.prefs.mods, |m| m.mods),
                movie.is_some() || !self.training,
            );
        }
        if let Some(m) = self.movie.as_ref() {
            return self.seek_movie(m.start);
        }
        let mut mods = self.prefs.mods;
        let mut rate = mods.rate();
        let mut start = 0.;
        self.skip_ready = false;
        if self.training {
            let i = self.filter[self.sel];
            let (at, plan_rate, njs) = self.practice_plan().context("Chart loading")?;
            start = held.unwrap_or(at);
            rate = plan_rate;
            self.start = self.practice_values().0;
            mods.speed = 0;
            if self.chart.as_ref().is_some_and(|c| c.speed != njs) {
                if self.original.as_ref().is_some_and(|c| c.speed == njs) {
                    self.chart = self.original.take();
                } else {
                    let mut song = self.songs[i].clone();
                    song.diffs[self.diff].speed = njs;
                    let previous = self.chart.replace(map::load_for(
                        &song,
                        self.diff,
                        self.prefs.rules(&song, self.diff),
                    )?);
                    // Keep the chart's own copy when the speed changes again.
                    if self.original.is_none() {
                        self.original = previous;
                    }
                }
            }
        }
        let c = self.chart.as_mut().context("Select a playable chart")?;
        let data = self.pcm.as_ref().context("Waiting for decoded audio")?;
        self.audio = None;
        let game = if self.training {
            Game::practice(c, mods, start)
        } else {
            Game::new(c, mods, start)
        };
        let audio_start = game.song_time();
        self.opening = if self.training { 0 } else { OPENING };
        let a = if held.is_some() || self.opening > 0 {
            Audio::hold_with_settings(data.clone(), audio_start, rate, &self.prefs.sound)?
        } else {
            Audio::play_with_settings(data.clone(), audio_start, rate, &self.prefs.sound)?
        };
        self.sound_status = a.route_name().to_owned();
        let jump_half = self.prefs.jump_half(rate, c.speed, self.placement.0);
        c.place(jump_half, |_| self.placement.1);
        self.height_tracker = (self.vr && self.placement.2 && !self.prefs.mods.auto)
            .then(|| crate::map::HeightTracker::new(c, self.placement.1));
        self.last_blades = LastBlades::default();
        self.game = Some(game.with_visuals());
        self.game.as_mut().unwrap().rate = rate;
        if !self.training && self.record && !self.prefs.mods.auto {
            let game = self.game.as_mut().unwrap();
            game.record_replay();
            // Beat Saber reports the starting height before its first change.
            if let (Some(journal), Some(_)) = (&mut game.journal, &self.height_tracker) {
                journal.height(audio_start, self.placement.1);
            }
        }
        self.time = audio_start;
        self.capture = (!self.training && self.record && !self.prefs.mods.auto).then(|| {
            Capture::new(
                &self.songs[self.filter[self.sel]],
                self.diff,
                self.prefs.mods,
                start,
                self.prefs.audio_offset_ms as f32 * 0.001,
                (jump_half, self.placement.1, self.height_tracker.is_some()),
                c.left,
                &self.profile,
            )
        });
        if let Some(capture) = &mut self.capture {
            let song = &self.songs[self.filter[self.sel]];
            capture.set_rules(song.version(self.diff, self.prefs.newer), c.recent);
            capture.set_device(&self.device);
            let scheme = self.draw.scheme.unwrap_or(HANDS);
            let model = &self.prefs.model;
            capture.set_play_settings(
                [
                    model.saber.tint(0, scheme[0]),
                    model.saber.tint(1, scheme[1]),
                    self.draw.wall_color,
                ],
                model.trail.opacity,
                self.prefs.haptics,
                Some(self.controllers.replay_offsets()),
            );
        }
        self.paused_at = held.map(|_| (Instant::now(), SystemTime::now()));
        self.last = Instant::now();
        self.audio = Some(a);
        self.page = if held.is_some() {
            Page::Paused
        } else {
            Page::Playing
        };
        self.cam.reset();
        self.error.clear();
        Ok(())
    }
    fn finish(&mut self) {
        self.feedback.stop();
        self.trails.clear();
        // Unfinished swings have advanced the multiplier, but have no award yet.
        self.page = Page::Results;
        self.audio = None;
        if self.movie.is_some() {
            self.review_run(Outcome::Unknown);
            return;
        }
        self.review_run(if self.game.as_ref().unwrap().failed() {
            Outcome::Fail
        } else {
            Outcome::Clear
        });
        let g = self.game.as_ref().unwrap();
        let s = &g.score;
        if !g.failed() && !self.prefs.mods.auto && !self.training && self.start == 0 {
            let song = &self.songs[self.filter[self.sel]];
            let file = &song.diffs[self.diff].file;
            let acc = 100. * s.raw as f32 / self.chart.as_ref().unwrap().max_score.max(1) as f32;
            if let Err(e) = self.board.record(
                file,
                s.adjusted(self.prefs.mods),
                acc,
                s.best,
                self.prefs.mods.factor(s.depleted),
                self.vr,
                s.missed + s.bad + s.walls,
                g.combo_break.is_none(),
                self.last_recording.as_deref(),
            ) {
                self.error = e.to_string();
            }
            self.sort_data.played(
                self.filter[self.sel],
                &self.songs[self.filter[self.sel]].diffs[self.diff].label,
                self.board.played_files().count(),
                self.board.rows.last().unwrap_or(&Value::Null),
            );
            self.rows = self.board.top(file);
        }
    }
    pub fn open_controllers(&mut self) {
        if matches!(self.page, Page::Library | Page::Options) {
            self.from_options = self.page == Page::Options;
            self.page = Page::Controllers;
        }
    }
    fn leave_equipment(&mut self) {
        self.page = if self.library.equipment_from_library {
            Page::Library
        } else {
            Page::Options
        };
    }
    fn act(&mut self, action: Action) {
        use Action::*;
        if self.start_pending
            && !matches!(action, None | Start)
            && !matches!(action, Song(i) if i == self.sel)
        {
            self.start_pending = false;
            if matches!(action, Back | Quit) {
                return;
            }
        }
        if self.library.searching
            && !matches!(action, None | Input(keyboard::Input::Search) | ClearSearch)
        {
            self.library.searching = false;
        }
        if self.page == Page::Library
            && self.keyboard.is_none()
            && self.library.drawer.is_some()
            && !matches!(
                action,
                None | Library(_)
                    | SortMenu
                    | CloseSort
                    | ChooseSort(_)
                    | Reverse
                    | Scroll(_)
                    | Rail(_)
                    | SortRail(_)
                    | BoardRail(_)
                    | Locate
                    | Step(_)
                    | Input(_)
                    | ClearSearch
                    | Back
            )
        {
            self.library.drawer = Option::None;
        }
        match action {
            Discover(op, i) => self.discover_action(op, i),
            Wing(tab) => {
                self.trails.clear();
                self.library.wing = tab;
                self.library.setup_open = !self.vr;
            }
            Adjust(change) => self.adjust_saber(change),
            Scroll(rows) => self.library.scroll(rows as f32, self.filter.len()),
            Locate => self.library.reveal(self.sel, self.filter.len()),
            Board(tab) => self.switch_board(tab),
            RefreshBoard => self.request_side_board(self.prefs.board),
            BoardRail(y) => self.library.ranking[self.prefs.board].begin_drag(self.pointer_hand, y),
            PracticeHere => self.practice_here(),
            Options(section) => {
                if self.page == Page::Hub {
                    self.hub.reset();
                    self.library.changed();
                }
                self.section = section;
                self.open_list = Option::None;
                self.page = Page::Options;
                if section == Section::Audio && self.hits.is_none() {
                    self.open_mixer();
                }
            }
            Set(setting) => self.apply_setting(setting),
            ResetView => self.reset_view = Some(view::Reset::Panel),
            Calibrate(axis) => self.start_calibration(axis),
            RestoreView => {
                self.restore_floor = true;
                self.apply_view(view::Calibration::default());
            }
            Track(track, fraction) => {
                let volume = || (fraction * 20.).round() / 20.;
                match track {
                    // The pointer always holds one of the two handles.
                    self::Track::Range(..) => {}
                    self::Track::Catalog(i) => self.discover.slide(i, fraction),
                    self::Track::Color(channel) => self
                        .apply_setting(Setting::Channel(channel, (fraction * 255.).round() as u8)),
                    self::Track::Music => self.apply_setting(Setting::Music(volume())),
                    self::Track::Hits => self.apply_setting(Setting::Hits(volume())),
                    self::Track::Practice => {
                        if let Some(c) = &self.chart {
                            let limit = c.beat_limit(self.duration - 0.1);
                            let beat = browser::snap_beat(fraction, limit, |b| c.beat_info(b).0);
                            self.apply_setting(Setting::StartAt(beat))
                        }
                    }
                    self::Track::Bpm => {
                        self.apply_setting(Setting::PracticeRate(0, Some(fraction)))
                    }
                    self::Track::Njs => self.apply_setting(Setting::PracticeNjs(0, Some(fraction))),
                    self::Track::Jump => self.apply_setting(Setting::JumpSlide(fraction)),
                    self::Track::Replay => {
                        if let Some(m) = &self.movie {
                            if let Err(e) = self.seek_movie(m.end() * fraction) {
                                self.error = e.to_string();
                            }
                        }
                    }
                }
            }
            ResetMods => {
                self.prefs.mods = Mods::default();
                self.save_prefs();
            }
            Favorite => self.toggle_favorite(),
            OnlyFavorites => self.collection(Option::None, !self.favorites_only),
            Library(action) => self.browse_action(action),
            Rail(y) | SortRail(y) => {
                let hand = self.pointer_hand;
                if let Some(list) = self.list() {
                    list.begin_drag(hand, y);
                } else if self.discover.open {
                    self.discover.begin_drag(hand, y);
                } else {
                    self.library.begin_drag(hand, y, self.filter.len());
                }
            }
            ChartRail(y) => self.discover.charts.begin_drag(self.pointer_hand, y),
            SortMenu => self.toggle_sort(),
            CloseSort => self.library.drawer = Option::None,
            ChooseSort(i) => {
                self.library.drawer = Option::None;
                self.act(Sort(i));
            }
            Reverse if self.library.filters.native => {
                self.library.filters.reverse_playlist ^= true;
                self.reorder();
            }
            Reverse => {
                self.descending ^= true;
                self.act(Sort(self.sort));
            }
            Sort(sort) => {
                self.library.filters.native = false;
                self.sort = sort;
                self.prefs.order = Some((sort, self.descending));
                self.save_prefs();
                self.reorder();
            }
            Shuffle => {
                let n = self.filter.len();
                if n > 1 {
                    let tick = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .subsec_nanos();
                    self.select((self.sel + 1 + tick as usize % (n - 1)) % n);
                }
            }
            Mode(i) => self.change_mode(i),
            Preview => {
                self.preview_pending = self.preview_audio.take().is_none();
                self.preview_cache.tail = Option::None;
            }
            Input(keyboard::Input::Search) if !self.vr => self.library.searching = true,
            Input(mode) => self.open_keyboard(mode),
            Key(key) => self.type_key(key),
            ClearSearch => {
                self.query.clear();
                self.filter_in_place();
            }
            Score(a) => {
                self.score_action(a);
                if self.boards.in_detail() {
                    self.page = Page::Hub;
                }
            }
            None => {}
            Controllers => self.open_controllers(),
            Tweak(edit) => {
                if let Err(e) = self.controllers.edit(edit) {
                    self.controllers.failed = true;
                    self.controllers.message = format!("{e}");
                }
            }
            Back if self.page == Page::Controllers => {
                self.controllers.discard();
                self.page = if self.from_options {
                    Page::Options
                } else {
                    Page::Library
                };
            }
            Tab(i) => self.show_hub(i, 0),
            ChartReplays => {
                self.show_hub(hub::REPLAYS, 0);
                self.recordings.selected = true;
            }
            ExitMenu => {
                self.page = Page::Exit;
                self.error.clear();
            }
            ReplayOrder(best) => {
                self.recordings.best = best;
                self.recordings.scroll.reset();
            }
            ReplayScope(selected) => {
                self.recordings.selected = selected;
                self.recordings.scroll.reset();
            }
            ReplaySource(source) => {
                self.recordings.source = source;
                self.recordings.scroll.reset();
            }
            ClearReplaySearch => {
                self.recordings.query.clear();
                self.recordings.scroll.reset();
            }
            WatchLocal(i) => {
                if let Some(path) = self
                    .rows
                    .get(i)
                    .and_then(|v| recording_path(&self.recording_dir, v))
                {
                    self.watch_file(path);
                }
            }
            WatchLast => {
                if let Some(path) = self.last_recording.clone() {
                    self.watch_file(path);
                }
            }
            Refresh => {
                self.recordings.refresh();
                if self.hub.tab == hub::REPLAYS {
                    self.hub.files = Option::None;
                }
                self.load_page(self.hub.tab, self.hub.page, false)
            }
            Watch(i) => {
                if !self.hub.busy() {
                    self.begin_watch();
                    if let Err(e) = self.hub.view(i) {
                        self.hub.status = e.to_string();
                    }
                }
            }
            Record => self.record ^= true,
            Scrub(s) => {
                if let Err(e) = self.seek_movie(self.time + s as f32) {
                    self.error = e.to_string()
                }
            }
            Rate => {
                if let Some(m) = &mut self.movie {
                    m.speed = if m.speed == 1. {
                        0.5
                    } else if m.speed == 0.5 {
                        0.75
                    } else {
                        1.
                    };
                    if let Err(e) = self.seek_movie(self.time) {
                        self.error = e.to_string()
                    }
                }
            }
            View => {
                if let Some(m) = &mut self.movie {
                    m.fixed ^= true;
                    self.cam.reset()
                }
            }
            Style => self.embedded ^= true,
            Quit => self.running = false,
            Start if self.page == Page::Library && !self.ready() => {
                self.start_pending = !self.start_pending && self.can_start();
            }
            Start => {
                self.start_pending = false;
                if (self.page == Page::Paused && self.movie.is_none()) || self.editing_practice() {
                    // Practice from a normal run ends that run.
                    let leaving = self.editing_practice() && !self.training;
                    self.review_run(if leaving {
                        Outcome::Quit
                    } else {
                        Outcome::Restart
                    });
                }
                if self.page == Page::Options && self.section == Section::Practice {
                    self.training = true;
                    self.start = self.practice_values().0;
                }
                if let Err(e) = self.start() {
                    self.error = format!("{e:#}");
                }
            }
            Back if self.page == Page::Hub && self.replay_origin.is_some() => self.close_replay(),
            Back if self.reset_view.is_some() => self.reset_view = Option::None,
            Back if self.keyboard.is_some() => self.cancel_keyboard(),
            Back if self.editing_practice() => self.close_practice_edit(),
            Back if self.library.drawer.is_some() => self.library.drawer = Option::None,
            Back if self.open_list.is_some() => self.open_list = Option::None,
            Back if self.page == Page::Library && self.library.setup_open => {
                self.library.setup_open = false;
            }
            Back if matches!(self.page, Page::Equipment(..)) => self.leave_equipment(),
            Back if self.page == Page::Hub && self.boards.in_detail() => {
                self.boards.close();
                self.page = Page::Library;
                self.pending_movie = Option::None;
                if self.hub.busy() {
                    self.hub.reset();
                    self.library.changed();
                }
            }
            Back => {
                self.resume_at = Option::None;
                if self.page == Page::Paused && self.movie.is_none() {
                    self.review_run(Outcome::Quit);
                }
                if self.training {
                    if let Some(c) = self.original.take() {
                        self.chart = Some(c);
                    }
                    self.training = false;
                    self.start = 0;
                }
                if self.preview_after.take().is_some()
                    || (self.page == Page::Options && self.section == Section::Practice)
                {
                    self.preview_audio = Option::None;
                    self.preview_pending = self.prefs.previews;
                }
                self.audio = Option::None;
                self.game = Option::None;
                self.pending_movie = Option::None;
                if self.movie.take().is_some() {
                    self.close_replay();
                } else {
                    if self.page == Page::Hub && self.hub.tab <= hub::HB && !self.hub.busy() {
                        self.library.keep_board();
                    } else if matches!(self.page, Page::Hub | Page::Paused | Page::Results) {
                        self.hub.reset();
                        self.library.changed();
                    }
                    self.page = Page::Library;
                }
            }
            Pause => {
                self.trails.clear();
                self.feedback.stop();
                if self.editing_practice() {
                    self.close_practice_edit();
                }
                if self.page == Page::Playing {
                    if let Some(a) = &mut self.audio {
                        a.pause(true);
                        self.page = Page::Paused;
                        self.paused_at = Some((Instant::now(), SystemTime::now()));
                        self.resume_at = Option::None;
                    }
                } else if self.page == Page::Paused && self.audio.is_some() {
                    if self.movie.is_some() {
                        self.resume(Instant::now());
                    } else {
                        if self.practice_changed() {
                            // Continue from here with the new speed and a short lead-in.
                            let at = self.time.max(self.game.as_ref().unwrap().practice_start);
                            if let Err(e) = self.start_run(Some(at)) {
                                self.error = format!("{e:#}");
                                return;
                            }
                        }
                        self.resume_at =
                            Some(Instant::now() + Duration::from_secs_f32(RESUME_SECONDS));
                    }
                }
            }
            Smooth => self.act(Smoothing(self.prefs.next_smoothing())),
            Smoothing(value) => {
                self.prefs.camera_smoothing = value;
                self.save_prefs();
            }
            Mirror => {
                self.prefs.mirror ^= true;
                self.save_prefs();
            }
            Step(k) => {
                if !self.filter.is_empty() {
                    let next =
                        (self.sel as i32 + k).clamp(0, self.filter.len() as i32 - 1) as usize;
                    if next != self.sel {
                        self.select(next);
                    }
                }
            }
            Song(i) => {
                if i != self.sel {
                    self.select(i);
                    self.update_preview();
                }
            }
            Diff(index) => self.choose_chart(index),
            Mod(i) => {
                self.prefs.mods.cycle(i);
                if i != 8 {
                    self.save_prefs();
                }
            }
            ModChoice(row, value) => {
                match row {
                    0 => self.prefs.mods.speed = value,
                    1 => self.prefs.mods.life = value,
                    _ => self.prefs.mods.vision = value,
                }
                self.save_prefs();
            }
            Equipment(kind) => {
                self.library.equipment_from_library = self.page == Page::Library;
                self.page = Page::Equipment(kind);
                self.picker_list.reveal(self.picker(kind).index / 2);
            }
            SongFolders => self.show_folders(),
            ChooseFolder(i) => self.choose_folder(i),
            BrowseFolder => self.browse_folder(),
            ChooseFile(i) => {
                if let Page::Equipment(kind) = self.page {
                    if i >= self.picker(kind).files.len() {
                        return;
                    }
                    if self.error.starts_with("Saber") || self.error.starts_with("HSV") {
                        self.error.clear();
                    }
                    if i != self.picker(kind).index {
                        match kind {
                            self::Equipment::Saber => {
                                self.saber.index = i;
                                self.prefs.trail_override = false;
                                self.import_saber();
                                self.apply_model_trail();
                            }
                            self::Equipment::Hsv => {
                                self.hsv.index = i;
                                self.import_hsv();
                            }
                        }
                    }
                    if self.picker(kind).index == i {
                        let selected = Some(self.picker(kind).files[i].clone());
                        match kind {
                            self::Equipment::Saber => self.prefs.saber_file = selected,
                            self::Equipment::Hsv => self.prefs.hsv_file = selected,
                        }
                        self.save_prefs();
                        self.leave_equipment();
                    }
                }
            }
            Seek(step) => self.apply_setting(Setting::StartAt(self.practice_values().0 + step)),
            Offset(step) => {
                self.prefs.audio_offset_ms = (self.prefs.audio_offset_ms + step).clamp(-300, 300);
                self.save_prefs();
            }
        }
    }
    fn detector_only(&mut self, dt: f32, eye_y: f32) {
        if self.movie.is_some() {
            return;
        }
        if let (Some(tracker), Some(chart)) = (&mut self.height_tracker, &mut self.chart) {
            tracker.update(chart, self.time, dt, eye_y, !self.prefs.mods.no_walls);
            if let Some(rec) = &mut self.capture {
                rec.height_input(self.time, dt, eye_y);
            }
            if let Some(journal) = self.game.as_mut().and_then(|g| g.journal.as_mut()) {
                journal.height(self.time, tracker.current_height());
            }
        }
    }
    fn countdown(&mut self, now: Instant, until: Instant, hands: [Option<Pose>; 2], head: Pose) {
        self.menu_frame = false;
        let t = (RESUME_SECONDS - until.saturating_duration_since(now).as_secs_f32()).max(0.);
        // The menu rises slightly, then slides out while the ring fades in.
        let ease = |x: f32| x * x * (3. - 2. * x);
        if t < 0.25 {
            self.pause_menu(&mut |d, x, y, w, h, title, active, a| {
                browser::button(d, false, [x, y, w, h], title, active, a)
            });
            let dy = if t < 4. / 60. {
                0.1 * ease(t * 15.)
            } else {
                0.1 - 11.4 * ease((t - 4. / 60.) / (23. / 60.))
            };
            self.draw.slide_pause(self.menu_height.unwrap_or(1.3) + dy);
        }
        let d = &mut self.draw;
        let movie = self.movie.as_ref();
        let profile = movie
            .and_then(|m| m.profile.as_ref())
            .filter(|_| self.embedded)
            .unwrap_or(&self.profile);
        let poses = movie.map_or(hands, |m| m.frames[m.cursor.saturating_sub(1)].hands);
        play(
            d,
            self.chart.as_ref().unwrap(),
            self.game.as_ref().unwrap(),
            self.time,
            movie.map_or(self.duration, |m| m.end().max(0.1)),
            poses,
            profile,
            movie.is_some(),
        );
        let eye = if self.vr && head.p.1 > 0. {
            head
        } else if self.view.p.1 > 0. {
            self.view
        } else {
            Pose {
                p: V(0., 1.6, 0.),
                ..Default::default()
            }
        };
        if !self.vr {
            self.view = eye;
        }
        if !(5. / 60. ..1.).contains(&t) {
            return;
        }
        let alpha = if t < 0.25 {
            ease((t - 5. / 60.) * 6.)
        } else {
            1. - ease((t - 0.25) / 0.75)
        };
        let rim = |turn: f32, r: f32| {
            let (s, c) = (turn * std::f32::consts::TAU).sin_cos();
            V(s * r, 1.5 + c * r, -3.)
        };
        let mut prev = [rim(0., 0.426), rim(0., 0.488)];
        for j in 1..=96 {
            let turn = (j as f32 / 96.).min(1. - t);
            let next = [rim(turn, 0.426), rim(turn, 0.488)];
            d.quad([prev[0], prev[1], next[1], next[0]], [1., 1., 1., alpha]);
            if turn >= 1. - t {
                break;
            }
            prev = next;
        }
    }
    fn resume(&mut self, now: Instant) {
        self.resume_at = None;
        self.opening = 0;
        self.page = Page::Playing;
        self.audio.as_mut().unwrap().pause(false);
        if let Some((at, start)) = self.paused_at.take() {
            if self.movie.is_none() {
                let elapsed = now - at;
                self.game.as_mut().unwrap().resume(elapsed.as_secs_f32());
                if let Some(c) = &mut self.capture {
                    c.record_pause(self.time, elapsed, start);
                }
            }
        }
        self.last = now;
    }
    pub fn sync_device(&mut self, device: &crate::xr::Device) {
        if &self.device != device {
            self.device.clone_from(device);
            if let Some(rec) = &mut self.capture {
                rec.set_device(device);
            }
        }
    }
    // Finish background work before sampling the poses used for this frame.
    pub fn prepare_frame(&mut self) {
        self.tasks();
        self.warm_previews();
        self.update_preview();
        if self.page == Page::Library && self.keyboard.is_none() {
            self.update_side_board();
        }
        if self.page == Page::Hub {
            if let Some(m) = self.hub.poll() {
                if let Err(e) = self.queue_movie(m) {
                    self.hub.status = e.to_string()
                }
            }
            self.boards.poll(&self.hub);
            if self.pending_movie.is_some()
                && !self.ready()
                && self.loading_chart.is_none()
                && !self.error.is_empty()
                && (self.chart.is_none() || self.pcm.is_none())
            {
                self.pending_movie = None;
                self.hub.status = self.error.clone();
            }
            if self.ready() && self.pending_movie.is_some() {
                let m = self.pending_movie.take().unwrap();
                if let Err(e) = self.play_movie(m) {
                    self.hub.status = e.to_string()
                }
            }
        }
    }

    pub fn update(&mut self, w: &Window, hands: [Option<Pose>; 2], head: Pose, ctl: Control) {
        self.prepare_frame();
        self.update_frame(w, hands, head, ctl, None);
    }

    pub fn update_frame(
        &mut self,
        w: &Window,
        mut hands: [Option<Pose>; 2],
        mut head: Pose,
        mut ctl: Control,
        runtime: Option<&crate::xr::Xr>,
    ) {
        self.editor_frame = false;
        self.lanes_frame = false;
        self.menu_frame = true;
        self.wide_frame = false;
        self.feedback.touch = ctl.touch;
        if self.vr && self.menu_height.is_none() && (0.65..=2.45).contains(&head.p.1) {
            self.menu_height = Some((head.p.1 - 0.345).max(1.24));
            self.menu_eye = head.p.1;
        }
        let height = self.menu_height.unwrap_or(1.275);
        let now = Instant::now();
        let mut dt = (now - self.last).as_secs_f32();
        self.last = now;
        let vr = self.vr;
        // The spectator follows the same physical pose in every menu and
        // during live play. Menus have no song clock and pause freezes it.
        if vr && head.p.1 > 0. && (self.page != Page::Playing || self.movie.is_none() || ctl.back) {
            self.view = self
                .cam
                .follow(head, dt, self.prefs.camera_smoothing as f32);
        }
        let pressed = |key| !vr && w.keys.contains(&key);
        let mut back = pressed(VK_ESCAPE) || ctl.back;
        let mut space = pressed(VK_SPACE);
        let confirm = pressed(VK_RETURN);
        if pressed(VK_F2) {
            self.act(Action::Smooth)
        }
        let mut action = Action::None;
        self.draw.clear();
        if self.calibrating(head, &ctl) {
            return;
        }
        // Only the detector runs while the gameplay clock is stopped.
        // A default OpenXR pose after tracking loss is not a head sample.
        if self.page == Page::Paused && self.reset_view.is_none() && head.p.1 > 0. {
            self.detector_only(dt, head.p.1);
        }
        // Use the same calibrated grip space as the live blades, including
        // unsaved adjustments while the controller editor is open.
        if vr {
            hands = self.controllers.blades(ctl.grips);
        }
        let mut resumed = None;
        if let Some(until) = self.resume_at {
            let lost = vr
                && self.movie.is_none()
                && !self.prefs.mods.auto
                && hands.iter().all(Option::is_none);
            if back || space || lost {
                self.resume_at = None;
                back = false;
                space = false;
            } else if now < until {
                self.countdown(now, until, hands, head);
                return;
            } else {
                self.resume(now);
                resumed = Some(dt);
                dt = 0.;
            }
        }
        if self.page == Page::Playing {
            let mut missing = false;
            if self.vr && self.movie.is_none() {
                if !self.prefs.mods.auto {
                    if let Some(tracked) = self.last_blades.update(hands) {
                        hands = tracked;
                    } else {
                        missing = true;
                    }
                }
            }
            if back || space || missing {
                self.act(Action::Pause);
                if head.p.1 > 0. {
                    self.detector_only(dt, head.p.1);
                }
                // Consume the press here so the menu cannot also resume or exit.
                self.menu(
                    if self.vr { (-100., -100.) } else { w.mouse },
                    [None; 2],
                    &mut [None; 2],
                );
                if vr {
                    self.draw
                        .wrap_menu(MenuSurface::new(height, self.prefs.menu_scale, false), &[]);
                    self.draw.blades(hands);
                }
                return;
            } else {
                self.menu_frame = false;
                if self.movie.is_some() {
                    if pressed(VK_LEFT) || pressed(VK_RIGHT) {
                        self.act(Action::Scrub(if pressed(VK_LEFT) { -10 } else { 10 }));
                        if self.audio.is_none() {
                            return;
                        }
                    }
                    let movie = self.movie.as_ref().unwrap();
                    let t = self.audio.as_mut().unwrap().time() + movie.offset;
                    let end = movie.end();
                    let finished = t >= end || t >= self.duration + 0.45;
                    self.draw_movie(if finished { end } else { t }, dt);
                    if finished {
                        self.finish()
                    }
                    return;
                }
                if !self.vr {
                    let held = |key| unsafe {
                        GetForegroundWindow() == w.hwnd && GetAsyncKeyState(key) < 0
                    };
                    let mut buttons = [held(VK_LBUTTON), held(VK_RBUTTON)];
                    // Either button swings the only saber.
                    if let Some(idle) = self.chart.as_ref().and_then(|c| c.idle_hand()) {
                        buttons = [buttons[0] || buttons[1]; 2];
                        buttons[idle] = false;
                    }
                    (head, hands) = camera::desktop(w.mouse, buttons);
                    head.p.0 += 0.78 * ((held(0x44) as i32 - held(0x41) as i32) as f32);
                    if held(VK_LCONTROL) || held(0x53) {
                        head.p.1 = 0.93;
                    }
                    // The mouse has no way to look around, so follow the lanes.
                    let angle = self.game.as_ref().map_or(0., |g| g.heading.angle);
                    head = camera::turned(head, angle);
                    hands = hands.map(|h| h.map(|h| camera::turned(h, angle)));
                }
                let untracked = self.opening == OPENING && !self.prefs.mods.auto;
                let audio = self.audio.as_mut().unwrap();
                let t = if self.opening > 0 {
                    self.opening -= 1;
                    if self.opening == 0 {
                        audio.pause(false);
                    }
                    0.
                } else if resumed.is_some() {
                    // Song time moves on in the update after this one.
                    self.time
                } else {
                    let first = if self.training { f32::MIN } else { 0. };
                    (audio.time() + self.prefs.audio_offset_ms as f32 * 0.001).max(first)
                };
                let skip = self
                    .chart
                    .as_ref()
                    .unwrap()
                    .skip(t, self.duration, self.prefs.skip);
                if !ctl.held.iter().any(|x| *x) && !ctl.select.iter().any(|x| *x) {
                    self.skip_ready = true
                }
                if let Some((to, _)) = skip {
                    if pressed(0x49) || (vr && self.skip_ready && ctl.select.iter().any(|x| *x)) {
                        self.skip_ready = false;
                        let rate = self.game.as_ref().unwrap().rate;
                        match Audio::play_with_settings(
                            self.pcm.as_ref().unwrap().clone(),
                            to,
                            rate,
                            &self.prefs.sound,
                        ) {
                            Ok(audio) => {
                                self.audio = Some(audio);
                                self.trails.clear();
                                self.opening = 0;
                                self.time = to;
                                return;
                            }
                            Err(e) => self.error = e.to_string(),
                        }
                    }
                    hud::skip_prompt(&mut self.draw);
                }
                self.time = t;
                if !vr {
                    self.view = self
                        .cam
                        .sample(head, t, dt, self.prefs.camera_smoothing as f32);
                }
                // Beat Saber's first update comes before any tracking.
                let (eyes, blades) = if untracked {
                    self.detector_only(dt, 0.);
                    let hand = |x| {
                        Some(Pose {
                            p: V(x, 0.2, 0.),
                            ..Pose::default()
                        })
                    };
                    (Pose::default(), [hand(-0.2), hand(0.2)])
                } else {
                    (head, hands)
                };
                let g = self.game.as_mut().unwrap();
                let c = self.chart.as_mut().unwrap();
                if let Some(tracker) = &mut self.height_tracker {
                    if eyes.p.1 > 0. {
                        tracker.update(c, t, dt, eyes.p.1, !self.prefs.mods.no_walls);
                    }
                }
                g.tick_frame(c, t, blades, eyes.p, dt);
                self.audio.as_ref().unwrap().set_in_wall(g.inside_wall);
                let rumble = self.prefs.haptics && vr && !self.prefs.mods.auto;
                self.feedback.events(g, self.hits.as_ref(), rumble);
                self.feedback
                    .beats(g, c, dt, self.audio.as_ref(), self.hits.as_ref());
                if rumble {
                    self.feedback.contact(g, c, c.blades(hands), t, dt);
                    if let Some(xr) = runtime {
                        self.feedback.dispatch(xr);
                    }
                }
                if let (Some(journal), Some(tracker)) = (&mut g.journal, &self.height_tracker) {
                    journal.height(t, tracker.current_height());
                }
                if let Some(rec) = &mut self.capture {
                    rec.push(t, resumed.unwrap_or(dt), eyes, blades)
                }
                play(
                    &mut self.draw,
                    c,
                    g,
                    t,
                    self.duration,
                    hands,
                    &self.profile,
                    false,
                );
                if self.prefs.trails {
                    self.trails
                        .draw_with(&mut self.draw, hands, t, g.rate, &self.prefs.model);
                }
                // Beat Saber ends a run 0.2 seconds before the song does.
                if g.failed() || t >= self.duration - 0.2 {
                    self.finish();
                }
                return;
            }
        }
        if self.page == Page::Options && self.section == Section::Hud && self.reset_view.is_none() {
            self.menu_frame = false;
            self.editor_frame = true;
            self.edit_hud(w, hands, &ctl, back);
            return;
        }
        self.wide_frame = self.page == Page::Library
            && (self.keyboard.is_none() || self.vr)
            && !self.library.setup_open
            && self.reset_view.is_none();
        let (half_w, half_h) = self.half_extents();
        self.lanes_frame = self.practice_page();
        let lane_camera =
            (!vr && self.lanes_frame).then(|| lanes::Camera::new(w.w as f32 / w.h as f32));
        let surface = if let Some(camera) = lane_camera {
            camera.surface()
        } else if self.lanes_frame {
            MenuSurface::beside_lanes(height)
        } else {
            MenuSurface::new(height, self.prefs.menu_scale, self.wide_frame)
        };
        let keyboard_plane =
            (vr && self.keyboard.is_some()).then_some(crate::scene::KeyboardPlane(height));
        let points = hands.map(|p| {
            if let Some(plane) = keyboard_plane {
                return p
                    .and_then(|p| plane.pointer(p))
                    .filter(|(x, y)| (0. ..1200.).contains(x) && (0. ..700.).contains(y));
            }
            p.and_then(|p| surface.pointer(p))
                .filter(|(x, y)| (x - 600.).abs() < half_w && (y - 350.).abs() < half_h)
        });
        let hit = (0..2).find(|&i| ctl.select[i] && points[i].is_some());
        if let Some(i) = hit {
            self.pointer_hand = i;
        } else if points[self.pointer_hand].is_none() {
            self.pointer_hand ^= 1;
        }
        let pointer = if vr {
            points[self.pointer_hand].unwrap_or((-999., -999.))
        } else if let Some(camera) = lane_camera {
            camera.pointer(w.mouse)
        } else {
            let aspect = w.w as f32 / w.h as f32;
            let scale = (half_w / aspect).max(half_h) / (600. / aspect).max(350.);
            (
                600. + (w.mouse.0 - 600.) * scale,
                350. + (w.mouse.1 - 350.) * scale,
            )
        };
        let clicked = if vr { hit.is_some() } else { w.click };
        // A ray from the other controller must never activate the moving stick.
        let scroll_point = if vr {
            points[ctl.stick_hand]
        } else {
            Some(pointer)
        };
        let in_list = scroll_point.is_some_and(|p| self.list().is_some_and(|l| l.over(p)));
        let over_list = scroll_point.is_some_and(|p @ (x, y)| match self.page {
            Page::Library if self.discover.open => {
                (80. ..946.).contains(&x) && (106. ..834.).contains(&y)
            }
            Page::Library => match self.library.drawer {
                Some(browser::Drawer::Playlists) => {
                    (-86. ..1286.).contains(&x) && (0. ..700.).contains(&y)
                }
                Some(browser::Drawer::Sort) => browser::Library::over_sort(p),
                _ => browser::Library::over_songs(p),
            },
            // Only the list of outputs can get longer than its frame.
            Page::Options if self.open_list.is_some() => in_list && x < 592.,
            Page::Equipment(_) | Page::Songs | Page::Hub => in_list,
            _ => true,
        });
        let over_charts = self.page == Page::Library
            && scroll_point.is_some_and(|p| self.discover.over_charts(p));
        let board = self.prefs.board;
        let (over_board, near_board) = {
            let list = &self.library.ranking[board];
            let open = self.page == Page::Library
                && self.keyboard.is_none()
                && self.reset_view.is_none()
                && !self.discover.open
                && !self.library.setup_open;
            let width = if vr { 1350. ..2300. } else { 1323. ..1638. };
            let over = |&(x, y): &(f32, f32)| open && width.contains(&x) && list.spans(y);
            let near = if vr {
                points.iter().flatten().any(over)
            } else {
                over(&pointer)
            };
            (scroll_point.as_ref().is_some_and(over), near)
        };
        // Either hand makes the list load more scores.
        self.library.over_ranking = near_board;
        if over_board {
            // A slanted push of the stick must not change the difficulty.
            ctl.dx = 0;
        }
        if !over_list && self.page != Page::Library {
            ctl.dx = 0;
            ctl.dy = 0;
        }
        let wheel = if !vr && (over_list || over_charts) {
            w.wheel
        } else {
            0
        };
        let board_wheel = if !vr && over_board { w.wheel } else { 0 };
        // Where a held scrollbar is now. Letting go or going back ends the drag.
        let grip = |hand: usize| {
            let at = if vr {
                points[hand].filter(|_| ctl.held[hand])
            } else {
                let down =
                    unsafe { GetForegroundWindow() == w.hwnd && GetAsyncKeyState(VK_LBUTTON) < 0 };
                down.then_some(pointer)
            };
            at.filter(|_| !clicked && !back).map(|p| p.1)
        };
        if self.reset_view.is_some() {
            if back {
                action = Action::Back;
            }
        } else if self.keyboard.is_some() {
            if back {
                action = Action::Back;
            } else if confirm {
                action = Action::Key(Key::Submit);
            } else if pressed(VK_BACK) {
                action = Action::Key(Key::Erase);
            } else if !vr {
                for &c in &w.chars {
                    self.type_key(Key::Char(c));
                }
            }
        } else if self.page == Page::Options && self.open_list.is_none() {
            if back {
                action = Action::Back
            }
        } else if self.page == Page::Controllers {
            if back || pressed(VK_F5) {
                action = Action::Back
            } else if confirm {
                action = Action::Tweak(Edit::Save)
            }
        } else if self.page == Page::Exit
            || (self.page == Page::Hub && self.replay_origin.is_some())
        {
            if back {
                action = Action::Back;
            }
        } else if matches!(
            self.page,
            Page::Hub | Page::Songs | Page::Equipment(_) | Page::Options
        ) {
            let detail = self.page == Page::Hub && self.boards.in_detail();
            let mut dragging = false;
            if let Some(list) = self.list() {
                if let Some((hand, _)) = list.drag {
                    dragging = true;
                    match grip(hand) {
                        Some(y) => list.drag_to(y),
                        None => list.end_drag(),
                    }
                } else {
                    let page = pressed(VK_NEXT) as i32 - pressed(VK_PRIOR) as i32;
                    list.advance(
                        if over_list { ctl.scroll } else { 0. },
                        dt,
                        pressed(VK_DOWN) as i32 - pressed(VK_UP) as i32 - 2 * wheel
                            + page * list.shown as i32,
                    );
                }
            }
            if !dragging {
                if back {
                    action = Action::Back;
                } else if detail {
                    self.boards
                        .step(ctl.dx + pressed(VK_RIGHT) as i32 - pressed(VK_LEFT) as i32);
                }
            }
        } else if self.page == Page::Library {
            let ranking = &mut self.library.ranking[board];
            if over_board && ranking.drag.is_none() {
                ranking.advance(ctl.scroll, dt, -2 * board_wheel);
            }
            if self.discover.open {
                if self.discover.picker.is_some() {
                    if back {
                        action = Action::Discover("dismiss", 0);
                    }
                } else if let Some((hand, _)) = self.discover.drag {
                    match grip(hand) {
                        Some(y) => self.discover.drag_to(y),
                        None => self.discover.drag = None,
                    }
                } else if let Some((hand, _)) = self.discover.charts.drag {
                    match grip(hand) {
                        Some(y) => self.discover.charts.drag_to(y),
                        None => self.discover.charts.end_drag(),
                    }
                } else {
                    let keys = pressed(VK_DOWN) as i32 - pressed(VK_UP) as i32;
                    let on_list = |on: bool| if on { (ctl.scroll, wheel) } else { (0., 0) };
                    let (axis, notches) = on_list(over_list);
                    self.discover.scroll(axis, dt, keys - notches);
                    let (axis, notches) = on_list(over_charts);
                    self.discover.charts.advance(axis, dt, -notches);
                    if back {
                        action = Action::Discover("back", 0)
                    } else if confirm {
                        action = Action::Discover("go", 0)
                    } else if !vr && (pressed(VK_BACK) || !w.chars.is_empty()) {
                        if pressed(VK_BACK) {
                            self.discover.input().pop();
                        } else {
                            let remaining =
                                64usize.saturating_sub(self.discover.input().chars().count());
                            self.discover.input().extend(w.chars.iter().take(remaining));
                        }
                        self.discover.delay();
                    }
                }
            } else if self.library.setup_open {
                if back {
                    action = Action::Back;
                }
            } else if let Some((hand, _)) = self.library.ranking[board].drag {
                let list = &mut self.library.ranking[board];
                match grip(hand) {
                    Some(y) => list.drag_to(y),
                    None => list.end_drag(),
                }
            } else if let Some((hand, _)) = self.library.drag {
                let rows = self.filter.len();
                match grip(hand) {
                    Some(y) => self.library.drag_to(y, rows),
                    None => {
                        self.library.end_drag(rows);
                        if back {
                            self.library.drawer = None;
                        }
                    }
                }
            } else if back && self.library.drawer.is_some() {
                action = Action::CloseSort;
            } else if self.library.drawer == Some(browser::Drawer::Sort) {
                self.library
                    .advance(over_list.then_some(ctl.scroll), dt, self.filter.len());
                let step = pressed(VK_DOWN) as i32 - pressed(VK_UP) as i32 - wheel
                    + 4 * (pressed(VK_NEXT) as i32 - pressed(VK_PRIOR) as i32);
                if step != 0 {
                    self.library.scroll_sort(step);
                }
            } else if self.library.drawer == Some(browser::Drawer::Playlists) {
                self.library
                    .advance(over_list.then_some(ctl.scroll), dt, self.filter.len());
                let step = pressed(VK_DOWN) as i32 - pressed(VK_UP) as i32
                    + 2 * (pressed(VK_NEXT) as i32 - pressed(VK_PRIOR) as i32)
                    - if over_list { wheel } else { 0 };
                if step != 0 {
                    self.library.scroll_playlists(step);
                }
            } else {
                self.library
                    .advance(over_list.then_some(ctl.scroll), dt, self.filter.len());
                if back && (self.library.searching || !self.query.is_empty()) {
                    self.library.searching = false;
                    action = Action::ClearSearch;
                } else if self.library.searching && confirm {
                    self.library.searching = false;
                } else if (!vr && !w.chars.is_empty()) || pressed(VK_BACK) && !self.query.is_empty()
                {
                    self.library.searching = true;
                    if pressed(VK_BACK) {
                        self.query.pop();
                    } else {
                        self.query.extend(
                            w.chars
                                .iter()
                                .take(56usize.saturating_sub(self.query.chars().count())),
                        )
                    }
                    self.filter_in_place()
                } else if pressed(VK_F4) {
                    action = Action::Tab(hub::REPLAYS)
                } else if pressed(VK_F5) {
                    action = Action::Controllers
                } else if back
                    && (self.library.filters.playlist.is_some()
                        || self.favorites_only
                        || self.library.filters.active())
                {
                    action = Action::Library(browser::BrowseAction::List(None))
                } else if back && !vr {
                    action = Action::Quit
                } else if confirm {
                    if self.can_start() {
                        action = Action::Start
                    }
                } else if pressed(VK_UP) || pressed(VK_DOWN) {
                    action = Action::Step(pressed(VK_DOWN) as i32 - pressed(VK_UP) as i32)
                } else if wheel != 0 || pressed(VK_PRIOR) || pressed(VK_NEXT) {
                    action = Action::Scroll(
                        -wheel * 3
                            + browser::ROWS as i32
                                * (pressed(VK_NEXT) as i32 - pressed(VK_PRIOR) as i32),
                    )
                } else if pressed(VK_RIGHT) || pressed(VK_LEFT) || ctl.dx != 0 {
                    let step = pressed(VK_RIGHT) as i32 - pressed(VK_LEFT) as i32 + ctl.dx;
                    if let Some(next) = self.step_chart(step) {
                        action = Action::Diff(next);
                    }
                }
            }
        } else if back && vr && self.page == Page::Paused {
            action = Action::Pause
        } else if back {
            action = Action::Back
        } else if confirm || space {
            action = if self.page == Page::Paused {
                Action::Pause
            } else {
                Action::Start
            };
        }
        let mut targets = [None; 2];
        let rays = if vr { points } else { [Some(pointer), None] };
        let hover = self.menu(pointer, rays, &mut targets);
        self.warm_hovered_song(hover);
        // Repeat only the original adjustment on the same hand.
        // Moving off the target or opening another panel cancels the hold.
        let hand = self.pointer_hand;
        let slot = if vr { hand } else { 0 };
        let repeatable = matches!(
            hover,
            Action::Adjust(browser::Adjust::Value(..))
                | Action::Tweak(Edit::Adjust(..))
                | Action::Discover("inc" | "dec", _)
                | Action::Offset(_)
                | Action::Seek(_)
                | Action::Set(Setting::PracticeRate(..) | Setting::PracticeNjs(..))
                | Action::Set(
                    Setting::NoteSize(-1 | 1)
                        | Setting::JumpStep(_)
                        | Setting::HitOffset(_)
                        | Setting::HitStart(_)
                        | Setting::Floor(-1 | 1)
                )
        );
        let target = targets[hand].filter(|_| vr && repeatable && !back);
        let held = if vr {
            ctl.held[hand]
        } else {
            unsafe { GetForegroundWindow() == w.hwnd && GetAsyncKeyState(VK_LBUTTON) < 0 }
        };
        if clicked && !back {
            self.release_slider();
            if let (
                Action::Track(
                    track @ (Track::Practice
                    | Track::Color(_)
                    | Track::Music
                    | Track::Hits
                    | Track::Njs
                    | Track::Bpm
                    | Track::Jump
                    | Track::Catalog(_)),
                    _,
                ),
                Some([x, _, width, _]),
            ) = (hover, targets[slot])
            {
                self.slider = Some(Slider {
                    track,
                    page: self.page,
                    x,
                    width,
                    unsaved: false,
                });
            }
        } else if !held || back {
            self.release_slider();
        } else if let Some(s) = self.slider {
            let hidden = matches!(s.track, Track::Catalog(_)) && !self.discover.open;
            if hidden || s.page != self.page {
                self.release_slider();
            } else if let Some((x, _)) = rays[slot] {
                action = Action::Track(s.track, browser::track_at(s.track, s.x, s.width, x));
            }
        }
        if clicked && !back {
            action = hover;
            self.held_control =
                target.map(|bounds| (hand, bounds, now + Duration::from_millis(435)));
        } else if let Some((started, bounds, when)) = self.held_control {
            if !ctl.held[started] || started != hand || target != Some(bounds) {
                self.held_control = None;
            } else if now >= when {
                action = hover;
                self.held_control = Some((hand, bounds, now + Duration::from_millis(90)));
            }
        }
        if self.vr {
            let mut rays = [(V::ZERO, V::ZERO, WHITE); 2];
            let mut count = 0;
            self.feedback.hover(targets, self.prefs.haptics);
            // Beside the menu a line would only make the saber look longer. The
            // keyboard hides the sabers, so there the lines always show.
            self.pointing = std::array::from_fn(|i| {
                keyboard_plane.is_some()
                    || points[i].is_some_and(|p| {
                        targets[i].is_some()
                            || ctl.held[i] && self.pointing[i]
                            || self.draw.covers(p, 18.)
                    })
            });
            for (i, hand) in hands.into_iter().enumerate() {
                let Some(p) = hand.filter(|_| self.pointing[i]) else {
                    continue;
                };
                let color = self.draw.scheme.unwrap_or(HANDS)[i];
                let end = points[i].map_or_else(
                    || p.point(V::FRONT * 1.3),
                    |(x, y)| {
                        keyboard_plane.map_or_else(
                            || surface.curved(panel(x, y, 0.03)),
                            |k| k.world(panel(x, y, 0.03)),
                        )
                    },
                );
                let origin = if keyboard_plane.is_some() {
                    p.p
                } else {
                    p.point(V::FRONT * 0.96)
                };
                rays[count] = (origin, end, color);
                count += 1;
                if let Some((x, y)) = points[i] {
                    let r = if targets[i].is_some() { 8. } else { 6. };
                    browser::round(&mut self.draw, x - r, y - r, r * 2., r * 2., r, 0.05, color);
                    browser::round(&mut self.draw, x - 3., y - 3., 6., 6., 3., 0.054, WHITE);
                }
            }
            self.draw.wrap_menu(surface, &rays[..count]);
            if keyboard_plane.is_none() {
                self.draw.blades(hands);
            }
            if keyboard_plane.is_none()
                && self.wide_frame
                && self.library.wing == browser::Wing::Sabers
            {
                if self.prefs.trails {
                    self.trails.draw_with(
                        &mut self.draw,
                        hands,
                        self.library.preview_time,
                        1.,
                        &self.prefs.model,
                    );
                }
            }
        }
        if let Some(hologram) = self.draw.hologram {
            hologram.draw(&mut self.draw, &self.prefs.model, self.prefs.trails);
        }
        if self.keyboard.is_none()
            && self.reset_view.is_none()
            && self.page != Page::Paused
            && self.draw.hud.layout[20].on
        {
            if self.vr {
                // Every page uses the height that clears Discover, the tallest
                // menu, so the clock stays in one place.
                const DISCOVER_TOP: f32 = -140.;
                let it = self.draw.hud.layout[20];
                let top = MenuSurface::new(height, self.prefs.menu_scale, true).level(
                    DISCOVER_TOP,
                    self.menu_eye,
                    it.x.hypot(it.depth),
                );
                self.draw.menu_clock(top);
            } else if self.wide_frame {
                let (x, y, w) = match self.discover.clock_left() {
                    Some(x) => (x, -118., 225.),
                    None => (1306., -71., 320.),
                };
                browser::mid(
                    &mut self.draw,
                    x,
                    y,
                    24.,
                    w,
                    MUTED,
                    &crate::scene::hud::local_time(),
                );
            } else {
                browser::mid(
                    &mut self.draw,
                    507.,
                    -22.,
                    15.,
                    186.,
                    MUTED,
                    &crate::scene::hud::local_time(),
                );
            }
        }
        if self.lanes_frame {
            if !vr {
                self.draw.wrap_menu(surface, &[]);
            }
            self.draw_lanes(dt);
        } else {
            self.lanes = None;
        }
        if self.start_pending {
            if !self.can_start() || self.page != Page::Library {
                self.start_pending = false;
            } else if matches!(action, Action::Start) || back {
                self.start_pending = false;
                action = Action::None;
            } else if self.ready() && matches!(action, Action::None) {
                action = Action::Start;
            }
        }
        self.act(action);
    }
    pub fn spectating(&self) -> bool {
        self.prefs.mirror
    }
    fn half_extents(&self) -> (f32, f32) {
        match (self.wide_frame, self.vr) {
            // Leaves a strip above the panel for the clock.
            (false, _) if self.draw.hud.layout[20].on => (600., 380.),
            (false, _) => (600., 350.),
            (true, _) if self.discover.open => (1050., 530.),
            (true, true) => (1770., 495.),
            (true, false) => (1050., 465.),
        }
    }
    pub fn desktop(&self, w: &Window) {
        let aspect = w.w as f32 / w.h as f32;
        if self.editor_frame && !self.vr {
            hud_editor::desktop(&self.draw, w);
            return;
        }
        if self.lanes_frame && !self.vr {
            lanes::Camera::new(aspect).render(&self.draw, w);
            return;
        }
        // A button can change the page after its menu has already been drawn.
        if !self.vr && self.menu_frame {
            let (half_w, half_h) = self.half_extents();
            self.draw
                .flat_menu(half_h.max(half_w / aspect) * UNIT, w.w, w.h);
            return;
        }
        let eye = if self.vr && self.view.p.1 == 0. {
            Pose {
                p: V(0., 1.62, 0.),
                ..Default::default()
            }
        } else {
            self.view
        };
        let y = if self.vr && self.menu_frame {
            0.52f32
        } else {
            0.87
        };
        let x = (aspect * y).atan();
        let y = y.atan();
        self.draw.spectator(eye, [-x, x, -y, y], w.w, w.h);
    }
    fn menu(
        &mut self,
        mouse: (f32, f32),
        points: [Option<(f32, f32)>; 2],
        targets: &mut [Option<[f32; 4]>; 2],
    ) -> Action {
        let sort_open =
            self.library.drawer == Some(browser::Drawer::Sort) && self.keyboard.is_none();
        let dragging = self.library.drag.is_some()
            || self.discover.drag.is_some()
            || self.discover.charts.drag.is_some()
            || self.library.ranking.iter().any(|l| l.drag.is_some())
            || self.list().is_some_and(|l| l.drag.is_some());
        let picker_open =
            self.discover.open && self.discover.picker.is_some() && self.keyboard.is_none();
        let list_open = self.open_list.is_some();
        let mut hover = if picker_open {
            Action::Discover("dismiss", 0)
        } else if sort_open {
            Action::CloseSort
        } else if list_open {
            Action::Set(Setting::CloseList)
        } else {
            Action::None
        };
        let mut button =
            |d: &mut Draw, x: f32, y: f32, w: f32, h: f32, title: &str, active: bool, a: Action| {
                let over = |(mx, my): (f32, f32)| mx >= x && mx < x + w && my >= y && my < y + h;
                let mut focus = false;
                let rail = matches!(
                    a,
                    Action::Rail(_)
                        | Action::SortRail(_)
                        | Action::ChartRail(_)
                        | Action::BoardRail(_)
                );
                if !matches!(a, Action::None)
                    && (!dragging || rail)
                    && (!picker_open || matches!(a, Action::Discover("choice", _)))
                    && (!list_open
                        || rail
                        || matches!(
                            a,
                            Action::Set(Setting::Output(_) | Setting::Sound(_) | Setting::List(_))
                        ))
                    && (!sort_open
                        || matches!(
                            a,
                            Action::Library(browser::BrowseAction::Original)
                                | Action::SortRail(_)
                                | Action::SortMenu
                                | Action::ChooseSort(_)
                                | Action::CloseSort
                        ))
                {
                    if over(mouse) {
                        hover = match a {
                            Action::Rail(_) => Action::Rail(mouse.1),
                            Action::SortRail(_) => Action::SortRail(mouse.1),
                            Action::ChartRail(_) => Action::ChartRail(mouse.1),
                            Action::BoardRail(_) => Action::BoardRail(mouse.1),
                            Action::Track(track, high) => {
                                let at = browser::track_at(track, x, w, mouse.0);
                                Action::Track(browser::grabbed(track, high, at), at)
                            }
                            _ => a,
                        };
                        focus = true;
                    }
                    for (i, p) in points.iter().enumerate() {
                        if p.is_some_and(over) {
                            // A moving row is still the same hover target until
                            // the next song actually crosses the ray.
                            targets[i] = Some(if let Action::Song(index) = a {
                                [x, index as f32, w, -1.]
                            } else {
                                [x, y, w, h]
                            });
                            focus = true;
                        }
                    }
                }
                if let Action::Track(track, position) = a {
                    browser::track(
                        d,
                        [x, y, w, h],
                        track,
                        position,
                        (focus && over(mouse)).then_some(mouse.0),
                    );
                } else {
                    browser::button(d, focus, [x, y, w, h], title, active, a);
                }
            };
        if self.reset_view.is_some() {
            browser::backdrop(&mut self.draw);
            self.reset_view_menu(&mut button);
            return hover;
        }
        if self.page == Page::Paused {
            self.pause_menu(&mut button);
            return hover;
        }
        if !self.wide_frame && self.page != Page::Exit {
            browser::backdrop(&mut self.draw);
        }
        if self.keyboard.is_none() {
            if self.page == Page::Library {
                // Either hand can preview a playlist name before its first click.
                let cover =
                    |(x, y): (f32, f32)| (293. ..1050.).contains(&x) && (6. ..91.).contains(&y);
                let cursor = if dragging || sort_open {
                    (-999., -999.)
                } else if self.vr && !cover(mouse) {
                    points[1 - self.pointer_hand]
                        .filter(|&p| cover(p))
                        .unwrap_or(mouse)
                } else {
                    mouse
                };
                self.library_menu(&mut button, cursor);
                return hover;
            }
            if let Page::Equipment(kind) = self.page {
                self.equipment_menu(&mut button, kind);
                return hover;
            }
            if self.page == Page::Songs {
                self.folders_menu(&mut button);
                return hover;
            }
            if self.page == Page::Options {
                self.options_menu(&mut button);
                return hover;
            }
        }
        if self.vr && self.keyboard.is_some() {
            // The menu remains visible, but only the near keyboard can receive clicks.
            let mut behind = |d: &mut Draw, x, y, w, h, title: &str, active, a| {
                if let Action::Track(track, f) = a {
                    browser::track(d, [x, y, w, h], track, f, None);
                } else {
                    browser::button(d, false, [x, y, w, h], title, active, a);
                }
            };
            match self.page {
                Page::Library => self.library_menu(&mut behind, (-999., -999.)),
                Page::Hub if self.hub.tab == hub::REPLAYS => self.recordings_menu(&mut behind),
                Page::Hub => self.score_menu(&mut behind, (-999., -999.)),
                _ => {}
            }
            self.draw.begin_keyboard(crate::scene::KeyboardPlane(
                self.menu_height.unwrap_or(1.275),
            ));
            browser::round(
                &mut self.draw,
                8.,
                -5.,
                1184.,
                660.,
                36.,
                -0.02,
                browser::HAIRLINE,
            );
            browser::round(
                &mut self.draw,
                12.,
                -1.,
                1176.,
                652.,
                32.,
                -0.01,
                browser::SLAB,
            );
        }
        let d = &mut self.draw;
        if let Some(k) = &self.keyboard {
            k.draw(
                d,
                &mut button,
                self.filter.get(self.sel).map(|&id| &self.songs[id]),
            );
            return hover;
        }
        match self.page {
            Page::Controllers => self.controllers_menu(&mut button),
            Page::Exit => self.exit_menu(&mut button),
            Page::Hub if self.replay_origin.is_some() => self.opening_menu(&mut button),
            Page::Hub if self.hub.tab == hub::REPLAYS => self.recordings_menu(&mut button),
            Page::Hub => self.score_menu(&mut button, mouse),
            Page::Results => self.results_menu(&mut button),
            _ => {}
        }
        hover
    }
}

#[test]
#[ignore = "requires Windows OpenGL and a playback device"]
fn desktop_session() -> Result<()> {
    use std::fs;
    let _device = crate::audio::DEVICE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("pulsecut-smoke-{}", std::process::id()));
    fs::create_dir(&dir)?;
    silent_song(
        &dir,
        24_000,
        r#"{"colorNotes":[{"b":0.25,"x":1,"y":1,"c":0,"d":0}]}"#,
    )?;
    let mut w = Window::new(true)?;
    w.poll();
    let mut a = App::new(
        dir.clone(),
        Some(dir.join("none.saber")),
        Some(dir.join("none.json")),
        false,
    )?;
    a.prefs.board = 0;
    let deadline = Instant::now() + Duration::from_secs(12);
    while !a.ready() {
        a.tasks();
        anyhow::ensure!(
            Instant::now() < deadline,
            "audio decode timeout {}",
            a.error
        );
        thread::sleep(Duration::from_millis(10));
    }
    a.preview(0.02);
    crate::draw::msaa::check_stereo(&mut a.draw);
    a.page = Page::Library;
    let update = |a: &mut App, w: &Window| {
        a.update(w, [None; 2], Pose::default(), Control::default());
        a.desktop(w);
    };
    a.controllers = Editor::new(dir.join("local-controls.json"));
    w.keys = vec![VK_F5];
    update(&mut a, &w);
    assert!(a.page == Page::Controllers);
    w.keys.clear();
    w.click = true;
    for point in [
        (600., 110.),
        (550., 252.),
        (1020., 630.),
        (550., 252.),
        (870., 630.),
    ] {
        w.mouse = point;
        update(&mut a, &w);
    }
    assert!(a.page == Page::Library);
    assert!(a.controllers.draft.enabled);
    assert!((a.controllers.draft.hands[0][0] + 0.9).abs() < 1e-6);
    assert_eq!(
        a.controllers.draft,
        controllers::Settings::load(&dir.join("local-controls.json"))?
    );
    let ratio = (w.w as f32) / (w.h as f32);
    update(&mut a, &w);
    let (width, height) = a.half_extents();
    let scale = (600. / ratio).max(350.) / (width / ratio).max(height);
    let library_at = |x: f32, y: f32| (600. + (x - 600.) * scale, 350. + (y - 350.) * scale);
    // Re-selecting the same row never acts as a transport button.
    w.mouse = library_at(180., 280.);
    w.click = true;
    update(&mut a, &w);
    update(&mut a, &w);
    thread::sleep(Duration::from_millis(580));
    update(&mut a, &w);
    assert!(a.preview_audio.as_mut().unwrap().time() > 0.5);
    w.mouse = library_at(761., 214.);
    update(&mut a, &w);
    w.mouse = library_at(180., 280.);
    update(&mut a, &w);
    assert!(a.preview_audio.is_none() && !a.preview_pending);
    // The scaled desktop list accepts the wheel only over the song rows.
    w.click = false;
    a.filter.resize(12, 0);
    w.wheel = -1;
    w.mouse = library_at(880., 320.);
    update(&mut a, &w);
    assert_eq!(a.library.top, 0.);
    w.mouse = library_at(235., 320.);
    update(&mut a, &w);
    assert_eq!(a.library.top, 3.);
    w.wheel = 0;
    w.click = true;
    a.filter.truncate(1);
    a.library.top = 0.;
    w.mouse = library_at(132., 145.);
    update(&mut a, &w);
    assert!(a.library.searching && a.keyboard.is_none());
    w.click = false;
    w.chars = "silent".chars().collect();
    update(&mut a, &w);
    assert_eq!(a.query, "silent");
    assert!(a.ready() && a.filter.len() == 1);
    w.chars.clear();
    w.keys = vec![VK_ESCAPE];
    update(&mut a, &w);
    assert!(a.running && !a.library.searching && a.query.is_empty());
    w.keys.clear();
    w.click = true;
    w.mouse = library_at(89., 208.);
    update(&mut a, &w);
    assert!(a.library.drawer == Some(browser::Drawer::Sort));
    w.click = false;
    w.mouse = library_at(92., 370.);
    w.wheel = 20;
    update(&mut a, &w);
    assert_eq!(a.library.sort_top, 0.);
    w.wheel = -1;
    update(&mut a, &w);
    assert_eq!(a.library.sort_top, 1.);
    assert_eq!(a.library.top, 0.);
    w.wheel = 0;
    w.click = true;
    // Dismissing the popup over Play must not start the song.
    w.mouse = library_at(1050., 640.);
    update(&mut a, &w);
    assert!(a.page == Page::Library && a.library.drawer.is_none());
    w.mouse = library_at(-250., 173.);
    update(&mut a, &w);
    assert!(a.library.setup_open && a.library.wing == browser::Wing::Mods);
    w.click = false;
    update(&mut a, &w);
    if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
        w.snapshot(&PathBuf::from(dir).join("desktop-setup.png"))?;
    }
    for (x, wing) in [(532., browser::Wing::Sabers), (236., browser::Wing::Mods)] {
        w.click = true;
        w.mouse = (x, 50.);
        update(&mut a, &w);
        w.click = false;
        update(&mut a, &w);
        assert!(a.library.wing == wing);
        assert_eq!(a.draw.hologram.is_some(), wing == browser::Wing::Sabers);
        if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
            if a.draw.hologram.is_some() {
                w.snapshot(&PathBuf::from(dir).join("desktop-sabers.png"))?;
            }
        }
    }
    w.click = true;
    w.mouse = (905., 520.);
    update(&mut a, &w);
    assert!(a.prefs.mods.auto);
    w.mouse = (974., 50.);
    update(&mut a, &w);
    assert!(!a.library.setup_open);
    if let Some(dir) = std::env::var_os("PULSECUT_DISCOVER_SNAPSHOT") {
        let dir = PathBuf::from(dir);
        let settle = |a: &mut App, w: &Window| {
            for _ in 0..12 {
                update(a, w);
                thread::sleep(std::time::Duration::from_millis(16));
            }
        };
        a.discover_snapshot("search");
        w.click = false;
        settle(&mut a, &w);
        w.snapshot(&dir.join("discover.png"))?;
        w.click = true;
        w.mouse = library_at(740., 12.);
        update(&mut a, &w);
        assert_eq!(a.discover.picker, Some(0));
        w.click = false;
        w.mouse = library_at(750., 191.);
        update(&mut a, &w);
        w.snapshot(&dir.join("discover-dropdown.png"))?;
        w.click = true;
        w.mouse = library_at(1110., 735.);
        update(&mut a, &w);
        assert_eq!(a.discover.picker, None);
        assert!(a.discover.open && a.discover.drag.is_none());
        w.click = false;
        w.mouse = library_at(648., 320.);
        w.wheel = -1;
        update(&mut a, &w);
        w.wheel = 0;
        a.discover.check_scroll();
        // The wheel over the charts leaves the songs where they are.
        let songs = a.discover.check_charts();
        w.mouse = library_at(1200., 500.);
        update(&mut a, &w);
        w.wheel = -1;
        update(&mut a, &w);
        w.wheel = 0;
        assert_eq!((a.discover.top(), a.discover.charts.top), (songs, 1.));
        w.snapshot(&dir.join("discover-charts.png"))?;
        for (i, times) in [(3, 1), (6, 1), (10, 2), (23, 2)] {
            for _ in 0..times {
                a.discover_action("genre", i);
            }
        }
        // Each half of a range moves the handle on its side.
        a.discover_action("panel", 1);
        w.click = true;
        for (x, limits) in [(457., [30, 0]), (743., [30, 95])] {
            w.mouse = library_at(x, 137.);
            update(&mut a, &w);
            assert_eq!(a.discover.limits(16), limits);
        }
        w.click = false;
        w.mouse = library_at(600., -170.);
        for (name, panel, open) in [
            ("filters", 1, None),
            ("filters-open", 1, Some(4)),
            ("genres", 2, None),
            ("presets", 3, None),
        ] {
            a.discover_action("panel", panel);
            if panel == 3 {
                a.discover.check_presets();
            }
            if let Some(i) = open {
                a.discover_action("options", i);
            }
            update(&mut a, &w);
            w.snapshot(&dir.join(format!("discover-{name}.png")))?;
        }
        a.discover_action("panel", 0);
        for (name, status) in [
            ("empty", ""),
            (
                "offline",
                "Could not connect. Check the network and try again.",
            ),
        ] {
            a.discover.check_empty(status);
            update(&mut a, &w);
            w.snapshot(&dir.join(format!("discover-{name}.png")))?;
        }
        a.discover_action("panel", 1);
        a.discover_action("reset", 0);
        for mode in ["pick", "pools", "maps", "ladder", "updates"] {
            a.discover_action("panel", 0);
            a.discover_snapshot(mode);
            settle(&mut a, &w);
            w.snapshot(&dir.join(format!("discover-{mode}.png")))?;
        }
        a.discover_action("back", 0);
    }
    // A click during decode must survive until the track is ready. Back
    // cancels the pending start even when the result arrives on that frame.
    a.select(0);
    a.act(Action::Start);
    assert!(a.start_pending);
    w.click = false;
    w.keys = vec![VK_ESCAPE];
    update(&mut a, &w);
    assert!(!a.start_pending && a.running && a.page == Page::Library);
    w.keys.clear();
    a.select(0);
    a.act(Action::Start);
    a.read_chart();
    assert!(!a.start_pending);
    w.click = true;
    w.mouse = library_at(1050., 640.);
    update(&mut a, &w);
    w.click = false;
    while a.start_pending {
        anyhow::ensure!(Instant::now() < deadline, "Play stayed queued");
        update(&mut a, &w);
        thread::sleep(Duration::from_millis(4));
    }
    assert!(a.page == Page::Playing, "{}", a.error);
    w.click = false;
    w.keys = vec![VK_SPACE];
    update(&mut a, &w);
    assert!(a.page == Page::Paused);
    update(&mut a, &w);
    assert!(a.page == Page::Paused && a.resume_at.is_some());
    w.keys.clear();
    let frozen = a.time;
    let started = Instant::now();
    while a.page == Page::Paused && started.elapsed() < Duration::from_secs(4) {
        assert_eq!(a.time, frozen);
        update(&mut a, &w);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(a.page == Page::Playing && (1.0..1.3).contains(&started.elapsed().as_secs_f32()));
    while a.page == Page::Playing && Instant::now() < deadline {
        update(&mut a, &w);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(a.page == Page::Results);
    update(&mut a, &w);
    if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
        w.snapshot(&PathBuf::from(dir).join("results.png"))?;
    }
    assert_eq!(a.game.as_ref().unwrap().score.raw, 115);
    assert!(a.rows.is_empty());
    w.keys = vec![VK_ESCAPE];
    update(&mut a, &w);
    assert!(a.page == Page::Library);
    w.keys.clear();
    a.prefs.mods.auto = false;
    a.recording_dir = dir.clone();
    a.start()?;
    for _ in 0..OPENING + 4 {
        update(&mut a, &w);
        thread::sleep(Duration::from_millis(8));
    }
    a.act(Action::Pause);
    a.act(Action::Back);
    let file = fs::read_dir(&dir)?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "pcut"))
        .context("missing recording")?;
    let review: Value = serde_json::from_slice(&fs::read(file.with_extension("review.json"))?)?;
    assert_eq!(review["end"], "Quit");
    replay::verify_files(&file, &dir)?;
    assert_eq!(review["hash"].as_str().unwrap().len(), 40);
    let movie = Movie::load(&file)?;
    a.draw.hud.title = "Another song     Standard Easy".into();
    a.queue_movie(movie)?;
    update(&mut a, &w);
    assert!(a.movie.is_some(), "{}", a.board_status());
    // A replay shows its own song and difficulty.
    let song = &a.songs[a.filter[a.sel]];
    let shown = format!("{}     {}", song.title, song.diffs[a.diff].label);
    assert_eq!(a.draw.hud.title, shown);
    assert!(a.capture.is_none());
    if a.watching() {
        a.finish()
    }
    assert!(a.page == Page::Results);
    assert_eq!(a.review["playback"], true);
    assert!(a.rows.is_empty());
    assert_eq!(
        fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "pcut"))
            .count(),
        1
    );
    a.act(Action::Back);
    // Exercise a recorded run without touching the player's score file or services.
    let scores = dir.join("fixture-scores.jsonl");
    a.board = Board::load(&a.songs, scores.clone(), &dir);
    a.start()?;
    while a.page == Page::Playing {
        update(&mut a, &w);
        anyhow::ensure!(Instant::now() < deadline, "Live fixture timed out");
        thread::sleep(Duration::from_millis(6));
    }
    let original = a.review.clone();
    let run = a.last_recording.clone().context("Missing live recording")?;
    assert_eq!(original["end"], "Clear");
    assert_eq!(a.rows.len(), 1);
    assert_eq!(recording_path(&dir, &a.rows[0]).as_ref(), Some(&run));
    // An old, unlinked score can match the clear, but never the quit above.
    let mut old = a.rows[0].clone();
    old.as_object_mut().unwrap().remove("recording");
    fs::write(&scores, old.to_string())?;
    let file = &a.songs[0].diffs[0].file;
    let old_scores = Board::load(&a.songs, scores.clone(), &dir).top(file);
    assert_eq!(recording_path(&dir, &old_scores[0]).as_ref(), Some(&run));
    let click = |a: &mut App, w: &mut Window, xy| {
        w.mouse = xy;
        w.click = true;
        update(a, w);
        w.click = false;
    };
    let wait_for_replay = |a: &mut App, w: &Window| -> Result<()> {
        let until = Instant::now() + Duration::from_secs(6);
        while a.page == Page::Hub && (a.hub.busy() || a.pending_movie.is_some()) {
            update(a, w);
            anyhow::ensure!(Instant::now() < until, "Local replay timed out");
            thread::sleep(Duration::from_millis(4));
        }
        anyhow::ensure!(a.watching(), "Playback failed. {}", a.board_status());
        Ok(())
    };
    update(&mut a, &w);
    if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
        w.snapshot(&PathBuf::from(dir).join("results-watch.png"))?;
    }
    click(&mut a, &mut w, (555., 621.));
    wait_for_replay(&mut a, &w)?;
    a.finish();
    assert_eq!(a.review["playback"], true);
    click(&mut a, &mut w, (179., 620.));
    assert!(a.page == Page::Results && a.movie.is_none());
    assert_eq!(a.review, original);
    assert_eq!(a.last_recording.as_ref(), Some(&run));
    click(&mut a, &mut w, (179., 620.));
    assert!(a.page == Page::Library);
    update(&mut a, &w);
    if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
        w.snapshot(&PathBuf::from(dir).join("desktop-local.png"))?;
    }
    // A chart that needs the newer rules shows the switch on and ignores presses.
    let audio = a.songs[0].audio.clone();
    let setup_open = a.library.setup_open;
    a.act(Action::Wing(browser::Wing::Player));
    for (name, folder) in [("rules-free", None), ("rules-forced", Some("purr"))] {
        if let Some(folder) = folder {
            a.songs[0].built_in = true;
            a.songs[0].audio = dir.join(folder).join("song.ost");
        }
        w.mouse = (0., 0.);
        update(&mut a, &w);
        if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
            w.snapshot(&PathBuf::from(dir).join(format!("{name}.png")))?;
        }
        let forced = folder.is_some();
        assert_eq!(a.songs[0].needs_newer(0), forced);
        for on in [true, false] {
            click(&mut a, &mut w, (600., 628.));
            assert_eq!(a.prefs.newer, on && !forced);
        }
    }
    a.songs[0].built_in = false;
    a.songs[0].audio = audio;
    a.library.setup_open = setup_open;
    update(&mut a, &w);
    click(&mut a, &mut w, library_at(1583., 141.));
    wait_for_replay(&mut a, &w)?;
    a.act(Action::Pause);
    update(&mut a, &w);
    if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
        w.snapshot(&PathBuf::from(dir).join("desktop-replay-pause.png"))?;
    }
    click(&mut a, &mut w, (837., 466.));
    assert!(a.watching() && a.resume_at.is_none());
    a.act(Action::Pause);
    click(&mut a, &mut w, (251., 459.));
    assert!(a.page == Page::Library);
    // A row in a filtered, scrolled list must use its file index, not the visible row number.
    a.hub.files=Some((0..9).map(|i|serde_json::json!({"title":"Silent","label":"Standard Easy",
        "source":if i==0 {"BeatLeader"}else{"Pulsecut"},"file":if i==7{run.clone()}else{dir.join("absent.pcut")}})).collect());
    click(&mut a, &mut w, library_at(551., -53.));
    click(&mut a, &mut w, (836., 123.));
    assert!(a.page == Page::Hub && a.hub.tab == hub::REPLAYS && a.recordings.selected);
    a.act(Action::Back);
    click(&mut a, &mut w, library_at(551., -53.));
    assert!(a.page == Page::Hub && a.hub.tab == hub::REPLAYS && !a.recordings.selected);
    click(&mut a, &mut w, (425., 182.));
    w.click = false;
    w.mouse = (600., 400.);
    w.wheel = -9;
    update(&mut a, &w);
    w.wheel = 0;
    assert_eq!(a.recordings.scroll.top, 2.);
    click(&mut a, &mut w, (211., 500.));
    wait_for_replay(&mut a, &w)?;
    a.act(Action::Pause);
    click(&mut a, &mut w, (251., 459.));
    assert!(a.page == Page::Hub && a.recordings.scroll.top == 2. && a.recordings.source == 1);
    click(&mut a, &mut w, (211., 560.));
    assert!(a.replay_origin.is_some());
    a.act(Action::Back);
    assert!(!a.hub.busy() && a.replay_origin.is_none() && a.page == Page::Hub);
    assert_eq!(fs::read_to_string(&scores)?, old.to_string());
    // Use this window's existing WGL context to exercise real panel hit tests.
    let mut vr = App::new(
        dir.clone(),
        Some(dir.join("none.saber")),
        Some(dir.join("none.json")),
        true,
    )?;
    vr.prefs.board = 0;
    vr.controllers = Editor::new(dir.join("local-controls.json"));
    while !vr.ready() {
        vr.tasks();
        anyhow::ensure!(Instant::now() < deadline, "VR fixture failed to load");
        thread::sleep(Duration::from_millis(10));
    }
    vr_session(&mut vr, &mut w)?;
    // Check both wall styles in the actual gameplay renderer.
    fs::write(
        dir.join("map.dat"),
        r#"{
        "colorNotes":[{"b":2.2,"x":1,"y":0,"c":0,"d":1},{"b":2.2,"x":2,"y":1,"c":1,"d":0}],
        "obstacles":[{"b":2.35,"x":0,"y":0,"d":0.8,"w":1,"h":5},{"b":2.35,"x":3,"y":0,"d":0.8,"w":1,"h":5}]}"#,
    )?;
    a.chart = Some(map::load(&a.songs[0], 0)?);
    a.prefs.mods = Mods::default();
    a.apply_setting(Setting::Preset(2));
    a.apply_setting(Setting::ColorTarget(2));
    a.apply_setting(Setting::Swatch([255; 3]));
    let walls = |a: &mut App, name: &str| -> Result<_> {
        a.preview(0.93);
        a.desktop(&w);
        if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
            w.snapshot(&PathBuf::from(dir).join(format!("{name}.png")))?;
        }
        Ok(w.pixels())
    };
    let outlines = walls(&mut a, "wall-outlines")?;
    a.apply_setting(Setting::FillWalls);
    let white = walls(&mut a, "wall-fill")?;
    assert!(outlines != white);
    a.apply_setting(Setting::Preset(1));
    let glowing = walls(&mut a, "wall-classic")?;
    assert!(white != glowing);
    a.apply_setting(Setting::ArrowGlow);
    assert!(glowing != walls(&mut a, "arrow-glow-off")?);
    // The same switch controls the halo around dot notes.
    fs::write(
        dir.join("map.dat"),
        r#"{"colorNotes":[{"b":2.2,"x":1,"y":0,"c":0,"d":8},{"b":2.2,"x":2,"y":1,"c":1,"d":8}]}"#,
    )?;
    a.chart = Some(map::load(&a.songs[0], 0)?);
    let plain = walls(&mut a, "dot-glow-off")?;
    a.apply_setting(Setting::ArrowGlow);
    let dots = walls(&mut a, "dot-glow-on")?;
    assert!(plain != dots);
    a.apply_setting(Setting::AccDot(15));
    let small = walls(&mut a, "acc-dot-115")?;
    a.apply_setting(Setting::AccDot(12));
    assert!(small != dots && small != walls(&mut a, "acc-dot-112")?);
    // A nearer note covers the dot of the note behind it.
    fs::write(
        dir.join("map.dat"),
        r#"{"colorNotes":[{"b":2.1,"x":1,"y":0,"c":0,"d":8},{"b":2.25,"x":1,"y":0,"c":1,"d":8},{"b":2.4,"x":2,"y":0,"c":1,"d":8},{"b":2.7,"x":0,"y":0,"c":0,"d":8},{"b":3.0,"x":3,"y":0,"c":1,"d":8}]}"#,
    )?;
    a.chart = Some(map::load(&a.songs[0], 0)?);
    walls(&mut a, "acc-dot-overlap")?;
    for (vision, name) in [(1, "acc-dot-fade"), (2, "acc-dot-ghost")] {
        a.prefs.mods.vision = vision;
        walls(&mut a, name)?;
    }
    a.prefs.mods.vision = 0;
    // Arrow notes keep their arrow and gain the same dot.
    fs::write(
        dir.join("map.dat"),
        r#"{"colorNotes":[{"b":2.1,"x":1,"y":0,"c":0,"d":1},{"b":2.2,"x":2,"y":1,"c":1,"d":0},{"b":2.4,"x":3,"y":0,"c":1,"d":6},{"b":2.5,"x":0,"y":1,"c":0,"d":2}]}"#,
    )?;
    a.chart = Some(map::load(&a.songs[0], 0)?);
    a.apply_setting(Setting::AccDotOn);
    let arrows = walls(&mut a, "acc-arrow-off")?;
    for points in [15, 14, 12] {
        a.apply_setting(Setting::AccDot(points));
        assert!(arrows != walls(&mut a, &format!("acc-arrow-1{points}"))?);
    }
    a.apply_setting(Setting::AccDot(14));
    let bare = walls(&mut a, "acc-arrow-plain")?;
    a.apply_setting(Setting::AccDotOutline);
    assert!(bare != walls(&mut a, "acc-arrow-outline")?);
    a.apply_setting(Setting::AccDotOutline);
    for (vision, name) in [(1, "acc-arrow-fade"), (2, "acc-arrow-ghost")] {
        a.prefs.mods.vision = vision;
        walls(&mut a, name)?;
    }
    a.prefs.mods.vision = 0;
    a.apply_setting(Setting::AccDotOn);
    // Name the reason a chart cannot be played on the song screen.
    a.game = None;
    a.page = Page::Library;
    a.library.setup_open = false;
    for (map, issue, name) in [
        (
            r#"{"colorNotes":[],"basicBeatmapEvents":[{"b":1}]}"#,
            "Light show",
            "light-show",
        ),
        (
            r#"{"futureNotes":[{"b":1}]}"#,
            "Unsupported chart",
            "unsupported-chart",
        ),
    ] {
        fs::write(dir.join("map.dat"), map)?;
        a.diff = 0;
        a.read_chart();
        while a.loading_chart.is_some() {
            a.tasks();
            anyhow::ensure!(
                Instant::now() < deadline + Duration::from_secs(60),
                "Chart check stalled"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(a.chart.is_none() && !a.can_start());
        assert_eq!(a.chart_issue, issue);
        w.click = false;
        w.keys.clear();
        w.chars.clear();
        update(&mut a, &w);
        if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
            w.snapshot(&PathBuf::from(dir).join(format!("{name}.png")))?;
        }
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

/// A silent song at 120 beats per minute with one difficulty.
#[cfg(test)]
fn silent_song(dir: &Path, frames: u32, map: &str) -> Result<()> {
    use std::fs;
    fs::write(
        dir.join("Info.dat"),
        r#"{"_songName":"Silent","_beatsPerMinute":120,"_songFilename":"test.wav","_difficultyBeatmapSets":[{"_beatmapCharacteristicName":"Standard","_difficultyBeatmaps":[{"_difficulty":"Easy","_beatmapFilename":"map.dat"}]}]}"#,
    )?;
    fs::write(dir.join("map.dat"), map)?;
    // 48 kHz stereo.
    let size = frames * 4;
    let mut wav = Vec::from(*b"RIFF");
    wav.extend((size + 36).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(192_000u32.to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.resize(wav.len() + size as usize, 0);
    fs::write(dir.join("test.wav"), wav)?;
    Ok(())
}

/// Swings through every note in VR until the results appear.
#[cfg(test)]
fn play_through(a: &mut App, w: &Window, pause: bool) -> Result<()> {
    a.start()?;
    let chart = a.chart.as_ref().unwrap();
    let notes: Vec<_> = chart.notes.iter().map(|n| (n.t, n.p, n.hand)).collect();
    let last = notes.last().unwrap().0;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut waited = 0;
    while a.page != Page::Results {
        // A frame passes between two updates, also after the start.
        thread::sleep(Duration::from_millis(8));
        let t = a.time;
        let grips = [0, 1].map(|hand| {
            let mut own = notes.iter().filter(|n| n.2 == hand);
            let next = own.clone().find(|n| n.0 + 0.5 > t).or(own.next_back());
            let (at, spot, _) = *next.unwrap();
            // The last swing stops inside its note, which keeps its rating open.
            let top = if at == last { 5. } else { 100. };
            let half = (1000. * (t - at)).clamp(-100., top).to_radians() * 0.5;
            Some(Pose {
                q: [half.sin(), 0., 0., half.cos()],
                p: V(spot.0, spot.1, 0.),
            })
        });
        if a.page == Page::Paused {
            waited += 1;
            if waited == 10 {
                a.act(Action::Pause);
            }
        }
        let ctl = Control {
            grips,
            back: pause && waited == 0 && t > 0.9,
            ..Control::default()
        };
        let head = Pose {
            p: V(0., 1.55, 0.),
            ..Pose::default()
        };
        a.update(w, [None; 2], head, ctl);
        anyhow::ensure!(Instant::now() < deadline, "VR fixture timed out");
    }
    Ok(())
}

#[test]
#[ignore = "requires Windows OpenGL and a playback device"]
fn recordings_start_pause_and_end_like_the_mods() -> Result<()> {
    use std::fs;
    let _device = crate::audio::DEVICE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("pulsecut-run-{}", std::process::id()));
    fs::create_dir(&dir)?;
    silent_song(
        &dir,
        96_000,
        r#"{"colorNotes":[{"b":1.2,"x":1,"y":1,"c":0,"d":0},{"b":2.4,"x":2,"y":1,"c":1,"d":0},{"b":3.2,"x":1,"y":1,"c":0,"d":0}]}"#,
    )?;
    let mut w = Window::new(true)?;
    w.poll();
    let mut a = App::new(
        dir.clone(),
        Some(dir.join("none.saber")),
        Some(dir.join("none.json")),
        true,
    )?;
    a.prefs.board = 0;
    a.recording_dir = dir.clone();
    a.controllers = Editor::new(dir.join("local-controls.json"));
    a.controllers.draft.hands = [[0.; 7]; 2];
    a.controllers.edit(controllers::Edit::Toggle)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    while !a.ready() {
        a.tasks();
        anyhow::ensure!(Instant::now() < deadline, "VR fixture failed to load");
        thread::sleep(Duration::from_millis(10));
    }
    // Loading the library replaces the board. Install the test board afterwards
    // so these simulated plays cannot be appended to the player's score file.
    let scores = dir.join("fixture-scores.jsonl");
    a.board = Board::load(&a.songs, scores.clone(), &dir);
    // One paused run with automatic height, then one with a fixed height.
    for paused in [true, false] {
        a.placement = (None, 1.7, paused);
        play_through(&mut a, &w, paused)?;
        let file = a.last_recording.clone().context("Missing recording")?;
        let data = fs::read(file.with_extension("bsor"))?;
        let folder = std::env::var_os("PULSECUT_TEST_RECORDINGS").map(PathBuf::from);
        if let Some(folder) = &folder {
            fs::write(folder.join(format!("paused-{paused}.bsor")), &data)?;
        }
        let (replay, motion) = crate::bsor::from_bytes(&data)?;
        let frames = &motion.frames;
        let opening = frames.iter().filter(|f| f.time == 0.).count();
        assert!((5..=7).contains(&opening), "{opening} updates at the start");
        // The first update comes before any tracking.
        assert_eq!(frames[0].head.p, V::ZERO);
        let hands = frames[0].hands.map(|h| h.unwrap().p);
        assert_eq!(hands, [V(-0.2, 0.2, 0.), V(0.2, 0.2, 0.)]);
        assert_eq!(frames[1].head.p, V(0., 1.55, 0.));
        // The run ends in the first update of the song's last 0.2 seconds.
        let end = a.duration - 0.2;
        let [.., before, last] = &frames[..] else {
            anyhow::bail!("Recording too short")
        };
        assert!(before.time < end && last.time >= end);
        // The last cut had no final rating yet.
        assert_eq!(replay.notes.len(), 2);
        assert!(replay.notes.iter().all(|n| n.event == 0));
        assert_eq!(crate::game::verify::recompute(&replay), replay.score as u64);
        if paused {
            assert_eq!(motion.heights[0], (0., 1.7));
            let heights = motion.heights.iter().filter(|h| h.0 == 0.).count();
            assert_eq!(heights, opening + 1);
            let [(at, _)] = motion.pauses[..] else {
                anyhow::bail!("Expected one pause")
            };
            let stopped: Vec<_> = frames.iter().filter(|f| f.time == at).collect();
            assert_eq!(stopped.len(), 2);
            assert!(stopped[1].fps > 15, "{} fps", stopped[1].fps);
        } else {
            assert!(motion.heights.is_empty() && motion.pauses.is_empty());
        }
        a.act(Action::Back);
    }
    assert_eq!(fs::read_to_string(&scores)?.lines().count(), 2);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(test)]
fn vr_session(a: &mut App, w: &mut Window) -> Result<()> {
    let y = 0.69;
    let x = (y * w.w as f32 / w.h as f32).atan();
    // The rays below are built for a nearly unshifted grip.
    a.controllers.draft.hands = [[0.; 7]; 2];
    a.controllers.edit(controllers::Edit::Adjust(0, 0, 1))?;
    a.controllers.edit(controllers::Edit::Save)?;
    // A click and keypress on the monitor must never drive the game in VR.
    w.mouse = (1130., 34.);
    w.click = true;
    w.keys = vec![VK_ESCAPE, VK_F5];
    w.chars = vec!['x'];
    let point = |a: &App, x, y| {
        let p = V(0.13, 1.17, -0.25);
        let wide = a.page == Page::Library && a.keyboard.is_none() && a.reset_view.is_none();
        let surface = if a.practice_page() {
            MenuSurface::beside_lanes(1.275)
        } else {
            MenuSurface::new(1.275, a.prefs.menu_scale, wide)
        };
        let target = if a.keyboard.is_some() {
            crate::scene::KeyboardPlane(1.275).world(panel(x, y, 0.))
        } else {
            surface.curved(panel(x, y, 0.))
        };
        Some(camera::aim(p, target - p))
    };
    let aim = |a: &mut App, hand: usize, x, y, click| {
        let mut hands = [point(a, 1150., -55.); 2];
        hands[hand] = point(a, x, y);
        let mut ctl = Control::default();
        ctl.select[hand] = click;
        ctl.grips = hands;
        // Grip calibration is on. The unadjusted aim ray misses the button.
        a.update(w, [point(a, 10., -110.); 2], Pose::default(), ctl);
    };
    let drag = |a: &mut App, x, y, click| {
        let mut ctl = Control::default();
        ctl.select[1] = click;
        ctl.held[1] = true;
        ctl.grips = [point(a, 1150., -55.), point(a, x, y)];
        a.update(w, [point(a, 10., -110.); 2], Pose::default(), ctl);
    };
    let back = |a: &mut App| {
        a.update(
            w,
            [None; 2],
            Pose::default(),
            Control {
                back: true,
                ..Default::default()
            },
        )
    };
    let capture = |name: &str| -> Result<()> {
        if let Some(dir) = std::env::var_os("PULSECUT_TEST_SNAPSHOTS") {
            w.snapshot(&PathBuf::from(dir).join(format!("{name}.png")))?;
        }
        Ok(())
    };
    assert!(!a.spectating());
    aim(a, 0, 733., -57., false);
    assert!(a
        .feedback
        .take()
        .iter()
        .all(|p| p.is_some_and(|p| p.seconds == 0.010)));
    aim(a, 0, 733., -57., false);
    assert_eq!(
        a.feedback.take(),
        [None; 2],
        "Holding a pointer still must not buzz again"
    );
    let mirror = |a: &mut App| {
        aim(a, 0, 733., -57., true);
        aim(a, 0, 605., 41., true);
        aim(a, 0, 886., 232., true);
        assert!(a.page == Page::Options && a.section == Section::Display);
        back(a);
    };
    mirror(a);
    assert!(a.running && a.spectating() && a.page == Page::Library && a.query.is_empty());
    a.draw.render(
        camera::aim(V(0., 1.6, 0.), V(0., -1., 0.)),
        [-0.29, 0.29, -0.175, 0.175],
        w.w,
        w.h,
    );
    capture("standing-guide")?;
    a.open_keyboard(Input::Search);
    aim(a, 0, 94., 412., true);
    assert_eq!(a.query, "a");
    aim(a, 1, 480., 348., false);
    a.draw.render(
        camera::aim(V(0., 1.62, 0.), V(0., -0.46, -1.)),
        [-1., 1., -0.79, 0.79],
        w.w,
        w.h,
    );
    capture("vr-near-keyboard")?;
    back(a);
    assert!(a.keyboard.is_none() && a.query.is_empty());
    let until = Instant::now() + Duration::from_secs(10);
    while !a.ready() {
        assert!(Instant::now() < until, "Search cancel timed out");
        aim(a, 0, 1150., -55., false);
        thread::sleep(Duration::from_millis(5));
    }
    let selected = a.filter[a.sel];
    let chart_score = a.chart.as_ref().unwrap().max_score;
    aim(a, 0, 65., 208., true);
    assert!(a.page == Page::Library && a.library.drawer.is_some());
    if a.library.sort_top > 0. {
        aim(a, 0, 217., 255., true);
        aim(a, 0, 217., 255., false);
        assert_eq!(a.library.sort_top, 0.);
    }
    aim(a, 0, 65., 300., false);
    a.desktop(w);
    capture("sort-dropdown")?;
    aim(a, 1, 65., 468., true);
    assert!(a.page == Page::Library && a.library.drawer.is_none() && a.sort == 3);
    assert_eq!(a.filter[a.sel], selected);
    assert_eq!(a.chart.as_ref().unwrap().max_score, chart_score);
    aim(a, 0, 287., 208., true);
    assert!(a.descending);
    aim(a, 1, 287., 208., true);
    assert!(!a.descending);
    aim(a, 0, 65., 208., true);
    aim(a, 1, 65., 272., true);
    assert_eq!(a.sort, 0);
    if a.sort_data.list_count() == 0 {
        aim(a, 1, 912., 45., true);
        assert!(a.page == Page::Songs);
        back(a);
        assert!(a.page == Page::Library && a.filter[a.sel] == selected);
        aim(a, 0, 1170., 45., true);
    } else {
        aim(a, 0, 1170., 45., true);
        assert!(a.library.drawer == Some(browser::Drawer::Playlists));
        aim(a, 1, 998., 49., true);
    }
    assert!(a.keyboard.is_some());
    aim(a, 1, 550., 220., false);
    a.draw.render(
        camera::aim(V(0., 1.62, 0.), V(0., -0.8, -1.)),
        [-0.53, 0.53, -0.345, 0.345],
        w.w,
        w.h,
    );
    capture("new-playlist")?;
    back(a);
    if a.library.drawer.is_some() {
        back(a);
    }
    assert!(a.keyboard.is_none() && a.library.drawer.is_none());
    assert_eq!(a.filter[a.sel], selected);
    aim(a, 1, 371., 208., true);
    assert!(a.library.drawer == Some(browser::Drawer::Filters));
    aim(a, 0, 1217., 225., true);
    assert!(a.filter.is_empty());
    aim(a, 0, 1181., 151., true);
    assert_eq!(a.filter.len(), 1);
    back(a);
    assert!(a.library.drawer.is_none());
    aim(a, 1, 944., -57., true);
    assert!(matches!(a.reset_view, Some(view::Reset::Panel)));
    aim(a, 0, 938., 273., false);
    a.desktop(w);
    capture("reset-view")?;
    aim(a, 1, 938., 273., true);
    let looking_down = camera::aim(V(0., 1.62, 0.), V(0., -1., -0.36));
    let lower = |a: &mut App, y, tracked, select, held| {
        let grip = Pose {
            p: V(0.18, y, -0.37),
            ..Default::default()
        };
        a.update(
            w,
            [None; 2],
            looking_down,
            Control {
                grips: [Some(Pose::default()), Some(grip)],
                grip_tracked: [true, tracked],
                head_tracked: true,
                select,
                held,
                ..Default::default()
            },
        );
    };
    lower(a, 1., true, [false, true], [false, true]);
    lower(a, 0.5, true, [false; 2], [false; 2]);
    lower(a, 0.2, false, [false; 2], [false; 2]);
    lower(a, 0.19, true, [false, true], [false, true]);
    lower(a, 0.14, true, [true, false], [true, false]);
    assert!(matches!(
        a.reset_view,
        Some(view::Reset::Preview { hand: 1, .. })
    ));
    assert_eq!(a.prefs.view.floor, 0.);
    a.draw
        .render(looking_down, [-0.94, 0.94, -0.6, 0.6], w.w, w.h);
    capture("floor-preview")?;
    lower(a, 0.12, true, [false, true], [false, true]);
    assert!(matches!(a.reset_view, Some(view::Reset::Panel)));
    assert_eq!(a.prefs.view.floor, 0.12);
    aim(a, 0, 952., 156., true);
    let facing = camera::aim(V(0., 1.62, 0.), V(1., 0., 0.));
    a.update(
        w,
        [None; 2],
        facing,
        Control {
            head_tracked: true,
            ..Default::default()
        },
    );
    a.draw.render(facing, [-0.94, 0.94, -0.6, 0.6], w.w, w.h);
    capture("forward-preview")?;
    a.update(
        w,
        [None; 2],
        facing,
        Control {
            head_tracked: true,
            select: [true, false],
            ..Default::default()
        },
    );
    assert!((a.view_transform().dir(facing.dir(V::FRONT)) - V::FRONT).len() < 1e-5);
    assert_eq!(a.prefs.view.floor, 0.12);
    // Next frame arrives in the calibrated space, with the user facing the menu.
    a.update(
        w,
        [None; 2],
        Pose {
            p: V(0., 1.62, 0.),
            ..Default::default()
        },
        Control::default(),
    );
    back(a);
    assert!(a.reset_view.is_none() && a.page == Page::Library);
    aim(a, 1, 733., -57., true);
    aim(a, 1, 1115., 136., false);
    assert!(a.page == Page::Options && a.section == Section::Audio);
    a.desktop(w);
    capture("spatial-audio")?;
    assert!(a.prefs.haptics && a.prefs.trails && a.prefs.previews);
    assert_eq!(a.prefs.sound.route, audio::OutputRoute::Headset);
    let playing = a.preview_audio.is_some();
    drag(a, 110., 428., true);
    assert_eq!(a.prefs.sound.volume, 0.1);
    drag(a, 314., 390., false);
    assert_eq!(a.preview_audio.is_some(), playing);
    assert!(a.slider.is_some_and(|s| s.unsaved));
    drag(a, 885., 360., true);
    assert_eq!(a.prefs.sound.hit_volume, 0.5);
    drag(a, 984., 400., false);
    aim(a, 1, 944., 392., false);
    assert!(a.slider.is_none());
    assert_eq!((a.prefs.sound.volume, a.prefs.sound.hit_volume), (0.5, 0.7));
    // An open list covers the volume below it.
    aim(a, 1, 886., 237., true);
    assert!(a.open_list == Some(browser::AudioList::Sounds));
    aim(a, 0, 760., 410., false);
    a.desktop(w);
    capture("hit-sounds")?;
    aim(a, 1, 886., 358., true);
    assert!(a.open_list.is_none() && a.prefs.sound.hit_volume == 0.7);
    assert_eq!(a.prefs.sound.hit_sound, audio::HitSound::ChromapperTick);
    // Each timing has its own offset.
    aim(a, 1, 1109., 590., true);
    assert!(!a.prefs.sound.on_beat);
    let offsets = |a: &App| (a.prefs.sound.hit_start, a.prefs.sound.hit_offset);
    assert_eq!(offsets(a), (1, audio::HIT_OFFSET));
    a.desktop(w);
    capture("hit-start")?;
    aim(a, 0, 921., 590., true);
    assert_eq!(offsets(a), (0, audio::HIT_OFFSET));
    aim(a, 1, 1015., 488., true);
    assert!(a.prefs.sound.on_beat);
    aim(a, 1, 1109., 590., true);
    assert_eq!(offsets(a), (0, 190));
    aim(a, 0, 921., 590., true);
    assert_eq!(offsets(a), (0, 185));
    a.desktop(w);
    capture("hit-timing")?;
    aim(a, 0, 314., 189., true);
    assert!(a.open_list == Some(browser::AudioList::Outputs));
    aim(a, 0, 314., 189., false);
    a.desktop(w);
    capture("outputs")?;
    back(a);
    assert!(a.open_list.is_none() && a.page == Page::Options);
    aim(a, 0, 314., 189., true);
    aim(a, 1, 1075., 690., true);
    assert!(a.open_list.is_none());
    assert_eq!(a.prefs.sound.route, audio::OutputRoute::Headset);
    aim(a, 1, 605., 41., true);
    assert!(a.page == Page::Options && a.section == Section::Display);
    for (x, samples) in [(250., 2), (379., 4), (508., 8), (121., 0)] {
        aim(a, 0, x, 232., true);
        assert_eq!(a.draw.samples, samples);
    }
    aim(a, 1, 929., 364., true);
    assert_eq!(a.prefs.camera_smoothing, 8);
    aim(a, 1, 220., 620., false);
    a.desktop(w);
    capture("settings")?;
    for (x, scale) in [(314., 115), (486., 130), (142., 100)] {
        aim(a, 1, x, 364., true);
        assert_eq!(a.prefs.menu_scale, scale);
    }
    back(a);
    assert!(a.page == Page::Library);
    // Open Songs, then load the current folder again from the list.
    aim(a, 1, 733., -57., true);
    aim(a, 1, 812., 41., true);
    assert!(a.page == Page::Songs);
    let until = Instant::now() + Duration::from_secs(20);
    while a.folders.list.is_empty() {
        assert!(Instant::now() < until, "Song folders timed out");
        aim(a, 1, 1150., -55., false);
        thread::sleep(Duration::from_millis(5));
    }
    a.desktop(w);
    capture("song-folders")?;
    let root = a.discover.root.clone();
    assert_eq!(a.folders.list[0].path, root);
    aim(a, 1, 500., 142., true);
    assert_eq!(a.folders.opening, Some(root.clone()));
    while a.folders.opening.is_some() || !a.ready() {
        assert!(Instant::now() < until, "Song folder timed out");
        aim(a, 1, 1150., -55., false);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(a.page == Page::Library && a.songs.len() == 1);
    assert_eq!(a.prefs.levels, Some(root));
    aim(a, 1, 944., -57., true);
    aim(a, 1, 702., 509., true);
    assert!((a.prefs.view.floor - 0.11).abs() < 1e-5);
    aim(a, 1, 1022., 509., true);
    assert!((a.prefs.view.floor - 0.12).abs() < 1e-5);
    aim(a, 1, 938., 397., true);
    let tip = V(0.01, -0.03, 0.09);
    let floor = a.prefs.view.floor;
    for i in 0..=200 {
        // Release, hold through one circle, then release again.
        let held = i > 0 && i < 200;
        let (s, c) = (i as f32 / 100. * std::f32::consts::PI).sin_cos();
        let mut grip = camera::aim(V::ZERO, V(0.45 * c, 0.9, 0.45 * s));
        grip.p = V(0.18, -0.05, -0.37) - grip.dir(tip);
        a.update(
            w,
            [None; 2],
            looking_down,
            Control {
                grips: [None, Some(grip)],
                grip_tracked: [false, true],
                head_tracked: true,
                held: [false, held],
                ..Default::default()
            },
        );
        if i == 60 {
            a.draw
                .render(looking_down, [-0.94, 0.94, -0.6, 0.6], w.w, w.h);
            capture("tip-calibration")?;
        }
    }
    assert!(matches!(a.reset_view, Some(view::Reset::Panel)));
    assert!((a.prefs.view.tips[1].unwrap() - tip).len() < 1e-3);
    assert!((a.prefs.view.floor - floor + 0.05).abs() < 1e-3);
    // The floor reset now follows the measured end instead of the grip.
    aim(a, 1, 938., 273., true);
    let floor = a.prefs.view.floor;
    lower(a, 0.2, true, [false; 2], [false; 2]);
    lower(a, 0.2, true, [false, true], [false, true]);
    assert!((a.prefs.view.floor - floor - 0.17).abs() < 2e-3);
    // Look ahead again, so the captures below show their menus.
    a.update(
        w,
        [None; 2],
        Pose {
            p: V(0., 1.62, 0.),
            ..Default::default()
        },
        Control::default(),
    );
    aim(a, 1, 911., 618., true);
    assert!(std::mem::take(&mut a.restore_floor));
    assert_eq!(a.prefs.view, view::Calibration::default());
    back(a);
    aim(a, 1, 762., 635., true);
    assert!(a.page == Page::Options && a.section == Section::Practice);
    aim(a, 1, 290., 154., false);
    a.desktop(w);
    capture("practice")?;
    back(a);
    // Side panels are photographed from where the player stands, looking at their middle.
    let side_panel = |a: &App, x: f32, name: &str| -> Result<()> {
        let eye = V(0., 1.62, 0.);
        let target = MenuSurface::new(1.275, 100, true).curved(panel(x, 350., 0.));
        a.draw.render(
            camera::aim(eye, target - eye),
            [-0.65, 0.65, -0.44, 0.44],
            w.w,
            w.h,
        );
        capture(name)
    };
    let left_panel = |a: &App, name: &str| side_panel(a, -625., name);
    aim(a, 0, -241., 49., true);
    assert!(a.section == Section::Hud);
    aim(a, 1, 80., 172., false);
    a.desktop(w);
    capture("hud-editor")?;
    hud_editor::walkthrough(a, w, &capture)?;
    assert!(a.page == Page::Library);
    aim(a, 0, -433., 49., true);
    assert!(
        a.library.wing == browser::Wing::Colors
            && a.draw.wall_color == [1.; 4]
            && !a.draw.fill_walls
    );
    aim(a, 0, -625., 125., true);
    let scheme = a.draw.scheme.unwrap();
    aim(a, 1, -646., 218., true);
    aim(a, 0, -598., 340., true);
    aim(a, 1, -394., 218., true);
    aim(a, 1, -394., 290., true);
    assert!(!a.draw.arrow_glow);
    assert_eq!(a.draw.wall_color, [1.; 4]);
    assert!(a.draw.fill_walls && a.draw.scheme == Some(scheme));
    aim(a, 1, -416., 524., true);
    assert_eq!(a.draw.accuracy_dot, Some(crate::game::accuracy_radius(11)));
    aim(a, 1, -394., 614., true);
    assert!(a.draw.accuracy_outline);
    aim(a, 1, -394., 614., true);
    assert!(!a.draw.accuracy_outline);
    aim(a, 1, -1000., 85., false);
    left_panel(a, "colors")?;
    // One press turns the dot off or on, and its score stays.
    aim(a, 1, -394., 416., true);
    assert!(a.draw.accuracy_dot.is_none());
    aim(a, 1, -1000., 85., false);
    left_panel(a, "colors-dot-off")?;
    aim(a, 1, -394., 416., true);
    assert_eq!(a.draw.accuracy_dot, Some(crate::game::accuracy_radius(11)));
    aim(a, 1, -394., 416., true);
    assert!(a.draw.accuracy_dot.is_none());
    drag(a, -969., 409., true);
    assert!(a.draw.wall_color[0] < 0.1);
    drag(a, -810., 465., false);
    assert_eq!(a.draw.wall_color[1], 1.);
    assert!((a.draw.wall_color[0] - 0.5).abs() < 0.01);
    aim(a, 0, -708., 614., true);
    assert_eq!(a.draw.scheme, Some([scheme[1], scheme[0]]));
    aim(a, 1, -394., 218., true);
    aim(a, 1, -394., 290., true);
    assert!(a.draw.arrow_glow);
    aim(a, 0, -1009., 125., true);
    assert!(!a.draw.fill_walls && a.draw.wall_color == [1.; 4]);
    aim(a, 0, -817., 49., true);
    aim(a, 1, -357., 295., true);
    assert!((a.draw.note_scale - 1.05).abs() < 0.001);
    aim(a, 0, -850., 295., false);
    left_panel(a, "note-size")?;
    aim(a, 1, -235., 295., true);
    assert_eq!(a.draw.note_scale, 1.);
    let njs = a.chart.as_ref().unwrap().speed;
    let rate = a.prefs.mods.rate();
    let ms = 1000. * a.chart.as_ref().unwrap().wall_jump(njs) / rate;
    aim(a, 0, -1000., 85., false);
    left_panel(a, "jump-auto")?;
    // Selecting a number keeps it, and Auto turns off.
    aim(a, 1, -390., 459., true);
    assert!(!a.prefs.jump_meters);
    assert_eq!(a.prefs.jump_value, Some(ms.round()));
    aim(a, 1, -391., 527., true);
    let next = ((ms.round() / 5.).floor() + 1.) * 5.;
    assert_eq!(a.prefs.jump_value, Some(next));
    // The rays land a few pixels off, at most one step of the slider.
    let near = |a: &App, ms: f32| {
        let value = a.prefs.jump_value.unwrap();
        value % 10. == 0. && (value - ms).abs() <= 10.
    };
    drag(a, -866., 527., true);
    assert!(near(a, 450.));
    // The slider follows the ray outside its own bounds until the trigger is released.
    drag(a, -300., 600., false);
    assert_eq!(a.prefs.jump_value, Some(1200.));
    drag(a, -785., 480., false);
    assert!(near(a, 600.));
    assert!(a.slider.is_some_and(|s| s.unsaved));
    aim(a, 1, -1000., 85., false);
    assert!(a.slider.is_none());
    left_panel(a, "jump-distance")?;
    let half = a.prefs.jump_half(rate, njs, None).unwrap();
    aim(a, 1, -871., 459., true);
    assert!(a.prefs.jump_meters);
    assert!((a.prefs.jump_half(rate, njs, None).unwrap() - half).abs() < 1e-5);
    aim(a, 1, -1000., 85., false);
    left_panel(a, "jump-meters")?;
    aim(a, 1, -249., 527., true);
    assert!(a.prefs.jump_value.is_none());
    aim(a, 1, -249., 527., true);
    assert!((a.prefs.jump_half(rate, njs, None).unwrap() - half).abs() < 1e-5);
    aim(a, 1, -249., 527., true);
    assert!(a.prefs.jump_value.is_none());
    aim(a, 1, -812., 365., true);
    assert!(!a.prefs.haptics);
    aim(a, 0, -812., 365., true);
    assert!(a
        .feedback
        .take()
        .iter()
        .all(|p| p.is_some_and(|v| v.strength > 0.)));
    aim(a, 0, -860., 202., true);
    assert!(a.page == Page::Equipment(Equipment::Hsv));
    back(a);
    assert!(a.page == Page::Library);
    aim(a, 0, -860., 128., true);
    assert!(a.page == Page::Controllers);
    aim(a, 1, 12., 85., false);
    a.desktop(w);
    capture("offsets")?;
    back(a);
    assert!(a.page == Page::Library);
    aim(a, 0, -625., 49., true);
    aim(a, 1, -880., 575., true);
    assert!(!a.prefs.trails);
    aim(a, 0, -880., 575., true);
    assert!(a.prefs.trails);
    aim(a, 1, -640., 388., false);
    left_panel(a, "trails")?;
    assert!(a.draw.hologram.is_some() && a.pointing[1]);
    // Beside the menu nothing makes the saber look longer.
    aim(a, 1, -600., 790., false);
    left_panel(a, "no-line")?;
    assert!(!a.pointing[1]);
    // A longer saber still fits its place.
    let size = |a: &App| a.draw.hologram.unwrap().size;
    let usual = size(a);
    aim(a, 0, -767., 182., true);
    aim(a, 1, -694., 241., true);
    aim(a, 1, -694., 300., false);
    left_panel(a, "saber-model")?;
    assert!(a.prefs.model.saber.scale[2] > 1. && size(a) < usual);
    aim(a, 1, -884., 241., true);
    assert!((a.prefs.model.saber.scale[2] - 1.).abs() < 1e-5);
    aim(a, 0, -993., 182., true);
    // A large collection should be reachable without cycling through every item.
    let original_files = a.saber.files.len();
    a.saber
        .files
        .extend((1..=17).map(|i| PathBuf::from(format!("Example {i}.saber"))));
    aim(a, 1, -900., 123., true);
    assert!(a.page == Page::Equipment(Equipment::Saber));
    aim(a, 1, 234., 184., false);
    a.desktop(w);
    capture("equipment")?;
    // The stick scrolls only while its own ray is on the list.
    for (at, moves) in [(None, false), (Some((334., 200.)), true)] {
        thread::sleep(Duration::from_millis(20));
        let ray = at.and_then(|(x, y)| point(a, x, y));
        a.update(
            w,
            [None; 2],
            Pose::default(),
            Control {
                scroll: -1.,
                grips: [ray, None],
                ..Default::default()
            },
        );
        assert_eq!(a.picker_list.top > 0., moves);
    }
    a.desktop(w);
    capture("equipment-scrolled")?;
    aim(a, 0, 1154., 630., true);
    aim(a, 0, 2., 2., false);
    let end = a.saber.files.len().div_ceil(2).saturating_sub(7);
    assert!(a.picker_list.top == end as f32 && a.picker_list.drag.is_none());
    aim(a, 0, 1154., 150., true);
    aim(a, 0, 2., 2., false);
    assert_eq!(a.picker_list.top, 0.);
    aim(a, 0, 234., 180., true);
    assert!(a.page == Page::Library && a.saber.current().is_none());
    // The library walkthrough later loads an installed saber if one exists.
    a.saber.files.truncate(original_files);
    aim(a, 0, 1230., 164., true);
    aim(a, 0, 184., 49., true);
    assert!(a.favorites_only && a.filter.len() == 1);
    aim(a, 1, 508., 567., false);
    a.desktop(w);
    capture("favorite")?;
    aim(a, 0, 184., 49., true);
    aim(a, 0, 1230., 164., true);
    assert!(a.prefs.favorites.is_empty());
    aim(a, 0, 421., 142., true);
    aim(a, 1, 237., 431., false);
    a.desktop(w);
    capture("search")?;
    aim(a, 1, 185., 420., true);
    aim(a, 0, 1030., 567., true);
    assert_eq!(a.query, "s");
    assert_eq!(a.filter.len(), 1);
    back(a);
    assert!(a.query.is_empty());
    a.show_hub(0, 0);
    assert!(a.page == Page::Library && a.prefs.board == 0);
    aim(a, 0, 2100., 114., true);
    assert!(a.page == Page::Hub && a.hub.tab == hub::REPLAYS && a.recordings.selected);
    back(a);
    assert!(a.page == Page::Library && a.prefs.board == 0);
    aim(a, 0, 1166., -63., true);
    assert!(a.page == Page::Exit);
    aim(a, 1, 120., 122., false);
    a.desktop(w);
    capture("exit-menu")?;
    back(a);
    aim(a, 1, 733., -57., true);
    back(a);
    assert!(a.page == Page::Library);
    aim(a, 0, -625., 49., true);
    let old = a.prefs.model.trail.width;
    aim(a, 1, -694., 300., true);
    assert!(a.prefs.model.trail.width > old);
    let once = a.prefs.model.trail.width;
    let hold = |a: &mut App, x| {
        a.held_control.as_mut().unwrap().2 = Instant::now();
        a.update(
            w,
            [None; 2],
            Pose::default(),
            Control {
                grips: [None, point(a, x, 300.)],
                held: [false, true],
                ..Control::default()
            },
        );
    };
    hold(a, -694.);
    let twice = a.prefs.model.trail.width;
    assert!(twice > once);
    hold(a, -884.);
    assert_eq!(a.prefs.model.trail.width, twice);
    assert!(a.held_control.is_none());
    aim(a, 1, -884., 300., true);
    aim(a, 1, -694., 511., true);
    assert_eq!(a.prefs.model.trail.offset, 0.005);
    assert_eq!(
        crate::saber_settings::Settings::from_value(&a.prefs.model.to_value())
            .trail
            .offset,
        0.005
    );
    aim(a, 1, -694., 300., false);
    a.desktop(w);
    capture("library-trail")?;
    aim(a, 1, -880., 641., true);
    assert_eq!(a.prefs.model.trail.width, old);
    assert_eq!(a.prefs.model.trail.offset, 0.);
    aim(a, 1, -940., 48., true);
    aim(a, 1, -305., 512., true);
    assert!(a.prefs.mods.auto);
    aim(a, 1, 1., 1., false);
    a.desktop(w);
    capture("spatial-modifiers")?;
    assert!(a.page == Page::Library);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !a.ready() {
        a.tasks();
        anyhow::ensure!(Instant::now() < deadline, "VR audio timeout {}", a.error);
        thread::sleep(Duration::from_millis(5));
    }
    aim(a, 1, 1065., 640., true);
    assert!(a.page == Page::Playing && a.menu_frame);
    aim(a, 0, 570., 630., false);
    assert!(!a.menu_frame && a.spectating());
    back(a);
    assert!(a.page == Page::Paused && a.menu_frame && a.spectating());
    back(a);
    assert!(a.page == Page::Paused && a.audio.is_some() && a.resume_at.is_some());
    a.resume_at = Some(Instant::now() + Duration::from_millis(650));
    aim(a, 0, 610., 370., false);
    a.desktop(w);
    capture("resume-countdown")?;
    back(a);
    assert!(a.page == Page::Paused && a.resume_at.is_none());
    a.desktop(w);
    capture("vr-pause")?;
    aim(a, 0, 600., 567., true);
    aim(a, 0, 944., 273., true);
    assert!(matches!(
        a.reset_view,
        Some(view::Reset::Preview { hand: 0, .. })
    ));
    back(a);
    assert!(matches!(a.reset_view, Some(view::Reset::Panel)));
    back(a);
    assert!(a.reset_view.is_none() && a.prefs.view == view::Calibration::default());
    assert!(a.page == Page::Paused && a.resume_at.is_none());
    aim(a, 0, 904., 567., true);
    assert!(!a.spectating());
    aim(a, 1, 904., 567., true);
    assert!(a.spectating());
    aim(a, 1, 233., 474., true);
    assert!(a.page == Page::Library);
    // Optional live UI check against a public Standard Hard map with replays.
    if let Some(folder) = std::env::var_os("PULSECUT_TEST_BOARD_MAP") {
        a.songs = library::index(Path::new(&folder))?;
        a.sort_data = browser::SortData::load(&a.songs);
        a.refilter();
        a.diff = a.songs[0]
            .diffs
            .iter()
            .position(|d| d.label == "Standard Hard")
            .context("Missing Hard chart")?;
        a.read_chart();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            aim(a, 1, 922., 615., false);
            if a.ready() && !a.loading_covers() {
                break;
            }
            anyhow::ensure!(Instant::now() < until, "Map or cover timed out");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(a
            .covers
            .slot(a.songs[0].cover.as_deref().context("No art")?)
            .is_some());
        a.desktop(w);
        capture("spatial-song")?;
        a.draw.render(
            Pose {
                p: V(0., 1.5, 0.),
                ..Default::default()
            },
            [-x, x, -y.atan(), y.atan()],
            w.w,
            w.h,
        );
        capture("spatial-curved")?;
        // Clicking the cover stops and restarts the preview.
        let playing = a.preview_audio.is_some();
        aim(a, 1, 761., 214., true);
        assert_ne!(a.preview_audio.is_some() || a.preview_pending, playing);
        aim(a, 1, 761., 214., false);
        a.desktop(w);
        capture("cover-play")?;
        aim(a, 1, 761., 214., true);
        aim(a, 1, 761., 214., false);
        a.desktop(w);
        capture("cover-stop")?;
        // Every mode has its own tab and opens near the current difficulty.
        let (diffs, diff) = (a.songs[0].diffs.clone(), a.diff);
        let last = a.prefs.last_chart.clone();
        let hard = diffs[diff].clone();
        let add = |a: &mut App, label: &str| {
            let mut d = hard.clone();
            d.label = label.to_owned();
            a.songs[0].diffs.push(d);
        };
        add(a, "Lawless Easy");
        add(a, "Lawless Hard");
        add(a, "Lawless Expert+");
        aim(a, 1, 870., 342., true);
        assert_eq!(a.songs[0].diffs[a.diff].label, "Lawless Hard");
        aim(a, 1, 1., 1., false);
        aim(a, 0, 1., 1., false);
        a.desktop(w);
        capture("modes-two")?;
        for label in ["OneSaber", "NoArrows", "90Degree", "360Degree", "Lightshow"] {
            add(a, &format!("{label} Hard"));
        }
        aim(a, 1, 1., 1., false);
        aim(a, 0, 1., 1., false);
        a.desktop(w);
        capture("modes-all")?;
        a.songs[0].diffs = diffs;
        a.diff = diff;
        a.prefs.last_chart = last;
        a.read_chart();
        let until = Instant::now() + Duration::from_secs(10);
        while !a.ready() {
            a.tasks();
            anyhow::ensure!(Instant::now() < until, "Chart timed out");
            thread::sleep(Duration::from_millis(5));
        }
        aim(a, 1, 754., 638., true);
        aim(a, 0, 360., 300., true);
        let limit = a.chart.as_ref().unwrap().beat_limit(a.duration - 0.1);
        assert!((a.practice_values().0 - limit / 2).abs() <= 3);
        let c = a.chart.as_ref().unwrap();
        let beat = a.practice_values().0;
        let near = |b: i32| (c.beat_info(b).0 - c.beat_info(beat).0.round()).abs();
        assert!(near(beat) <= near(beat - 1) && near(beat) <= near(beat + 1));
        let (_, bpm, njs) = a.practice_values();
        aim(a, 0, 930., 380., true);
        aim(a, 1, 930., 480., true);
        assert_eq!(a.practice_values().1, bpm + 1.);
        assert_eq!(a.practice_values().2, njs + 1.);
        aim(a, 1, 174., 178., false);
        a.desktop(w);
        capture("practice-song")?;
        a.draw.render(
            Pose {
                p: V(0., 1.62, 0.),
                ..Default::default()
            },
            [-1., 0.5, -0.6, 0.45],
            w.w,
            w.h,
        );
        capture("practice-lanes-vr")?;
        // Walls reaching far to the left must not cross the settings panel.
        let beat = a.practice_values().0;
        let c = a.chart.as_mut().unwrap();
        if let Some(t) = c.walls.first().map(|w| w.t) {
            let shapes: Vec<_> = c.walls.iter().map(|w| (w.center, w.ext)).collect();
            for w in &mut c.walls {
                w.center.0 = -3.;
                w.ext.0 = 3.;
            }
            let at = c.beat_limit(t);
            a.act(Action::Set(browser::Setting::StartAt(at)));
            a.lanes = None;
            aim(a, 1, 174., 178., false);
            a.draw.render(
                Pose {
                    p: V(0., 1.62, 0.),
                    ..Default::default()
                },
                [-1., 0.5, -0.6, 0.45],
                w.w,
                w.h,
            );
            capture("practice-wide-wall")?;
            for (w, (center, ext)) in a.chart.as_mut().unwrap().walls.iter_mut().zip(shapes) {
                (w.center, w.ext) = (center, ext);
            }
            a.act(Action::Set(browser::Setting::StartAt(beat)));
            a.lanes = None;
            aim(a, 1, 174., 178., false);
        } else {
            eprintln!("no walls in the test map");
        }
        let old = a.lanes.as_ref().unwrap().time;
        a.act(Action::Seek(10));
        aim(a, 1, 174., 178., false);
        assert!(a.lanes.as_ref().unwrap().time > old);
        a.act(Action::Seek(-10));
        a.vr = false;
        let quiet = a.practice_values().0;
        let busy = {
            let c = a.chart.as_ref().unwrap();
            let busy = c
                .notes
                .windows(12)
                .min_by(|a, b| (a[11].t - a[0].t).total_cmp(&(b[11].t - b[0].t)))
                .unwrap();
            c.beat_limit(busy[0].t)
        };
        a.act(Action::Set(browser::Setting::StartAt(busy)));
        a.lanes = None;
        a.update(w, [None; 2], Pose::default(), Control::default());
        a.desktop(w);
        capture("practice-lanes-desktop")?;
        // The monitor click left over from the start of this test pressed Back.
        assert!(!a.practice_page());
        a.page = Page::Options;
        a.section = Section::Practice;
        a.training = true;
        a.act(Action::Set(browser::Setting::StartAt(quiet)));
        a.vr = true;
        aim(a, 0, 900., 600., true);
        assert!(a.training && a.capture.is_none() && a.time > 0.);
        let target = a.chart.as_ref().unwrap().beat_info(a.start).0;
        assert_eq!(a.game.as_ref().unwrap().practice_start, target);
        assert!((a.time - (target - 1.)).abs() < 0.1);
        assert_eq!(a.chart.as_ref().unwrap().speed, njs + 1.);
        aim(a, 1, 12., 23., false);
        a.desktop(w);
        capture("practice-hud")?;
        // A close view of the rank letter, at about the size seen in a headset.
        let it = a.draw.hud.layout[3];
        eprintln!("rank scale {} depth {}", it.scale, it.depth);
        let angle = |v: f32| (v / it.depth).atan();
        let (cx, cy) = (it.x, it.y - 1.5);
        a.draw.render(
            Pose {
                p: V(0., 1.5, 0.),
                ..Default::default()
            },
            [
                angle(cx - 1.66),
                angle(cx + 1.66),
                angle(cy - 1.),
                angle(cy + 1.),
            ],
            w.w,
            w.h,
        );
        capture("rank-close")?;
        a.act(Action::Pause);
        aim(a, 1, 2., 2., false);
        a.desktop(w);
        capture("practice-paused")?;
        aim(a, 1, 418., 567., true);
        assert!(a.editing_practice());
        aim(a, 1, 2., 2., false);
        a.desktop(w);
        capture("practice-paused-settings")?;
        // Leaving without a change keeps the same run.
        let (paused, old_rate) = (a.time, a.game.as_ref().unwrap().rate);
        a.act(Action::Back);
        assert!(a.page == Page::Paused && a.training && !a.practice_changed());
        // A new speed and NJS continue from the paused position.
        aim(a, 1, 418., 567., true);
        a.act(Action::Set(browser::Setting::PracticeRate(10, None)));
        a.act(Action::Set(browser::Setting::PracticeNjs(1, None)));
        let edited = a.practice_values();
        a.act(Action::Back);
        assert!(a.page == Page::Paused && a.practice_changed());
        aim(a, 1, 2., 2., false);
        a.desktop(w);
        capture("practice-paused-changed")?;
        aim(a, 1, 874., 473., true);
        assert!(
            a.page == Page::Paused && a.resume_at.is_some(),
            "{}",
            a.error
        );
        let g = a.game.as_ref().unwrap();
        assert!(g.rate > old_rate && !a.practice_changed());
        let from = paused.max(target);
        assert_eq!(g.practice_start, from);
        assert_eq!(a.chart.as_ref().unwrap().speed, edited.2);
        let held = a.time;
        assert!((held - (from - 1.).max(0.)).abs() < 0.001);
        thread::sleep(Duration::from_millis(60));
        assert!((a.audio.as_mut().unwrap().time() - held).abs() < 0.001);
        a.resume(Instant::now());
        thread::sleep(Duration::from_millis(120));
        assert!(a.audio.as_mut().unwrap().time() > held);
        a.act(Action::Pause);
        // Restart uses the edited start point, and the map NJS can be restored.
        aim(a, 1, 418., 567., true);
        a.act(Action::Set(browser::Setting::PracticeReset));
        assert_eq!(a.practice_values().2, njs);
        aim(a, 1, 998., 600., true);
        assert!(
            a.page == Page::Playing && a.training && a.start == 0,
            "{}",
            a.error
        );
        assert_eq!(a.chart.as_ref().unwrap().speed, njs);
        assert_eq!(a.game.as_ref().unwrap().rate, 1.);
        // Put the earlier choice back for the checks below.
        a.act(Action::Set(browser::Setting::PracticeNjs(1, None)));
        a.act(Action::Pause);
        a.act(Action::Back);
        assert_eq!(a.chart.as_ref().unwrap().speed, njs);
        aim(a, 1, 754., 638., true);
        assert_eq!(a.practice_values().2, njs + 1.);
        aim(a, 0, 1090., 165., true);
        assert_eq!(a.practice_values().0, 0);
        back(a);
        // Practice from the pause menu of a normal run.
        assert!(a.page == Page::Library && !a.training && a.game.is_none());
        a.act(Action::Start);
        assert!(a.page == Page::Playing && !a.training, "{}", a.error);
        a.act(Action::Pause);
        aim(a, 1, 2., 2., false);
        a.desktop(w);
        capture("normal-paused")?;
        let (held, speed) = (a.time, a.chart.as_ref().unwrap().speed);
        a.time = 60.;
        let rate = a.practice_plan().unwrap().1;
        aim(a, 1, 418., 567., true);
        assert!(a.editing_practice() && !a.training);
        let (at, plan_rate, _) = a.practice_plan().unwrap();
        assert!(at <= 60. && at > 59., "{at}");
        assert!((plan_rate - rate).abs() < 0.001);
        aim(a, 1, 2., 2., false);
        a.desktop(w);
        capture("normal-practice")?;
        // Back leaves the normal run untouched.
        a.time = held;
        a.act(Action::Back);
        assert!(a.page == Page::Paused && !a.training && a.game.is_some());
        assert_eq!(a.chart.as_ref().unwrap().speed, speed);
        a.time = 60.;
        aim(a, 1, 418., 567., true);
        aim(a, 1, 998., 600., true);
        assert!(a.page == Page::Playing && a.training, "{}", a.error);
        assert!(a.capture.is_none());
        assert_eq!(a.game.as_ref().unwrap().practice_start, at);
        a.act(Action::Pause);
        a.act(Action::Back);
        assert!(a.page == Page::Library && !a.training);
        a.act(Action::Set(browser::Setting::StartAt(0)));
        for (provider, x) in [("bl", 1470.), ("ss", 1710.)] {
            aim(a, 1, x, 55., true);
            let timeout = Instant::now() + Duration::from_secs(55);
            while a.library.pending.is_some() || a.hub.busy() || a.boards.loading_images() {
                aim(a, 1, 2., 2., false);
                anyhow::ensure!(Instant::now() < timeout, "Library board timed out");
                thread::sleep(Duration::from_millis(20));
            }
            assert!(a.page == Page::Library);
            a.desktop(w);
            capture(&format!("library-{provider}"))?;
            assert_eq!(a.hub.rows.len(), 10, "{}", a.hub.status);
            if provider == "bl" {
                assert_eq!(a.library.standby[1].tab, 2);
                while a.library.standby[1].busy() {
                    aim(a, 1, 2., 2., false);
                    anyhow::ensure!(Instant::now() < timeout, "Other board timed out");
                    thread::sleep(Duration::from_millis(15));
                }
                assert_eq!(
                    a.library.standby[1].rows.len(),
                    10,
                    "{}",
                    a.library.standby[1].status
                );
                let loaded = a.library.standby[1].rows.as_ptr();
                aim(a, 1, 1710., 55., true);
                assert!(a.hub.tab == 2 && !a.hub.busy() && a.library.pending.is_none());
                assert_eq!(a.hub.rows.as_ptr(), loaded);
                aim(a, 1, 1470., 55., true);
                assert!(a.hub.tab == 1 && !a.hub.busy() && a.library.pending.is_none());
                println!("Both public boards loaded together. Switched twice using cached rows.");
            }
            aim(a, 0, 1715., 595., true);
            assert!(a.page == Page::Hub && a.boards.in_detail());
            back(a);
            assert!(a.page == Page::Library && !a.hub.busy());
            aim(a, 1, 1435., 110., true);
            assert!(a.boards.in_detail());
            back(a);
            let snapshot = |a: &App, which: &str| {
                a.desktop(w);
                capture(&format!("vr-{provider}-{which}"))
            };
            aim(a, 1, 2., 2., false);
            side_panel(a, 1825., &format!("vr-{provider}-board"))?;
            // Pointing at the list loads more scores, and its stick leaves the songs alone.
            assert!(a.hub.more);
            let first = a.hub.rows.clone();
            let songs = a.library.top;
            while a.hub.rows.len() < 20 {
                aim(a, 0, 1700., 400., false);
                anyhow::ensure!(Instant::now() < timeout, "More scores timed out");
                thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(a.hub.rows[..10], first);
            let ray = point(a, 1700., 400.);
            for _ in 0..25 {
                a.update(
                    w,
                    [None; 2],
                    Pose::default(),
                    Control {
                        scroll: -1.,
                        grips: [ray, None],
                        ..Default::default()
                    },
                );
                thread::sleep(Duration::from_millis(16));
            }
            assert!(a.library.ranking[a.prefs.board].top > 3.);
            assert_eq!(a.library.top, songs);
            let resting = a.library.ranking[a.prefs.board].top;
            // The stick belongs to the hand away from the board.
            a.update(
                w,
                [None; 2],
                Pose::default(),
                Control {
                    scroll: -1.,
                    grips: [ray, point(a, 860., 300.)],
                    stick_hand: 1,
                    ..Default::default()
                },
            );
            assert_eq!(a.library.ranking[a.prefs.board].top, resting);
            while a.boards.loading_images() {
                aim(a, 1, 2., 2., false);
                anyhow::ensure!(Instant::now() < timeout, "Pictures timed out");
                thread::sleep(Duration::from_millis(20));
            }
            side_panel(a, 1825., &format!("vr-{provider}-board-scrolled"))?;
            a.library.ranking[a.prefs.board].reset();
            aim(a, 1, 2., 2., false);
            aim(a, 0, 1674., 110., true);
            assert!(a.boards.in_detail());
            aim(a, 0, 2., 2., false);
            snapshot(a, "map")?;
            back(a);
            aim(a, 1, 1650., 170., true);
            assert!(a.boards.in_detail());
            aim(a, 1, 685., 190., true);
            while a.boards.fetching_stats() {
                aim(a, 1, 2., 2., false);
                anyhow::ensure!(Instant::now() < timeout, "Stats timed out");
                thread::sleep(Duration::from_millis(20));
            }
            aim(a, 1, 2., 2., false);
            snapshot(a, "grid")?;
            aim(a, 1, 1001., 190., true);
            aim(a, 1, 620., 415., false);
            snapshot(a, "graph")?;
            aim(a, 1, 110., 188., true);
            aim(a, 1, 2., 2., false);
            snapshot(a, "overview")?;
            back(a);
            aim(a, 0, 1420., 110., true);
            aim(a, 0, 2., 2., false);
            snapshot(a, "filters")?;
            back(a);
            let visible = a.hub.rows[..20].to_vec();
            let top = a.library.ranking[a.prefs.board].top;
            aim(a, 0, 2220., 172., true);
            assert!(a.replay_origin == Some(Page::Library));
            loop {
                aim(a, 1, 4., 5., false);
                if a.watching() {
                    break;
                }
                anyhow::ensure!(
                    a.hub.busy() || a.pending_movie.is_some(),
                    "Replay failed: {}",
                    a.hub.status
                );
                anyhow::ensure!(Instant::now() < timeout, "Replay timed out");
                thread::sleep(Duration::from_millis(20));
            }
            assert!(!a.movie.as_ref().unwrap().frames.is_empty());
            if std::env::var_os("PULSECUT_TEST_SNAPSHOTS").is_some() {
                a.movie_snapshot(31.35)?;
                a.menu_frame = false;
                snapshot(a, "swing")?;
            }
            back(a);
            assert!(a.page == Page::Paused);
            // The simulated headset is looking forward again after the replay's camera stops.
            a.view = Pose {
                p: V(0., 1.62, 0.),
                ..Default::default()
            };
            aim(a, 1, 694., 280., false);
            snapshot(a, "replay-pause")?;
            let end = a.movie.as_ref().unwrap().end();
            aim(a, 0, 696., 280., true);
            // Within one pixel of the slider.
            assert!(a.watching() && (a.time - end * 0.5).abs() < end / 484.);
            back(a);
            aim(a, 0, 255., 421., true);
            assert_eq!(a.hub.rows.get(..20), Some(visible.as_slice()));
            assert_eq!(a.library.ranking[a.prefs.board].top, top);
            assert!(a.movie.is_none() && a.ready() && !a.hub.busy());
            assert!(a.page == Page::Library);
        }
    }
    if let Some(folder) = std::env::var_os("PULSECUT_TEST_ACC_MAP") {
        // Keep BeatLeader selected through the map change, then verify
        // that the AccSaber tab takes over the already-loaded scores.
        a.prefs.board = 1;
        a.songs = library::index(Path::new(&folder))?;
        a.sort_data = browser::SortData::load(&a.songs);
        a.refilter();
        a.diff = a.songs[0]
            .diffs
            .iter()
            .position(|d| d.label == "Standard Hard")
            .context("Missing AccSaber Hard chart")?;
        a.read_chart();
        let until = Instant::now() + Duration::from_secs(60);
        while a.library.pending.is_some() || a.library.standby[hub::ACC - 1].busy() || !a.ready() {
            aim(a, 0, 2., 2., false);
            anyhow::ensure!(Instant::now() < until, "AccSaber preload timeout");
            thread::sleep(Duration::from_millis(15));
        }
        let acc = &a.library.standby[hub::ACC - 1];
        assert_eq!(a.hub.tab, 1);
        assert_eq!(a.library.standby[1].tab, 2);
        assert_eq!(acc.tab, hub::ACC);
        assert_eq!(acc.rows.len(), 10, "{}", acc.status);
        let ready = acc.rows.as_ptr();
        assert_eq!(a.library.standby[hub::ACC - 1].rows.as_ptr(), ready);
        aim(a, 1, 1825., 55., true);
        assert_eq!(a.hub.tab, hub::ACC);
        assert!(!a.hub.busy() && a.library.pending.is_none());
        assert_eq!(ready, a.hub.rows.as_ptr());
        assert!(a.hub.rows[0]["ap"].as_f64().is_some_and(|ap| ap > 0.));
        println!("AccSaber scores preloaded alongside BeatLeader and ScoreSaber. Switched without a new request.");
        while a.boards.loading_images() {
            aim(a, 0, 2., 2., false);
            anyhow::ensure!(Instant::now() < until, "AccSaber avatars timed out");
            thread::sleep(Duration::from_millis(15));
        }
        aim(a, 1, 1700., -25., false);
        a.draw.render(
            camera::aim(
                V(0., 1.62, 0.),
                MenuSurface::new(1.275, 100, true).curved(panel(1825., 300., 0.)),
            ),
            [-0.65, 0.65, -0.44, 0.44],
            w.w,
            w.h,
        );
        capture("acc-preloaded")?;
        aim(a, 0, 1435., 110., true);
        assert!(a.boards.in_detail());
        aim(a, 0, 2., 2., false);
        a.desktop(w);
        capture("acc-filters")?;
        back(a);
        assert!(a.page == Page::Library);
        aim(a, 0, 2., 2., false);
        a.desktop(w);
        capture("acc-board")?;
        aim(a, 1, 1460., 55., true);
        assert_eq!(a.hub.tab, 1);
        aim(a, 1, 1825., 55., true);
        assert_eq!(a.hub.tab, hub::ACC);
        assert_eq!(a.hub.rows.as_ptr(), ready);
        let i = a
            .hub
            .rows
            .iter()
            .position(hub::has_replay)
            .context("No linked replay")?;
        a.act(Action::Watch(i));
        while !a.watching() {
            anyhow::ensure!(
                a.hub.busy() || a.pending_movie.is_some(),
                "AccSaber replay failed: {}",
                a.hub.status
            );
            aim(a, 1, 2., 2., false);
            anyhow::ensure!(Instant::now() < until, "AccSaber replay timeout");
            thread::sleep(Duration::from_millis(15));
        }
        assert!(!a.movie.as_ref().unwrap().frames.is_empty());
        back(a);
        a.view = Pose {
            p: V(0., 1.62, 0.),
            ..Default::default()
        };
        aim(a, 0, 255., 421., true);
        assert!(a.page == Page::Library && a.hub.tab == hub::ACC);
    }
    mirror(a);
    assert!(a.page == Page::Library && !a.spectating() && a.running);
    if let Some(root) = std::env::var_os("PULSECUT_TEST_LIBRARY") {
        // Scrolling through art must not replace the selected chart or audio.
        a.interactive = false;
        a.prefs.mods = Mods::default();
        a.songs = library::index(Path::new(&root))?;
        a.sort_data = browser::SortData::load(&a.songs);
        a.refilter();
        let last = (a.songs.len() - 1).min(120);
        let mut timings = Vec::new();
        let rays = [point(a, 895., 288.), point(a, 318., 286.)];
        let stick = |a: &mut App, stick_hand| {
            a.last = Instant::now() - Duration::from_millis(16);
            a.update(
                w,
                [None; 2],
                Pose::default(),
                Control {
                    scroll: -1.,
                    grips: rays,
                    stick_hand,
                    ..Default::default()
                },
            );
        };
        let initial = a.library.top;
        stick(a, 0);
        assert_eq!(
            a.library.top, initial,
            "the other hand is pointing at the list"
        );
        for i in 1..=last {
            let start = Instant::now();
            stick(a, 1);
            timings.push(start.elapsed().as_micros());
            assert_eq!(a.sel, 0);
            if i == last {
                assert!(a.library.top > 20.);
            }
            thread::sleep(Duration::from_millis(8));
        }
        let scrolled = a.library.top;
        stick(a, 0);
        assert_eq!(
            a.library.top, scrolled,
            "moving off the list must immediately stop scrolling"
        );
        timings.sort_unstable();
        if !timings.is_empty() {
            println!(
                "{} songs, {} steps, menu update us median {}, p95 {}, max {}",
                a.songs.len(),
                last,
                timings[last / 2],
                timings[last * 95 / 100],
                timings[last - 1]
            );
        }
        let selected = a.library.top.round() as usize + 1;
        a.library.top = a.library.top.round();
        let provider = a.prefs.board;
        a.prefs.board = 0;
        a.interactive = true;
        a.prefs.previews = true;
        a.preview_pending = false;
        let until = Instant::now() + Duration::from_secs(10);
        while a.preview_cache.get(&a.songs[a.filter[selected]]).is_none() {
            aim(a, 1, 818., 297., false);
            anyhow::ensure!(Instant::now() < until, "Preview clip did not warm");
            thread::sleep(Duration::from_millis(8));
        }
        let start = Instant::now();
        aim(a, 1, 315., 349., true);
        assert_eq!(a.sel, selected);
        assert!(a.can_start());
        a.act(Action::Start);
        assert!(a.start_pending);
        a.act(Action::Start);
        assert!(!a.start_pending);
        a.update_preview();
        let clip_end = a
            .preview_audio
            .as_ref()
            .context("Cached preview failed to play")?
            .end;
        assert!(a.pcm.is_none() && clip_end <= 3.001 && a.preview_cache.tail.is_some());
        println!(
            "Cached clip started in {:?} before full decode",
            start.elapsed()
        );
        let until = Instant::now() + Duration::from_secs(20);
        let mut chart_time = None;
        let mut pcm_time = None;
        loop {
            aim(a, 1, 315., 349., false);
            if a.chart.is_some() {
                chart_time.get_or_insert_with(|| start.elapsed());
            }
            if a.pcm.is_some() {
                pcm_time.get_or_insert_with(|| start.elapsed());
            }
            if a.ready() {
                break;
            }
            anyhow::ensure!(
                Instant::now() < until,
                "Selection failed to settle. {}",
                a.error
            );
            thread::sleep(Duration::from_millis(6));
        }
        println!(
            "Cold song selection ready after {:?}, chart {:?}, audio {:?}",
            start.elapsed(),
            chart_time.unwrap(),
            pcm_time.unwrap()
        );
        let song = &a.songs[a.filter[a.sel]];
        let (at, len) = previews::range(song);
        let expected = (a.duration - at).min(len);
        let preview = a.preview_audio.as_mut().context("Preview ended early")?;
        assert!((preview.end - expected).abs() < 0.002 && a.preview_cache.tail.is_none());
        if expected > clip_end + 0.3 {
            while preview.time() < clip_end + 0.1 {
                anyhow::ensure!(Instant::now() < until, "Stopped at preview handoff");
                thread::sleep(Duration::from_millis(10));
            }
        }
        println!("Preview continued from {clip_end}s to a {expected}s slice");
        a.preview_audio = None;
        a.interactive = false;
        a.prefs.board = provider;
        let chart = map::load(song, a.diff)?;
        assert_eq!(chart.max_score, a.chart.as_ref().unwrap().max_score);
        assert!(
            a.pcm.as_deref().unwrap().as_slice() == audio::decode(&song.audio)?,
            "Wrong audio after scrolling"
        );
        // Revisit the same song with the pointer resting on it first. Verify
        // that a rapid selection change also cancels a queued Play click.
        a.interactive = true;
        a.prefs.previews = false;
        a.prefs.board = 0;
        a.select(selected + 1);
        a.act(Action::Start);
        assert!(a.start_pending);
        a.select(selected - 1);
        assert!(!a.start_pending);
        let until = Instant::now() + Duration::from_secs(10);
        while !a.ready() {
            aim(a, 1, 818., 297., false);
            anyhow::ensure!(Instant::now() < until, "Neighbor selection timed out");
            thread::sleep(Duration::from_millis(6));
        }
        a.library.top = (selected - 1) as f32;
        loop {
            aim(a, 1, 315., 349., false);
            if a.decoder.is_warm(&a.songs[a.filter[selected]].audio) {
                break;
            }
            anyhow::ensure!(Instant::now() < until, "Hover did not prepare the song");
            thread::sleep(Duration::from_millis(6));
        }
        a.prefs.previews = true;
        let start = Instant::now();
        aim(a, 1, 315., 349., true);
        assert_eq!(a.sel, selected);
        assert!(a.pcm.is_some() && a.can_start());
        while !a.ready() {
            aim(a, 1, 315., 349., false);
            anyhow::ensure!(Instant::now() < until, "Warm selection timed out");
            thread::sleep(Duration::from_millis(6));
        }
        println!("Warm song selection ready after {:?}", start.elapsed());
        assert_eq!(chart.max_score, a.chart.as_ref().unwrap().max_score);
        a.preview_audio = None;
        a.interactive = false;
        a.prefs.board = provider;
        aim(a, 1, 315., 349., false);
        a.desktop(w);
        capture("library-scrolled")?;
        a.vr = false;
        a.draw.clear();
        a.menu((-999., -999.), [None; 2], &mut [None; 2]);
        a.desktop(w);
        capture("desktop-songs")?;
        a.vr = true;
        aim(a, 1, 315., 349., false);
        a.draw.render(
            Pose {
                p: V(0., 1.5, 0.),
                ..Pose::default()
            },
            [-x, x, -y.atan(), y.atan()],
            w.w,
            w.h,
        );
        capture("spatial-vr-library")?;
        aim(a, 0, 48., 208., true);
        aim(a, 0, 52., 462., false);
        a.desktop(w);
        capture("library-sort")?;
        let songs_top = a.library.top;
        aim(a, 1, 216., 599., true);
        aim(a, 1, 216., 599., false);
        assert_eq!(a.library.sort_top, 12.);
        assert_eq!(a.library.top, songs_top);
        assert_eq!(a.sel, selected);
        back(a);
        aim(a, 0, 595., 440., true);
        assert!(a.library.drag.is_some());
        let last_top = a.library.top;
        let mut held = Control::default();
        held.held[0] = true;
        held.grips = [point(a, 564., 547.), None];
        a.update(w, held.grips, Pose::default(), held);
        assert!(a.library.top > last_top && a.sel == selected);
        a.desktop(w);
        capture("library-scrollbar")?;
        aim(a, 0, 565., 540., false);
        assert!(a.library.drag.is_none());
        a.library.reveal(a.sel, a.filter.len());
        aim(a, 0, 371., 208., true);
        aim(a, 0, 790., 276., true);
        aim(a, 1, 790., 276., false);
        assert!(a.filter.iter().all(|&i| a.songs[i]
            .diffs
            .iter()
            .any(|d| d.label.starts_with("Standard "))));
        a.desktop(w);
        capture("song-filters")?;
        aim(a, 0, 1181., 151., true);
        back(a);
        // Repeated song clicks through a forced fallback must not demote Expert+.
        let full = a.filter.iter().position(|&id| {
            let diffs = &a.songs[id].diffs;
            ["Standard Easy", "Standard Expert+"]
                .iter()
                .all(|name| diffs.iter().any(|d| d.label == *name))
        });
        let easy = a.filter.iter().position(|&id| {
            let diffs = &a.songs[id].diffs;
            diffs.len() == 1 && diffs[0].label == "Standard Easy"
        });
        if let (Some(full), Some(easy)) = (full, easy) {
            let saved = a.prefs.last_chart.clone();
            a.prefs.last_chart = ("Standard".into(), 4);
            for pos in [easy, full, easy, full] {
                a.select(pos);
                assert_eq!(
                    a.songs[a.filter[pos]].diffs[a.diff].label,
                    if pos == full {
                        "Standard Expert+"
                    } else {
                        "Standard Easy"
                    }
                );
                assert_eq!(a.step_chart(1), None);
                assert_eq!(a.prefs.last_chart.1, 4);
            }
            assert!(a.step_chart(-1).is_some());
            println!("Difficulty restored after repeated Easy-only selections");
            a.prefs.last_chart = saved;
        }
        let previous = (a.sort, a.descending, a.filter.clone());
        a.sort = 16;
        a.descending = true;
        a.sort_songs();
        let records: Vec<_> = (0..a.filter.len())
            .filter_map(|i| a.sort_data.accuracy_row(i))
            .collect();
        println!("Accuracy rows: {}", records.len());
        assert!(records.windows(2).all(|w| w[0].1 >= w[1].1));
        if let Some(&(j, _)) = records.first() {
            a.select(0);
            assert_eq!(a.diff, j);
            aim(a, 1, 30., 171., false);
            a.desktop(w);
            capture("accuracy-sort")?;
        }
        a.descending = false;
        a.sort_songs();
        assert_eq!(
            (0..a.filter.len())
                .filter_map(|i| a.sort_data.accuracy_row(i))
                .count(),
            records.len()
        );
        a.sort = previous.0;
        a.descending = previous.1;
        a.sort_songs();
        assert_eq!(a.filter, previous.2);
        a.select(0);
        aim(a, 0, 1160., 49., true);
        aim(a, 1, 240., 209., false);
        a.desktop(w);
        if a.sort_data.list_count() > 0 {
            assert!(a.library.drawer == Some(browser::Drawer::Playlists));
            capture("song-playlists")?;
        } else {
            assert!(a.keyboard.is_some());
            capture("playlist-create")?;
        }
        println!("{} installed playlists", a.sort_data.list_count());
        if a.sort_data.list_count() > 6 {
            aim(a, 1, 1242., 684., true);
            aim(a, 1, 1242., 684., false);
            assert!(a.library.playlist_first() > 0);
            a.desktop(w);
            capture("playlist-bottom")?;
            aim(a, 0, 1242., 115., true);
            aim(a, 0, 1242., 115., false);
            assert_eq!(a.library.playlist_first(), 0);
        }
        if a.sort_data.list_count() > 0 {
            aim(a, 0, 215., 260., true);
            assert!(a.library.filters.native && a.library.filters.playlist == Some(0));
            let original = a.filter.clone();
            aim(a, 1, 287., 208., true);
            assert!(a.filter.iter().eq(original.iter().rev()));
            aim(a, 0, 21., 42., true);
            aim(a, 1, 336., 45., true);
            assert!(a.library.filters.playlist == Some(0) && a.filter == original);
            aim(a, 0, 21., 42., true);
            assert_eq!(a.filter.len(), a.songs.len());
            a.select(selected);
        } else {
            back(a);
            a.select(selected);
        }
        a.board = Board::load(
            &a.songs,
            "pulsecut-scores.jsonl".into(),
            Path::new(replay::STORE),
        );
        let mut linked = 0;
        for s in &a.songs {
            for diff in &s.diffs {
                linked += a
                    .board
                    .top(&diff.file)
                    .iter()
                    .filter(|r| recording_path(&a.recording_dir, r).is_some())
                    .count();
            }
        }
        println!("{linked} local scores linked to recordings");
        aim(a, 0, 500., -57., true);
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            aim(a, 1, 386., 190., false);
            if a.hub_ready() && !a.loading_covers() {
                break;
            }
            anyhow::ensure!(Instant::now() < deadline, "Replay library timed out.");
            thread::sleep(Duration::from_millis(15));
        }
        assert!(
            a.hub.tab == hub::REPLAYS && a.hub.files.is_some(),
            "{}",
            a.hub.status
        );
        a.desktop(w);
        capture("replays-library")?;
        aim(a, 1, 431., 190., true);
        aim(a, 1, 812., 41., true);
        assert!(a.recordings.best && a.recordings.source == 1);
        aim(a, 1, 610., 230., false);
        a.desktop(w);
        capture("replays-pulsecut")?;
        if std::env::var_os("PULSECUT_EXPORT_TEST_RECORDING").is_some() {
            let chart = a.filter[a.sel];
            let origin = (a.sel, a.diff, a.library.top);
            aim(a, 1, 267., 124., true);
            for x in [185., 921., 921., 90.] {
                aim(a, 0, x, 272., true);
            }
            aim(a, 0, 1034., 564., true);
            assert_eq!(a.recordings.query, "2001");
            aim(a, 1, 241., 252., true);
            let deadline = Instant::now() + Duration::from_secs(10);
            while !a.watching() {
                aim(a, 1, 3., 8., false);
                anyhow::ensure!(
                    Instant::now() < deadline,
                    "Local playback failed. {}",
                    a.hub.status
                );
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(a.movie.as_ref().unwrap().meta["title"], "2001");
            back(a);
            if a.movie.as_ref().unwrap().profile.is_some() {
                a.view = Pose {
                    p: V(0., 1.62, 0.),
                    ..Default::default()
                };
                let embedded = a.embedded;
                aim(a, 1, 958., 518., true);
                assert_ne!(a.embedded, embedded);
                aim(a, 1, 958., 518., true);
                assert_eq!(a.embedded, embedded);
                a.update(w, [None; 2], Pose::default(), Control::default());
                a.desktop(w);
                capture("vr-replay-profile")?;
            }
            aim(a, 1, 254., 419., true);
            assert!(a.page == Page::Hub && a.hub.tab == hub::REPLAYS && a.recordings.best);
            assert_eq!(a.recordings.query, "2001");
            assert_eq!((a.sel, a.diff, a.library.top), origin);
            assert_eq!(a.filter[a.sel], chart);
        }
        back(a);
        assert!(a.page == Page::Library && a.sel == selected);
        // Open the real board within a populated library, then filter it
        // directly. The page, selection and loaded song must survive both.
        if let Some(folder) = std::env::var_os("PULSECUT_TEST_BOARD_MAP") {
            let path = Path::new(&folder);
            if let Some(pos) = a
                .filter
                .iter()
                .position(|&i| a.songs[i].audio.parent() == Some(path))
            {
                a.interactive = true;
                a.prefs.previews = false;
                a.select(pos);
                a.library.top = pos.saturating_sub(3) as f32;
                a.diff = a.songs[a.filter[pos]]
                    .diffs
                    .iter()
                    .position(|d| d.label == "Standard Hard")
                    .unwrap();
                a.read_chart();
                aim(a, 1, 1500., 50., true);
                let timeout = Instant::now() + Duration::from_secs(45);
                loop {
                    a.update(w, [None; 2], Pose::default(), Control::default());
                    if a.ready()
                        && !a.loading_covers()
                        && a.library.pending.is_none()
                        && !a.hub.busy()
                        && !a.boards.loading_images()
                    {
                        break;
                    }
                    anyhow::ensure!(Instant::now() < timeout, "Library timeout {}", a.hub.status);
                    thread::sleep(Duration::from_millis(15));
                }
                assert!(!a.hub.rows.is_empty(), "{}", a.hub.status);
                // Render the same populated board on a monitor and check both
                // targets on the top row without sending a second request.
                a.vr = false;
                a.draw.clear();
                let detail = a.menu((1420., 170.), [None; 2], &mut [None; 2]);
                assert!(matches!(detail, Action::Score(ScoreAction::Row(0))));
                a.draw.clear();
                let watch = a.menu((1580., 170.), [None; 2], &mut [None; 2]);
                assert!(matches!(watch, Action::Watch(0)));
                a.desktop(w);
                capture("desktop-library")?;
                a.vr = true;
                if let Some(model) = a.saber.files.get(1) {
                    a.draw.saber(Some(model), &a.prefs.model.saber)?;
                }
                // Same rendered scene for both eyes and the mirror. Look
                // forward, then turn far enough to read each side panel.
                let hand_poses = [
                    Some(camera::aim(V(-0.25, 1.23, -0.31), V(-0.32, 0.16, -1.))),
                    Some(camera::aim(V(0.25, 1.23, -0.31), V(0.45, 0.34, -1.))),
                ];
                a.cam.reset();
                let look = |a: &mut App, x, dt| {
                    let eye = V(0., 1.62, 0.);
                    let h = camera::aim(
                        eye,
                        MenuSurface::new(1.275, 100, true).curved(panel(x, 350., 0.)) - eye,
                    );
                    a.last = Instant::now() - Duration::from_millis(dt);
                    a.update(
                        w,
                        hand_poses,
                        h,
                        Control {
                            grips: hand_poses,
                            ..Default::default()
                        },
                    );
                    a.desktop(w);
                };
                look(a, 600., 300);
                a.desktop(w);
                capture("library-ready")?;
                let front = w.pixels();
                look(a, -625., 16);
                assert!((-0.4..-0.01).contains(&a.view.dir(V::FRONT).0));
                look(a, -625., 300);
                capture("mirror-left")?;
                assert!(a.view.dir(V::FRONT).0 < -0.8 && front != w.pixels());
                look(a, 1825., 300);
                capture("mirror-right")?;
                assert!(a.view.dir(V::FRONT).0 > 0.8 && front != w.pixels());
                look(a, 600., 300);
                let mut close = camera::aim(V(0., 1.62, 0.), V(0., -0.62, -1.));
                close.p.2 = 0.09;
                a.draw.render(close, [-0.75, 0.75, -0.51, 0.51], w.w, w.h);
                capture("menu-sabers")?;
                let start = a.library.top;
                aim(a, 0, 1465., 112., true);
                assert!(a.boards.in_detail());
                a.score_action(ScoreAction::Scope(0));
                assert!(a.page == Page::Library && a.ready() && a.sel == pos);
                assert_eq!(a.library.top, start);
            }
        }
    }
    Ok(())
}
