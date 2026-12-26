//! Hit sounds that belong on a beat. The output of the song mixes them into the
//! music, so they keep their place at every song speed and on every device.

use super::{MIX_CHANNELS, RATE};
use std::sync::Arc;

/// A sound that began below this share of its volume was not really heard.
const QUIET: f32 = 0.25;
/// Seconds that a sound may begin too late.
const LATE: f64 = 0.02;

/// The sound of a good cut that belongs on a beat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    /// Stays the same from one update to the next.
    pub id: usize,
    /// Song time in seconds.
    pub t: f32,
    /// Share of the hit volume, which can change until the sound has ended.
    pub gain: f32,
    /// The cut already happened and has to be heard.
    pub cut: bool,
}

#[derive(Default)]
pub(super) struct Sounds {
    pub(super) all: Arc<Vec<Vec<i16>>>,
    pub(super) chosen: usize,
    pub(super) volume: f32,
    /// Seconds from the start of a sound to its beat.
    pub(super) early: f32,
}

struct Begun {
    id: usize,
    /// Share of the hit volume at its start.
    gain: f32,
    /// The cut came later and got a sound of its own.
    replaced: bool,
}

/// Beats around the current song time. The game replaces them every frame.
#[derive(Default)]
pub(super) struct Beats {
    list: Vec<Beat>,
    sounds: Sounds,
    begun: Vec<Begun>,
}

impl Beats {
    /// True when a note was cut after its sound began too quietly to be heard.
    /// That cut needs a sound right away, and the one on the beat ends.
    pub(super) fn replace(&mut self, list: &[Beat], sounds: Sounds) -> bool {
        self.list.clear();
        self.list.extend_from_slice(list);
        self.sounds = sounds;
        let mut late = false;
        self.begun.retain_mut(|begun| {
            let Some(beat) = self.list.iter_mut().find(|b| b.id == begun.id) else {
                return false;
            };
            if beat.cut && begun.gain < QUIET && !begun.replaced {
                begun.replaced = true;
                late = true;
            }
            if begun.replaced {
                beat.gain = 0.;
            }
            true
        });
        late
    }
}

struct Voice {
    beat: usize,
    sound: usize,
    /// Frames of its first block that pass before it begins.
    delay: usize,
    /// Frame of the sound, which can lie between two samples.
    position: f64,
    gain: f32,
}

#[derive(Default)]
pub(super) struct Mixer {
    voices: Vec<Voice>,
}

impl Mixer {
    /// Add hit sounds to a block of the song that begins at a song time. The
    /// output plays the song at another rate, but the sounds keep their pitch.
    pub(super) fn add(&mut self, beats: &mut Beats, start: f64, rate: f64, out: &mut [f32]) {
        let frames = out.len() / MIX_CHANNELS;
        let sounds = &beats.sounds;
        for beat in &beats.list {
            if beats.begun.iter().any(|b| b.id == beat.id) {
                continue;
            }
            let ahead = beat.t as f64 - start - sounds.early as f64 * rate;
            let delay = (ahead * RATE as f64).round();
            if delay >= frames as f64 {
                continue;
            }
            let missed = ahead < -LATE * rate;
            beats.begun.push(Begun {
                id: beat.id,
                gain: if missed { 0. } else { beat.gain },
                replaced: false,
            });
            if !missed {
                self.voices.push(Voice {
                    beat: beat.id,
                    sound: sounds.chosen,
                    delay: delay.max(0.) as usize,
                    position: 0.,
                    gain: beat.gain * sounds.volume,
                });
            }
        }
        self.voices.retain_mut(|voice| {
            let sound = &sounds.all[voice.sound];
            let last = sound.len() / MIX_CHANNELS;
            let beat = beats.list.iter().find(|b| b.id == voice.beat);
            let target = beat.map_or(voice.gain, |b| b.gain * sounds.volume);
            let step = (target - voice.gain) / frames as f32;
            for frame in out.chunks_exact_mut(MIX_CHANNELS).skip(voice.delay) {
                let i = voice.position as usize;
                if i >= last {
                    break;
                }
                voice.gain += step;
                let part = (voice.position - i as f64) as f32;
                for (channel, value) in frame.iter_mut().enumerate() {
                    let at = |i: usize| {
                        let sample = sound.get(i * MIX_CHANNELS + channel);
                        sample.map_or(0., |v| *v as f32 / 32768.)
                    };
                    *value += (at(i) + (at(i + 1) - at(i)) * part) * voice.gain;
                }
                voice.position += 1. / rate;
            }
            voice.delay = 0;
            voice.gain = target;
            voice.position < last as f64
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: usize = 100;

    fn beat(id: usize, t: f32, gain: f32, cut: bool) -> Beat {
        Beat { id, t, gain, cut }
    }

    /// Half volume of a sound that is constant at half of the range.
    fn sounds(frames: usize, early: f32) -> Sounds {
        Sounds {
            all: Arc::new(vec![vec![16_384; frames * MIX_CHANNELS]]),
            chosen: 0,
            volume: 0.5,
            early,
        }
    }

    /// What one side of the output plays from a block of the song on. The first
    /// block begins one second into the song.
    fn play(beats: &mut Beats, mixer: &mut Mixer, rate: f64, blocks: [usize; 2]) -> Vec<f32> {
        let mut heard = Vec::new();
        for block in blocks[0]..blocks[1] {
            let mut out = [0.; BLOCK * MIX_CHANNELS];
            let start = 1. + (block * BLOCK) as f64 / RATE as f64;
            mixer.add(beats, start, rate, &mut out);
            heard.extend(out.chunks_exact(MIX_CHANNELS).map(|frame| frame[1]));
        }
        heard
    }

    #[test]
    fn sounds_begin_on_their_frame_and_keep_their_length() {
        for (rate, early, frame) in [
            (1., 0., 240),
            (1.5, 0., 240),
            (0.5, 0., 240),
            (1., 0.002, 144),
            (1.5, 0.002, 96),
            (0.5, 0.002, 192),
            (1., -0.002, 336),
        ] {
            let mut beats = Beats::default();
            let mut mixer = Mixer::default();
            beats.replace(&[beat(3, 1.005, 1., false)], sounds(60, early));
            let heard = play(&mut beats, &mut mixer, rate, [0, 6]);
            let first = heard.iter().position(|v| *v > 0.).unwrap();
            let length = heard.iter().filter(|v| **v > 0.).count();
            assert_eq!(first, frame, "{rate} {early}");
            assert_eq!(heard[first], 0.25);
            assert!(length.abs_diff((60. * rate) as usize) <= 1, "{length}");
            assert!(mixer.voices.is_empty());
        }
    }

    #[test]
    fn volume_follows_the_beat_until_the_sound_has_ended() {
        let mut beats = Beats::default();
        let mut mixer = Mixer::default();
        beats.replace(&[beat(3, 1., 0.5, false)], sounds(250, 0.));
        assert_eq!(play(&mut beats, &mut mixer, 1., [0, 1]), [0.125; BLOCK]);
        assert!(!beats.replace(&[beat(3, 1., 1., true)], sounds(250, 0.)));
        let louder = play(&mut beats, &mut mixer, 1., [1, 2]);
        assert!(louder.is_sorted() && louder[0] < 0.13);
        assert!((louder[BLOCK - 1] - 0.25).abs() < 1e-5);
        // It rings out when the game no longer lists the beat.
        beats.replace(&[], sounds(250, 0.));
        let rest = play(&mut beats, &mut mixer, 1., [2, 4]);
        assert_eq!(rest[..50], [0.25; 50]);
        assert_eq!(rest[50..], [0.; 150]);
    }

    #[test]
    fn a_cut_after_a_quiet_beat_is_reported_once_and_not_heard_twice() {
        let mut beats = Beats::default();
        let mut mixer = Mixer::default();
        let slow = [beat(7, 1., 0.1, false), beat(8, 1.005, 0.1, false)];
        assert!(!beats.replace(&slow, sounds(1000, 0.)));
        play(&mut beats, &mut mixer, 1., [0, 1]);
        // The sound of the second beat has not begun, so its cut is in time.
        let cut = [beat(7, 1., 1., true), beat(8, 1.005, 1., true)];
        assert!(beats.replace(&cut, sounds(1000, 0.)));
        assert!(!beats.replace(&cut, sounds(1000, 0.)));
        let heard = play(&mut beats, &mut mixer, 1., [1, 4]);
        assert_eq!(heard[BLOCK..140], [0.; 40]);
        assert_eq!(heard[140..], [0.25; 160]);
        assert!(!beats.replace(&cut, sounds(1000, 0.)));
    }

    #[test]
    fn beats_that_come_too_late_wait_for_their_cut() {
        for (rate, ms, plays) in [(1., 10., true), (1., 25., false), (1.5, 25., true)] {
            let mut beats = Beats::default();
            let mut mixer = Mixer::default();
            let t = 1. - ms * 0.001;
            beats.replace(&[beat(7, t, 1., false)], sounds(1000, 0.));
            let heard = play(&mut beats, &mut mixer, rate, [0, 1]);
            assert_eq!(heard, [if plays { 0.25 } else { 0. }; BLOCK]);
            assert_eq!(
                beats.replace(&[beat(7, t, 1., true)], sounds(1000, 0.)),
                !plays
            );
        }
    }
}
