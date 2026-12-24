//! Read only the numeric fields needed by the song list from SongDetailsCache v3.
//! Schema: kinsi55/BeatSaber_SongDetails, Structs/{SongProtoContainer,SongProto,SongDifficultyProto}.
use std::collections::HashMap;

#[derive(Clone, Copy, Default)]
pub(super) struct Details {
    pub uploaded: u32,
    pub stars: Option<[u32; 2]>,
    pub bl_stars: Option<[u32; 2]>,
    pub votes: u32,
    pub notes: u32,
    pub curated: bool,
    /// Qualified on ScoreSaber and on BeatLeader.
    pub qualified: [bool; 2],
}

fn uint(bytes: &mut &[u8]) -> Option<u64> {
    let mut n = 0;
    for shift in (0..=63).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        if shift == 63 && byte > 1 {
            return None;
        }
        n |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Some(n);
        }
    }
    None
}
enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Other,
}
fn field<'a>(bytes: &mut &'a [u8]) -> Option<(u64, Field<'a>)> {
    let key = uint(bytes)?;
    let wire = key & 7;
    let value = match wire {
        0 => Field::Number(uint(bytes)?),
        1 | 2 | 5 => {
            let n = match wire {
                1 => 8,
                5 => 4,
                _ => usize::try_from(uint(bytes)?).ok()?,
            };
            let (data, rest) = bytes.split_at_checked(n)?;
            *bytes = rest;
            if wire == 2 {
                Field::Bytes(data)
            } else {
                Field::Other
            }
        }
        _ => return None,
    };
    Some((key >> 3, value))
}

fn parse_song(mut song: &[u8]) -> Option<Details> {
    let mut value = Details::default();
    let mut ranked = 0;
    let mut ranges = [[u32::MAX, 0]; 2];
    while !song.is_empty() {
        match field(&mut song)? {
            (4, Field::Number(t)) => value.uploaded = t.try_into().ok()?,
            (2, Field::Number(v)) => value.votes = v.try_into().ok()?,
            (13, Field::Number(flags)) => ranked = flags,
            (15, Field::Number(flags)) => value.curated = flags & 1 != 0,
            (11, Field::Bytes(mut diff)) => {
                while !diff.is_empty() {
                    match field(&mut diff)? {
                        (id @ (4 | 5), Field::Number(s)) if s > 0 => {
                            let s = u32::try_from(s).ok()?;
                            let range = &mut ranges[(id - 4) as usize];
                            range[0] = range[0].min(s);
                            range[1] = range[1].max(s);
                        }
                        (8, Field::Number(n)) => value.notes = value.notes.max(n.try_into().ok()?),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    value.qualified = [4, 8].map(|bit| ranked & bit != 0);
    value.stars = (ranked & 1 != 0 && ranges[0][1] > 0).then_some(ranges[0]);
    value.bl_stars = (ranked & 2 != 0 && ranges[1][1] > 0).then_some(ranges[1]);
    Some(value)
}

pub(super) fn read(
    mut bytes: &[u8],
    ids: &HashMap<String, String>,
) -> Option<HashMap<String, Details>> {
    let mut wanted = HashMap::with_capacity(ids.len());
    for (id, folder) in ids {
        if let Some(digits) = id
            .strip_prefix("custom_level_")
            .and_then(|s| s.get(..40))
            .filter(|s| s.is_ascii())
        {
            let mut hash = [0u8; 20];
            for (i, b) in hash.iter_mut().enumerate() {
                *b = u8::from_str_radix(&digits[i * 2..i * 2 + 2], 16)
                    .ok()
                    .unwrap_or(0);
            }
            wanted.insert(hash, folder);
        }
    }
    let mut result = HashMap::new();
    let mut hashes = &[][..];
    let mut version = 0;
    while !bytes.is_empty() {
        match field(&mut bytes)? {
            (1, Field::Number(v)) => version = v,
            (3, Field::Bytes(h)) => hashes = h,
            (4, Field::Bytes(song)) => {
                let (key, left) = hashes.split_at_checked(20)?;
                hashes = left;
                if let Some(&folder) = wanted.get(key) {
                    result.insert(folder.clone(), parse_song(song)?);
                }
            }
            _ => {}
        }
    }
    (version == 3 && hashes.is_empty()).then_some(result)
}

#[test]
fn stars_require_scoresaber_ranking_and_ignore_beatleader_values() {
    let mut song = vec![32, 50, 90, 4, 32, 74, 40, 99, 90, 2, 32, 20, 104, 2];
    assert_eq!(parse_song(&song).unwrap().stars, None);
    *song.last_mut().unwrap() = 8;
    assert_eq!(parse_song(&song).unwrap().qualified, [false, true]);
    *song.last_mut().unwrap() = 3;
    let info = parse_song(&song).unwrap();
    assert_eq!(info.stars, Some([20, 74]));
    assert_eq!(info.bl_stars, Some([99, 99]));
    assert_eq!(info.uploaded, 50);
    assert!(parse_song(&song[..6]).is_none());
}
