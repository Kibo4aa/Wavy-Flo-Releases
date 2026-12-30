//! What the rest of the program needs of Android and only Java has: a page asked for on
//! the network, an address or a file opened by the program it belongs to, old Japanese
//! text. `wavy_core::place` hands these on to where they are asked for.

use std::ffi::CStr;
use std::path::Path;

use super::activity;
use super::ask::{give, into_the_gallery, offer};
use super::java::{self, i, l, z, Java, Object};

// ---- The network ------------------------------------------------------------------

/// A request made through the system's own way to the network, with the proxies and the
/// certificates it knows (HttpURLConnection), and waited for on this thread. As
/// `wavy_script`'s net.rs has it elsewhere: `sink` is told the body as it comes, and how
/// much there will be; the answer's status and headers.
pub fn exchange(method: &str, url: &str, headers: &[(String, String)], data: &[u8], timeout: i32, sink: &mut dyn FnMut(&[u8], Option<u64>) -> bool) -> Result<(i32, Vec<(String, String)>), String> {
    let (mut url, mut method, mut data) = (url.to_owned(), method.to_uppercase(), data);
    // Java follows an address to another of its own kind, never from http to https.
    for _ in 0..8 {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(format!("Protocol \"{}\" is unknown", url.split("://").next().unwrap_or(&url)));
        }
        let (status, got) = java::with(|java| once(java, &method, &url, headers, data, timeout, sink)).unwrap_or_else(|| Err("No answer came".into()))?;
        let Some(to) = onward(status, &got) else { return Ok((status, got)) };
        if matches!(status, 301..=303) && method != "HEAD" {
            (method, data) = ("GET".into(), &[]);
        }
        url = to.to_owned();
    }
    Err("It is sent on without end".into())
}

/// Where an answer sends one on to, if it does.
fn onward(status: i32, headers: &[(String, String)]) -> Option<&str> {
    let to = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Location")).map(|(_, v)| v.as_str())?;
    (matches!(status, 301 | 302 | 303 | 307 | 308) && to.contains("://")).then_some(to)
}

fn once(java: Java, method: &str, url: &str, headers: &[(String, String)], data: &[u8], timeout: i32, sink: &mut dyn FnMut(&[u8], Option<u64>) -> bool) -> Result<(i32, Vec<(String, String)>), String> {
    const TWO_TEXTS: &CStr = c"(Ljava/lang/String;Ljava/lang/String;)V";
    let failed = || format!("No answer came: {}", java::why());
    let wrong = || format!("Not an address: {url}");
    let address = java.class(c"java/net/URL").and_then(|class| java.new(class, c"(Ljava/lang/String;)V", &[l(java.text(url))])).ok_or_else(wrong)?;
    let page = java.get(address, c"openConnection", c"()Ljava/net/URLConnection;", &[]).ok_or_else(wrong)?;
    java.call(page, c"setRequestMethod", c"(Ljava/lang/String;)V", &[l(java.text(method))]).ok_or_else(failed)?;
    java.call(page, c"setConnectTimeout", c"(I)V", &[i(timeout)]);
    java.call(page, c"setReadTimeout", c"(I)V", &[i(timeout)]);
    java.call(page, c"setUseCaches", c"(Z)V", &[z(false)]);
    // (As it is, not packed: its length is then the one the answer says.)
    let own = [("User-Agent".to_owned(), concat!("Wavy-Flo/", env!("CARGO_PKG_VERSION")).to_owned()), ("Accept-Encoding".to_owned(), "identity".to_owned())];
    for (key, value) in own.iter().chain(headers) {
        let (key, value) = (java.text(key), java.text(value));
        java.call(page, c"setRequestProperty", TWO_TEXTS, &[l(key), l(value)]);
        java.drop(key);
        java.drop(value);
    }
    // Whatever way it ends, the connection is let go of.
    struct Ends(Java, Object);
    impl Drop for Ends {
        fn drop(&mut self) {
            self.0.call(self.1, c"disconnect", c"()V", &[]);
        }
    }
    let _ends = Ends(java, page);
    if !data.is_empty() {
        java.call(page, c"setDoOutput", c"(Z)V", &[z(true)]);
        java.call(page, c"setFixedLengthStreamingMode", c"(I)V", &[i(data.len() as i32)]);
        let out = java.get(page, c"getOutputStream", c"()Ljava/io/OutputStream;", &[]).ok_or_else(failed)?;
        let bytes = java.bytes(data).ok_or_else(failed)?;
        java.call(out, c"write", c"([B)V", &[l(bytes)]).ok_or_else(failed)?;
        java.call(out, c"close", c"()V", &[]);
        java.drop(bytes);
    }
    let status = java.call(page, c"getResponseCode", c"()I", &[]).ok_or_else(failed)?.int();
    let mut got = Vec::new();
    // (The first of them is the answer's first line, and has no name.)
    for k in 0..200 {
        let Some(value) = java.get(page, c"getHeaderField", c"(I)Ljava/lang/String;", &[i(k)]) else { break };
        if let Some(key) = java.get(page, c"getHeaderFieldKey", c"(I)Ljava/lang/String;", &[i(k)]) {
            got.push((java.said(key), java.said(value)));
            java.drop(key);
        }
        java.drop(value);
    }
    if onward(status, &got).is_some() {
        return Ok((status, got));
    }
    let total = java.call(page, c"getContentLengthLong", c"()J", &[]).and_then(|n| u64::try_from(n.long()).ok()).filter(|&n| n > 0);
    // What an answer that says no brings lies apart.
    let body = if status >= 400 { java.get(page, c"getErrorStream", c"()Ljava/io/InputStream;", &[]) } else { java.get(page, c"getInputStream", c"()Ljava/io/InputStream;", &[]) };
    let Some(body) = body else { return Ok((status, got)) };
    let some = java.bytes(&[0; 1 << 16]).ok_or_else(failed)?;
    loop {
        let n = java.call(body, c"read", c"([B)I", &[l(some)]).ok_or_else(failed)?.int();
        if n < 0 {
            break;
        }
        if !sink(&java.held_of(some, n as usize), total) {
            return Err("Cancelled".into());
        }
    }
    java.call(body, c"close", c"()V", &[]);
    Ok((status, got))
}

// ---- Opened elsewhere ---------------------------------------------------------------

/// An address opened by the program it belongs to. A file too, by its path: a movie, a
/// picture or a sound in what shows those here, any other handed on (`share`). A folder
/// cannot be shown: false.
pub fn opens(target: &str) -> bool {
    if target.contains("://") {
        let target = target.to_owned();
        give(move |java| {
            view(java, &target, None);
        });
        return true;
    }
    let file = Path::new(target).to_path_buf();
    if !file.is_file() {
        return false;
    }
    let _ = std::thread::Builder::new().name("shows".into()).spawn(move || {
        let Some((address, kind)) = into_the_gallery(&file) else { return };
        give(move |java| {
            if kind.starts_with("application/") || view(java, &address, Some(kind)).is_none() {
                offer(java, &[(address, kind)]);
            }
        });
    });
    true
}

fn view(java: Java, address: &str, kind: Option<&str>) -> Option<()> {
    let intent = java.new(java.class(c"android/content/Intent")?, c"(Ljava/lang/String;)V", &[l(java.text("android.intent.action.VIEW"))])?;
    let uri = java.call_static(c"android/net/Uri", c"parse", c"(Ljava/lang/String;)Landroid/net/Uri;", &[l(java.text(address))])?;
    match kind {
        Some(kind) => java.call(intent, c"setDataAndType", c"(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;", &[uri, l(java.text(kind))])?,
        None => java.call(intent, c"setData", c"(Landroid/net/Uri;)Landroid/content/Intent;", &[uri])?,
    };
    const MAY_BE_READ: i32 = 1;
    java.call(intent, c"addFlags", c"(I)Landroid/content/Intent;", &[i(MAY_BE_READ)])?;
    java.call(activity(), c"startActivity", c"(Landroid/content/Intent;)V", &[l(intent)]).map(|_| ())
}

// ---- Old text -----------------------------------------------------------------------

/// Text of Windows' Japanese code page (932), as Java reads it; None where it is not that.
pub fn japanese(bytes: &[u8]) -> Option<String> {
    java::with(|java| {
        let text = java.new(java.class(c"java/lang/String")?, c"([BLjava/lang/String;)V", &[l(java.bytes(bytes)?), l(java.text("windows-31j"))])?;
        Some(java.said(text)).filter(|t| !t.contains('\u{fffd}'))
    })?
}
