//! Proxies (proxies.cpp): a small copy of a footage, quick to read, for the
//! viewer. With View > Playback > Use Proxies on, the preview draws a video layer from
//! its footage's proxy when there is one; renders, exports and Save Frame
//! always read the footage itself. The list of them is kept beside the
//! program's settings rather than in a project: every project of the footage
//! finds it, and undo never takes one away.

use crate::modal::ShowModal as _;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use eframe::egui;
use wavy_core::project::{Json, Object, Wtf8};
use wavy_media::sequence::{footage_file_exists, footage_first_file, parse_image_sequence, ImageSequence};

use crate::app::State;

/// ProxyInfo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProxyInfo {
    /// The proxy: an H.264 movie, or -- for footage that is see-through -- a
    /// numbered run of PNG pictures named with its rate ("...png|24").
    pub path: String,
    /// The footage it stands for, as footage_source() names it.
    pub source: String,
    /// The footage's own size, which a layer of it keeps.
    pub footage: (u32, u32),
    pub size: (u32, u32),
    /// The footage's file when the proxy was made: changed since, the proxy
    /// is old and not used.
    pub footage_bytes: i64,
    pub footage_time: i64,
    /// Made here, so Remove Proxies deletes its file.
    pub made: bool,
}

impl ProxyInfo {
    /// How many times smaller than the footage it is: 1 to 4.
    pub fn divisor(&self) -> u32 {
        if self.footage.0 == 0 || self.size.0 == 0 {
            return 1;
        }
        ((f64::from(self.footage.0) / f64::from(self.size.0)).round() as i64).clamp(1, 4) as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProxyState {
    None,
    Ready,
    Old,
    Missing,
}

/// How much later than the footage's own time the viewer asks a proxy for its
/// picture (100 ns).
pub const PROXY_LEAD: i64 = 10000;

struct Entry {
    info: ProxyInfo,
    state: ProxyState,
    checked: Option<Instant>,
}

#[derive(Default)]
struct List {
    /// Set by a test; none for the program's own.
    file: Option<PathBuf>,
    read: bool,
    listed: HashMap<String, Entry>,
}

fn list() -> std::sync::MutexGuard<'static, List> {
    static LIST: OnceLock<Mutex<List>> = OnceLock::new();
    LIST.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn key_of(source: &str) -> String {
    source.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// A footage's name without its rate: a run's, or the path itself.
fn path_of(source: &str) -> String {
    parse_image_sequence(source).map_or_else(|| source.to_string(), |run| run.name())
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A footage's name as it is shown: a run's without its rate.
pub fn shown_name(source: &str) -> String {
    file_name(&path_of(source))
}

fn current_file(list: &List) -> PathBuf {
    list.file.clone().unwrap_or_else(|| wavy_script::places::kept().join("proxies.json"))
}

fn to_json(p: &ProxyInfo) -> Object {
    let pair = |(w, h): (u32, u32)| Json::Array(vec![Json::Integer(i64::from(w)), Json::Integer(i64::from(h))]);
    let mut o = Object::new();
    o.insert("path", Json::String(Wtf8::from(p.path.as_str())));
    o.insert("source", Json::String(Wtf8::from(p.source.as_str())));
    o.insert("footage", pair(p.footage));
    o.insert("size", pair(p.size));
    o.insert("footageBytes", Json::Double(p.footage_bytes as f64));
    o.insert("footageTime", Json::Double(p.footage_time as f64));
    o.insert("made", Json::Bool(p.made));
    o
}

fn from_json(o: &Object) -> ProxyInfo {
    let pair = |key: &str| {
        let a = o.get(key).and_then(Json::as_array).unwrap_or(&[]);
        let n = |i: usize| a.get(i).map_or(0.0, |v| v.to_double(0.0)).max(0.0) as u32;
        (n(0), n(1))
    };
    ProxyInfo {
        path: o.text("path").to_string(),
        source: o.text("source").to_string(),
        footage: pair("footage"),
        size: pair("size"),
        footage_bytes: o.get("footageBytes").map_or(-1.0, |v| v.to_double(-1.0)) as i64,
        footage_time: o.get("footageTime").map_or(0.0, |v| v.to_double(0.0)) as i64,
        made: o.get("made").is_none_or(|v| v.to_bool(true)),
    }
}

fn read_list(list: &mut List) {
    if list.read {
        return;
    }
    list.read = true;
    list.listed.clear();
    let Ok(text) = std::fs::read(current_file(list)) else { return };
    let doc = wavy_core::json::parse(&text);
    if doc.error().0 != wavy_core::json::NO_ERROR {
        return;
    }
    let Json::Array(all) = Json::read(&doc, doc.root()) else { return };
    for value in all {
        let Some(o) = value.as_object() else { continue };
        let info = from_json(o);
        if !info.source.is_empty() && !info.path.is_empty() {
            list.listed.insert(key_of(&info.source), Entry { info, state: ProxyState::None, checked: None });
        }
    }
}

fn write_list(list: &List) {
    let mut keys: Vec<&String> = list.listed.keys().collect();
    keys.sort();
    let mut out = b"[".to_vec();
    for (i, key) in keys.iter().enumerate() {
        out.extend_from_slice(if i == 0 { b"\n    " } else { b",\n    " });
        wavy_core::project::value::write_object_text(&to_json(&list.listed[*key].info), true, &mut out);
    }
    out.extend_from_slice(b"\n]\n");
    let file = current_file(list);
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let part = file.with_extension("json.part");
    if std::fs::write(&part, out).is_ok() {
        let _ = std::fs::rename(&part, &file);
    }
}

fn modified_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

fn state_of(p: &ProxyInfo) -> ProxyState {
    if !footage_file_exists(&p.path) {
        return ProxyState::Missing;
    }
    // The footage itself gone (a drive not plugged in), the proxy still shows it.
    match std::fs::metadata(footage_first_file(&path_of(&p.source))) {
        Ok(footage) if footage.len() as i64 != p.footage_bytes || modified_ms(&footage) != p.footage_time => ProxyState::Old,
        _ => ProxyState::Ready,
    }
}

/// A proxy's file, or its pictures and their folder, deleted; false where any
/// will not go.
fn delete_files(p: &ProxyInfo) -> bool {
    if !p.made || p.path.is_empty() {
        return false;
    }
    let Some(run) = parse_image_sequence(&p.path) else { return !Path::new(&p.path).exists() || std::fs::remove_file(&p.path).is_ok() };
    let mut all = true;
    for file in wavy_media::sequence::image_sequence_files(&p.path) {
        all &= std::fs::remove_file(file).is_ok();
    }
    let _ = std::fs::remove_dir(&run.folder);
    all
}

/// Whatever is listed for `source`, and whether it can be used. Checked again
/// at most every two seconds, so the viewer can ask for every frame.
pub fn proxy_state(source: &str) -> (ProxyState, ProxyInfo) {
    if source.is_empty() {
        return (ProxyState::None, ProxyInfo::default());
    }
    let mut list = list();
    read_list(&mut list);
    let Some(entry) = list.listed.get_mut(&key_of(source)) else { return (ProxyState::None, ProxyInfo::default()) };
    if entry.checked.is_none_or(|at| at.elapsed().as_millis() > 2000) {
        entry.state = state_of(&entry.info);
        entry.checked = Some(Instant::now());
    }
    (entry.state, entry.info.clone())
}

/// The proxy listed for `source` that can be used.
pub fn proxy_of(source: &str) -> Option<ProxyInfo> {
    let (state, info) = proxy_state(source);
    (state == ProxyState::Ready).then_some(info)
}

/// Listed by info.source, in place of what was: a proxy made here that it
/// replaces is deleted.
pub fn set_proxy(info: &ProxyInfo) {
    if info.source.is_empty() || info.path.is_empty() {
        return;
    }
    let mut list = list();
    read_list(&mut list);
    let key = key_of(&info.source);
    if let Some(was) = list.listed.get(&key) {
        if key_of(&was.info.path) != key_of(&info.path) {
            delete_files(&was.info);
        }
    }
    list.listed.insert(key, Entry { info: info.clone(), state: ProxyState::None, checked: None });
    write_list(&list);
}

/// Taken off the list; with `delete`, its files deleted as well when made here.
pub fn forget_proxy(source: &str, delete: bool) -> bool {
    let mut list = list();
    read_list(&mut list);
    let Some(entry) = list.listed.remove(&key_of(source)) else { return false };
    if delete {
        delete_files(&entry.info);
    }
    write_list(&list);
    true
}

/// Every proxy checked again at the next ask (footage reloaded).
pub fn recheck_proxies() {
    for entry in list().listed.values_mut() {
        entry.checked = None;
    }
}

/// Where the list is kept (a test keeps one of its own).
#[cfg(test)]
pub fn set_list_file(file: Option<PathBuf>) {
    let mut list = list();
    list.file = file;
    list.read = false;
    list.listed.clear();
}

/// The least of 2, 3 and 4 that brings the footage to 1280 wide or less.
pub fn default_divisor(footage: (u32, u32)) -> u32 {
    (2..4).find(|d| footage.0 / d <= 1280).unwrap_or(4)
}

/// "Proxies" beside the footage, or the program's own data where that cannot
/// be written (a card, a share).
fn folder_for(source: &str) -> PathBuf {
    let beside = Path::new(&path_of(source)).parent().map(|p| p.join("Proxies")).unwrap_or_else(|| PathBuf::from("Proxies"));
    if std::fs::create_dir_all(&beside).is_ok() {
        // Written to, not only made: a card or a share can refuse files.
        let probe = beside.join(".wavy-flo-proxy-check");
        if std::fs::write(&probe, b"").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return beside;
        }
    }
    wavy_script::places::local().join("Proxies")
}

/// SHA-1, for the short mark of where a footage came from.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (s, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut out = [0u8; 20];
    for (chunk, word) in out.chunks_mut(4).zip(h) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// The name a proxy of `source` starts from.
fn stem_of(source: &str, folder: &Path) -> String {
    let path = path_of(source);
    let mut stem = file_name(&path).replace(['[', ']'], "");
    let beside = Path::new(&path).parent().map(|p| key_of(&p.join("Proxies").to_string_lossy()));
    if beside != Some(key_of(&folder.to_string_lossy())) {
        let mark: String = sha1(key_of(source).as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
        stem = format!("{stem}-{mark}");
    }
    stem
}

/// `folder/stem + ending`, or with " 2", " 3"... where that is taken: a proxy
/// being replaced may still be open in the viewer.
fn free_name(folder: &Path, stem: &str, ending: &str) -> String {
    let base = folder.to_string_lossy().replace('\\', "/");
    let mut name = format!("{base}/{stem}{ending}");
    let mut n = 2;
    while Path::new(&name).exists() && n < 1000 {
        name = format!("{base}/{stem} {n}{ending}");
        n += 1;
    }
    name
}

fn rename_soon(from: &str, to: &str) -> bool {
    // A file just written may be held a moment (a virus scanner reading it).
    (0..40).any(|_| {
        std::fs::rename(from, to).is_ok() || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            false
        }
    })
}

/// makeProxy: a proxy of `source` at 1/divisor of its size (0: the default) in
/// `folder`, reading the footage once: an H.264 movie with a key picture every
/// quarter second, or a run of PNG pictures where it is see-through.
/// `progress` (0 to 1) returning false stops it, and leaves nothing behind.
/// Err("Stopped.") or why it failed.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub fn make_proxy(source: &str, divisor: u32, duration_ms: f64, folder: Option<&Path>, progress: &mut dyn FnMut(f64) -> bool) -> Result<ProxyInfo, String> {
    use wavy_media::native::Media;
    use wavy_media::Picture;

    let path = path_of(source);
    let name = file_name(&path);
    if source.is_empty() {
        return Err("There is no footage to make a proxy of.".into());
    }
    if wavy_media::animated::is_animated_image_name(&path) {
        return Err(format!("{name} is an animated picture, quick to read already."));
    }
    let Ok(footage_file) = std::fs::metadata(footage_first_file(&path)) else { return Err(format!("{name} is not there.")) };
    let mut out = ProxyInfo { source: source.to_string(), footage_bytes: footage_file.len() as i64, footage_time: modified_ms(&footage_file), made: true, ..ProxyInfo::default() };
    let mut media = Media::new().map_err(|e| format!("{name}: {e}"))?;
    // Its own size, and whether it is see-through, from up to three pictures.
    let first = media.video_frame(source, 0).map_err(|e| format!("{name}: {e}"))?.picture;
    out.footage = media.footage_size();
    if first.is_null() || out.footage.0 == 0 || out.footage.1 == 0 {
        return Err(format!("{name} could not be read."));
    }
    let mut divisor = if divisor == 0 { default_divisor(out.footage) } else { divisor }.clamp(2, 4);
    // Never under 160 wide: smaller footage reads quickly as it is.
    while divisor > 2 && out.footage.0 / divisor < 160 {
        divisor -= 1;
    }
    if out.footage.0 / divisor < 160 {
        return Err(format!("{name} is {} wide: small enough to read quickly as it is.", out.footage.0));
    }
    out.size = (2.max((out.footage.0 / divisor) & !1), 2.max((out.footage.1 / divisor) & !1));
    let transparent = |p: &Picture| p.alpha && p.data.chunks_exact(4).any(|c| c[3] < 255);
    let mut see_through = transparent(&first);
    if !see_through && first.alpha && duration_ms > 0.0 {
        for ms in [duration_ms / 2.0, duration_ms - 1.0] {
            if media.video_frame(source, (ms.max(0.0) * 1e4) as i64).is_ok_and(|s| transparent(&s.picture)) {
                see_through = true;
                break;
            }
        }
    }
    let folder = folder.map_or_else(|| folder_for(source), Path::to_path_buf);
    let _ = std::fs::create_dir_all(&folder);
    let stem = stem_of(source, &folder);
    // Pictures made smaller on the card where it decodes.
    media.set_shrink(divisor);
    let size = out.size;
    let smaller = |p: &Picture| if (p.width, p.height) == size { p.clone() } else { wavy_media::footage::resized_picture(p, size.0, size.1) };
    let mut told = |f: f64| progress(f.clamp(0.0, 1.0));
    let along = |at: i64| if duration_ms > 0.0 { at as f64 / (duration_ms * 1e4) } else { 0.0 };
    let (mut stopped, mut pictures) = (false, 0i64);
    let mut error: Option<String> = None;
    let (part, final_name);
    let read;
    if !see_through {
        final_name = free_name(&folder, &stem, ".proxy.mp4");
        part = format!("{}.making.mp4", &final_name[..final_name.len() - 4]);
        let _ = std::fs::remove_file(&part);
        let mut writer = Media::new().map_err(|e| format!("{name}: {e}"))?;
        let mut begun = false;
        let mut fps = 30u32;
        let mut held: Option<(Picture, i64)> = None;
        let mut last_length = 0i64;
        let begin = |writer: &mut Media, step: i64| -> Result<u32, String> {
            let fps = if step > 0 { ((1e7 / step as f64).round() as i64).clamp(1, 240) as u32 } else { 30 };
            let bits = ((f64::from(size.0) * f64::from(size.1) * f64::from(fps) * 0.25) as i64).clamp(1_500_000, 20_000_000) as u32;
            // A key picture every quarter second.
            writer.begin_movie_keyed(&part, size.0, size.1, fps, bits, false, 1.max((f64::from(fps) / 4.0).round() as u32))?;
            Ok(fps)
        };
        let result = media.read_video(source, 0, &mut |at, picture| {
            if let Some((held_picture, held_at)) = &held {
                let length = 1.max(at - held_at);
                if !begun {
                    match begin(&mut writer, length) {
                        Ok(rate) => fps = rate,
                        Err(e) => {
                            error = Some(e);
                            return false;
                        }
                    }
                    begun = true;
                }
                if let Err(e) = writer.write_frame_at(&held_picture.data, size.0, size.1, *held_at, length) {
                    error = Some(e);
                    return false;
                }
                last_length = length;
            }
            held = Some((smaller(picture), at));
            pictures += 1;
            if !told(along(at)) {
                stopped = true;
                return false;
            }
            true
        });
        read = matches!(result, Ok(true));
        if !stopped && error.is_none() {
            if let Some((held_picture, held_at)) = &held {
                let written = (|| {
                    if !begun {
                        fps = begin(&mut writer, 0)?;
                        begun = true;
                    }
                    let length = if last_length > 0 { last_length } else { (1e7 / f64::from(fps)) as i64 };
                    writer.write_frame_at(&held_picture.data, size.0, size.1, *held_at, length)
                })();
                error = written.err();
            }
        }
        if begun {
            if let Err(e) = writer.finish_movie() {
                error.get_or_insert(e);
            }
        }
        out.path = final_name.clone();
    } else {
        // See-through: PNG pictures, numbered as the footage's (a run's own
        // numbers, a movie's from 0), at its rate.
        let source_run = parse_image_sequence(source);
        let mut run = ImageSequence {
            folder: String::new(),
            prefix: source_run.as_ref().map_or_else(|| format!("{}_", Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()), |r| r.prefix.clone()),
            suffix: ".png".into(),
            first: source_run.as_ref().map_or(0, |r| r.first),
            last: 0,
            digits: source_run.as_ref().map_or(6, |r| r.digits),
            fps: 0.0,
        };
        final_name = free_name(&folder, &stem, ".proxy");
        part = format!("{final_name}.making");
        let _ = std::fs::remove_dir_all(&part);
        let _ = std::fs::create_dir_all(&part);
        run.folder = part.clone();
        let (mut first_at, mut last_at) = (-1i64, -1i64);
        let result = media.read_video(source, 0, &mut |at, picture| {
            let reduced = smaller(picture);
            if !write_png(&run.file(run.first + pictures), &reduced) {
                error = Some(format!("The proxy's pictures could not be written in {}.", folder.display()));
                return false;
            }
            if first_at < 0 {
                first_at = at;
            }
            last_at = at;
            pictures += 1;
            if !told(along(at)) {
                stopped = true;
                return false;
            }
            true
        });
        read = matches!(result, Ok(true));
        run.folder = final_name.clone();
        run.last = run.first + (pictures - 1).max(0);
        let mut rate = source_run.as_ref().map_or(30.0, |r| if r.fps > 0.0 { r.fps } else { 30.0 });
        if source_run.is_none() && pictures > 1 && last_at > first_at {
            rate = (pictures - 1) as f64 * 1e7 / (last_at - first_at) as f64;
        }
        out.path = format!("{}|{rate}", run.name());
    }
    if !read && error.is_none() && !stopped {
        error = Some(format!("{name} could not be read to the end."));
    }
    if pictures == 0 && error.is_none() && !stopped {
        error = Some(format!("{name} has no pictures to read."));
    }
    let remove = |part: &str| {
        if see_through {
            let _ = std::fs::remove_dir_all(part);
        } else {
            let _ = std::fs::remove_file(part);
        }
    };
    // Stopped or failed: nothing left behind.
    if stopped || error.is_some() {
        remove(&part);
        return Err(if stopped { "Stopped.".into() } else { error.unwrap_or_default() });
    }
    if !rename_soon(&part, &final_name) {
        remove(&part);
        return Err(format!("The proxy could not be put in place as {final_name}."));
    }
    told(1.0);
    Ok(out)
}

/// A premultiplied BGRA picture kept as a PNG.
fn write_png(file: &str, picture: &wavy_media::Picture) -> bool {
    let mut rgba = vec![0u8; picture.data.len()];
    for (o, c) in rgba.chunks_exact_mut(4).zip(picture.data.chunks_exact(4)) {
        let a = u32::from(c[3]);
        // qUnpremultiply.
        let straight = |v: u8| match a {
            0 => 0,
            255 => v,
            _ => ((u32::from(v) * (0x00ff_00ff / a) + 0x8000) >> 16).min(255) as u8,
        };
        o.copy_from_slice(&[straight(c[2]), straight(c[1]), straight(c[0]), c[3]]);
    }
    let Ok(out) = std::fs::File::create(file) else { return false };
    let mut encoder = ::png::Encoder::new(std::io::BufWriter::new(out), picture.width, picture.height);
    encoder.set_color(::png::ColorType::Rgba);
    encoder.set_depth(::png::BitDepth::Eight);
    encoder.set_compression(::png::Compression::Fast);
    encoder.write_header().and_then(|mut w| w.write_image_data(&rgba)).is_ok()
}

#[derive(Clone)]
struct Job {
    source: String,
    divisor: u32,
    duration_ms: f64,
}

struct Running {
    source: String,
    stop: Arc<AtomicBool>,
    done: Arc<Mutex<f64>>,
    thread: std::thread::JoinHandle<Result<ProxyInfo, String>>,
}

/// The proxies being made, one after another.
#[derive(Default)]
pub struct Queue {
    jobs: VecDeque<Job>,
    running: Option<Running>,
    /// Create Proxies, open now: the footage and the size chosen.
    pub dialog: Option<(Vec<String>, i32)>,
}

/// The footage the proxy commands are about: the selected video layers', else
/// the Project panel's chosen items'.
pub fn targets(s: &State) -> Vec<String> {
    let mut sources: Vec<String> = Vec::new();
    let mut add = |source: String| {
        if !source.is_empty() && !wavy_media::animated::is_animated_image_name(&source) && !sources.contains(&source) {
            sources.push(source);
        }
    };
    for i in s.targets() {
        if let Some(l) = s.scene.layers.get(i) {
            if l.kind == "video" && !l.path.is_empty() {
                add(wavy_render::footage_source(l));
            }
        }
    }
    if sources.is_empty() {
        for &i in &s.assets_picked {
            if let Some(o) = s.scene.assets.get(i).and_then(Json::as_object) {
                if o.text("type") == "video" {
                    let mut add = |source: String| {
                        if !source.is_empty() && !wavy_media::animated::is_animated_image_name(&source) && !sources.contains(&source) {
                            sources.push(source);
                        }
                    };
                    add(asset_source(o));
                }
            }
        }
    }
    sources
}

/// A footage item's name as footage_source() gives a layer's.
pub fn asset_source(o: &Object) -> String {
    let path = o.text("path").to_string();
    if o.text("type") != "video" || !wavy_media::sequence::is_image_sequence_name(&path) {
        return path;
    }
    let fps = o.get("footageFps").map_or(0.0, |v| v.to_double(0.0));
    format!("{path}|{}", if fps > 0.0 { fps.min(1000.0) } else { 30.0 })
}

fn duration_of(s: &State, source: &str) -> f64 {
    let layer = s.scene.layers.iter().find(|l| l.kind == "video" && l.source_duration_ms > 0.0 && wavy_render::footage_source(l) == source);
    if let Some(l) = layer {
        return l.source_duration_ms;
    }
    s.scene
        .assets
        .iter()
        .filter_map(Json::as_object)
        .find(|o| asset_source(o) == source && o.get("sourceDurationMs").is_some_and(|v| v.to_double(0.0) > 0.0))
        .and_then(|o| o.get("sourceDurationMs").map(|v| v.to_double(0.0)))
        .unwrap_or(0.0)
}

/// Proxies listed or taken away: the viewer reads the footage again.
fn changed(s: &mut State) {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    s.media.forget_files();
    s.changes += 1;
}

/// File > Footage > Create Proxies.
pub fn create(s: &mut State) {
    let sources = targets(s);
    if sources.is_empty() {
        s.dialogs.told = Some(("Create Proxies".into(), "Select video layers, or their items in the Project panel, to make proxies of.".into()));
        return;
    }
    let kept = wavy_script::settings::app_get("proxy", "size").num();
    s.proxies.dialog = Some((sources, if kept.is_finite() { (kept as i32).clamp(0, 3) } else { 0 }));
}

/// The dialog, and the proxies being made; called every pass over the window.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    dialog(ctx, s);
    finish(s);
    start(s);
    if let Some(r) = &s.proxies.running {
        let done = *r.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut said = format!("Making a proxy of {}: {}%", shown_name(&r.source), (done * 100.0) as i32);
        if !s.proxies.jobs.is_empty() {
            said += &format!(" ({} more waiting)", s.proxies.jobs.len());
        }
        s.status = said + ". File > Footage > Stop Making Proxies stops it.";
        ctx.request_repaint_after(std::time::Duration::from_millis(300));
    }
}

fn dialog(ctx: &egui::Context, s: &mut State) {
    let Some((sources, mut size)) = s.proxies.dialog.take() else { return };
    const SIZES: [&str; 4] = ["Automatic: 1280 wide or less", "Half", "Third", "Quarter"];
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Create Proxies").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("create proxies").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Footage");
            ui.label(if sources.len() == 1 { shown_name(&sources[0]) } else { format!("{} footage items", sources.len()) });
            ui.end_row();
            ui.label("Size");
            egui::ComboBox::from_id_salt("proxy size").selected_text(SIZES[size.clamp(0, 3) as usize]).show_ui(ui, |ui| {
                for (i, name) in SIZES.iter().enumerate() {
                    ui.selectable_value(&mut size, i as i32, *name);
                }
            });
            ui.end_row();
        });
        ui.set_max_width(380.0);
        ui.label("Made in the background, in a Proxies folder beside the footage. The viewer reads them while View > Playback > Use Proxies is on; renders, exports and Save Frame always read the footage itself.");
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            wavy_script::settings::app_set("proxy", "size", &wavy_script::V::from(size.to_string()));
            for source in sources {
                let waiting = s.proxies.running.as_ref().is_some_and(|r| r.source == source) || s.proxies.jobs.iter().any(|j| j.source == source);
                if !waiting {
                    let duration_ms = duration_of(s, &source);
                    s.proxies.jobs.push_back(Job { source, divisor: [0, 2, 3, 4][size.clamp(0, 3) as usize], duration_ms });
                }
            }
        }
        None if open => s.proxies.dialog = Some((sources, size)),
        _ => {}
    }
}

fn start(s: &mut State) {
    if s.proxies.running.is_some() {
        return;
    }
    let Some(job) = s.proxies.jobs.pop_front() else { return };
    let (stop, done) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(0.0)));
    let (stop2, done2, source) = (stop.clone(), done.clone(), job.source.clone());
    let thread = std::thread::spawn(move || {
        // Behind whatever the person is doing (main.cpp).
        wavy_render::priority::lower();
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        {
            make_proxy(&job.source, job.divisor, job.duration_ms, None, &mut |f| {
                *done2.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = f;
                !stop2.load(Ordering::Relaxed)
            })
        }
        #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
        {
            let _ = (done2, stop2, job);
            Err("Proxies are not there on this system.".to_string())
        }
    });
    s.proxies.running = Some(Running { source, stop, done, thread });
}

fn finish(s: &mut State) {
    if !s.proxies.running.as_ref().is_some_and(|r| r.thread.is_finished()) {
        return;
    }
    let Some(running) = s.proxies.running.take() else { return };
    let shown = shown_name(&running.source);
    match running.thread.join().unwrap_or_else(|_| Err("it failed".to_string())) {
        Ok(made) => {
            list_proxy(s, &made);
            s.status = format!(
                "Proxy of {shown} made, {}x{}. {}",
                made.size.0,
                made.size.1,
                if use_proxies(s) { "The viewer reads it; renders read the footage itself." } else { "View > Playback > Use Proxies is off: turn it on to use it." }
            );
        }
        Err(why) if why == "Stopped." => s.status = format!("Proxy of {shown} stopped."),
        Err(why) => s.status = format!("No proxy of {shown}: {why}"),
    }
}

/// A proxy listed in place of another: the viewer lets go of the old one first.
fn list_proxy(s: &mut State, info: &ProxyInfo) {
    let (state, was) = proxy_state(&info.source);
    if state != ProxyState::None && was.path != info.path && was.made {
        changed(s);
    }
    set_proxy(info);
    changed(s);
}

pub fn stop(s: &mut State) {
    let busy = s.proxies.running.is_some() || !s.proxies.jobs.is_empty();
    s.proxies.jobs.clear();
    if let Some(r) = &s.proxies.running {
        r.stop.store(true, Ordering::Relaxed);
    }
    s.status = if busy { "Proxies stopped." } else { "No proxy is being made." }.into();
}

/// removeProxiesCore.
pub fn remove_of(s: &mut State, sources: &[String]) -> usize {
    if !sources.iter().any(|source| proxy_state(source).0 != ProxyState::None) {
        return 0;
    }
    // The viewer lets go of the proxies' files, so they can be deleted.
    changed(s);
    let removed = sources.iter().filter(|source| forget_proxy(source, true)).count();
    changed(s);
    removed
}

/// File > Footage > Remove Proxies.
pub fn remove(s: &mut State) {
    let sources = targets(s);
    if sources.is_empty() {
        s.dialogs.told = Some(("Remove Proxies".into(), "Select video layers, or their items in the Project panel, to take their proxies away.".into()));
        return;
    }
    let removed = remove_of(s, &sources);
    s.status = if removed > 0 { format!("{removed} proxies removed; the viewer reads the footage itself.") } else { "The selected footage has no proxy.".into() };
}

/// setProxyFileCore.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub fn set_file(s: &mut State, source: &str, file: &Path) -> Result<(), String> {
    use wavy_media::native::Media;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf()).to_string_lossy().replace('\\', "/");
    let mut footage = Media::new()?;
    let mut proxy = Media::new()?;
    if footage.video_frame(source, 0).map_or(true, |f| f.picture.is_null()) {
        return Err(format!("{} could not be read.", shown_name(source)));
    }
    if proxy.video_frame(&text, 0).map_or(true, |f| f.picture.is_null()) {
        return Err(format!("{name} could not be read as video."));
    }
    let (own, size) = (footage.footage_size(), proxy.footage_size());
    // The footage's shape: a proxy is drawn over the footage's own box.
    if own.1 == 0 || size.1 == 0 || (f64::from(own.0) / f64::from(own.1) - f64::from(size.0) / f64::from(size.1)).abs() > 0.02 {
        return Err(format!("{name} is {}x{}, another shape than the footage's {}x{}.", size.0, size.1, own.0, own.1));
    }
    let meta = std::fs::metadata(footage_first_file(&path_of(source))).ok();
    let info = ProxyInfo {
        path: text,
        source: source.to_string(),
        footage: own,
        size,
        footage_bytes: meta.as_ref().map_or(-1, |m| m.len() as i64),
        footage_time: meta.as_ref().map_or(0, modified_ms),
        made: false,
    };
    list_proxy(s, &info);
    Ok(())
}

/// File > Footage > Set Proxy File: a smaller copy made elsewhere.
pub fn set_proxy_file(s: &mut State) {
    let sources = targets(s);
    if sources.len() != 1 {
        s.dialogs.told = Some(("Set Proxy File".into(), "Select one video layer, or its item in the Project panel, to give a proxy file.".into()));
        return;
    }
    let mut dialog = rfd::FileDialog::new().set_title("Set Proxy File").add_filter("Movies", &["mp4", "mov", "m4v", "avi", "mkv", "webm", "wmv"]).add_filter("All files", &["*"]);
    if let Some(folder) = Path::new(&path_of(&sources[0])).parent() {
        dialog = dialog.set_directory(folder);
    }
    let Some(file) = dialog.pick_file() else { return };
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    match set_file(s, &sources[0], &file) {
        Ok(()) => s.status = format!("{} is the proxy of {}.", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), shown_name(&sources[0])),
        Err(why) => s.dialogs.told = Some(("Set Proxy File".into(), why)),
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    let _ = file;
}

/// View > Playback > Use Proxies.
pub fn use_proxies(s: &State) -> bool {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    {
        s.media.use_proxies
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    {
        let _ = s;
        false
    }
}

/// As the program last had it (on, unless switched off).
pub fn use_from_settings() -> bool {
    let kept = wavy_script::settings::app_get("view", "useProxies");
    kept.is_undef() || kept.string() != "false"
}

pub fn toggle_use(s: &mut State) {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    {
        s.media.use_proxies = !s.media.use_proxies;
        wavy_script::settings::app_set("view", "useProxies", &wavy_script::V::from(s.media.use_proxies.to_string()));
    }
    s.changes += 1;
}

#[cfg(all(test, any(windows, target_vendor = "apple", target_os = "android")))]
mod tests {
    //! The Qt program's own checks of proxies (proxies.cpp, main.cpp).
    use super::*;
    use wavy_media::native::Media;

    /// Eight blocks along the top third, white where `number` has a 1.
    fn numbered(w: u32, h: u32, number: u32) -> Vec<u8> {
        let mut bgra = [0u8, 0, 0, 255].repeat((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let at = ((y * w + x) * 4) as usize;
                if y < h / 3 && number & (1 << (x * 8 / w)) != 0 {
                    bgra[at..at + 3].copy_from_slice(&[255, 255, 255]);
                } else if y >= h / 2 {
                    bgra[at..at + 3].copy_from_slice(&[200, 90, 30]);
                }
            }
        }
        bgra
    }

    fn number_in(p: &wavy_media::Picture) -> u32 {
        let mut number = 0;
        for bit in 0..8 {
            let (mut sum, mut count) = (0u64, 0u64);
            for y in p.height / 12..=p.height / 4 {
                for x in p.width * (bit * 10 + 3) / 80..=p.width * (bit * 10 + 7) / 80 {
                    sum += u64::from(p.data[((y * p.width + x) * 4) as usize + 1]);
                    count += 1;
                }
            }
            if sum / count.max(1) > 128 {
                number |= 1 << bit;
            }
        }
        number
    }

    #[test]
    fn a_movies_proxy_made_listed_and_removed() {
        let folder = std::env::temp_dir().join(format!("wavy-proxy-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        set_list_file(Some(folder.join("proxies.json")));
        let movie = folder.join("plate.mp4").to_string_lossy().replace('\\', "/");
        let mut writer = Media::new().unwrap();
        writer.begin_movie(&movie, 640, 360, 30, 12_000_000, false).unwrap();
        for k in 0..30 {
            writer.write_frame(&numbered(640, 360, k), 640, 360, i64::from(k), 30).unwrap();
        }
        writer.finish_movie().unwrap();
        let mut last = 0.0;
        let made = make_proxy(&movie, 0, 1000.0, None, &mut |f| {
            last = f;
            true
        })
        .unwrap();
        assert_eq!((made.footage, made.size, made.divisor(), made.made), ((640, 360), (320, 180), 2, true));
        assert_eq!(last, 1.0);
        assert!(made.path.ends_with("/Proxies/plate.mp4.proxy.mp4"), "{}", made.path);
        set_proxy(&made);
        assert_eq!(proxy_of(&movie), Some(made.clone()));
        // Every picture at its own time, read through the proxy.
        let mut reader = Media::new().unwrap();
        for k in [0i64, 7, 16, 29] {
            let shown = reader.video_frame(&made.path, k * 10_000_000 / 30 + PROXY_LEAD).unwrap();
            assert_eq!((shown.picture.width, shown.picture.height, i64::from(number_in(&shown.picture))), (320, 180, k));
        }
        drop(reader);
        // The list read again from its file.
        set_list_file(Some(folder.join("proxies.json")));
        assert_eq!(proxy_of(&movie), Some(made.clone()));
        // The footage changed: the proxy is old.
        std::fs::OpenOptions::new().append(true).open(&movie).and_then(|mut f| std::io::Write::write_all(&mut f, b"x")).unwrap();
        recheck_proxies();
        assert_eq!(proxy_state(&movie).0, ProxyState::Old);
        // Stopped: nothing left behind.
        assert_eq!(make_proxy(&movie, 4, 1000.0, None, &mut |_| false), Err("Stopped.".to_string()));
        assert!(forget_proxy(&movie, true) && !Path::new(&made.path).exists());
        assert_eq!(proxy_state(&movie).0, ProxyState::None);
        assert_eq!(std::fs::read_dir(folder.join("Proxies")).unwrap().count(), 0);
        set_list_file(None);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn sha1_of_abc() {
        let hex: String = sha1(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
    }
}
