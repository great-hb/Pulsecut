use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Input {
    Search,
    Playlist,
    Replay,
    Country,
    Clan,
}

#[derive(Clone, Copy)]
pub(super) enum Key {
    Char(char),
    Shift,
    Caps,
    Erase,
    Clear,
    Submit,
}

pub(super) struct Keyboard {
    mode: Input,
    original: String,
    pub(super) text: String,
    shift: bool,
    caps: bool,
    note: String,
}

pub(super) type Button<'a> = dyn FnMut(&mut Draw, f32, f32, f32, f32, &str, bool, Action) + 'a;

const LOWER: [&str; 4] = [
    "1234567890-=",
    "qwertyuiop[]",
    "asdfghjkl;'\\",
    "zxcvbnm,./\x60",
];
const UPPER: [&str; 4] = [
    "!@#$%^&*()_+",
    "QWERTYUIOP{}",
    "ASDFGHJKL:\"|",
    "ZXCVBNM<>?~",
];

impl App {
    pub(super) fn open_keyboard(&mut self, mode: Input) {
        let text = match mode {
            Input::Search if self.discover.open => self.discover.input().clone(),
            Input::Search => self.query.clone(),
            Input::Replay => self.recordings.query.clone(),
            Input::Country | Input::Clan => self.boards.field(mode),
            _ => String::new(),
        };
        self.keyboard = Some(Keyboard {
            mode,
            original: text.clone(),
            text,
            shift: false,
            caps: false,
            note: String::new(),
        });
    }
    pub(super) fn cancel_keyboard(&mut self) {
        if let Some(k) = self.keyboard.take() {
            if self.vr && k.mode == Input::Search && k.original != k.text {
                self.live_search(k.original);
            }
        }
    }
    fn live_search(&mut self, text: String) {
        if self.discover.open {
            *self.discover.input() = text;
            self.discover.delay();
        } else if self.query != text {
            self.query = text;
            self.refilter();
        }
    }
    pub(super) fn type_key(&mut self, key: Key) {
        let Some(k) = &mut self.keyboard else { return };
        let mode = k.mode;
        let field = &mut k.text;
        k.note.clear();
        match key {
            Key::Char(c) => {
                let limit = match mode {
                    Input::Search | Input::Replay | Input::Playlist => 56,
                    Input::Country => 2,
                    Input::Clan => 12,
                };
                if field.chars().count() < limit {
                    field.push(c);
                } else {
                    k.note = format!("This field accepts up to {limit} characters.");
                }
                k.shift = false;
            }
            Key::Shift => k.shift ^= true,
            Key::Caps => k.caps ^= true,
            Key::Erase => {
                field.pop();
            }
            Key::Clear => field.clear(),
            Key::Submit => match mode {
                Input::Playlist => {
                    let name = k.text.trim().to_owned();
                    if let Err(e) = self.create_playlist(&name) {
                        self.keyboard.as_mut().unwrap().note = e.to_string();
                        return;
                    }
                }
                Input::Replay => {
                    self.recordings.query = std::mem::take(&mut k.text);
                    self.recordings.scroll.reset();
                }
                Input::Search if self.discover.open => {
                    *self.discover.input() = std::mem::take(&mut k.text);
                    self.discover.delay();
                }
                Input::Search => {
                    if k.text != self.query {
                        self.query = std::mem::take(&mut k.text);
                        self.refilter();
                    }
                }
                Input::Country | Input::Clan => {
                    if let Err(msg) = self.boards.set_field(mode, &k.text) {
                        k.note = msg.into();
                        return;
                    }
                    self.apply_score_filter();
                }
            },
        }
        if self.vr && mode == Input::Search && matches!(key, Key::Char(_) | Key::Erase | Key::Clear)
        {
            let text = self.keyboard.as_ref().unwrap().text.clone();
            self.live_search(text);
        }
        if matches!(key, Key::Submit) {
            self.keyboard = None;
        }
    }
}

impl Keyboard {
    pub(super) fn draw(&self, d: &mut Draw, button: &mut Button<'_>, selected: Option<&Song>) {
        let (title, hint, submit) = match self.mode {
            Input::Search => ("Search songs", "Title, artist, mapper or map ID", "Search"),
            Input::Playlist => ("New playlist", "Playlist name", "Create"),
            Input::Replay => ("Search replays", "Song, artist or difficulty", "Search"),
            Input::Clan => ("BeatLeader clan", "Clan tag", "Apply"),
            Input::Country => ("Country", "Two-letter country code", "Apply"),
        };
        label(d, 48., 22., 32., 843., WHITE, title);
        button(d, 990., 21., 160., 46., "Cancel", false, Action::Back);
        if self.mode == Input::Playlist {
            if let Some(song) = selected {
                label(d, 48., 78., 23., 130., MUTED, "First song");
                label(d, 187., 78., 23., 956., WHITE, &song.title);
            }
        }
        {
            let (x, w) = (48., 1102.);
            // Keep the end of a long text and the insertion point in view.
            let mut value = self.text.as_str();
            while d.measure(value, 30.) > w - 56. {
                value = &value[value.chars().next().unwrap().len_utf8()..];
            }
            button(d, x, 126., w, 60., "", true, Action::None);
            let (shown, tint, caret) = if value.is_empty() {
                (hint, MUTED, x + 18.)
            } else {
                (value, WHITE, x + 28. + d.measure(value, 30.))
            };
            label(d, x + 26., 139.8, 30., w - 40., tint, shown);
            rect(d, caret, 140., 3., 32., 0.009, GREEN);
        }
        if !self.note.is_empty() {
            label_lines(d, 49., 197., 16., 1090., HANDS[0], &self.note, 2);
        }
        for (r, row) in (if self.shift { UPPER } else { LOWER }).iter().enumerate() {
            let x = 48. + (12 - row.len()) as f32 * 46.25;
            for (i, mut c) in row.chars().enumerate() {
                if self.caps && c.is_ascii_alphabetic() {
                    c = if self.shift {
                        c.to_ascii_lowercase()
                    } else {
                        c.to_ascii_uppercase()
                    };
                }
                let x = x + i as f32 * 92.5;
                let y = 245. + r as f32 * 73.;
                button(d, x, y, 84., 65., "", false, Action::Key(Key::Char(c)));
                let value = c.to_string();
                let width = d.measure(&value, 38.);
                label(d, x + 42. - width * 0.5, y + 9., 38., 54., WHITE, &value);
            }
        }
        for (x, w, name, key, active) in [
            (48., 134., "Shift", Key::Shift, self.shift),
            (191., 124., "Caps", Key::Caps, self.caps),
            (324., 280., "Space", Key::Char(' '), false),
            (613., 175., "Backspace", Key::Erase, false),
            (797., 125., "Clear", Key::Clear, false),
            (931., 219., submit, Key::Submit, true),
        ] {
            button(d, x, 545., w, 65., name, active, Action::Key(key));
        }
    }
}
#[test]
fn printable_keyboard_has_every_ascii_symbol() {
    let mut keys = LOWER.concat() + &UPPER.concat() + " ";
    let mut set = keys.drain(..).collect::<Vec<_>>();
    set.sort_unstable();
    assert_eq!(set, (' '..='~').collect::<Vec<_>>());
}
