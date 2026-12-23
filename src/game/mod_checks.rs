//! Deterministic modifier configurations for the installed-game parity verifier.
use super::Mods;
use anyhow::Result;
use std::{fmt::Write as _, fs::File, io::Write, path::Path};

/// Write modifier states and production-side factor/rate results for offline comparison.
pub fn generate(output: &Path) -> Result<()> {
    let mut data = String::from("PULSECUT_MOD_CHECK\t2\n");
    let mut id = 0usize;

    // Cover every speed, life and vision setting and all combinations of the
    // supported bomb, wall, strict, small-cube and pro flags.
    for speed in 0..4 {
        for life in 0..4 {
            for vision in 0..4 {
                for bits in 0..32 {
                    let mods = Mods {
                        speed,
                        life,
                        vision,
                        no_bombs: bits & 1 != 0,
                        no_walls: bits & 2 != 0,
                        strict: bits & 4 != 0,
                        small: bits & 8 != 0,
                        pro: bits & 16 != 0,
                        auto: false,
                    };
                    writeln!(
                        data,
                        "M\t{id}\t{speed}\t{life}\t{vision}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{}\t{}",
                        u8::from(mods.no_bombs),
                        u8::from(mods.no_walls),
                        u8::from(mods.strict),
                        u8::from(mods.small),
                        u8::from(mods.pro),
                        mods.rate(),
                        mods.multiplier(false).to_bits(),
                        mods.multiplier(true).to_bits(),
                    )?;
                    id += 1;
                }
            }
        }
    }

    File::create_new(output)?.write_all(data.as_bytes())?;
    Ok(())
}
