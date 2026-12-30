//! wavy.net: a request, waited for (the editor keeps drawing meanwhile, the
//! script's thread waits): {status, headers, body, error}, or {saved, size}
//! when it was written to a file. Through the system's own way to the network,
//! with the proxies and certificates it knows: WinHTTP, a Mac's NSURLSession, or on
//! Android Java's (`wavy_core::place`).

use crate::paths::native_path;
use crate::value::{map, V};

#[cfg(target_vendor = "apple")]
use mac::exchange;
#[cfg(windows)]
use win::exchange;

/// How long is waited for the other side, where nothing is said of it.
const PATIENCE_MS: i32 = 30000;

fn failed(why: String) -> V {
    map([("status", V::Int(0)), ("error", V::from(why)), ("body", V::from("")), ("headers", V::Map(Vec::new()))])
}

/// The body as text, and whether it is JSON (an object or array given).
fn payload(body: &V) -> (Vec<u8>, bool) {
    match body {
        V::Map(_) | V::List(_) => {
            let mut out = Vec::new();
            match body.to_json() {
                wavy_core::project::Json::Object(o) => wavy_core::project::value::write_object_text(&o, true, &mut out),
                wavy_core::project::Json::Array(a) => wavy_core::project::value::write_array_text(&a, true, &mut out),
                _ => {}
            }
            (out, true)
        }
        V::Undef | V::Null => (Vec::new(), false),
        other => (other.string().into_bytes(), false),
    }
}

pub fn request(method: &str, url: &str, headers: &V, body: &V, timeout_ms: i32, save_to: &str) -> V {
    if let Some(rest) = url.strip_prefix("file:///").or_else(|| url.strip_prefix("file://")) {
        // A file:// address: the file itself.
        let path = native_path(rest);
        return match std::fs::read(&path) {
            Err(_) => map([("status", V::Int(0)), ("error", V::from(format!("Cannot read {url}"))), ("body", V::from(""))]),
            Ok(bytes) if save_to.is_empty() => map([("status", V::Int(0)), ("body", V::from(String::from_utf8_lossy(&bytes).into_owned())), ("headers", V::Map(Vec::new()))]),
            Ok(bytes) => {
                let saved = std::fs::write(native_path(save_to), &bytes).is_ok();
                map([("status", V::Int(0)), ("saved", V::Bool(saved)), ("size", V::Int(bytes.len() as i32))])
            }
        };
    }
    match fetch(method, url, headers, body, if timeout_ms > 0 { timeout_ms } else { PATIENCE_MS }) {
        Err(why) => failed(why),
        Ok((status, got, bytes)) => {
            let headers = V::Map(got.into_iter().map(|(k, v)| (k.as_str().into(), V::from(v))).collect());
            if save_to.is_empty() {
                map([("status", V::Int(status)), ("headers", headers), ("body", V::from(String::from_utf8_lossy(&bytes).into_owned()))])
            } else {
                let target = native_path(save_to);
                if let Some(parent) = std::path::Path::new(&target).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let saved = (200..300).contains(&status) && std::fs::write(&target, &bytes).is_ok();
                map([("status", V::Int(status)), ("headers", headers), ("saved", V::Bool(saved)), ("size", V::Int(bytes.len() as i32))])
            }
        }
    }
}

fn fetch(method: &str, url: &str, headers: &V, body: &V, timeout: i32) -> Result<(i32, Vec<(String, String)>, Vec<u8>), String> {
    let (data, json) = payload(body);
    let mut list: Vec<(String, String)> = headers.pairs().iter().map(|(k, v)| (k.to_string(), v.string())).collect();
    if json && !list.iter().any(|(k, _)| k.eq_ignore_ascii_case("Content-Type")) {
        list.push(("Content-Type".into(), "application/json".into()));
    }
    let mut bytes = Vec::new();
    let (status, got) = exchange(method, url, &list, &data, timeout, &mut |chunk, _| {
        bytes.extend_from_slice(chunk);
        true
    })?;
    Ok((status, got, bytes))
}

/// The name this program goes by on the network.
#[cfg(any(windows, target_vendor = "apple"))]
fn agent() -> String {
    format!("Wavy-Flo/{}", env!("CARGO_PKG_VERSION"))
}

#[cfg(any(windows, target_vendor = "apple"))]
fn unknown_protocol(url: &str) -> String {
    format!("Protocol \"{}\" is unknown", url.split("://").next().unwrap_or(url))
}

/// A request of raw bytes, waited for: the answer's status and body.
/// `headers` as name and value.
pub fn send(method: &str, url: &str, headers: &[(String, String)], body: &[u8], timeout_ms: i32) -> Result<(i32, Vec<u8>), String> {
    let mut bytes = Vec::new();
    let (status, _) = exchange(method, url, headers, body, if timeout_ms > 0 { timeout_ms } else { PATIENCE_MS }, &mut |chunk, _| {
        bytes.extend_from_slice(chunk);
        true
    })?;
    Ok((status, bytes))
}

/// A download into `target`, `progress(got, total)` told as it comes (it
/// says false to stop it). The answer's status; a file that did not arrive
/// whole is not left behind.
pub fn download(url: &str, target: &std::path::Path, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<i32, String> {
    use std::io::Write;
    let mut file = std::fs::File::create(target).map_err(|e| format!("Cannot write {}: {e}", target.display()))?;
    let (mut got, mut whole) = (0u64, None);
    let mut failed = None;
    let answer = exchange("GET", url, &[], &[], PATIENCE_MS, &mut |chunk, total| {
        whole = total;
        if let Err(e) = file.write_all(chunk) {
            failed = Some(e.to_string());
            return false;
        }
        got += chunk.len() as u64;
        progress(got, total)
    });
    let result = match (answer, failed) {
        (_, Some(why)) => Err(why),
        (Ok(_), None) if whole.is_some_and(|all| got < all) => Err("Only a part of it came".to_string()),
        (Ok((status, _)), None) => Ok(status),
        (Err(why), None) => Err(why),
    };
    drop(file);
    if result.as_ref().map_or(true, |status| !(200..300).contains(status)) {
        let _ = std::fs::remove_file(target);
    }
    result
}

/// As the two below, where neither is: by what has the program's window, if that can.
#[cfg(not(any(windows, target_vendor = "apple")))]
fn exchange(method: &str, url: &str, headers: &[(String, String)], data: &[u8], timeout: i32, sink: &mut dyn FnMut(&[u8], Option<u64>) -> bool) -> Result<(i32, Vec<(String, String)>), String> {
    let told = wavy_core::place::told().ok_or("The network is not reached here yet")?;
    (told.exchange)(method, url, headers, data, timeout, sink)
}

#[cfg(target_vendor = "apple")]
mod mac {
    use std::sync::mpsc::{sync_channel, SyncSender};

    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AnyThread, DefinedClass};
    use objc2_foundation::{
        NSData, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURLSession, NSURLSessionConfiguration, NSURLSessionDataDelegate, NSURLSessionDataTask,
        NSURLSessionDelegate, NSURLSessionTask, NSURLSessionTaskDelegate, NSURL,
    };

    /// What comes, in the order it comes: the body a piece at a time, then that
    /// it is all of it, or why it is not.
    enum Told {
        Piece(Vec<u8>),
        Ended(Option<String>),
    }

    define_class!(
        // SAFETY: NSObject asks nothing of a class made from it, and this one has
        // nothing to do when it goes.
        #[unsafe(super(NSObject))]
        #[name = "WavyFloAnswer"]
        #[ivars = SyncSender<Told>]
        struct Answer;

        // SAFETY: nothing is asked of who says it is one.
        unsafe impl NSObjectProtocol for Answer {}

        // SAFETY: as above.
        unsafe impl NSURLSessionDelegate for Answer {}

        // SAFETY: the method is as the protocol declares it.
        unsafe impl NSURLSessionTaskDelegate for Answer {
            #[unsafe(method(URLSession:task:didCompleteWithError:))]
            fn ended(&self, _session: &NSURLSession, _task: &NSURLSessionTask, error: Option<&NSError>) {
                let _ = self.ivars().send(Told::Ended(error.map(|e| e.localizedDescription().to_string())));
            }
        }

        // SAFETY: as above.
        unsafe impl NSURLSessionDataDelegate for Answer {
            #[unsafe(method(URLSession:dataTask:didReceiveData:))]
            fn piece(&self, _session: &NSURLSession, _task: &NSURLSessionDataTask, data: &NSData) {
                // (Where nobody listens any more it was stopped.)
                let _ = self.ivars().send(Told::Piece(data.to_vec()));
            }
        }
    );

    /// The address with what may not stand in one written as addresses write it.
    fn plain(url: &str) -> String {
        let path = url.find("://").and_then(|at| url[at + 3..].find('/').map(|slash| at + 3 + slash)).unwrap_or(url.len());
        let mut out = url[..path].to_string();
        for b in url[path..].bytes() {
            match b {
                b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}' | ..=b' ' | 0x7f.. => out.push_str(&format!("%{b:02X}")),
                _ => out.push(char::from(b)),
            }
        }
        out
    }

    /// One request, as the one through Windows below.
    pub fn exchange(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        data: &[u8],
        timeout: i32,
        sink: &mut dyn FnMut(&[u8], Option<u64>) -> bool,
    ) -> Result<(i32, Vec<(String, String)>), String> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(super::unknown_protocol(url));
        }
        autoreleasepool(|_| {
            let address = NSURL::URLWithString(&NSString::from_str(&plain(url))).ok_or_else(|| format!("Not an address: {url}"))?;
            let request = NSMutableURLRequest::requestWithURL(&address);
            request.setHTTPMethod(&NSString::from_str(&method.to_uppercase()));
            request.setTimeoutInterval(f64::from(timeout) / 1000.0);
            // (As it is, not packed: its length is then the one the answer says.)
            let own = [("User-Agent".to_string(), super::agent()), ("Accept-Encoding".to_string(), "identity".to_string())];
            for (key, value) in own.iter().chain(headers) {
                request.setValue_forHTTPHeaderField(Some(&NSString::from_str(value)), &NSString::from_str(key));
            }
            if !data.is_empty() {
                request.setHTTPBody(Some(&NSData::with_bytes(data)));
            }
            // Pieces wait for whoever takes them, not without end.
            let (tell, told) = sync_channel(64);
            let answer = Answer::alloc().set_ivars(tell);
            // SAFETY: NSObject's own init.
            let answer: Retained<Answer> = unsafe { msg_send![super(answer), init] };
            // Nothing is kept of it: no cookies, no copies on disk.
            let session = unsafe {
                NSURLSession::sessionWithConfiguration_delegate_delegateQueue(&NSURLSessionConfiguration::ephemeralSessionConfiguration(), Some(ProtocolObject::from_ref(&*answer)), None)
            };
            let task = session.dataTaskWithRequest(&request);
            task.resume();
            // It lets go of `answer`, and of itself, once the last was told.
            session.finishTasksAndInvalidate();
            let mut total = None;
            let ended = loop {
                match told.recv() {
                    Ok(Told::Piece(bytes)) => {
                        total = total.or_else(|| u64::try_from(task.countOfBytesExpectedToReceive()).ok().filter(|&n| n > 0));
                        if !sink(&bytes, total) {
                            task.cancel();
                            return Err("Cancelled".to_string());
                        }
                    }
                    Ok(Told::Ended(why)) => break why,
                    Err(_) => break Some("the connection was lost".to_string()),
                }
            };
            if let Some(why) = ended {
                return Err(format!("No answer came: {why}"));
            }
            let response = task.response().and_then(|r| r.downcast::<NSHTTPURLResponse>().ok()).ok_or("No answer came")?;
            let (names, values) = response.allHeaderFields().to_vecs();
            let text = |of: &objc2::runtime::AnyObject| of.downcast_ref::<NSString>().map(ToString::to_string).unwrap_or_default();
            let mut got: Vec<(String, String)> = names.iter().zip(&values).map(|(name, value)| (text(name), text(value))).collect();
            got.sort();
            Ok((response.statusCode() as i32, got))
        })
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: a handle WinHTTP gave, closed once.
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn last_error(what: &str) -> String {
        format!("{what}: {}", windows::core::Error::from_thread().message())
    }

    /// One request: its headers and body sent, the answer's status and
    /// headers, its body handed to `sink` a piece at a time with the whole
    /// length when the answer says it (`sink` says false to stop).
    pub fn exchange(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        data: &[u8],
        timeout: i32,
        sink: &mut dyn FnMut(&[u8], Option<u64>) -> bool,
    ) -> Result<(i32, Vec<(String, String)>), String> {
        let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(super::unknown_protocol(url));
        };
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        let authority = authority.rsplit('@').next().unwrap_or(authority);
        let (host, port) = if authority.starts_with('[') {
            let close = authority.find(']').unwrap_or(authority.len() - 1);
            (&authority[1..close], authority[close + 1..].strip_prefix(':').and_then(|p| p.parse().ok()))
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h, p.parse::<u16>().ok()),
                None => (authority, None),
            }
        };
        let port = port.unwrap_or(if secure { 443 } else { 80 });
        let agent = wide(&super::agent());
        // SAFETY: WinHTTP's own calls; every buffer outlives the call it is in.
        unsafe {
            let session = Handle(WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
            if session.0.is_null() {
                return Err(last_error("WinHTTP"));
            }
            let _ = WinHttpSetTimeouts(session.0, timeout, timeout, timeout, timeout);
            let host_w = wide(host);
            let connection = Handle(WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0));
            if connection.0.is_null() {
                return Err(last_error(&format!("Host {host} not found")));
            }
            let verb = wide(&method.to_uppercase());
            let object = wide(path);
            let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
            let request = Handle(WinHttpOpenRequest(connection.0, PCWSTR(verb.as_ptr()), PCWSTR(object.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
            if request.0.is_null() {
                return Err(last_error("The request could not be made"));
            }
            let mut lines = String::new();
            for (key, value) in headers {
                lines.push_str(&format!("{key}: {value}\r\n"));
            }
            if !lines.is_empty() {
                let w: Vec<u16> = lines.encode_utf16().collect();
                let _ = WinHttpAddRequestHeaders(request.0, &w, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE);
            }
            let body_ptr = if data.is_empty() { None } else { Some(data.as_ptr() as *const c_void) };
            if WinHttpSendRequest(request.0, None, body_ptr, data.len() as u32, data.len() as u32, 0).is_err() {
                return Err(last_error("The request could not be sent"));
            }
            if WinHttpReceiveResponse(request.0, std::ptr::null_mut()).is_err() {
                return Err(last_error("No answer came"));
            }
            let mut status = 0u32;
            let mut size = std::mem::size_of::<u32>() as u32;
            let _ = WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut c_void),
                &mut size,
                std::ptr::null_mut(),
            );
            let mut got = Vec::new();
            let mut length = 0u32;
            let _ = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), None, &mut length, std::ptr::null_mut());
            if length > 0 {
                let mut buffer = vec![0u16; length as usize / 2 + 1];
                if WinHttpQueryHeaders(request.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), Some(buffer.as_mut_ptr() as *mut c_void), &mut length, std::ptr::null_mut()).is_ok() {
                    let text = String::from_utf16_lossy(&buffer[..length as usize / 2]);
                    for line in text.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':') {
                            got.push((k.trim().to_string(), v.trim().to_string()));
                        }
                    }
                }
            }
            let total = got.iter().find(|(k, _)| k.eq_ignore_ascii_case("Content-Length")).and_then(|(_, v)| v.parse::<u64>().ok());
            loop {
                let mut available = 0u32;
                if WinHttpQueryDataAvailable(request.0, &mut available).is_err() || available == 0 {
                    break;
                }
                let mut chunk = vec![0u8; available as usize];
                let mut read = 0u32;
                if WinHttpReadData(request.0, chunk.as_mut_ptr() as *mut c_void, available, &mut read).is_err() || read == 0 {
                    break;
                }
                if !sink(&chunk[..read as usize], total) {
                    return Err("Cancelled".into());
                }
            }
            Ok((status as i32, got))
        }
    }
}

#[cfg(all(test, any(windows, target_vendor = "apple", target_os = "android")))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};

    /// A web server of the test's own, on this machine: `answer` is given each
    /// request's head and body and who asked. Its address, and what was asked.
    fn serve(answer: impl Fn(&str, &[u8], &mut TcpStream) + Send + 'static) -> (String, Receiver<(String, Vec<u8>)>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let web = format!("http://{}", server.local_addr().unwrap());
        let (tell, asked) = channel();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let Ok(mut s) = stream else { continue };
                let (mut all, mut buffer) = (Vec::new(), [0u8; 4096]);
                let (head, body) = loop {
                    let n = s.read(&mut buffer).unwrap_or(0);
                    all.extend_from_slice(&buffer[..n]);
                    let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else {
                        if n == 0 {
                            break (String::new(), Vec::new());
                        }
                        continue;
                    };
                    let head = String::from_utf8_lossy(&all[..end]).into_owned();
                    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                    if n == 0 || all.len() >= end + 4 + length {
                        break (head, all[end + 4..].to_vec());
                    }
                };
                answer(&head, &body, &mut s);
                if tell.send((head, body)).is_err() {
                    return;
                }
            }
        });
        (web, asked)
    }

    fn say(s: &mut TcpStream, status: &str, more: &str, body: &[u8]) {
        let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{more}\r\n", body.len());
        let _ = s.write_all(body);
    }

    /// Every byte there and back, the headers, another status, another place.
    #[test]
    fn asked_and_answered() {
        let bytes: Vec<u8> = (0..=255).collect();
        let back: Vec<u8> = bytes.iter().rev().copied().collect();
        let (web, asked) = serve(move |head, _, s| match head.split(' ').nth(1) {
            Some("/moved") => say(s, "302 Found", "Location: /here\r\n", b""),
            Some("/none") => say(s, "404 Not Found", "", b"nothing here"),
            _ => say(s, "201 Created", "X-Kind: of its own\r\n", &back),
        });
        let own = [("X-Mine".to_string(), "a b".to_string()), ("Content-Type".to_string(), "application/x-wavy".to_string())];
        let (status, body) = send("put", &format!("{web}/here"), &own, &bytes, 0).unwrap();
        assert_eq!((status, body), (201, bytes.iter().rev().copied().collect()));
        let (head, sent) = asked.recv().unwrap();
        let low = head.to_ascii_lowercase();
        assert!(head.starts_with("PUT /here HTTP/1.1"), "{head}");
        assert!(low.contains("x-mine: a b") && low.contains("content-type: application/x-wavy") && low.contains("user-agent: wavy-flo/"), "{head}");
        assert_eq!(sent, bytes);
        assert_eq!(send("GET", &format!("{web}/none"), &[], &[], 0), Ok((404, b"nothing here".to_vec())));
        let _ = asked.recv();
        let got = request("GET", &format!("{web}/moved"), &V::Undef, &V::Undef, 0, "").to_json();
        let got = got.as_object().unwrap();
        assert_eq!(got.double_or("status", 0.0), 201.0);
        assert_eq!(got.get("headers").and_then(|h| h.as_object()).map(|h| h.text("X-Kind").to_string()), Some("of its own".to_string()));
        assert!(asked.recv().unwrap().0.starts_with("GET /moved") && asked.recv().unwrap().0.starts_with("GET /here"));
        #[cfg(target_os = "macos")]
        {
            let _ = send("GET", &format!("{web}/a b/\u{e9}?q=1 2&r=%20"), &[], &[], 0);
            assert!(asked.recv().unwrap().0.starts_with("GET /a%20b/%C3%A9?q=1%202&r=%20 "));
        }
    }

    /// Fetched into a file: told as it comes, stopped, cut off.
    #[test]
    fn fetched_into_a_file() {
        let large: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let whole = large.clone();
        let (web, _asked) = serve(move |head, _, s| {
            if head.starts_with("GET /cut") {
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\nonly this");
            } else {
                say(s, "200 OK", "", &large);
            }
        });
        let file = std::env::temp_dir().join(format!("wavy-fetched-{}", std::process::id()));
        let mut told = Vec::new();
        let came = download(&format!("{web}/all"), &file, &mut |got, total| {
            told.push((got, total));
            true
        });
        assert_eq!(came, Ok(200));
        assert_eq!(std::fs::read(&file).unwrap(), whole);
        assert!(told.windows(2).all(|w| w[0].0 < w[1].0) && told.iter().all(|t| t.1 == Some(3_000_000)) && told.last().map(|t| t.0) == Some(3_000_000));
        let stopped = download(&format!("{web}/all"), &file, &mut |got, _| got < 100_000);
        assert_eq!((stopped, file.exists()), (Err("Cancelled".to_string()), false));
        let cut = download(&format!("{web}/cut"), &file, &mut |_, _| true);
        assert!(cut.is_err() && !file.exists(), "{cut:?}");
    }

    /// Nobody there, or nobody who answers: said in words, and not waited for long.
    #[test]
    fn nobody_answers() {
        let began = Instant::now();
        assert_eq!(send("GET", "ftp://127.0.0.1/", &[], &[], 0), Err("Protocol \"ftp\" is unknown".to_string()));
        let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(send("GET", &format!("http://{gone}/"), &[], &[], 2000).is_err());
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let why = send("GET", &format!("http://{}/", silent.local_addr().unwrap()), &[], &[], 400);
        assert!(why.is_err() && began.elapsed() < Duration::from_secs(10), "{why:?} after {:?}", began.elapsed());
    }
}
