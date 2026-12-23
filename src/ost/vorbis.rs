//! Turn the game's song banks into regular Ogg streams.
use anyhow::{ensure, Context, Result};

pub const RATE: u32 = 44_100;
/// The game leaves out the Vorbis setup header, which is the same for every
/// song. This is the one libvorbis writes for stereo 44.1 kHz at quality 9.
const SETUP: &[u8] = include_bytes!("../../assets/vorbis-setup.bin");
const SETUP_CRC: u32 = 0x6D39_BF3E;

pub struct Vorbis<'a> {
    packets: Vec<&'a [u8]>,
    /// The song sample each packet begins at.
    pub starts: Vec<usize>,
    pub samples: usize,
}
impl<'a> Vorbis<'a> {
    pub fn new(bank: &'a [u8]) -> Result<Self> {
        let raw = |at: usize, n: usize| {
            let part = bank.get(at..).and_then(|rest| rest.get(..n));
            part.context("Damaged song")
        };
        let number = |at| Ok::<_, anyhow::Error>(u32::from_le_bytes(raw(at, 4)?.try_into()?));
        let known = raw(0, 4)? == b"FSB5" && number(8)? == 1 && number(24)? == 15;
        ensure!(known, "Unknown song format");
        let (headers, names, size) = (number(12)?, number(16)?, number(20)?);
        let sample = u64::from_le_bytes(raw(60, 8)?.try_into()?);
        let stereo = sample >> 1 & 15 == 8 && sample >> 5 & 3 == 1;
        ensure!(stereo, "Unknown song format");
        let (mut at, mut more, mut setup) = (68, sample & 1 != 0, None);
        while more {
            let chunk = number(at)?;
            more = chunk & 1 != 0;
            if chunk >> 25 == 11 {
                setup = Some(number(at + 4)?);
            }
            at += 4 + (chunk >> 1 & 0xFF_FFFF) as usize;
        }
        ensure!(setup == Some(SETUP_CRC), "Unknown song format");

        let mut at = 60 + headers as usize + names as usize;
        let end = at + size as usize;
        let mut packets = Vec::new();
        while at + 2 <= end {
            let length = u16::from_le_bytes(raw(at, 2)?.try_into()?);
            if matches!(length, 0 | 0xFFFF) {
                break;
            }
            packets.push(raw(at + 2, length as usize)?);
            at += 2 + length as usize;
        }
        ensure!(!packets.is_empty(), "Damaged song");
        // Each packet adds a quarter of its own block and the one before it.
        let block = |p: &[u8]| if p[0] & 2 != 0 { 2048 } else { 256 };
        let mut starts = vec![0];
        for pair in packets.windows(2) {
            starts.push(starts[starts.len() - 1] + (block(pair[0]) + block(pair[1])) / 4);
        }
        Ok(Self {
            packets,
            starts,
            samples: (sample >> 34) as usize,
        })
    }
    pub fn all(&self) -> Vec<u8> {
        self.ogg(0, self.packets.len())
    }
    /// A stream of the packets from first up to last.
    pub fn ogg(&self, first: usize, last: usize) -> Vec<u8> {
        let last = last.min(self.packets.len());
        let begin = self.starts[first];
        let end = |i: usize| self.starts[i].min(self.samples).saturating_sub(begin) as u64;
        let mut out = Pages::default();
        let mut identity = b"\x01vorbis\0\0\0\0\x02".to_vec();
        identity.extend(RATE.to_le_bytes());
        identity.extend([0; 12]);
        identity.extend([0xB8, 1]);
        out.page(&[&identity], 0, 2);
        out.page(&[b"\x03vorbis\x08\0\0\0Pulsecut\0\0\0\0\x01", SETUP], 0, 0);
        let (mut group, mut segments) = (first, 0);
        for i in first..last {
            let need = self.packets[i].len() / 255 + 1;
            if i > group && segments + need > 120 {
                out.page(&self.packets[group..i], end(i - 1), 0);
                (group, segments) = (i, 0);
            }
            segments += need;
        }
        out.page(&self.packets[group..last], end(last - 1), 4);
        out.data
    }
}

#[derive(Default)]
struct Pages {
    data: Vec<u8>,
    count: u32,
}
impl Pages {
    fn page(&mut self, packets: &[&[u8]], position: u64, flags: u8) {
        let mut lacing = Vec::new();
        for p in packets {
            lacing.resize(lacing.len() + p.len() / 255, 255);
            lacing.push((p.len() % 255) as u8);
        }
        let start = self.data.len();
        self.data.extend(b"OggS\0");
        self.data.push(flags);
        self.data.extend(position.to_le_bytes());
        self.data.extend(1u32.to_le_bytes());
        self.data.extend(self.count.to_le_bytes());
        self.data.extend([0; 4]);
        self.data.push(lacing.len() as u8);
        self.data.extend(lacing);
        for p in packets {
            self.data.extend(*p);
        }
        let sum = checksum(&self.data[start..]);
        self.data[start + 22..start + 26].copy_from_slice(&sum.to_le_bytes());
        self.count += 1;
    }
}
fn checksum(data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let (mut v, mut bit) = ((i as u32) << 24, 0);
            while bit < 8 {
                v = v << 1 ^ if v >> 31 == 1 { 0x04C1_1DB7 } else { 0 };
                bit += 1;
            }
            table[i] = v;
            i += 1;
        }
        table
    };
    let step = |sum: u32, &b: &u8| sum << 8 ^ TABLE[(sum >> 24) as usize ^ b as usize];
    data.iter().fold(0, step)
}
