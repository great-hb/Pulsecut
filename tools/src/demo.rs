//! The original First Light exercise. No downloaded music or charts.
use anyhow::Result;
use serde_json::json;
use std::{f64::consts::TAU, fs, path::Path};

const RATE: usize = 24000;
const BEATS: usize = 80;

fn synth() -> Vec<u8> {
    let count = BEATS * RATE / 2;
    let size = count as u32 * 2;
    let mut wave = b"RIFF".to_vec();
    wave.extend((36 + size).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    // Uncompressed, one channel.
    wave.extend([1, 0, 1, 0]);
    wave.extend((RATE as u32).to_le_bytes());
    wave.extend((RATE as u32 * 2).to_le_bytes());
    wave.extend([2, 0, 16, 0]);
    wave.extend(b"data");
    wave.extend(size.to_le_bytes());
    let mut seed = 41u32;
    for i in 0..count {
        let (beat, tick) = (i / (RATE / 2), i % (RATE / 2));
        let t = tick as f64 / RATE as f64;
        let bass = [55., 82.407, 65.406, 73.416][beat / 4 % 4];
        let half = usize::from(t >= 0.25);
        let step = [0., 7., 12., 15., 19., 15., 12., 7.][(beat * 2 % 8 + half) % 8];
        let u = t % 0.25;
        let kick = (TAU * (47. * t + 2. * (1. - (-60. * t).exp()))).sin();
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = seed as f64 / u32::MAX as f64 * 2. - 1.;
        let lead = 4. * bass * 2f64.powf(step / 12.);
        let tone = (TAU * lead * u).sin() + 0.23 * (TAU * lead * 2. * u).sin();
        let snare = (beat % 2) as f64 * 0.16 * (-25. * t).exp();
        let value = 0.36 * kick * (-16. * t).exp()
            + 0.22 * (TAU * bass * t).sin() * (-8. * t).exp()
            + 0.17 * tone * (-13. * u).exp() * (u * 250.).min(1.)
            + noise * (0.09 * (-95. * u).exp() + snare);
        let fade = (BEATS as f64 - i as f64 * 2. / RATE as f64) / 6.;
        wave.extend(((30000. * value * fade.min(1.)) as i16).to_le_bytes());
    }
    wave
}

pub fn write(folder: &Path) -> Result<()> {
    fs::create_dir_all(folder)?;
    fs::write(folder.join("first.wav"), synth())?;
    let mut charts = Vec::new();
    for (difficulty, rank, stride) in [("Easy", 1, 2), ("Hard", 5, 1)] {
        let notes = (0..128 / stride).map(|i| {
            let (hand, pair) = (i % 2, i / 2);
            let lane = [1, 0, 0, 1, 1, 0, 1, 1][pair % 8];
            json!({
                "_time": 8. + (i * stride) as f64 / 2.,
                "_lineIndex": if hand == 1 { 3 - lane } else { lane },
                "_lineLayer": pair % 2,
                "_type": hand,
                "_cutDirection": if stride == 2 { 8 } else { 1 - pair % 2 },
            })
        });
        let beats: &[i32] = if stride == 1 { &[8, 24, 40, 56] } else { &[] };
        let walls = beats.iter().map(
            |b| json!({"_time": b, "_lineIndex": 0, "_type": 0, "_duration": 1.25, "_width": 1}),
        );
        let file = format!("{difficulty}.dat");
        let chart = json!({
            "_version": "2.2.0",
            "_notes": notes.collect::<Vec<_>>(),
            "_obstacles": walls.collect::<Vec<_>>(),
            "_events": [],
        });
        fs::write(folder.join(&file), chart.to_string())?;
        charts.push(json!({
            "_difficulty": difficulty,
            "_difficultyRank": rank,
            "_beatmapFilename": file,
            "_noteJumpMovementSpeed": 10,
            "_noteJumpStartBeatOffset": 0,
        }));
    }
    let info = json!({
        "_version": "2.1.0",
        "_songName": "First Light",
        "_songSubName": "",
        "_songAuthorName": "Pulsecut",
        "_levelAuthorName": "Pulsecut",
        "_beatsPerMinute": 120,
        "_songFilename": "first.wav",
        "_songTimeOffset": 0,
        "_previewStartTime": 4,
        "_previewDuration": 16,
        "_environmentName": "DefaultEnvironment",
        "_difficultyBeatmapSets": [{
            "_beatmapCharacteristicName": "Standard",
            "_difficultyBeatmaps": charts,
        }],
    });
    Ok(fs::write(folder.join("Info.dat"), format!("{info:#}"))?)
}
