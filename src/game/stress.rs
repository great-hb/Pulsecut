//! Plays a dense song at several frame rates and checks that every object counts once.
use super::{tests::chart_from_json, Game, Kind, Mods, Pose, V};
use serde_json::json;

const RATES: [u32; 5] = [72, 80, 90, 120, 144];

/// Wide diagonal swings with crossing hands.
fn swing(t: f32, hand: usize) -> Pose {
    let side = [-1., 1.][hand];
    let a = std::f32::consts::TAU * t.rem_euclid(5.);
    let turn = |angle: f32| (0.5 * angle).sin_cos();
    Pose {
        p: V(
            side * (0.32 + 0.69 * a.cos()),
            1.26 + 0.36 * a.sin(),
            0.18 * (2. * a).cos() - 0.29,
        ),
        q: crate::map::euler_zxy(turn(1.55 * a.sin()), turn(1.3 * a.cos()), turn(a)),
    }
}

#[test]
#[ignore = "long offline stress test"]
fn dense_songs_keep_finalized_awards() {
    let (mut notes, mut arcs, mut chains, mut bombs, mut walls) =
        (vec![], vec![], vec![], vec![], vec![]);
    // At 120 BPM each group spans half a second. Overlap the two hands
    // on every beat, with bursts interleaved with ordinary contacts.
    for n in 0..180 {
        let b = (n + 2) as f32;
        for k in 0..6 {
            let t = b + k as f32 / 6.;
            for hand in 0..2 {
                let x = 1 + hand;
                notes.push(json!({"b":t,"x":x,"y":1,"c":hand,"d":if k%2==0 {8} else {1}}));
            }
        }
        arcs.push(json!({"b":b,"x":1,"y":1,"c":0,"tb":b+0.5,"tx":1,"ty":1}));
        chains
            .push(json!({"b":b,"x":2,"y":1,"c":1,"d":1,"tb":b+0.125,"tx":2,"ty":0,"sc":6,"s":1.0}));
        bombs.push(json!({"b":b+0.25,"x":1,"y":0}));
        if n % 6 == 0 {
            walls.push(json!({"b":b,"x":1,"y":0,"w":2,"h":5,"d":0.5}));
        }
    }
    let chart = chart_from_json(
        &json!({"version":"3.3.0","colorNotes":notes,"sliders":arcs,
        "burstSliders":chains,"bombNotes":bombs,"obstacles":walls})
        .to_string(),
    );
    for kind in [
        Kind::Head,
        Kind::Tail,
        Kind::Chain,
        Kind::Link,
        Kind::Tap,
        Kind::Bomb,
    ] {
        assert!(chart.notes.iter().any(|n| n.kind == kind));
    }
    assert!(!chart.walls.is_empty());
    let mut ticks = 0;
    let mut pauses = 0;
    let mut gaps = 0;
    let mut manual_hits = 0;
    let mut judged = 0;
    let mut runs = 0;
    for hz in RATES {
        for speed in 0..4 {
            for mode in 0..4 {
                let mods = Mods {
                    speed,
                    auto: mode == 0,
                    strict: mode == 2,
                    small: mode == 2,
                    pro: mode == 3,
                    life: 1,
                    ..Mods::default()
                };
                let mut g = Game::new(&chart, mods, 0.);
                let mut awards = vec![None; chart.notes.len()];
                let mut time = 0.;
                let mut frame = 0;
                let mut last = 0;
                let mut previous_events = 0;
                while time < 94.0 {
                    frame += 1;
                    let dt = if frame % 131 == 0 { 6. } else { 1. } / hz as f32;
                    time += dt * mods.rate();
                    if frame % 727 == 0 {
                        g.resume(3.5);
                        pauses += 1;
                    }
                    let hands = [0, 1].map(|hand| {
                        if (frame + hand * 19) % 307 < 4 {
                            gaps += 1;
                            None
                        } else {
                            Some(swing(time, hand))
                        }
                    });
                    g.tick_frame(&chart, time, hands, V(0., 1.65, 0.), dt);
                    ticks += 1;
                    assert!((0.0..=1.).contains(&g.score.energy));
                    assert!(g.score.raw >= last);
                    assert!(matches!(g.score.mult, 1 | 2 | 4 | 8));
                    last = g.score.raw;
                    for hit in &g.feedback {
                        let idx = hit.note_index;
                        if hit.event >= previous_events {
                            assert!(awards[idx].is_none(), "object {idx} awarded twice");
                            if !mods.auto && hit.fault == 0 {
                                manual_hits += 1;
                            }
                            judged += 1;
                        }
                        assert!(hit.total <= chart.notes[idx].kind.max());
                        if hit.fault != 0 {
                            assert_eq!(hit.total, 0);
                        }
                        awards[idx] = Some(u64::from(hit.total * hit.multiplier));
                    }
                    previous_events = g.event;
                }
                assert!(g.follow.is_empty() && g.done.iter().all(|&v| v));
                for (note, award) in chart.notes.iter().zip(&awards) {
                    if note.kind != Kind::Bomb {
                        assert!(award.is_some());
                    }
                }
                assert_eq!(g.score.raw, awards.into_iter().flatten().sum::<u64>());
                if mods.auto {
                    assert_eq!(g.score.raw, chart.max_score);
                }
                runs += 1;
            }
        }
    }
    assert!(manual_hits > 0);
    println!("{runs} complete runs, {ticks} ticks, {judged} judgments, {manual_hits} non-autoplay good cuts, {pauses} resumes, {gaps} missing hand samples");
}
