//! Small HTTPS client on the Windows HTTP stack.
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    ptr::null_mut,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use winapi::{shared::minwindef::DWORD, um::winhttp::*};

const KEEP: Duration = Duration::from_secs(3600);
// Missing from winapi: accept gzip and deflate, and unpack them.
const DECOMPRESSION: DWORD = 118;
const DECOMPRESS_ALL: DWORD = 3;
const DISABLE_COOKIES: DWORD = 1;
const DISABLE_REDIRECTS: DWORD = 2;
const TIMED_OUT: i32 = 12002;
const ACCESS_DENIED: i32 = 5;
pub const JSON_LIMIT: usize = 2 << 20;

struct Handle(HINTERNET);
impl Handle {
    fn new(raw: HINTERNET) -> Result<Self, Fail> {
        if raw.is_null() {
            Err(Fail::last())
        } else {
            Ok(Self(raw))
        }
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

/// Why no complete answer arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fail {
    Timeout,
    Blocked,
    Offline,
    TooLarge,
}
impl Fail {
    fn last() -> Self {
        match std::io::Error::last_os_error().raw_os_error() {
            Some(TIMED_OUT) => Self::Timeout,
            Some(ACCESS_DENIED) => Self::Blocked,
            _ => Self::Offline,
        }
    }
}

/// Response to a request. Cookies hold the raw Set-Cookie headers.
pub struct Reply {
    pub status: u32,
    pub location: Option<String>,
    #[allow(dead_code)]
    pub cookies: Vec<String>,
    pub body: Vec<u8>,
}

pub struct Request<'a> {
    pub verb: &'a str,
    /// Header lines separated by CRLF.
    pub headers: &'a str,
    pub body: &'a [u8],
    pub seconds: i32,
    pub limit: usize,
    /// Let Windows follow redirects to any server.
    pub follow: bool,
}
impl Default for Request<'_> {
    fn default() -> Self {
        Self {
            verb: "GET",
            headers: "",
            body: &[],
            seconds: 6,
            limit: 8 << 20,
            follow: true,
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// One session for the whole program, so connections are reused.
fn session() -> Result<&'static Handle, Fail> {
    static SESSION: OnceLock<Result<Handle, Fail>> = OnceLock::new();
    SESSION
        .get_or_init(|| unsafe {
            let agent = wide("Pulsecut/1.0");
            // 4 is WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY.
            let session = Handle::new(WinHttpOpen(agent.as_ptr(), 4, null_mut(), null_mut(), 0))?;
            let mut flags = DECOMPRESS_ALL;
            WinHttpSetOption(session.0, DECOMPRESSION, &mut flags as *mut _ as _, 4);
            Ok(session)
        })
        .as_ref()
        .map_err(|e| *e)
}

unsafe fn header(request: &Handle, name: DWORD, index: &mut DWORD) -> Option<String> {
    let mut text = vec![0u16; 8 << 10];
    let mut bytes = (text.len() * 2) as DWORD;
    if WinHttpQueryHeaders(
        request.0,
        name,
        null_mut(),
        text.as_mut_ptr() as _,
        &mut bytes,
        index,
    ) == 0
    {
        return None;
    }
    text.truncate(bytes as usize / 2);
    Some(String::from_utf16_lossy(&text))
}

/// Send one request. Cookies are never kept between requests.
pub fn send(host: &str, path: &str, what: &Request) -> Result<Reply, Fail> {
    let (host, path, verb) = (wide(host), wide(path), wide(what.verb));
    let lines = wide(what.headers);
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
        let wait = what.seconds * 1000;
        WinHttpSetTimeouts(request.0, wait, wait, wait, wait);
        let mut disabled = DISABLE_COOKIES;
        if !what.follow {
            disabled |= DISABLE_REDIRECTS;
        }
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            &mut disabled as *mut _ as _,
            4,
        ) == 0
        {
            return Err(Fail::last());
        }
        // The header length excludes the terminating zero.
        let (head, count) = if what.headers.is_empty() {
            (std::ptr::null(), 0)
        } else {
            (lines.as_ptr(), lines.len() - 1)
        };
        let size = what.body.len() as DWORD;
        let sent = WinHttpSendRequest(
            request.0,
            head,
            count as _,
            what.body.as_ptr() as _,
            size,
            size,
            0,
        );
        if sent == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(Fail::last());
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
            return Err(Fail::last());
        }
        let location = header(&request, WINHTTP_QUERY_LOCATION, &mut 0);
        let mut cookies = Vec::new();
        let mut index = 0;
        while let Some(text) = header(&request, WINHTTP_QUERY_SET_COOKIE, &mut index) {
            cookies.push(text);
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
                return Err(Fail::last());
            }
            if read == 0 {
                return Ok(Reply {
                    status,
                    location,
                    cookies,
                    body,
                });
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > what.limit {
                return Err(Fail::TooLarge);
            }
        }
    }
}

/// Host and path of an address on one of the listed servers.
pub fn check<'a>(url: &'a str, hosts: &[&str]) -> Result<(String, &'a str)> {
    let blocked = || anyhow!("blocked URL");
    let scheme = url.get(..8).ok_or_else(blocked)?;
    ensure!(scheme.eq_ignore_ascii_case("https://"), blocked());
    let rest = &url[8..];
    let (host, path) = rest.split_at(rest.find('/').ok_or_else(blocked)?);
    let host = host.strip_suffix(":443").unwrap_or(host).to_lowercase();
    ensure!(hosts.contains(&host.as_str()), blocked());
    let path = path.split('#').next().unwrap_or(path);
    ensure!(path.bytes().all(|b| b.is_ascii_graphic()), blocked());
    Ok((host, path))
}

/// The message for a status other than success.
pub fn problem(status: u32) -> String {
    match status {
        404 => "No public result was found for this chart or replay.".into(),
        429 => "The service is rate limiting requests. Please try again later.".into(),
        _ => format!("The service returned HTTP {status}."),
    }
}

/// The error for a status other than success.
#[derive(Debug)]
pub struct Status(pub u32);
impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&problem(self.0))
    }
}
impl std::error::Error for Status {}

/// Download from a listed server. Redirects may only lead to listed servers.
pub fn fetch(url: &str, hosts: &[&str], headers: &str, limit: usize) -> Result<Vec<u8>> {
    let mut url = url.to_owned();
    let start = check(&url, hosts)?.0;
    for _ in 0..10 {
        let (host, path) = check(&url, hosts)?;
        let what = Request {
            // Private headers never follow a redirect to another server.
            headers: if host == start { headers } else { "" },
            seconds: 12,
            limit,
            follow: false,
            ..Default::default()
        };
        let reply = send(&host, path, &what).map_err(|e| {
            anyhow!(match e {
                Fail::Timeout => "The service timed out. Try again later.",
                Fail::Blocked => "Network access is blocked on this computer.",
                Fail::Offline => "Could not connect. Check the network and try again.",
                Fail::TooLarge => "public response too large",
            })
        })?;
        match reply.status {
            200..=299 => return Ok(reply.body),
            301 | 302 | 303 | 307 | 308 => {
                let next = reply.location.ok_or_else(|| anyhow!("blocked URL"))?;
                url = if next.starts_with('/') && !next.starts_with("//") {
                    format!("https://{host}{next}")
                } else {
                    next
                };
            }
            status => bail!(Status(status)),
        }
    }
    bail!("blocked URL")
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
    let reply = send(host, path, &Request::default()).ok()?;
    let value = match reply.status {
        200 => Some(serde_json::from_slice(&reply.body).ok()?),
        404 => None,
        _ => return None,
    };
    let mut cache = lock();
    let cache = cache.get_or_insert_with(HashMap::new);
    cache.retain(|_, (at, _)| at.elapsed() < KEEP);
    cache.insert(key, (Instant::now(), value.clone()));
    value
}

/// Percent-encode text for one path segment or query value.
pub fn quote(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// Encode the pairs that have a value.
pub fn query(pairs: &[(&str, Option<String>)]) -> String {
    pairs
        .iter()
        .filter_map(|(k, v)| Some(format!("{k}={}", quote(v.as_ref()?))))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_https_servers_are_reached() {
        let hosts = &["scoresaber.com"];
        let ok = check("https://ScoreSaber.com:443/api?x=1#top", hosts).unwrap();
        assert_eq!(ok, ("scoresaber.com".into(), "/api?x=1"));
        for url in [
            "http://scoresaber.com/",
            "https://evil.example/file",
            "https://scoresaber.com",
            "https://user:pass@scoresaber.com/",
            "https://scoresaber.com:8443/",
            "https://scoresaber.com/a b",
            "é",
        ] {
            assert!(check(url, hosts).is_err(), "{url}");
        }
    }

    #[test]
    fn failures_have_distinct_messages() {
        assert!(problem(429).contains("rate limiting"));
        assert!(problem(404).contains("No public result"));
        assert!(problem(503).contains("HTTP 503"));
    }

    #[test]
    fn addresses_are_encoded() {
        assert_eq!(quote("a b|é/~"), "a%20b%7C%C3%A9%2F~");
        let pairs = [
            ("page", Some("1".into())),
            ("scope", None),
            ("q", Some("a&b".into())),
        ];
        assert_eq!(query(&pairs), "page=1&q=a%26b");
    }
}
