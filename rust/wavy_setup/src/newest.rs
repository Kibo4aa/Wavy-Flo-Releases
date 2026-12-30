//! Setup installs the newest Wavy-Flo, not only the one it carries: it asks
//! the place Wavy-Flo asks for updates, and when something newer is out there
//! it fetches that version's Setup, checks it arrived whole, and hands over to
//! it. With no network, or nothing newer, it installs what it carries.

use std::cmp::Ordering;
use std::ffi::c_void;
use std::io::Write;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD,
    WINHTTP_FLAG_SECURE, WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

use crate::{registry, wide};

/// Where Wavy-Flo's releases are, unless Help > Update Address says otherwise.
const RELEASES: &str = "https://api.github.com/repos/Kibo4aa/Wavy-Flo-Releases/releases/latest";

/// _wtoi: the digits a piece starts with, after spaces and a sign.
fn wtoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (negative, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let value = digits.bytes().take_while(u8::is_ascii_digit).fold(0i32, |n, c| n.saturating_mul(10).saturating_add(i32::from(c - b'0')));
    if negative {
        -value
    } else {
        value
    }
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let parts = |v: &str| -> Vec<i32> { v.strip_prefix(['v', 'V']).unwrap_or(v).split('.').map(wtoi).collect() };
    let (x, y) = (parts(a), parts(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p.cmp(&q);
        }
    }
    Ordering::Equal
}

// ---- What the address says ------------------------------------------------
/// Each place `"key" : "` begins a text, with where the text starts.
fn texts<'a>(json: &'a str, key: &'a str) -> impl Iterator<Item = (usize, &'a str)> + 'a {
    let quoted = format!("\"{key}\"");
    let found: Vec<usize> = json.match_indices(&quoted).map(|(at, _)| at).collect();
    found.into_iter().filter_map(move |at| {
        let rest = json[at + quoted.len()..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
        Some((at, &rest[..rest.find('"')?]))
    })
}

/// The first text `"key": "..."` that is not empty and passes `good`.
fn text_of(json: &str, key: &str, good: impl Fn(&str) -> bool) -> Option<String> {
    texts(json, key).map(|(_, v)| v).find(|v| !v.is_empty() && good(v)).map(str::to_string)
}

fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// "v?([^"]+)": a leading v left off where something is left.
fn without_v(s: String) -> String {
    match s.strip_prefix('v') {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => s,
    }
}

/// The checksum written in a release's notes: "Setup SHA-256: <64 hex>".
fn noted_checksum(json: &str) -> Option<String> {
    json.match_indices("Setup SHA-256:").find_map(|(at, mark)| {
        let rest = json[at + mark.len()..].trim_start();
        let sum = rest.get(..64)?;
        hex64(sum).then(|| sum.to_string())
    })
}

#[derive(Debug, Default, PartialEq)]
pub struct Newest {
    pub version: String,
    pub url: String,
    /// Lower-case; empty when the address gives none.
    pub sha256: String,
}

/// What the update address says is the newest Setup: a GitHub release (its
/// tag, and its asset ending in Setup.exe) or Wavy-Flo's own small JSON.
pub fn parse_release(json: &str) -> Option<Newest> {
    let tag = text_of(json, "tag_name", |_| true).map(without_v);
    let (version, url, sha) = match tag {
        Some(version) => {
            let (mut url, mut sha) = (None, None);
            // The Setup among the release's files: from its name to its download address.
            if let Some((at, _)) = texts(json, "name").find(|(_, v)| v.ends_with("Setup.exe")) {
                let rest = &json[at..];
                if let Some(end) = rest.find("\"browser_download_url\"") {
                    url = text_of(&rest[end..], "browser_download_url", |_| true);
                    sha = text_of(&rest[..end], "digest", |d| d.strip_prefix("sha256:").is_some_and(hex64)).map(|d| d["sha256:".len()..].to_string());
                }
            }
            (version, url, sha.or_else(|| noted_checksum(json)))
        }
        None => (
            text_of(json, "version", |_| true).map(without_v)?,
            text_of(json, "url", |u| u.len() > 4 && u.ends_with(".exe")),
            text_of(json, "sha256", hex64),
        ),
    };
    Some(Newest { version, url: url?, sha256: sha.unwrap_or_default().to_ascii_lowercase() })
}

// ---- Over the network -----------------------------------------------------
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a handle WinHTTP gave, closed once.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// GET over HTTP(S), each piece handed to `sink` with the whole length (0 when
/// the answer does not say it). True when a 200 answer came whole.
pub fn http_get(url: &str, json: bool, timeout_ms: i32, sink: &mut dyn FnMut(&[u8], u64) -> bool) -> bool {
    let url: Vec<u16> = url.encode_utf16().collect();
    let mut host = vec![0u16; 256];
    let mut path = vec![0u16; 4096];
    let mut extra = vec![0u16; 4096];
    let mut parts = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host.as_mut_ptr()),
        dwHostNameLength: host.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path.as_mut_ptr()),
        dwUrlPathLength: path.len() as u32,
        lpszExtraInfo: windows::core::PWSTR(extra.as_mut_ptr()),
        dwExtraInfoLength: extra.len() as u32,
        ..Default::default()
    };
    // SAFETY: WinHTTP's own calls; every buffer outlives the call it is in.
    unsafe {
        if WinHttpCrackUrl(&url, 0, &mut parts).is_err() {
            return false;
        }
        let agent = wide("Wavy-Flo-Setup");
        let session = Handle(WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return false;
        }
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
        let connection = Handle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), parts.nPort, 0));
        if connection.0.is_null() {
            return false;
        }
        let mut object = path[..path.iter().position(|&c| c == 0).unwrap_or(0)].to_vec();
        object.extend_from_slice(&extra[..extra.iter().position(|&c| c == 0).unwrap_or(0)]);
        object.push(0);
        let verb = wide("GET");
        let flags = if parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let request = Handle(WinHttpOpenRequest(connection.0, PCWSTR(verb.as_ptr()), PCWSTR(object.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        if request.0.is_null() {
            return false;
        }
        if json {
            let accept: Vec<u16> = "Accept: application/vnd.github+json, application/json\r\n".encode_utf16().collect();
            let _ = WinHttpAddRequestHeaders(request.0, &accept, WINHTTP_ADDREQ_FLAG_ADD);
        }
        if WinHttpSendRequest(request.0, None, None, 0, 0, 0).is_err() || WinHttpReceiveResponse(request.0, std::ptr::null_mut()).is_err() {
            return false;
        }
        let number = |level: u32| {
            let mut value = 0u32;
            let mut size = std::mem::size_of::<u32>() as u32;
            let _ = WinHttpQueryHeaders(request.0, level | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut value as *mut u32 as *mut c_void), &mut size, std::ptr::null_mut());
            value
        };
        if number(WINHTTP_QUERY_STATUS_CODE) != 200 {
            return false;
        }
        let length = u64::from(number(WINHTTP_QUERY_CONTENT_LENGTH));
        let mut got = 0u64;
        let mut chunk = vec![0u8; 1 << 16];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read).is_err() || read == 0 {
                break;
            }
            got += u64::from(read);
            if !sink(&chunk[..read as usize], length) {
                return false;
            }
        }
        length == 0 || got == length
    }
}

/// The file at `url` into `save_to`, `progress(got, total)` as it comes.
pub fn download(url: &str, save_to: &Path, progress: &mut dyn FnMut(u64, u64)) -> bool {
    let Ok(mut file) = std::fs::File::create(save_to) else { return false };
    let mut got = 0u64;
    let whole = http_get(url, false, 30000, &mut |chunk, total| {
        got += chunk.len() as u64;
        let kept = file.write_all(chunk).is_ok();
        progress(got, total);
        kept
    });
    whole && file.flush().is_ok()
}

/// Asks the update address (the one set in Help > Update Address, else the
/// releases) what is newest.
pub fn newest_setup(timeout_ms: i32) -> Option<Newest> {
    let address = registry::string(r"Software\Wavy-Flo\Wavy-Flo\update", Some("source")).filter(|a| !a.is_empty()).unwrap_or_else(|| RELEASES.to_string());
    let mut body = Vec::new();
    let got = http_get(&address, true, timeout_ms, &mut |chunk, _| {
        body.extend_from_slice(chunk);
        true
    });
    if !got || body.is_empty() {
        return None;
    }
    parse_release(&String::from_utf8_lossy(&body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(compare_versions("0.9", "0.10"), Ordering::Less);
        assert_eq!(compare_versions("v1.2", "1.2.0"), Ordering::Equal);
        assert_eq!(compare_versions("0.25-beta", "0.25"), Ordering::Equal);
        assert_eq!(compare_versions("1.0", "0.99.1"), Ordering::Greater);
    }

    #[test]
    fn a_github_release_and_the_small_json() {
        let sum = "A".repeat(64);
        let release = format!(
            r#"{{"tag_name": "v0.51.0", "body": "Notes\nSetup SHA-256: {sum}", "assets": [
                {{"name": "Wavy-Flo-0.51.0-win64.zip", "browser_download_url": "https://x/a.zip"}},
                {{"name": "Wavy-Flo-0.51.0-Setup.exe", "size": 2000, "browser_download_url": "https://x/a.exe"}}]}}"#
        );
        assert_eq!(parse_release(&release), Some(Newest { version: "0.51.0".into(), url: "https://x/a.exe".into(), sha256: sum.to_ascii_lowercase() }));
        let digest = "b".repeat(64);
        let with_digest = format!(
            r#"{{"tag_name":"0.52","assets":[{{"name":"X Setup.exe","digest":"sha256:{digest}","browser_download_url":"https://x/s.exe"}}]}}"#
        );
        assert_eq!(parse_release(&with_digest).map(|n| (n.version, n.sha256)), Some(("0.52".into(), digest.clone())));
        let own = format!(r#"{{"version": "v2.0", "url": "https://x/w.exe", "sha256": "{digest}"}}"#);
        assert_eq!(parse_release(&own), Some(Newest { version: "2.0".into(), url: "https://x/w.exe".into(), sha256: digest }));
        assert_eq!(parse_release(r#"{"tag_name":"v1","assets":[]}"#), None);
        assert_eq!(parse_release("not json"), None);
    }
}
