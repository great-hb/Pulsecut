//! Deterministic offline score vectors for the installed-game verifier.
use super::{rated_components, Mods, Score};
use crate::map::Kind;
use anyhow::{ensure, Result};
use std::{fmt::Write as _, fs, path::Path};

const KINDS: [(Kind, &str); 7] = [
    (Kind::Tap, "Normal"),
    (Kind::Head, "ArcHead"),
    (Kind::Tail, "ArcTail"),
    (Kind::Both, "ArcHeadArcTail"),
    (Kind::Chain, "ChainHead"),
    (Kind::Link, "ChainLink"),
    (Kind::Bomb, "NoScore"),
];

/// Write strict tab-separated vectors from production Score methods.
pub fn generate(output: &Path) -> Result<()> {
    let mut data = String::from("PULSECUT_SCORE_CHECK\t2\n");
    let mut score = Score::default();
    let mut rng = 0x6d2b_79f5u32;
    let mut faults = 0u32;
    let mut wall_contacts = 0u32;
    for i in 0..768usize {
        let mut event = 'H';
        let mut kind = Kind::Tap;
        let mut value = 0u32;
        match i % 47 {
            45 => {
                event = 'F';
                kind = [Kind::Tap, Kind::Link, Kind::Bomb][(i / 47) % 3];
                score.fault(kind, i % 2 == 0);
                faults += 1;
            }
            46 => {
                event = 'W';
                score.wall();
                wall_contacts += 1;
            }
            _ => {
                kind = KINDS[(i * 5 + i / 11) % 6].0;
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                value = rng % (kind.max() + 1);
                score.hit(value);
            }
        }
        writeln!(
            data,
            "E\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            event,
            KINDS.iter().position(|(k, _)| *k == kind).unwrap(),
            value,
            score.mult,
            score.progress,
            score.raw,
            score.last
        )?;
    }

    for (code, (kind, scoring_type)) in KINDS.iter().enumerate() {
        writeln!(data, "C\t{code}\t{scoring_type}\t{}", kind.max())?;
        for (before, after, distance) in [
            (0.0, 0.0, 0.0),
            (0.5, 0.5, 0.15),
            (1.0, 1.0, 0.3),
            (1.2, -0.1, 0.31),
            (0.1, 0.9, 0.05),
            (0.35, 0.66, 0.14999999),
        ] {
            let (pre, post, center) = rated_components(*kind, before, after, distance);
            let total = if *kind == Kind::Link || *kind == Kind::Bomb {
                kind.max()
            } else {
                pre + post + center
            };
            writeln!(
                data,
                "N\t{code}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                before,
                after,
                distance,
                pre,
                post,
                center,
                total,
                kind.max()
            )?;
        }
    }

    for speed in 0..4 {
        for life in 0..4 {
            for vision in 0..4 {
                for no_bombs in [false, true] {
                    for no_walls in [false, true] {
                        for depleted in [false, true] {
                            let mods = Mods {
                                speed,
                                life,
                                vision,
                                no_bombs,
                                no_walls,
                                ..Mods::default()
                            };
                            for raw in [
                                0u64,
                                1,
                                2,
                                3,
                                5,
                                7,
                                10,
                                85,
                                115,
                                12_345,
                                1_234_567,
                                123_456_789,
                            ] {
                                let mut sample = Score::default();
                                sample.raw = raw;
                                sample.depleted = depleted;
                                ensure!(
                                    raw <= i32::MAX as u64,
                                    "score vector exceeds game API range"
                                );
                                let multiplier = mods.multiplier(depleted);
                                writeln!(
                                    data,
                                    "A\t{raw}\t{}\t{}",
                                    multiplier,
                                    sample.adjusted(mods)
                                )?;
                            }
                        }
                    }
                }
            }
        }
    }
    // Each sequence starts from a fresh energy bar. The verifier derives
    // its own inputs to ProcessEnergyChange from the frame's event codes.
    for life in 0..4 {
        let mods = Mods {
            life,
            ..Mods::default()
        };
        for events in [
            &["-", "W", "W", "W", "W", "W", "H"][..],
            &["H", "L", "HLM", "B", "K", "N", "X", "HX", "MM", "H"],
            &["WLM", "WK", "WH", "WBB", "H", "H"],
            &["HHHHHHHHHH"; 8],
        ] {
            let mut bar = Score::for_life(life);
            for (frame, codes) in events.iter().enumerate() {
                let dt = 1. / [90., 72., 144., 120.][frame % 4];
                for event in codes.bytes() {
                    match event {
                        b'H' => bar.contact(Kind::Tap, 0),
                        b'L' => bar.contact(Kind::Link, 0),
                        b'M' => bar.contact(Kind::Tap, 4),
                        b'B' => bar.contact(Kind::Tap, 1),
                        b'K' => bar.contact(Kind::Link, 1),
                        b'N' => bar.contact(Kind::Link, 4),
                        b'X' => bar.contact(Kind::Bomb, 3),
                        b'W' | b'-' => (),
                        _ => unreachable!(),
                    }
                }
                bar.finish_energy(mods, codes.contains('W'), dt);
                writeln!(
                    data,
                    "D\t{life}\t{frame}\t{dt}\t{codes}\t{}\t{}",
                    bar.energy,
                    u8::from(bar.depleted)
                )?;
            }
        }
    }
    writeln!(data, "Z\t768\t7\t42\t6144\t{faults}\t{wall_contacts}\t124")?;
    use std::io::Write as _;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?
        .write_all(data.as_bytes())?;
    Ok(())
}
