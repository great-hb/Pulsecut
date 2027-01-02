//! Cover pictures for the menus. A worker thread decodes the files, then the
//! render thread uploads the finished squares.

use crate::{
    com::{self, ok, Com},
    draw::{Draw, C},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use winapi::um::{
    objbase::COINIT_MULTITHREADED,
    wincodec::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnDemand,
    },
    wincrypt::{CryptStringToBinaryA, CRYPT_STRING_BASE64},
};

const FIRST_SLOT: usize = 300;
const SLOT_COUNT: usize = 48;
const IMAGE_SIDE: usize = 320;
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SOURCE_PIXELS: u64 = 16 * 1024 * 1024;
/// Fills the rest of the square when a cover has another shape, in BGRA.
const BACKGROUND: [u8; 4] = [34, 26, 24, 255];

struct Image {
    pixels: Vec<u8>,
    tint: C,
}

struct Entry {
    slot: usize,
    last_used: u64,
    tint: C,
}

/// The covers that were shown last, as textures.
pub struct Covers {
    jobs: Sender<PathBuf>,
    results: Receiver<(PathBuf, Option<Image>)>,
    pending: bool,
    entries: HashMap<PathBuf, Entry>,
    failed: HashSet<PathBuf>,
    clock: u64,
}

impl Default for Covers {
    fn default() -> Self {
        let (jobs, paths) = mpsc::channel::<PathBuf>();
        let (done, results) = mpsc::channel();
        thread::spawn(move || {
            com::with(COINIT_MULTITHREADED, || {
                for path in paths {
                    let image = decode(&path);
                    let _ = done.send((path, image));
                }
            })
        });
        Self {
            jobs,
            results,
            pending: false,
            entries: HashMap::new(),
            failed: HashSet::new(),
            clock: 0,
        }
    }
}

impl Covers {
    /// Upload the finished cover and start on the first visible one that is
    /// missing. The list begins with the selected song.
    pub fn update(&mut self, d: &mut Draw, visible: &[&Path]) {
        self.clock += SLOT_COUNT as u64 + 1;
        if let Ok((path, image)) = self.results.try_recv() {
            self.pending = false;
            if let Some(image) = image {
                self.install(d, path, image);
            } else {
                self.failed.insert(path);
            }
        }

        let mut missing = None;
        // Backwards, so the first mention of a cover decides its rank.
        for (index, path) in visible.iter().take(SLOT_COUNT).enumerate().rev() {
            if let Some(entry) = self.entries.get_mut(*path) {
                entry.last_used = self.clock + (SLOT_COUNT - index) as u64;
            } else if !self.failed.contains(*path) {
                missing = Some(path.to_path_buf());
            }
        }
        if let (false, Some(path)) = (self.pending, missing) {
            self.pending = self.jobs.send(path).is_ok();
        }
    }

    /// The texture slot of a cover that is ready.
    pub fn slot(&self, path: &Path) -> Option<usize> {
        self.entries.get(path).map(|entry| entry.slot)
    }

    /// The average color of a cover that is ready.
    pub fn tint(&self, path: &Path) -> Option<C> {
        self.entries.get(path).map(|entry| entry.tint)
    }

    pub fn loading(&self) -> bool {
        self.pending
    }

    fn install(&mut self, d: &mut Draw, path: PathBuf, image: Image) {
        let slot = if self.entries.len() < SLOT_COUNT {
            FIRST_SLOT + self.entries.len()
        } else {
            let oldest = self.entries.iter().min_by_key(|(_, entry)| entry.last_used);
            let oldest = oldest.unwrap().0.clone();
            self.entries.remove(&oldest).unwrap().slot
        };
        d.upload_image(slot, IMAGE_SIDE as i32, IMAGE_SIDE as i32, &image.pixels);
        let entry = Entry {
            slot,
            last_used: self.clock,
            tint: image.tint,
        };
        self.entries.insert(path, entry);
    }
}

fn decode(path: &Path) -> Option<Image> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let is = |kind: &str| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(kind))
    };
    let bytes = if is("bplist") || is("json") {
        playlist_image(path)?
    } else if is("bc7") {
        crate::bc7::bitmap(&std::fs::read(path).ok()?)?
    } else {
        std::fs::read(path).ok()?
    };
    let fit = |w: u32, h: u32| {
        let scale = |v: u32| (v as u64 * IMAGE_SIDE as u64 / w.max(h) as u64).max(1) as u32;
        (scale(w), scale(h))
    };
    unsafe { decode_wic(&bytes, fit) }.map(framed)
}

/// Playlists hold their picture as base64 text.
fn playlist_image(path: &Path) -> Option<Vec<u8>> {
    let playlist = crate::library::read_json(path).ok()?;
    let data = playlist["image"].as_str()?.trim();
    let text = data.split_once(',').map_or(data, |(_, text)| text);
    // With a length of zero, Windows would search for the end of the text.
    if text.is_empty() {
        return None;
    }
    let mut bytes = vec![0; text.len()];
    let mut size = text.len() as u32;
    let read = unsafe {
        CryptStringToBinaryA(
            text.as_ptr().cast(),
            size,
            CRYPT_STRING_BASE64,
            bytes.as_mut_ptr(),
            &mut size,
            null_mut(),
            null_mut(),
        )
    };
    bytes.truncate(size as usize);
    (read != 0).then_some(bytes)
}

struct Pixels {
    bgra: Vec<u8>,
    width: usize,
    height: usize,
}

/// A downloaded picture, cropped around its center to a square of BGRA pixels.
pub fn square(bytes: &[u8], side: usize) -> Option<Vec<u8>> {
    let image = if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp(bytes)?
    } else {
        com::with(COINIT_MULTITHREADED, || unsafe {
            decode_wic(bytes, |w, h| (w, h))
        })?
    };
    let crop = image.width.min(image.height);
    let (left, top) = ((image.width - crop) / 2, (image.height - crop) / 2);
    // Average the source area under each pixel, weighted by its alpha.
    let span = |i: usize| {
        let start = i * crop / side;
        start..((i + 1) * crop).div_ceil(side).max(start + 1)
    };
    let mut out = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (mut sum, mut alpha, mut count) = ([0u64; 3], 0u64, 0u64);
            for row in span(y) {
                for column in span(x) {
                    let at = ((top + row) * image.width + left + column) * 4;
                    let pixel = &image.bgra[at..at + 4];
                    let a = pixel[3] as u64;
                    for (s, &v) in sum.iter_mut().zip(pixel) {
                        *s += v as u64 * a;
                    }
                    alpha += a;
                    count += 1;
                }
            }
            let weight = alpha.max(1);
            out.extend(sum.map(|s| ((s + weight / 2) / weight) as u8));
            out.push(((alpha + count / 2) / count) as u8);
        }
    }
    Some(out)
}

/// Windows can only read WebP with an optional extension.
fn webp(bytes: &[u8]) -> Option<Pixels> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    if width as u64 * height as u64 > MAX_SOURCE_PIXELS {
        return None;
    }
    let mut raw = vec![0; decoder.output_buffer_size()?];
    decoder.read_image(&mut raw).ok()?;
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    let bgra = raw.chunks_exact(channels).flat_map(|p| {
        let alpha = p.get(3).copied().unwrap_or(255);
        [p[2], p[1], p[0], alpha]
    });
    Some(Pixels {
        bgra: bgra.collect(),
        width: width as usize,
        height: height as usize,
    })
}

/// Decode a picture and scale it to the size that the closure returns for its
/// original one.
unsafe fn decode_wic(bytes: &[u8], size: impl Fn(u32, u32) -> (u32, u32)) -> Option<Pixels> {
    let factory = Com::<IWICImagingFactory>::create(&CLSID_WICImagingFactory)?;
    let stream = Com::new(|p| factory.CreateStream(p))?;
    ok(stream.InitializeFromMemory(bytes.as_ptr().cast_mut(), bytes.len() as u32))?;
    let decoder = Com::new(|p| {
        factory.CreateDecoderFromStream(&**stream, null(), WICDecodeMetadataCacheOnDemand, p)
    })?;
    let frame = Com::new(|p| decoder.GetFrame(0, p))?;
    let (mut width, mut height) = (0, 0);
    ok(frame.GetSize(&mut width, &mut height))?;
    if !(1..=MAX_SOURCE_PIXELS).contains(&(width as u64 * height as u64)) {
        return None;
    }

    let converter = Com::new(|p| factory.CreateFormatConverter(p))?;
    ok(converter.Initialize(
        &**frame,
        &GUID_WICPixelFormat32bppBGRA,
        WICBitmapDitherTypeNone,
        null(),
        0.,
        WICBitmapPaletteTypeCustom,
    ))?;
    let (width, height) = size(width, height);
    let scaler = Com::new(|p| factory.CreateBitmapScaler(p))?;
    ok(scaler.Initialize(&**converter, width, height, WICBitmapInterpolationModeFant))?;
    let mut bgra = vec![0; (width * height * 4) as usize];
    ok(scaler.CopyPixels(null(), width * 4, bgra.len() as u32, bgra.as_mut_ptr()))?;
    Some(Pixels {
        bgra,
        width: width as usize,
        height: height as usize,
    })
}

/// Center a cover on the background and find its average color.
fn framed(image: Pixels) -> Image {
    let mut pixels = BACKGROUND.repeat(IMAGE_SIDE * IMAGE_SIDE);
    let (x, y) = (
        (IMAGE_SIDE - image.width) / 2,
        (IMAGE_SIDE - image.height) / 2,
    );
    let width = image.width * 4;
    let rows = pixels[(y * IMAGE_SIDE + x) * 4..].chunks_mut(IMAGE_SIDE * 4);
    for (row, source) in rows.zip(image.bgra.chunks_exact(width)) {
        row[..width].copy_from_slice(source);
    }

    let mut sum = [0u32; 3];
    for pixel in image.bgra.chunks_exact(4) {
        let alpha = pixel[3] as u32;
        for (i, sum) in sum.iter_mut().enumerate() {
            *sum += (pixel[i] as u32 * alpha + BACKGROUND[i] as u32 * (255 - alpha) + 127) / 255;
        }
    }
    let count = (image.width * image.height * 255) as f32;
    let [b, g, r] = sum.map(|s| s as f32 / count);
    Image {
        pixels,
        tint: [r, g, b, 1.],
    }
}
