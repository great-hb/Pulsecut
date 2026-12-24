//! Bounded, asynchronous cover image cache for the library UI.
//!
//! Image files are decoded on one worker thread with Windows Imaging
//! Component. The render thread only receives fixed-size BGRA buffers and
//! uploads them through `Draw`.

use crate::draw::{Draw, C};
use std::os::windows::ffi::OsStrExt;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::c_void,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
    thread,
    time::{Duration, Instant},
};

const FIRST_SLOT: usize = 300;
const SLOT_COUNT: usize = 48;
const IMAGE_SIDE: usize = 320;
const MAX_VISIBLE: usize = 48;
const MAX_FAILED: usize = 128;
const MAX_PATH_UNITS: usize = 32_767;
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SOURCE_PIXELS: u64 = 16 * 1024 * 1024;
const DECODE_TIMEOUT: Duration = Duration::from_secs(10);

struct Decoded {
    path: PathBuf,
    image: Option<Image>,
}

struct Image {
    pixels: Vec<u8>,
    tint: C,
}

struct Pending {
    path: PathBuf,
    since: Instant,
}

struct Entry {
    path: PathBuf,
    last_used: u64,
    tint: C,
}

/// Asynchronous cover art cache. Construct one for the library UI and call
/// `update` once per library frame with the selected item first in `visible`.
pub struct Covers {
    jobs: Option<SyncSender<PathBuf>>,
    results: Receiver<Decoded>,
    pending: Option<Pending>,
    slots: Vec<Option<Entry>>,
    by_path: HashMap<PathBuf, usize>,
    failed: HashSet<PathBuf>,
    failed_order: VecDeque<PathBuf>,
    clock: u64,
}

impl Default for Covers {
    fn default() -> Self {
        let (job_tx, job_rx) = mpsc::sync_channel::<PathBuf>(1);
        let (result_tx, result_rx) = mpsc::sync_channel::<Decoded>(1);
        let worker = thread::Builder::new()
            .name("pulsecut-cover-decoder".into())
            .spawn(move || worker_loop(job_rx, result_tx));
        Self {
            jobs: worker.ok().map(|_| job_tx),
            results: result_rx,
            pending: None,
            slots: std::iter::repeat_with(|| None).take(SLOT_COUNT).collect(),
            by_path: HashMap::with_capacity(SLOT_COUNT),
            failed: HashSet::with_capacity(MAX_FAILED),
            failed_order: VecDeque::with_capacity(MAX_FAILED),
            clock: 0,
        }
    }
}

impl Covers {
    /// Process completed decodes, upload ready images, and start the first
    /// missing visible cover. `visible` should list the selected song first.
    pub fn update(&mut self, d: &mut Draw, visible: &[&Path]) {
        while let Ok(decoded) = self.results.try_recv() {
            if self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.path == decoded.path)
            {
                self.pending = None;
            }
            if let Some(image) = decoded.image {
                self.install(d, decoded.path, image);
            } else {
                self.mark_failed(decoded.path);
            }
        }

        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.since.elapsed() >= DECODE_TIMEOUT)
        {
            if let Some(pending) = self.pending.take() {
                self.mark_failed(pending.path);
            }
            // A wedged decoder must not keep snapshot waits or later library
            // frames in a permanent loading state.
            self.jobs = None;
        }

        self.clock = self.clock.saturating_add(MAX_VISIBLE as u64 + 1);
        let mut seen = HashSet::with_capacity(MAX_VISIBLE);
        let mut first_missing = None;
        for (index, path) in visible.iter().take(MAX_VISIBLE).enumerate() {
            if !seen.insert(*path) {
                continue;
            }
            if let Some(&slot) = self.by_path.get(*path) {
                if let Some(entry) = &mut self.slots[slot] {
                    entry.last_used = self.clock.saturating_add((MAX_VISIBLE - index) as u64);
                }
            } else if self.pending.is_none()
                && first_missing.is_none()
                && !self.failed.contains(*path)
                && valid_path(path)
            {
                first_missing = Some((*path).to_path_buf());
            }
        }

        if self.pending.is_none() {
            if let (Some(jobs), Some(path)) = (&self.jobs, first_missing) {
                match jobs.try_send(path.clone()) {
                    Ok(()) => {
                        self.pending = Some(Pending {
                            path,
                            since: Instant::now(),
                        });
                    }
                    Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Disconnected(_)) => self.jobs = None,
                }
            }
        }
    }

    /// Return the GPU texture slot for a successfully decoded cover.
    pub fn slot(&self, path: &Path) -> Option<usize> {
        self.by_path.get(path).map(|slot| FIRST_SLOT + slot)
    }

    /// Return the decoded art's average RGB color in 0..1, with alpha 1.
    pub fn tint(&self, path: &Path) -> Option<C> {
        self.by_path
            .get(path)
            .and_then(|slot| self.slots[*slot].as_ref())
            .map(|entry| entry.tint)
    }

    /// Whether a decode is in progress. This becomes false after errors,
    /// worker startup failure, or a decode timeout.
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    fn install(&mut self, d: &mut Draw, path: PathBuf, image: Image) {
        if let Some(&slot) = self.by_path.get(&path) {
            d.upload_image(
                FIRST_SLOT + slot,
                IMAGE_SIDE as i32,
                IMAGE_SIDE as i32,
                &image.pixels,
            );
            if let Some(entry) = &mut self.slots[slot] {
                entry.last_used = self.clock.saturating_add(MAX_VISIBLE as u64 + 1);
                entry.tint = image.tint;
            }
            return;
        }

        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .unwrap_or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, entry)| entry.as_ref().map_or(0, |e| e.last_used))
                    .map_or(0, |(index, _)| index)
            });
        if let Some(old) = self.slots[slot].take() {
            self.by_path.remove(&old.path);
        }
        d.upload_image(
            FIRST_SLOT + slot,
            IMAGE_SIDE as i32,
            IMAGE_SIDE as i32,
            &image.pixels,
        );
        self.by_path.insert(path.clone(), slot);
        self.slots[slot] = Some(Entry {
            path,
            last_used: self.clock.saturating_add(MAX_VISIBLE as u64 + 1),
            tint: image.tint,
        });
    }

    fn mark_failed(&mut self, path: PathBuf) {
        if self.failed.insert(path.clone()) {
            self.failed_order.push_back(path);
            if self.failed_order.len() > MAX_FAILED {
                if let Some(oldest) = self.failed_order.pop_front() {
                    self.failed.remove(&oldest);
                }
            }
        }
    }
}

fn valid_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .as_os_str()
            .encode_wide()
            .take(MAX_PATH_UNITS + 1)
            .count()
            <= MAX_PATH_UNITS
}

fn worker_loop(jobs: Receiver<PathBuf>, results: SyncSender<Decoded>) {
    let com_ready = unsafe { CoInitializeEx(std::ptr::null_mut(), 0) >= 0 };
    while let Ok(path) = jobs.recv() {
        let image = if com_ready {
            std::panic::catch_unwind(|| decode(&path)).unwrap_or(None)
        } else {
            None
        };
        if results.send(Decoded { path, image }).is_err() {
            break;
        }
    }
    if com_ready {
        unsafe { CoUninitialize() };
    }
}

fn decode(path: &Path) -> Option<Image> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.len() > MAX_PATH_UNITS || wide.contains(&0) {
        return None;
    }
    wide.push(0);

    // Use the playlist path as its cache key. Large base64 images only
    // exist on this worker while decoding a visible playlist.
    let embedded = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("bplist") || ext.eq_ignore_ascii_case("json"))
    {
        Some(playlist_image(path)?)
    } else if path.extension().is_some_and(|ext| ext == "bc7") {
        Some(crate::bc7::bitmap(&std::fs::read(path).ok()?)?)
    } else {
        None
    };
    let limit = |w: u32, h: u32| {
        let (side, w, h) = (IMAGE_SIDE as u64, w as u64, h as u64);
        let long = w.max(h);
        (
            (w * side / long).max(1) as u32,
            (h * side / long).max(1) as u32,
        )
    };
    unsafe { decode_wic(wide.as_ptr(), embedded.as_deref(), limit) }.map(framed)
}

fn playlist_image(path: &Path) -> Option<Vec<u8>> {
    let raw = std::fs::read_to_string(path).ok()?;
    let object: serde_json::Value =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let data = object["image"].as_str()?.trim();
    let payload = data.split_once(',').map_or(data, |(_, value)| value);
    if payload.is_empty() || payload.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut bytes = vec![0; payload.len()];
    let mut size = bytes.len() as u32;
    let ok = unsafe {
        CryptStringToBinaryA(
            payload.as_ptr(),
            size,
            1,
            bytes.as_mut_ptr(),
            &mut size,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || size == 0 {
        return None;
    }
    bytes.truncate(size as usize);
    Some(bytes)
}

struct Pixels {
    bgra: Vec<u8>,
    width: usize,
    height: usize,
}

/// A downloaded picture, cropped around its center to a square of BGRA pixels.
/// The calling thread must have COM initialized.
fn square(bytes: &[u8], side: usize) -> Option<Vec<u8>> {
    let image = if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp(bytes)?
    } else {
        unsafe { decode_wic(std::ptr::null(), Some(bytes), |w, h| (w, h)) }?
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

/// Turn downloads into square BGRA pictures, one after another. Pictures that
/// cannot be read stay transparent.
pub fn squares(downloads: &[Option<Vec<u8>>], side: usize) -> Vec<u8> {
    let com_ready = unsafe { CoInitializeEx(std::ptr::null_mut(), 0) >= 0 };
    let empty = || vec![0; side * side * 4];
    let pictures = downloads.iter().flat_map(|bytes| {
        let picture = bytes.as_ref().filter(|_| com_ready);
        picture.and_then(|b| square(b, side)).unwrap_or_else(empty)
    });
    let pictures = pictures.collect();
    if com_ready {
        unsafe { CoUninitialize() };
    }
    pictures
}

unsafe fn decode_wic(
    filename: *const u16,
    embedded: Option<&[u8]>,
    size: impl Fn(u32, u32) -> (u32, u32),
) -> Option<Pixels> {
    let mut factory = std::ptr::null_mut();
    if CoCreateInstance(
        &CLSID_WIC_IMAGING_FACTORY,
        std::ptr::null_mut(),
        CLSCTX_INPROC_SERVER,
        &IID_IWIC_IMAGING_FACTORY,
        &mut factory,
    ) < 0
        || factory.is_null()
    {
        return None;
    }
    let factory = ComPtr(factory);

    let mut decoder = std::ptr::null_mut();
    let stream;
    let result = if let Some(bytes) = embedded {
        let raw = SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
        if raw.is_null() {
            return None;
        }
        stream = ComPtr(raw);
        let from_stream: extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const Guid,
            u32,
            *mut *mut c_void,
        ) -> i32 = method(factory.0, 4);
        from_stream(
            factory.0,
            stream.0,
            std::ptr::null(),
            WIC_DECODE_METADATA_CACHE_ON_DEMAND,
            &mut decoder,
        )
    } else {
        let create_decoder: extern "system" fn(
            *mut c_void,
            *const u16,
            *const Guid,
            u32,
            u32,
            *mut *mut c_void,
        ) -> i32 = method(factory.0, 3);
        create_decoder(
            factory.0,
            filename,
            std::ptr::null(),
            GENERIC_READ,
            WIC_DECODE_METADATA_CACHE_ON_DEMAND,
            &mut decoder,
        )
    };
    if result < 0 || decoder.is_null() {
        return None;
    }
    let decoder = ComPtr(decoder);

    let get_frame: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        method(decoder.0, 13);
    let mut frame = std::ptr::null_mut();
    if get_frame(decoder.0, 0, &mut frame) < 0 || frame.is_null() {
        return None;
    }
    let frame = ComPtr(frame);

    let get_size: extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32 = method(frame.0, 3);
    let (mut source_w, mut source_h) = (0, 0);
    if get_size(frame.0, &mut source_w, &mut source_h) < 0
        || source_w == 0
        || source_h == 0
        || source_w as u64 * source_h as u64 > MAX_SOURCE_PIXELS
    {
        return None;
    }

    let mut converter = std::ptr::null_mut();
    let create_converter: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        method(factory.0, 10);
    if create_converter(factory.0, &mut converter) < 0 || converter.is_null() {
        return None;
    }
    let converter = ComPtr(converter);
    let initialize_converter: extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const Guid,
        u32,
        *mut c_void,
        f64,
        u32,
    ) -> i32 = method(converter.0, 8);
    if initialize_converter(
        converter.0,
        frame.0,
        &GUID_WIC_PIXEL_FORMAT_32BPP_BGRA,
        0,
        std::ptr::null_mut(),
        0.0,
        0,
    ) < 0
    {
        return None;
    }

    let (target_w, target_h) = size(source_w, source_h);
    let mut scaler = std::ptr::null_mut();
    let create_scaler: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        method(factory.0, 11);
    if create_scaler(factory.0, &mut scaler) < 0 || scaler.is_null() {
        return None;
    }
    let scaler = ComPtr(scaler);
    let initialize_scaler: extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> i32 =
        method(scaler.0, 8);
    if initialize_scaler(scaler.0, converter.0, target_w, target_h, 3) < 0 {
        return None;
    }

    let stride = target_w.checked_mul(4)?;
    let byte_count = stride.checked_mul(target_h)?;
    let mut scaled = vec![0; byte_count as usize];
    let copy_pixels: extern "system" fn(*mut c_void, *const WicRect, u32, u32, *mut u8) -> i32 =
        method(scaler.0, 7);
    if copy_pixels(
        scaler.0,
        std::ptr::null(),
        stride,
        byte_count,
        scaled.as_mut_ptr(),
    ) < 0
    {
        return None;
    }
    Some(Pixels {
        bgra: scaled,
        width: target_w as usize,
        height: target_h as usize,
    })
}

/// Center a cover on the background and find its average color.
fn framed(image: Pixels) -> Image {
    let (scaled, target_w, target_h) = (image.bgra, image.width, image.height);
    let stride = target_w * 4;
    let mut output = vec![0; IMAGE_SIDE * IMAGE_SIDE * 4];
    for pixel in output.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[24, 26, 34, 255]);
    }
    let x = (IMAGE_SIDE - target_w) / 2;
    let y = (IMAGE_SIDE - target_h) / 2;
    let mut sum = [0u64; 3];
    for pixel in scaled.chunks_exact(4) {
        let alpha = pixel[3] as u32;
        let inv_alpha = 255 - alpha;
        let red = (pixel[2] as u32 * alpha + 24 * inv_alpha + 127) / 255;
        let green = (pixel[1] as u32 * alpha + 26 * inv_alpha + 127) / 255;
        let blue = (pixel[0] as u32 * alpha + 34 * inv_alpha + 127) / 255;
        sum[0] += red as u64;
        sum[1] += green as u64;
        sum[2] += blue as u64;
    }
    let count = (target_w as u64 * target_h as u64 * 255) as f32;
    let tint = [
        sum[0] as f32 / count,
        sum[1] as f32 / count,
        sum[2] as f32 / count,
        1.0,
    ];
    for row in 0..target_h {
        let source_start = row * stride;
        let dest_start = ((y + row) * IMAGE_SIDE + x) * 4;
        let count = target_w * 4;
        output[dest_start..dest_start + count]
            .copy_from_slice(&scaled[source_start..source_start + count]);
    }
    Image {
        pixels: output,
        tint,
    }
}

struct ComPtr(*mut c_void);
impl Drop for ComPtr {
    fn drop(&mut self) {
        unsafe {
            let release: extern "system" fn(*mut c_void) -> u32 = method(self.0, 2);
            release(self.0);
        }
    }
}

unsafe fn method<T: Copy>(object: *mut c_void, index: usize) -> T {
    let table = *(object as *mut *const *const c_void);
    std::mem::transmute_copy(&*table.add(index))
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct WicRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

const CLSCTX_INPROC_SERVER: u32 = 1;
const GENERIC_READ: u32 = 0x8000_0000;
const WIC_DECODE_METADATA_CACHE_ON_DEMAND: u32 = 0;
const CLSID_WIC_IMAGING_FACTORY: Guid = Guid {
    data1: 0xcacaf262,
    data2: 0x9370,
    data3: 0x4615,
    data4: [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a],
};
const IID_IWIC_IMAGING_FACTORY: Guid = Guid {
    data1: 0xec5ec8a9,
    data2: 0xc395,
    data3: 0x4314,
    data4: [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70],
};
const GUID_WIC_PIXEL_FORMAT_32BPP_BGRA: Guid = Guid {
    data1: 0x6fddc324,
    data2: 0x4e03,
    data3: 0x4bfe,
    data4: [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0f],
};

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(bytes: *const u8, size: u32) -> *mut c_void;
}
#[link(name = "crypt32")]
extern "system" {
    fn CryptStringToBinaryA(
        text: *const u8,
        size: u32,
        flags: u32,
        out: *mut u8,
        length: *mut u32,
        skip: *mut u32,
        format: *mut u32,
    ) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const Guid,
        outer: *mut c_void,
        context: u32,
        iid: *const Guid,
        object: *mut *mut c_void,
    ) -> i32;
}
