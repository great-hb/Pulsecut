//! Consume each contact once, independently of score finalization or eye rendering.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulse {
    pub seconds: f32,
    pub strength: f32,
    pub hz: f32,
}
impl Pulse {
    const fn new(seconds: f32, strength: f32, hz: f32) -> Self {
        Self {
            seconds,
            strength,
            hz,
        }
    }
}
// Generic impulse durations, with the Touch clip durations where available.
// Unity's normalized frequency is not an OpenXR frequency in hertz.
const CUT: Pulse = Pulse::new(0.130, 1., 0.);
const TOUCH_CUT: Pulse = Pulse::new(0.140, 1., 0.);
const LINK: Pulse = Pulse::new(0.070, 1., 0.);
const BOMB: Pulse = Pulse::new(0.250, 1., 0.);
const BAD: Pulse = Pulse::new(0.120, 0.818, 0.);
const HOVER: Pulse = Pulse::new(0.010, 1., 0.);
const STOP: Pulse = Pulse::new(0., 0., 0.);

fn hit_pulse(touch: bool, kind: map::Kind, fault: u8) -> Pulse {
    if !touch {
        return CUT;
    }
    match kind {
        map::Kind::Bomb => BOMB,
        _ if fault != 0 => BAD,
        map::Kind::Link => LINK,
        _ => TOUCH_CUT,
    }
}

/// Notes this close together share one hit sound.
const SAME_BEAT: f32 = 0.001;

/// Where the music is in song seconds, and how early hit sounds start.
#[derive(Clone, Copy)]
struct Music {
    start: f32,
    now: f32,
    rate: f32,
    early: f32,
}

/// Beat Saber's volume for a blade speed in metres per second.
fn loudness(speed: f32) -> f32 {
    let x = ((speed - 1.5) / 2.5).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

#[derive(Default)]
pub struct Feedback {
    pub touch: [bool; 2],
    next_event: usize,
    pending: [Option<Pulse>; 2],
    remaining: [f32; 2],
    continuous: [bool; 2],
    active_time: f32,
    targets: [Option<[f32; 4]>; 2],
    /// Volume that the next sound of each hand would begin with.
    swings: [f32; 2],
    /// Volume of each note's sound before the cut.
    levels: Vec<f32>,
    beats: Vec<audio::Beat>,
}
impl Feedback {
    pub fn dispatch(&mut self, xr: &crate::xr::Xr) {
        for (hand, pulse) in self.take().into_iter().enumerate() {
            if let Some(p) = pulse {
                xr.haptic(hand, p.seconds, p.strength, p.hz);
            }
        }
    }
    pub fn take(&mut self) -> [Option<Pulse>; 2] {
        std::mem::take(&mut self.pending)
    }
    pub fn reset(&mut self) {
        *self = Self {
            touch: self.touch,
            ..Self::default()
        };
    }
    pub fn stop(&mut self) {
        self.pending = [Some(STOP); 2];
        self.remaining = [0.; 2];
        self.continuous = [false; 2];
        self.targets = [None; 2];
    }
    pub fn hover(&mut self, targets: [Option<[f32; 4]>; 2], enabled: bool) {
        for (i, target) in targets.iter().enumerate() {
            if enabled && target.is_some() && *target != self.targets[i] {
                self.pending[i] = Some(HOVER);
            }
        }
        self.targets = targets;
    }
    pub fn test(&mut self) {
        self.pending = self.touch.map(|v| Some(if v { TOUCH_CUT } else { CUT }));
    }
    pub fn skip(&mut self, g: &Game) {
        self.reset();
        self.next_event = g.feedback.last().map_or(0, |f| f.event + 1);
    }
    pub fn events(&mut self, g: &Game, hits: Option<&audio::HitFeedback>, rumble: bool) {
        let start = g.feedback.partition_point(|h| h.event < self.next_event);
        let play = |sound: Option<(f32, bool)>| {
            if let (Some(m), Some((_, good))) = (hits, sound) {
                // Good cuts that sound on the beat have their own way there.
                if !good || !m.on_beat() {
                    m.cut(good);
                }
            }
        };
        // Simultaneous cuts get one sound, but a pulse on each cutting hand.
        let mut sound: Option<(f32, bool)> = None;
        for h in &g.feedback[start..] {
            self.next_event = h.event + 1;
            if h.fault == 4 {
                continue;
            }
            if h.kind != map::Kind::Bomb {
                if let Some((_, good)) = sound.as_mut().filter(|(t, _)| *t == h.t) {
                    *good &= h.fault == 0;
                } else {
                    play(sound);
                    sound = Some((h.t, h.fault == 0));
                }
            }
            if rumble && h.hand < 2 {
                let pulse = hit_pulse(self.touch[h.hand], h.kind, h.fault);
                if self.pending[h.hand].map_or(true, |old| old.seconds <= pulse.seconds) {
                    self.pending[h.hand] = Some(pulse);
                    self.remaining[h.hand] = pulse.seconds;
                    self.continuous[h.hand] = false;
                }
            }
        }
        play(sound);
    }
    /// Tell the music's output which hit sounds belong on a beat around now.
    pub fn beats(
        &mut self,
        g: &Game,
        c: &Chart,
        dt: f32,
        song: Option<&audio::Audio>,
        hits: Option<&audio::HitFeedback>,
    ) {
        let (Some(song), Some(hits)) = (song, hits.filter(|m| m.on_beat())) else {
            return;
        };
        let (start, now) = song.span();
        let music = Music {
            start,
            now,
            rate: song.rate(),
            early: hits.early(),
        };
        self.due(g, c, dt, music);
        hits.beats(song, &self.beats);
    }
    /// The cuts of a live run are not known in advance. As in Beat Saber, a
    /// sound is as loud as the blade is fast until its note is cut, and fades
    /// after the beat when nothing cuts it.
    fn due(&mut self, g: &Game, c: &Chart, dt: f32, music: Music) {
        let Music {
            start,
            now,
            rate,
            early,
        } = music;
        self.beats.clear();
        self.levels.resize(c.notes.len(), 0.);
        let start = start.max(g.practice_start);
        // The output is a little ahead of the song time, and a frame can be long.
        let end = now + (early.max(0.) + 0.25) * rate;
        let mut first = c.notes.partition_point(|n| n.t < now - 0.6 * rate);
        // A beat leaves as a whole. The output would take a rest of it for new.
        while first > 0
            && c.notes
                .get(first)
                .is_some_and(|n| n.t - c.notes[first - 1].t < SAME_BEAT)
        {
            first += 1;
        }
        let follow = |level: &mut f32, volume: f32| {
            let fall = (dt * 4.).min(1.);
            *level += (volume - *level) * if volume < *level { fall } else { 1. };
        };
        let blades = [0, 1].map(|hand| loudness(g.blade_speed(hand)));
        for (level, volume) in self.swings.iter_mut().zip(blades) {
            follow(level, volume);
        }
        for (i, n) in c.notes.iter().enumerate().skip(first) {
            if n.t > end {
                break;
            }
            if n.fake || n.kind == map::Kind::Bomb || n.t < start {
                continue;
            }
            let judged = |g: &Game| {
                let cut = g.feedback.iter().rev();
                cut.filter(|f| f.fault != 4)
                    .find(|f| f.note_index == i)
                    .map(|f| f.fault == 0)
            };
            let (gain, cut) = if let Some(good) = g.known_cut(i) {
                (f32::from(good), false)
            } else if let Some(good) = judged(g) {
                (f32::from(good), good)
            } else {
                let hand = n.hand.min(1);
                let since = (now - n.t) / rate + early;
                let level = &mut self.levels[i];
                if since < 0. {
                    *level = self.swings[hand];
                } else {
                    follow(level, blades[hand] * (1. - (since / 0.15).min(1.)));
                }
                (*level, false)
            };
            match self.beats.last_mut().filter(|b| n.t - b.t < SAME_BEAT) {
                Some(beat) => {
                    beat.gain = beat.gain.max(gain);
                    beat.cut |= cut;
                }
                None => self.beats.push(audio::Beat {
                    id: i,
                    t: n.t,
                    gain,
                    cut,
                }),
            }
        }
    }
}

// The controller axes describe one-metre blade segments.
fn clash(left: Pose, right: Pose) -> bool {
    let l = left.dir(V::FRONT);
    let r = right.dir(V::FRONT);
    let diff = left.p - right.p;
    let d = l.dot(r);
    let e = diff.dot(l);
    let f = diff.dot(r);
    let det = 1. - d * d;
    let u = if det > 1e-6 {
        ((d * f - e) / det).clamp(0., 1.)
    } else {
        0.
    };
    let v = (f + d * u).clamp(0., 1.);
    let closest = diff + l * (v * d - e).clamp(0., 1.) - r * v;
    closest.dot(closest) < 0.08 * 0.08
}

fn intersects(pose: Pose, center: V, extent: V) -> bool {
    intersects_local(pose.p - center, pose.dir(V::FRONT), extent)
}
fn intersects_local(delta: V, axis: V, extent: V) -> bool {
    let mut min: f32 = 0.;
    let mut max: f32 = 1.;
    for (p, d, r) in [
        (delta.0, axis.0, extent.0),
        (delta.1, axis.1, extent.1),
        (delta.2, axis.2, extent.2),
    ] {
        if d.abs() < 1e-6 {
            if p.abs() > r {
                return false;
            }
            continue;
        }
        let a = (-r - p) / d;
        let b = (r - p) / d;
        min = min.max(a.min(b));
        max = max.min(a.max(b));
        if min > max {
            return false;
        }
    }
    true
}

impl Feedback {
    pub fn contact(&mut self, g: &Game, c: &Chart, hands: [Option<Pose>; 2], t: f32, dt: f32) {
        self.active_time += dt;
        let crossed = matches!(hands,[Some(l),Some(r)] if self.active_time>=0.1 && clash(l,r));
        let mut wall = [false; 2];
        if !g.m.no_walls {
            let speed = c.speed_at(t).max(0.01);
            for k in c.nearby_walls(t, 1.7 / speed, 30. / speed) {
                let w = &c.walls[k];
                if w.fake || w.t < g.practice_start {
                    continue;
                }
                if w.animated() {
                    if let Some(s) = w
                        .sample(t, c.depth(g.head, w.turn), speed, c.wall_jump(speed))
                        .filter(|s| s.interactive)
                    {
                        for (i, hand) in hands.iter().enumerate() {
                            wall[i] |= hand.is_some_and(|p| {
                                intersects_local(
                                    s.project(p.p - s.p),
                                    s.project(p.dir(V::FRONT)),
                                    s.size,
                                )
                            });
                        }
                    }
                    continue;
                }
                let z =
                    c.depth(g.head, w.turn) + crate::game::wall_z((w.t + w.end) * 0.5, speed, t);
                let center = V(w.center.0, w.center.1, z);
                let extent = V(w.ext.0, w.ext.1, (w.end - w.t) * speed * 0.5);
                for (i, hand) in hands.iter().enumerate() {
                    wall[i] |= hand.is_some_and(|p| intersects(p, center, extent));
                }
            }
        }
        for i in 0..2 {
            // A new OpenXR impulse replaces the previous one. Let discrete hits
            // complete before resuming lower priority contact vibration.
            if self.pending[i].is_some() {
                continue;
            }
            self.remaining[i] = (self.remaining[i] - dt).max(0.);
            if self.remaining[i] > 0. {
                continue;
            }
            let slide = g.slides.rumbles(c, i, t, g.practice_start);
            let on = hands[i].is_some() && (crossed || wall[i] || slide);
            if on {
                let level = if self.touch[i] && slide && !crossed && !wall[i] {
                    0.319
                } else {
                    0.75
                };
                self.pending[i] = Some(Pulse::new(1. / 60., level, 0.));
            } else if self.continuous[i] {
                self.pending[i] = Some(STOP);
            }
            self.continuous[i] = on;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::tests::{chart_from_json, chart_needing};
    use map::Kind;

    fn blade(x: f32, y: f32) -> Pose {
        Pose {
            p: V(x, y, 0.),
            ..Default::default()
        }
    }

    #[test]
    fn contact_does_not_retrigger_on_swing_finalization_or_miss() {
        let c = chart_from_json(
            r#"{"colorNotes":[{"b":1,"x":1,"y":1,"c":0,"d":0},{"b":2,"x":1,"y":1,"c":0,"d":1}],
            "sliders":[{"b":1,"x":1,"y":1,"c":0,"tb":2,"tx":1,"ty":1}]}"#,
        );
        let mut g = Game::new(&c, Mods::default(), 0.);
        let mut f = Feedback {
            touch: [true, false],
            ..Default::default()
        };
        let V(x, y, _) = c.notes[0].p;
        let hands = [Some(blade(x, y + 0.1)), None];
        let head = V(x, y, 0.);
        g.tick(&c, 0.49, [Some(blade(x, y - 0.1)), None], head);
        g.tick(&c, 0.5, hands, head);
        f.events(&g, None, true);
        f.contact(&g, &c, hands, 0.5, 0.01);
        assert_eq!(f.take(), [Some(TOUCH_CUT), None]);
        g.tick(&c, 0.53, hands, head);
        f.events(&g, None, true);
        f.contact(&g, &c, hands, 0.53, 0.03);
        assert_eq!(f.take(), [None; 2]);
        f.contact(&g, &c, hands, 0.72, 0.19);
        assert_eq!(f.take(), [Some(Pulse::new(1. / 60., 0.319, 0.)), None]);
        f.contact(&g, &c, hands, 1., 0.28);
        assert_eq!(f.take(), [Some(STOP), None]);
        g.tick(&c, 1.26, [None; 2], head);
        assert_eq!(g.feedback.last().unwrap().fault, 4);
        f.events(&g, None, true);
        assert_eq!(f.take(), [None; 2]);
    }

    #[test]
    fn beats_are_as_loud_as_the_blade_until_the_cut() {
        let c = chart_from_json(
            r#"{"colorNotes":[{"b":1,"x":1,"y":1,"c":0,"d":0},{"b":1.4,"x":1,"y":1,"c":0,"d":1},
            {"b":2,"x":1,"y":1,"c":0,"d":0}]}"#,
        );
        let V(x, y, _) = c.notes[0].p;
        let head = V(x, y, 0.);
        let mut g = Game::new(&c, Mods::default(), 0.);
        let mut f = Feedback::default();
        let swing = |g: &mut Game, x: f32, t: f32| {
            g.tick(&c, t - 0.02, [None; 2], head);
            g.tick(&c, t - 0.01, [Some(blade(x, y - 0.1)), None], head);
            g.tick(&c, t, [Some(blade(x, y + 0.1)), None], head);
        };
        let mut due = |g: &Game, now: f32| {
            let music = Music {
                start: 0.,
                now,
                rate: 1.,
                early: 0.,
            };
            f.due(g, &c, 0.01, music);
            let beats = f.beats.iter();
            beats.map(|b| (b.id, b.gain, b.cut)).collect::<Vec<_>>()
        };
        assert!(due(&g, 0.2).is_empty());
        assert_eq!(due(&g, 0.26), [(0, 0., false)]);
        // A swing past the note is heard too, and fades slowly.
        swing(&mut g, x - 2., 0.39);
        assert_eq!(due(&g, 0.39), [(0, 1., false)]);
        g.tick(&c, 0.4, [None; 2], head);
        let fading = due(&g, 0.4)[0].1;
        assert!((fading - 0.96).abs() < 1e-5, "{fading}");
        swing(&mut g, x, 0.5);
        assert_eq!(due(&g, 0.5), [(0, 1., true), (1, 1., false)]);
        // The second note is cut in the wrong direction.
        swing(&mut g, x, 0.7);
        assert_eq!(due(&g, 0.7), [(0, 1., true), (1, 0., false)]);
        // Nothing cuts the third note. A swing after its beat is for others.
        swing(&mut g, x - 2., 1.);
        assert_eq!(due(&g, 1.)[2], (2, 1., false));
        g.tick(&c, 1.1, [None; 2], head);
        let missed = due(&g, 1.1)[2].1;
        swing(&mut g, x - 2., 1.2);
        let later = due(&g, 1.2);
        assert_eq!(later.last().unwrap().0, 2);
        assert!(later.last().unwrap().1 < missed && missed < 1.);
    }

    #[test]
    fn beats_of_autoplay_and_recordings_are_known() {
        let c = chart_needing(
            r#"{"colorNotes":[{"b":1,"x":1,"y":1,"c":0,"d":0},{"b":1,"x":2,"y":1,"c":1,"d":0},
            {"b":1.2,"x":2,"y":1,"c":1,"d":0}],"bombNotes":[{"b":1.1,"x":0,"y":0}],
            "burstSliders":[{"b":1.2,"x":2,"y":1,"c":1,"d":0,"tb":1.24,"tx":2,"ty":2,"sc":3,"s":1}],
            "customData":{"fakeColorNotes":[{"b":1.15,"x":0,"y":0,"c":0,"d":0}]}}"#,
            "Noodle Extensions",
        );
        assert!(c.notes.iter().any(|n| n.fake));
        let beats = |g: &Game, music: Music| {
            let mut f = Feedback::default();
            f.due(g, &c, 0.01, music);
            let beats = f.beats.iter();
            beats
                .map(|b| ((b.t * 1000.).round() as i32, b.gain))
                .collect::<Vec<_>>()
        };
        let music = Music {
            start: 0.,
            now: 0.5,
            rate: 1.,
            early: 0.,
        };
        let auto = Mods {
            auto: true,
            ..Default::default()
        };
        let g = Game::new(&c, auto, 0.);
        let all = [(500, 1.), (600, 1.), (610, 1.), (620, 1.)];
        assert_eq!(beats(&g, music)[..], all);
        // Notes from before the music stay silent.
        let later = Music {
            start: 0.55,
            ..music
        };
        assert_eq!(beats(&g, later)[..], all[1..]);
        // A sound that starts earlier has to be known sooner.
        let mut soon = Music {
            now: 0.,
            rate: 1.5,
            ..music
        };
        assert!(beats(&g, soon).is_empty());
        soon.early = 0.1;
        assert_eq!(beats(&g, soon)[..], all[..1]);
        let real = (0..c.notes.len())
            .filter(|&i| !c.notes[i].fake && c.notes[i].kind != Kind::Bomb)
            .collect();
        let cuts = [0, 1, 0, 2, 0].map(|event| crate::bsor::Note {
            event,
            ..Default::default()
        });
        let mut g = Game::new(&c, Mods::default(), 0.);
        g.play_recording(real, &cuts, &[]);
        let known = [(500, 1.), (600, 1.), (610, 0.), (620, 1.)];
        assert_eq!(beats(&g, music)[..], known);
    }

    #[test]
    fn wall_and_clash_route_to_contacting_controllers_only() {
        let c = chart_from_json(r#"{"obstacles":[{"b":1,"d":2,"x":1,"y":0,"w":2,"h":5}]}"#);
        let mut g = Game::new(&c, Mods::default(), 0.);
        g.tick(&c, 0.5, [None; 2], V(0., 1.6, 0.));
        let mut f = Feedback::default();
        let impulse = Some(Pulse::new(1. / 60., 0.75, 0.));
        let hands = [Some(blade(1., 1.6)), Some(blade(0., 1.6))];
        f.contact(&g, &c, hands, 0.5, 0.2);
        assert_eq!(f.take(), [None, impulse]);
        f.contact(&g, &c, hands, 2., 0.02);
        assert_eq!(f.take(), [None, Some(STOP)]);
        for (x, expected) in [(0.081, None), (0.079, impulse), (0.09, Some(STOP))] {
            f.contact(&g, &c, [Some(blade(x, 1.6)), hands[1]], 2., 0.02);
            assert_eq!(f.take(), [expected; 2]);
        }
        assert_eq!(hit_pulse(true, Kind::Link, 0), LINK);
        assert_eq!(hit_pulse(true, Kind::Bomb, 1), BOMB);
        assert_eq!(hit_pulse(true, Kind::Tap, 3), BAD);
        assert_eq!(hit_pulse(false, Kind::Link, 0), CUT);
    }
}
