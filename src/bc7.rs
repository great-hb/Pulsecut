//! BC7 pictures from the installed game, adapted from bcdec by Sergii Kudlai
//! (public domain). Windows cannot decode this format by itself.

// Four bits per pixel. The low two name its region, the high one marks the
// pixel whose index is stored with one bit less.
const PAIRS: [u64; 64] = [
    0x9100110011001108,
    0x9000100010001008,
    0x9110111011101118,
    0x9110110011001008,
    0x9100100010000008,
    0x9111111011101108,
    0x9111111011001008,
    0x9110110010000008,
    0x9100100000000008,
    0x9111111111101108,
    0x9111111010000008,
    0x9110100000000008,
    0x9111111111101008,
    0x9111111100000008,
    0x9111111111110008,
    0x9111000000000008,
    0x9111011100010008,
    0x0000000010001918,
    0x0111000900000008,
    0x0000100011001918,
    0x0000000010001908,
    0x0111001900010008,
    0x0011000900000008,
    0x9000110011001118,
    0x0000100010001908,
    0x0011000900010008,
    0x0110011001100918,
    0x0011011001101908,
    0x0001011911101008,
    0x0000111911110008,
    0x0111000110001918,
    0x0011100110011908,
    0x9010101010101018,
    0x9111000011110008,
    0x0101101009011018,
    0x0011001911001108,
    0x0011110000111908,
    0x0101010910101018,
    0x9001011010010118,
    0x9010010101011018,
    0x0111001111001918,
    0x0001001911001008,
    0x0011001001001908,
    0x0011101111011908,
    0x0110100110010918,
    0x9100001100111108,
    0x9001100101100118,
    0x0000011009100008,
    0x0000001009110018,
    0x0000010011100908,
    0x0100111009000008,
    0x0010011900100008,
    0x9100100100110118,
    0x9001001101101108,
    0x0011100111000918,
    0x0110001110011908,
    0x9001001100110118,
    0x9001110011000118,
    0x9000000101111118,
    0x9110011100011008,
    0x9100110011110008,
    0x0000111111001908,
    0x0111011101000908,
    0x9110111000100018,
];
const TRIPLES: [u64; 64] = [
    0xa222122011009108,
    0x1222112a11009008,
    0x9122112a10020008,
    0x911011002200a228,
    0xa211221900000008,
    0xa200220011009108,
    0x911111112200a208,
    0x9122112a11001108,
    0xa222111900000008,
    0xa222111911110008,
    0xa222222219110008,
    0xa100210029002108,
    0xa110211029102118,
    0xa210221022902218,
    0xa221221121109108,
    0x0222002a10029108,
    0xa211211011009008,
    0x0022100a11009118,
    0xa211221922110008,
    0x911122002200a208,
    0xa220222011109118,
    0x1222122a10009008,
    0xa210221019000008,
    0x0122092a00110008,
    0x000011002290a218,
    0xa222221921002108,
    0x011012291a210118,
    0x12211a2109100008,
    0xa200201920112208,
    0xa222200201900118,
    0x91002a1022101108,
    0x9222112a00020008,
    0xa221221920000008,
    0x910021002200a228,
    0xa220220021009108,
    0x02100a1002900218,
    0x00002a2219110008,
    0x0210290a10210218,
    0x021010a921020218,
    0x91002a1100221108,
    0x910000222a111108,
    0xa222222210109018,
    0x9212121a00000008,
    0xa211220022912208,
    0x910022001100a208,
    0x922102201a210228,
    0x901022222a221018,
    0x9212121a12120008,
    0xa222101010109018,
    0x911022201110a228,
    0xa111200021912008,
    0xa112211221920008,
    0xa220111011902228,
    0xa000211921112008,
    0xa222011001900118,
    0xa112291200000008,
    0xa222222201900118,
    0xa200190011002208,
    0xa200221922112208,
    0xa192000000000008,
    0x900020001000a008,
    0xa229222022212228,
    0xa222222222229018,
    0x0222102a11029118,
];
const COLOR_BITS: [u32; 8] = [4, 6, 5, 7, 5, 7, 7, 5];
const ALPHA_BITS: [u32; 8] = [0, 0, 0, 0, 6, 8, 7, 5];

struct Bits(u128);
impl Bits {
    fn take(&mut self, count: u32) -> u32 {
        let value = self.0 as u32 & ((1 << count) - 1);
        self.0 >>= count;
        value
    }
}

fn weight(bits: u32, index: u32) -> u32 {
    match bits {
        2 => [0, 21, 43, 64][index as usize],
        3 => [0, 9, 18, 27, 37, 46, 55, 64][index as usize],
        _ => [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64][index as usize],
    }
}

// Sixteen RGBA pixels in rows of four.
fn block(data: &[u8; 16]) -> [[u8; 4]; 16] {
    let mut out = [[0; 4]; 16];
    let mode = data[0].trailing_zeros() as usize;
    if mode > 7 {
        return out;
    }
    let mut bits = Bits(u128::from_le_bytes(*data) >> (mode + 1));
    let regions = [3, 2, 3, 2, 1, 1, 1, 2][mode];
    let shape = match mode {
        0 => bits.take(4),
        1 | 2 | 3 | 7 => bits.take(6),
        _ => 0,
    } as usize;
    let shape = [1 << 3, PAIRS[shape], TRIPLES[shape]][regions - 1];
    let rotation = if matches!(mode, 4 | 5) {
        bits.take(2)
    } else {
        0
    };
    let swapped = mode == 4 && bits.take(1) == 1;

    let mut ends = [[0; 4]; 6];
    let ends = &mut ends[..regions * 2];
    for channel in 0..4 {
        let count = if channel < 3 {
            COLOR_BITS[mode]
        } else {
            ALPHA_BITS[mode]
        };
        for end in ends.iter_mut() {
            end[channel] = bits.take(count);
        }
    }
    let shared = matches!(mode, 0 | 1 | 3 | 6 | 7) as u32;
    if mode == 1 {
        let low = [bits.take(1), bits.take(1)];
        for (i, end) in ends.iter_mut().enumerate() {
            *end = end.map(|v| v << 1 | low[i / 2]);
        }
    } else if shared == 1 {
        for end in ends.iter_mut() {
            let low = bits.take(1);
            *end = end.map(|v| v << 1 | low);
        }
    }
    for end in ends.iter_mut() {
        for (channel, value) in end.iter_mut().enumerate() {
            let stored = if channel < 3 {
                COLOR_BITS[mode]
            } else {
                ALPHA_BITS[mode]
            };
            if stored == 0 {
                *value = 255;
                continue;
            }
            let count = stored + shared;
            *value <<= 8 - count;
            *value |= *value >> count;
        }
    }

    let first = [3, 3, 2, 2, 2, 2, 4, 2][mode];
    let second = [0, 0, 0, 0, 3, 2, 0, 0][mode];
    let part = |i: usize| (shape >> (4 * i)) as u32;
    let mut indices = [0; 16];
    for (i, index) in indices.iter_mut().enumerate() {
        *index = bits.take(first - (part(i) >> 3 & 1));
    }
    for (i, pixel) in out.iter_mut().enumerate() {
        let region = (part(i) & 3) as usize * 2;
        let mut color = weight(first, indices[i]);
        let mut alpha = color;
        if second > 0 {
            alpha = weight(second, bits.take(second - (i == 0) as u32));
            if swapped {
                std::mem::swap(&mut color, &mut alpha);
            }
        }
        for (channel, value) in pixel.iter_mut().enumerate() {
            let w = if channel < 3 { color } else { alpha };
            let (a, b) = (ends[region][channel], ends[region + 1][channel]);
            *value = ((a * (64 - w) + b * w + 32) >> 6) as u8;
        }
        if rotation > 0 {
            pixel.swap(rotation as usize - 1, 3);
        }
    }
    out
}

/// Turn a cached cover into a bitmap file Windows can read. The header holds
/// the blocks per row, then the left, bottom, width and height to keep.
pub fn bitmap(file: &[u8]) -> Option<Vec<u8>> {
    let field = |i: usize| {
        let raw = file.get(i * 4..i * 4 + 4)?;
        Some(u32::from_le_bytes(raw.try_into().ok()?) as usize)
    };
    let (across, x, y, w, h) = (field(0)?, field(1)?, field(2)?, field(3)?, field(4)?);
    let blocks = &file[20..];
    let fits = w > 0 && h > 0 && w <= 4096 && h <= 4096 && x < 4 && y < 4;
    let rows = (y + h).div_ceil(4);
    if !fits || across != (x + w).div_ceil(4) || blocks.len() != across * rows * 16 {
        return None;
    }
    // Both formats start with the bottom row.
    let size = 54 + w * h * 4;
    let mut out = Vec::with_capacity(size);
    out.extend(b"BM");
    for value in [
        size,
        0,
        54,
        40,
        w,
        h,
        1 | 32 << 16,
        0,
        w * h * 4,
        0,
        0,
        0,
        0,
    ] {
        out.extend((value as u32).to_le_bytes());
    }
    out.resize(size, 255);
    for (i, data) in blocks.chunks_exact(16).enumerate() {
        for (k, [r, g, b, _]) in block(data.try_into().unwrap()).into_iter().enumerate() {
            let px = (i % across * 4 + k % 4).wrapping_sub(x);
            let py = (i / across * 4 + k / 4).wrapping_sub(y);
            if px < w && py < h {
                let at = 54 + (py * w + px) * 4;
                out[at..at + 3].copy_from_slice(&[b, g, r]);
            }
        }
    }
    Some(out)
}
