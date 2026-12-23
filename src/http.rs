//! Small HTTPS client on the Windows HTTP stack.
use serde_json::Value;
use std::{
    collections::HashMap,
    ptr::null_mut,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use winapi::{shared::minwindef::DWORD, um::winhttp::*};

const TIMEOUT: i32 = 6000;
const LIMIT: usize = 8 << 20;
const KEEP: Duration = Duration::from_secs(3600);
// Missing from winapi: accept gzip and deflate, and unpack them.
const DECOMPRESSION: DWORD = 118;
const DECOMPRESS_ALL: DWORD = 3;

struct Handle(HINTERNET);
impl Handle {
    fn new(raw: HINTERNET) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}
// WinHTTP handles may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// One session for the whole program, so connections are reused.
fn session() -> Option<&'static Handle> {
    static SESSION: OnceLock<Option<Handle>> = OnceLock::new();
    SESSION
        .get_or_init(|| unsafe {
            let agent = wide("Pulsecut/1.0");
            // 4 is WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY.
            let session = Handle::new(WinHttpOpen(agent.as_ptr(), 4, null_mut(), null_mut(), 0))?;
            WinHttpSetTimeouts(session.0, TIMEOUT, TIMEOUT, TIMEOUT, TIMEOUT);
            let mut flags = DECOMPRESS_ALL;
            WinHttpSetOption(session.0, DECOMPRESSION, &mut flags as *mut _ as _, 4);
            Some(session)
        })
        .as_ref()
}

/// Status and body of a GET request, or None when the server was not reached.
fn request(host: &str, path: &str) -> Option<(u32, Vec<u8>)> {
    let (host, path, verb) = (wide(host), wide(path), wide("GET"));
    unsafe {
        let connection = Handle::new(WinHttpConnect(session()?.0, host.as_ptr(), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            null_mut(),
            null_mut(),
            null_mut(),
            WINHTTP_FLAG_SECURE,
        ))?;
        if WinHttpSendRequest(request.0, null_mut(), 0, null_mut(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return None;
        }
        let (mut status, mut size) = (0u32, 4);
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null_mut(),
            &mut status as *mut _ as _,
            &mut size,
            null_mut(),
        ) == 0
        {
            return None;
        }
        let mut body = Vec::new();
        let mut chunk = vec![0u8; 32 << 10];
        loop {
            let mut read = 0;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr() as _,
                chunk.len() as _,
                &mut read,
            ) == 0
            {
                return None;
            }
            if read == 0 {
                return Some((status, body));
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > LIMIT {
                return None;
            }
        }
    }
}

/// JSON from an API. Answers are kept for an hour, including that the server
/// does not know the item, so replaying a map sends no requests.
pub fn json(host: &str, path: &str) -> Option<Value> {
    static CACHE: Mutex<Option<HashMap<String, (Instant, Option<Value>)>>> = Mutex::new(None);
    let key = format!("{host}{path}");
    let lock = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, value)) = lock().get_or_insert_with(HashMap::new).get(&key) {
        if at.elapsed() < KEEP {
            return value.clone();
        }
    }
    let value = match request(host, path)? {
        (200, body) => Some(serde_json::from_slice(&body).ok()?),
        (404, _) => None,
        _ => return None,
    };
    let mut cache = lock();
    let cache = cache.get_or_insert_with(HashMap::new);
    cache.retain(|_, (at, _)| at.elapsed() < KEEP);
    cache.insert(key, (Instant::now(), value.clone()));
    value
}
