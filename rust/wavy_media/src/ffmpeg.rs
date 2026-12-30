//! FFmpeg (native_media.cpp's FFmpegFootage, ffmpeg_export.cpp's
//! findExportFFmpeg): footage Windows has no decoder for -- ProRes, HEVC
//! without its extension -- or macOS -- Matroska, WebM -- read through
//! FFmpeg: started at the frame asked
//! for, it writes every picture after it down a pipe as raw BGRA, and is
//! read on from there, started again only when the time jumps.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use crate::footage::Shown;
use crate::{Error, Picture};

/// FFmpeg's program as this system names it.
pub const PROGRAM: &str = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

/// A process started with no window of its own.
pub fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn executable_dir() -> Option<PathBuf> {
    wavy_core::place::folder()
}

/// The FFmpeg export uses unless a path was chosen: beside the program, in
/// its tools folder, or on the PATH (findExportFFmpeg).
pub fn find_export_ffmpeg(saved: Option<&Path>) -> Option<PathBuf> {
    if let Some(saved) = saved.filter(|p| p.is_file()) {
        return Some(saved.to_path_buf());
    }
    if let Some(base) = executable_dir() {
        for relative in [format!("tools/ffmpeg/bin/{PROGRAM}"), PROGRAM.to_string()] {
            let candidate = base.join(relative);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH").map(|paths| std::env::split_paths(&paths).collect()).unwrap_or_default();
    // A program opened from the Finder is not told the PATH of the Terminal:
    // where Homebrew, an installer and MacPorts put it.
    if cfg!(target_os = "macos") {
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    }
    folders.iter().map(|d| d.join(PROGRAM)).find(|p| p.is_file())
}

/// The FFmpeg chosen in the Render dialog (QSettings "render/ffmpegPath"),
/// which findExportFFmpeg looks at first, footage's included. The program
/// tells it as it opens and whenever one is chosen.
static CHOSEN: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// The FFmpeg chosen in the Render dialog, for footage as well.
pub fn choose_ffmpeg(chosen: Option<PathBuf>) {
    if let Ok(mut kept) = CHOSEN.write() {
        *kept = chosen.filter(|p| !p.as_os_str().is_empty());
    }
}

/// footageFFmpeg: the one findExportFFmpeg finds, the one chosen in Render
/// first, or the tools beside the project for a program run from its build
/// folder.
pub fn footage_ffmpeg() -> Option<PathBuf> {
    let chosen = CHOSEN.read().ok().and_then(|kept| kept.clone());
    footage_ffmpeg_from(chosen.as_deref())
}

fn footage_ffmpeg_from(chosen: Option<&Path>) -> Option<PathBuf> {
    if let Some(found) = find_export_ffmpeg(chosen) {
        return Some(found);
    }
    let mut dir = executable_dir()?;
    for _ in 0..4 {
        dir = dir.parent()?.to_path_buf();
        let candidate = dir.join(format!("tools/ffmpeg/bin/{PROGRAM}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The first `(\d{2,5})x(\d{2,5})` in `text`.
fn frame_size_in(text: &str) -> Option<(u32, u32)> {
    let b = text.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    for i in 0..b.len() {
        if !b[i].is_ascii_digit() {
            continue;
        }
        let d = digits(i);
        if !(2..=5).contains(&d) || b.get(i + d) != Some(&b'x') {
            continue;
        }
        let e = digits(i + d + 1);
        if e < 2 {
            continue;
        }
        let w = text[i..i + d].parse().ok()?;
        let h = text[i + d + 1..i + d + 1 + e.min(5)].parse().ok()?;
        return Some((w, h));
    }
    None
}

/// The first `([0-9.]+) (fps|tbr)` in `line`.
fn rate_in(line: &str) -> Option<f64> {
    let b = line.as_bytes();
    let number = |c: &u8| c.is_ascii_digit() || *c == b'.';
    for i in 0..b.len() {
        if !number(&b[i]) || (i > 0 && number(&b[i - 1])) {
            continue;
        }
        let n = b[i..].iter().take_while(|c| number(c)).count();
        let rest = &line[i + n..];
        if rest.starts_with(" fps") || rest.starts_with(" tbr") {
            return Some(line[i..i + n].parse().unwrap_or(0.0));
        }
    }
    None
}

/// Footage read through FFmpeg.
pub struct FFmpegFootage {
    path: String,
    program: Option<PathBuf>,
    width: u32,
    height: u32,
    shrink: u32,
    fps: f64,
    process: Option<(Child, ChildStdout)>,
    next: i64,
    last_index: i64,
    last: Option<Picture>,
}

impl Default for FFmpegFootage {
    fn default() -> FFmpegFootage {
        FFmpegFootage::new()
    }
}

impl FFmpegFootage {
    pub fn new() -> FFmpegFootage {
        FFmpegFootage { path: String::new(), program: None, width: 0, height: 0, shrink: 1, fps: 0.0, process: None, next: 0, last_index: -1, last: None }
    }

    /// Its size and rate, read from what FFmpeg says of it. False when
    /// FFmpeg is missing or finds no video in it.
    pub fn open(&mut self, file: &str) -> bool {
        if file == self.path && self.width > 0 {
            return true;
        }
        self.stop();
        self.path = file.to_string();
        (self.width, self.height, self.fps) = (0, 0, 0.0);
        self.program = footage_ffmpeg();
        let Some(program) = &self.program else { return false };
        let Ok(mut probe) = command(program).args(["-hide_banner", "-nostdin", "-i", file]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() else {
            return false;
        };
        let mut said = String::new();
        let mut stderr = probe.stderr.take();
        let reading = std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(s) = stderr.as_mut() {
                let _ = s.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        });
        let started = Instant::now();
        loop {
            match probe.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if started.elapsed() < Duration::from_secs(15) => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = probe.kill();
                    let _ = probe.wait();
                    return false;
                }
            }
        }
        if let Ok(text) = reading.join() {
            said = text;
        }
        for line in said.split('\n') {
            let Some(at) = line.find("Video:") else { continue };
            let Some((w, h)) = frame_size_in(&line[at..]) else { continue };
            (self.width, self.height) = (w, h);
            self.fps = rate_in(line).unwrap_or(30.0);
            break;
        }
        if self.width == 0 || self.height == 0 || u64::from(self.width) * u64::from(self.height) > 100_000_000 || !(self.fps > 0.0) {
            (self.width, self.height) = (0, 0);
            return false;
        }
        true
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Pictures made at 1/shrink of the footage's size; started again to change.
    pub fn set_shrink(&mut self, divisor: u32) {
        let divisor = divisor.clamp(1, 4);
        if divisor == self.shrink {
            return;
        }
        self.shrink = divisor;
        self.stop();
        self.last = None;
        self.last_index = -1;
    }

    /// The picture on screen at `time` (100 ns), and where it starts and how
    /// long it lasts.
    pub fn frame(&mut self, time: i64) -> Result<Shown, Error> {
        let frame_length = 1e7 / self.fps;
        let wanted = 0i64.max((time as f64 / frame_length + 1e-6).floor() as i64);
        if self.last.is_some() && wanted == self.last_index {
            return self.give();
        }
        // A little ahead of where the pipe stands is read on to; anything
        // else starts it again where it is wanted.
        if !self.running() || wanted < self.next || wanted - self.next > (self.fps * 2.0).ceil() as i64 {
            self.restart(wanted)?;
        }
        while self.next <= wanted {
            match self.read_picture() {
                Some(picture) => {
                    self.last = Some(picture);
                    self.last_index = self.next;
                    self.next += 1;
                }
                None => {
                    // The end of the footage: its last picture stays.
                    if self.last.is_none() {
                        return Err("FFmpeg gave no picture of the footage".into());
                    }
                    return self.give();
                }
            }
        }
        self.give()
    }

    /// Every picture from `from` on, in order, until `picture` says stop.
    pub fn read_on(&mut self, from: i64, picture: &mut dyn FnMut(i64, &Picture) -> bool) -> Result<bool, Error> {
        let frame_length = 1e7 / self.fps;
        self.restart(0i64.max((from as f64 / frame_length + 1e-6).floor() as i64))?;
        loop {
            let Some(image) = self.read_picture() else { return Ok(true) };
            let at = (self.next as f64 * frame_length).round() as i64;
            self.next += 1;
            if !picture(at, &image) {
                return Ok(true);
            }
        }
    }

    fn give(&self) -> Result<Shown, Error> {
        let frame_length = 1e7 / self.fps;
        let start = (self.last_index as f64 * frame_length).round() as i64;
        let end = ((self.last_index + 1) as f64 * frame_length).round() as i64;
        let picture = self.last.clone().ok_or("FFmpeg gave no picture of the footage")?;
        Ok(Shown { picture, start, length: end - start })
    }

    fn running(&mut self) -> bool {
        self.process.as_mut().is_some_and(|(child, _)| matches!(child.try_wait(), Ok(None)))
    }

    fn stop(&mut self) {
        if let Some((mut child, _)) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn out_width(&self) -> u32 {
        2.max((self.width / self.shrink) & !1)
    }

    fn out_height(&self) -> u32 {
        2.max((self.height / self.shrink) & !1)
    }

    fn restart(&mut self, index: i64) -> Result<(), Error> {
        self.stop();
        let program = self.program.clone().ok_or("FFmpeg did not start")?;
        // A quarter of a picture before the one wanted: FFmpeg drops every
        // picture that starts before the time it is given, the one wanted
        // included when rounding puts its start a hair early.
        let seconds = 0f64.max((index as f64 - 0.25) / self.fps);
        let mut args: Vec<String> = ["-v", "error", "-nostdin", "-ss"].iter().map(|s| s.to_string()).collect();
        args.push(format!("{seconds:.6}"));
        args.extend(["-i".to_string(), self.path.clone()]);
        args.extend(["-map", "0:v:0", "-an", "-sn", "-fps_mode", "passthrough"].iter().map(|s| s.to_string()));
        if self.shrink > 1 {
            args.push("-vf".into());
            args.push(format!("scale={}:{}:flags=bilinear", self.out_width(), self.out_height()));
        }
        args.extend(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"].iter().map(|s| s.to_string()));
        let mut child = command(&program)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "FFmpeg did not start".to_string())?;
        let stdout = child.stdout.take().ok_or("FFmpeg did not start")?;
        self.process = Some((child, stdout));
        self.next = index;
        Ok(())
    }

    fn read_picture(&mut self) -> Option<Picture> {
        let (w, h) = (self.out_width(), self.out_height());
        let (_, stdout) = self.process.as_mut()?;
        let mut data = vec![0u8; (w * h * 4) as usize];
        stdout.read_exact(&mut data).ok()?;
        Some(Picture::new(w, h, data, false))
    }
}

impl Drop for FFmpegFootage {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------------------------------------------------------------------------
// Export through FFmpeg (ffmpeg_export.cpp): MOV (Animation, PNG, ProRes
// 4444), GIF, WebM, animated WebP and APNG, the frames fed down a pipe as they
// are rendered.
// ---------------------------------------------------------------------------

/// The movies FFmpeg makes. Gif: an animated GIF (a palette per frame, one
/// colour kept for clear pixels, looping), for posting -- no sound. WebM: VP9
/// at a constant quality, its alpha kept, with Opus sound. WebP and Apng:
/// animations that loop, for stickers and emotes -- no sound.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FFmpegMovie {
    Animation,
    Png,
    ProRes4444,
    Gif,
    WebM,
    WebP,
    Apng,
    /// Past the C++: AV1 in an MP4, ProRes 422 HQ and DNxHR HQ in a MOV.
    Av1,
    ProRes422,
    DnxHr,
}

/// The AV1 encoders an LGPL FFmpeg may have, the one to use first.
const AV1_ENCODERS: [&str; 3] = ["libsvtav1", "libaom-av1", "librav1e"];

/// The AV1 encoder the FFmpeg checked last has (check_export_ffmpeg).
static AV1_ENCODER: std::sync::Mutex<&'static str> = std::sync::Mutex::new("libsvtav1");

impl FFmpegMovie {
    /// The render format's FFmpeg movie (formats 2 to 8, and 10 to 12).
    pub fn of_format(format: i32) -> FFmpegMovie {
        match format - 2 {
            1 => FFmpegMovie::Png,
            2 => FFmpegMovie::ProRes4444,
            3 => FFmpegMovie::Gif,
            4 => FFmpegMovie::WebM,
            5 => FFmpegMovie::WebP,
            6 => FFmpegMovie::Apng,
            8 => FFmpegMovie::Av1,
            9 => FFmpegMovie::ProRes422,
            10 => FFmpegMovie::DnxHr,
            _ => FFmpegMovie::Animation,
        }
    }

    /// The muxer each movie is written with.
    pub fn container(self) -> &'static str {
        match self {
            FFmpegMovie::Gif => "gif",
            FFmpegMovie::WebM => "webm",
            FFmpegMovie::WebP => "webp",
            FFmpegMovie::Apng => "apng",
            FFmpegMovie::Av1 => "mp4",
            _ => "mov",
        }
    }

    /// Whether the movie carries no sound at all.
    pub fn silent(self) -> bool {
        matches!(self, FFmpegMovie::Gif | FFmpegMovie::WebP | FFmpegMovie::Apng)
    }

    pub fn sound_encoder(self) -> &'static str {
        match self {
            FFmpegMovie::WebM => "libopus",
            // FFmpeg's own AAC: an MP4's sound.
            FFmpegMovie::Av1 => "aac",
            _ => "pcm_s16le",
        }
    }

    pub fn encoder(self) -> &'static str {
        match self {
            FFmpegMovie::Animation => "qtrle",
            FFmpegMovie::Png => "png",
            FFmpegMovie::ProRes4444 => "prores_ks",
            FFmpegMovie::Gif => "gif",
            FFmpegMovie::WebM => "libvpx-vp9",
            FFmpegMovie::WebP => "libwebp_anim",
            FFmpegMovie::Apng => "apng",
            FFmpegMovie::Av1 => *AV1_ENCODER.lock().unwrap_or_else(|e| e.into_inner()),
            FFmpegMovie::ProRes422 => "prores_ks",
            FFmpegMovie::DnxHr => "dnxhd",
        }
    }

    /// Whether the movie can keep the picture's transparency.
    pub fn keeps_alpha(self) -> bool {
        !matches!(self, FFmpegMovie::Av1 | FFmpegMovie::ProRes422 | FFmpegMovie::DnxHr)
    }
}

/// Output kept from a process: the last 256 KB.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl Log {
    fn drain_from(&self, mut from: impl Read + Send + 'static) -> std::thread::JoinHandle<()> {
        let log = self.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n) = from.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut kept = log.0.lock().unwrap_or_else(|e| e.into_inner());
                kept.extend_from_slice(&chunk[..n]);
                if kept.len() > 256 * 1024 {
                    let cut = kept.len() - 256 * 1024;
                    kept.drain(..cut);
                }
            }
        })
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|e| e.into_inner())).into_owned()
    }
}

/// The last `n` characters of `text`.
fn tail(text: &str, n: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(n)).collect()
}

/// run: a program with separate arguments, never through a shell, its
/// output (both channels) kept; polled so cancelling is heard.
pub fn run(program: &Path, arguments: &[String], canceled: &dyn Fn() -> bool, timeout_ms: u64) -> Result<String, Error> {
    let mut child = command(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start FFmpeg: {e}"))?;
    let log = Log::default();
    let readers = [child.stdout.take().map(|o| log.drain_from(o)), child.stderr.take().map(|e| log.drain_from(e))];
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(format!("Cannot start FFmpeg: {e}")),
        }
        if canceled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Canceled".into());
        }
        if timeout_ms > 0 && started.elapsed() > Duration::from_millis(timeout_ms) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("FFmpeg did not respond in time.".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    for r in readers.into_iter().flatten() {
        let _ = r.join();
    }
    let output = log.text();
    if !status.success() {
        return Err(format!("FFmpeg failed:\n{}", tail(&output, 12000)));
    }
    Ok(output)
}

/// Whether FFmpeg says it is an LGPL build: nothing GPL or nonfree in it.
pub fn reports_lgpl(license: &str, version: &str) -> bool {
    let all = format!("{license}\n{version}").to_lowercase();
    let gpl_switch = all.match_indices("--enable-gpl").any(|(at, m)| match all[at + m.len()..].chars().next() {
        None => true,
        Some(c) => c == '=' || c.is_whitespace() || c == '\'' || c == '"',
    });
    license.to_lowercase().contains("gnu lesser general public license")
        && !all.contains("nonfree")
        && !all.contains("not legally redistributable")
        && !all.contains("gnu general public license")
        && !gpl_switch
}

/// `^\s*<flags>\s+<name>\s` on some line of `listing`, the flags a letter
/// of `first` and then `rest` more of [A-Z.] (an encoder: [VAS] and five).
fn listed(listing: &str, first: &[u8], rest: usize, name: &str) -> bool {
    let b = listing.as_bytes();
    let starts = std::iter::once(0).chain(b.iter().enumerate().filter(|(_, &c)| c == b'\n').map(|(i, _)| i + 1));
    starts.into_iter().any(|start| {
        let mut i = start;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || !first.contains(&b[i]) {
            return false;
        }
        i += 1;
        for _ in 0..rest {
            if i >= b.len() || !(b[i].is_ascii_uppercase() || b[i] == b'.') {
                return false;
            }
            i += 1;
        }
        let gap = b[i..].iter().take_while(|c| c.is_ascii_whitespace()).count();
        if gap == 0 {
            return false;
        }
        i += gap;
        b[i..].starts_with(name.as_bytes()) && b.get(i + name.len()).is_some_and(|c| c.is_ascii_whitespace())
    })
}

pub fn has_encoder(listing: &str, name: &str) -> bool {
    listed(listing, b"VAS", 5, name)
}

/// checkExportFFmpeg: the FFmpeg chosen is a file, an LGPL build, and has
/// the encoder and container the movie needs.
pub fn check_export_ffmpeg(program: &Path, codec: FFmpegMovie, audio: bool, canceled: &dyn Fn() -> bool) -> Result<(), Error> {
    if !program.is_file() {
        return Err(format!("Select an LGPL {PROGRAM} in the render dialog first."));
    }
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let license = run(program, &args(&["-L"]), canceled, 15000)?;
    let version = run(program, &args(&["-version"]), canceled, 15000)?;
    if !reports_lgpl(&license, &version) {
        return Err("This exporter accepts only FFmpeg builds that report LGPL licensing. GPL, nonfree, and unrecognized builds are not accepted.\n\
                    Choose an LGPL build without --enable-gpl or --enable-nonfree."
            .into());
    }
    let sound = audio && !codec.silent();
    let encoders = run(program, &args(&["-hide_banner", "-encoders"]), canceled, 15000)?;
    // AV1: whichever of the free encoders this build has.
    if codec == FFmpegMovie::Av1 {
        if let Some(found) = AV1_ENCODERS.iter().find(|e| has_encoder(&encoders, e)) {
            *AV1_ENCODER.lock().unwrap_or_else(|e| e.into_inner()) = found;
        }
    }
    if !has_encoder(&encoders, codec.encoder()) || (sound && !has_encoder(&encoders, codec.sound_encoder())) {
        let or_sound = if sound { format!(" or {} audio", codec.sound_encoder()) } else { String::new() };
        return Err(format!("This FFmpeg build is missing the required {}{or_sound} encoder.", codec.encoder()));
    }
    let muxers = run(program, &args(&["-hide_banner", "-muxers"]), canceled, 15000)?;
    let muxer = codec.container();
    if !listed(&muxers, b"E", 0, muxer) {
        return Err(format!("This FFmpeg build does not contain the {} muxer.", muxer.to_uppercase()));
    }
    Ok(())
}

/// The movie's arguments after its inputs (outputArguments).
#[allow(clippy::too_many_arguments)]
fn output_arguments(mut args: Vec<String>, codec: FFmpegMovie, output: &str, fps: i32, frames: i32, alpha: bool, audio: bool, depth: i32) -> Vec<String> {
    let mut push = |a: &[&str]| args.extend(a.iter().map(|s| s.to_string()));
    push(&["-map", "0:v:0"]);
    if codec == FFmpegMovie::Gif {
        // No sound. Each frame gets a palette made from its own colours; with
        // transparency one entry is kept for clear pixels, and a pixel is
        // clear below half its alpha.
        let graph = format!(
            "split[a][b];[a]palettegen=stats_mode=single:reserve_transparent={}[p];[b][p]paletteuse=new=1:dither=sierra2_4a{}",
            u8::from(alpha),
            if alpha { ":alpha_threshold=128" } else { "" }
        );
        push(&["-an", "-c:v", codec.encoder(), "-vf", &graph, "-loop", "0", "-frames:v", &frames.to_string(), "-f", "gif", output]);
        return args;
    }
    if matches!(codec, FFmpegMovie::WebP | FFmpegMovie::Apng) {
        // Stickers and emotes: no sound, looping for ever, 8 bits a channel.
        // The WebP lossy with its alpha kept whole (handed BGRA, libwebp takes
        // a frame of any size, odd ones too); the APNG lossless.
        let pixels = if codec == FFmpegMovie::WebP { "bgra" } else if alpha { "rgba" } else { "rgb24" };
        push(&["-an", "-c:v", codec.encoder(), "-vf", &format!("scale=iw:ih,setsar=1,format={pixels}"), "-pix_fmt", &format!("+{pixels}")]);
        if codec == FFmpegMovie::WebP {
            push(&["-lossless", "0", "-quality", "90", "-compression_level", "4", "-loop", "0"]);
        } else {
            push(&["-plays", "0"]);
        }
        push(&["-frames:v", &frames.to_string(), "-f", codec.container(), output]);
        return args;
    }
    let webm = codec == FFmpegMovie::WebM;
    if audio {
        push(&["-map", "1:a:0", "-c:a", codec.sound_encoder()]);
    } else {
        push(&["-an"]);
    }
    if audio && webm {
        push(&["-b:a", "192k"]);
    }
    push(&["-c:v", codec.encoder()]);
    let pixels = match codec {
        FFmpegMovie::Animation => {
            if alpha {
                "argb"
            } else {
                "rgb24"
            }
        }
        FFmpegMovie::Png => match (depth > 8, alpha) {
            (true, true) => "rgba64be",
            (true, false) => "rgb48be",
            (false, true) => "rgba",
            (false, false) => "rgb24",
        },
        FFmpegMovie::WebM => {
            if alpha {
                "yuva420p"
            } else {
                "yuv420p"
            }
        }
        FFmpegMovie::Av1 => {
            if depth > 8 {
                "yuv420p10le"
            } else {
                "yuv420p"
            }
        }
        FFmpegMovie::ProRes422 => "yuv422p10le",
        FFmpegMovie::DnxHr => "yuv422p",
        _ => {
            if alpha {
                "yuva444p10le"
            } else {
                "yuv444p10le"
            }
        }
    };
    // ProRes is video: made with the Rec. 709 matrix and tagged so, as the
    // MP4 is. Animation and PNG keep the RGB pixels as they are.
    let video = matches!(codec, FFmpegMovie::ProRes4444 | FFmpegMovie::Av1 | FFmpegMovie::ProRes422 | FFmpegMovie::DnxHr) || webm;
    let filter = if video { format!("scale=iw:ih:out_color_matrix=bt709:out_range=tv,setsar=1,format={pixels}") } else { format!("scale=iw:ih,setsar=1,format={pixels}") };
    push(&["-vf", &filter, "-pix_fmt", &format!("+{pixels}")]);
    if video {
        push(&["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv"]);
    }
    if codec == FFmpegMovie::ProRes4444 {
        push(&["-profile:v", "4", "-alpha_bits", if alpha { "16" } else { "0" }]);
    }
    // ProRes 422 HQ, DNxHR HQ: the editors' intermediates.
    if codec == FFmpegMovie::ProRes422 {
        push(&["-profile:v", "3", "-vendor", "apl0"]);
    }
    if codec == FFmpegMovie::DnxHr {
        push(&["-profile:v", "dnxhr_hq"]);
    }
    // AV1 at a constant quality, as each encoder asks for it; the MP4 ready
    // to play while it downloads.
    if codec == FFmpegMovie::Av1 {
        match codec.encoder() {
            "libaom-av1" => push(&["-crf", "30", "-b:v", "0", "-cpu-used", "6", "-row-mt", "1"]),
            "librav1e" => push(&["-qp", "80", "-speed", "8"]),
            _ => push(&["-crf", "30", "-preset", "8"]),
        }
        push(&["-movflags", "+faststart"]);
    }
    // VP9 at a constant quality, its rows worked on side by side.
    if webm {
        push(&["-b:v", "0", "-crf", "28", "-row-mt", "1", "-deadline", "good", "-cpu-used", "4"]);
    }
    push(&["-frames:v", &frames.to_string(), "-t", &format!("{:.9}", f64::from(frames) / f64::from(fps)), "-f", codec.container(), output]);
    args
}

/// movieArguments: a movie from a folder of PNG frames (frame-%06d.png) and
/// its audio.wav.
#[allow(clippy::too_many_arguments)]
pub fn movie_arguments(codec: FFmpegMovie, directory: &str, output: &str, fps: i32, frames: i32, alpha: bool, audio: bool, depth: i32) -> Vec<String> {
    let mut args: Vec<String> =
        ["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-framerate"].iter().map(|s| s.to_string()).collect();
    args.extend([fps.to_string(), "-start_number".into(), "0".into(), "-i".into(), format!("{directory}/frame-%06d.png")]);
    if audio {
        args.extend(["-i".into(), format!("{directory}/audio.wav")]);
    }
    output_arguments(args, codec, output, fps, frames, alpha, audio, depth)
}

/// pipeArguments: the same movie from raw frames on standard input --
/// straight RGBA, 8 or 16 bits a channel, the very pixels the PNG files held.
#[allow(clippy::too_many_arguments)]
pub fn pipe_arguments(codec: FFmpegMovie, audio: &str, output: &str, width: u32, height: u32, fps: i32, frames: i32, alpha: bool, depth: i32) -> Vec<String> {
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt"].iter().map(|s| s.to_string()).collect();
    args.push(if depth > 8 { "rgba64le" } else { "rgba" }.into());
    args.extend(["-s".into(), format!("{width}x{height}"), "-framerate".into(), fps.to_string(), "-i".into(), "-".into()]);
    if !audio.is_empty() {
        args.extend(["-i".into(), audio.to_string()]);
    }
    output_arguments(args, codec, output, fps, frames, alpha, !audio.is_empty(), depth)
}

/// FFmpeg fed the frames down a pipe as they are rendered, so nothing but
/// the movie itself is written to the drive.
pub struct FFmpegPipe {
    child: Option<Child>,
    stdin: Option<std::process::ChildStdin>,
    log: Log,
    readers: Vec<std::thread::JoinHandle<()>>,
    output: PathBuf,
    width: u32,
    height: u32,
    depth: i32,
}

impl FFmpegPipe {
    /// `audio` is a finished WAV file, or empty for none.
    #[allow(clippy::too_many_arguments)]
    pub fn new(program: &Path, codec: FFmpegMovie, audio: &str, output: &Path, width: u32, height: u32, fps: i32, frames: i32, alpha: bool, depth: i32) -> Result<FFmpegPipe, Error> {
        if fps <= 0 || frames <= 0 || width == 0 || height == 0 {
            return Err("Invalid movie size, duration or frame rate.".into());
        }
        let args = pipe_arguments(codec, audio, &output.to_string_lossy(), width, height, fps, frames, alpha, depth);
        let mut child = command(program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot start FFmpeg: {e}"))?;
        let log = Log::default();
        let readers = [child.stdout.take().map(|o| log.drain_from(o)), child.stderr.take().map(|e| log.drain_from(e))].into_iter().flatten().collect();
        let stdin = child.stdin.take();
        Ok(FFmpegPipe { child: Some(child), stdin, log, readers, output: output.to_path_buf(), width, height, depth })
    }

    /// One frame: straight RGBA rows, 8 bits a channel, or 16 (little end
    /// first) past 8 bits.
    pub fn write(&mut self, pixels: &[u8], canceled: &dyn Fn() -> bool) -> Result<(), Error> {
        let row = self.width as usize * if self.depth > 8 { 8 } else { 4 };
        if pixels.len() != row * self.height as usize {
            return Err("A frame came out the wrong size.".into());
        }
        if canceled() {
            return Err("Canceled".into());
        }
        let stdin = self.stdin.as_mut().ok_or("FFmpeg stopped taking frames")?;
        if std::io::Write::write_all(stdin, pixels).is_err() {
            return Err(format!("FFmpeg stopped taking frames:\n{}", tail(&self.log.text(), 12000)));
        }
        Ok(())
    }

    /// Ends the input and waits for the movie.
    pub fn finish(mut self, canceled: &dyn Fn() -> bool) -> Result<(), Error> {
        drop(self.stdin.take());
        let mut child = self.child.take().ok_or("FFmpeg failed")?;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(e) => return Err(format!("FFmpeg failed:\n{e}")),
            }
            if canceled() {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Canceled".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        for r in self.readers.drain(..) {
            let _ = r.join();
        }
        if !status.success() {
            return Err(format!("FFmpeg failed:\n{}", tail(&self.log.text(), 12000)));
        }
        if std::fs::metadata(&self.output).map_or(true, |m| m.len() == 0) {
            return Err("FFmpeg produced no movie.".into());
        }
        Ok(())
    }
}

impl Drop for FFmpegPipe {
    // Stops FFmpeg if it was not finished.
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footage_is_read_with_the_ffmpeg_chosen_in_render() {
        let folder = std::env::temp_dir().join(format!("wavy-chosen-ffmpeg-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let chosen = folder.join("ffmpeg.exe");
        std::fs::write(&chosen, b"").expect("written");
        assert_eq!(footage_ffmpeg_from(Some(&chosen)), Some(chosen.clone()));
        // One chosen and since taken away: the usual places, as before.
        assert_eq!(footage_ffmpeg_from(Some(&folder.join("gone.exe"))), footage_ffmpeg_from(None));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn arguments_as_the_cpp_gives_them() {
        let piped = pipe_arguments(FFmpegMovie::ProRes4444, "D:/a & b/audio.wav", "D:/out.mov", 1920, 1080, 30, 90, true, 16);
        let at = |args: &[String], name: &str| args.iter().position(|a| a == name).map(|i| args[i + 1].clone()).unwrap_or_default();
        assert_eq!(at(&piped, "-pix_fmt"), "rgba64le");
        assert!(piped.contains(&"1920x1080".to_string()) && at(&piped, "-i") == "-" && piped.contains(&"D:/a & b/audio.wav".to_string()));
        assert!(piped.contains(&"1:a:0".to_string()) && piped.last().unwrap() == "D:/out.mov" && !piped.contains(&"-nostdin".to_string()));
        let plain = pipe_arguments(FFmpegMovie::Animation, "", "o.mov", 640, 360, 24, 1, false, 8);
        assert!(at(&plain, "-pix_fmt") == "rgba" && plain.contains(&"-an".to_string()));
        let gif = pipe_arguments(FFmpegMovie::Gif, "", "o.gif", 640, 360, 24, 30, true, 8);
        let graph = at(&gif, "-vf");
        assert!(gif.contains(&"-an".to_string()) && !gif.contains(&"1:a:0".to_string()) && at(&gif, "-loop") == "0");
        assert!(graph.contains("palettegen=stats_mode=single:reserve_transparent=1") && graph.contains("paletteuse=new=1") && gif.last().unwrap() == "o.gif");
        for codec in [FFmpegMovie::Animation, FFmpegMovie::Png, FFmpegMovie::ProRes4444] {
            let args = movie_arguments(codec, "D:/space & test/x", "D:/out & test.mov", 30, 180, true, true, 8);
            assert!(args.contains(&"D:/space & test/x/frame-%06d.png".to_string()) && args.last().unwrap() == "D:/out & test.mov");
            assert!(args.contains(&"1:a:0".to_string()) && args.contains(&"pcm_s16le".to_string()));
            assert_eq!(at(&args, "-frames:v"), "180");
            assert_eq!(at(&args, "-t"), "6.000000000");
            assert!(at(&args, "-pix_fmt").starts_with('+'));
        }
        let prores = movie_arguments(FFmpegMovie::ProRes4444, "x", "y", 24, 1, false, false, 8);
        let animation = movie_arguments(FFmpegMovie::Animation, "x", "y", 24, 1, false, false, 8);
        assert!(at(&prores, "-vf").contains("out_color_matrix=bt709") && at(&prores, "-colorspace") == "bt709" && at(&prores, "-color_range") == "tv");
        assert!(!animation.contains(&"-colorspace".to_string()) && !at(&animation, "-vf").contains("color_matrix"));
        assert!(animation.contains(&"-an".to_string()) && animation.contains(&"+rgb24".to_string()));
    }

    /// The C++ test's WebM, WebP and APNG cases.
    #[test]
    fn webm_webp_and_apng_as_the_cpp_gives_them() {
        let after = |args: &[String], name: &str, from: &str| {
            let start = args.iter().position(|a| a == from).unwrap_or(0);
            args[start..].iter().position(|a| a == name).map(|i| args[start + i + 1].clone()).unwrap_or_default()
        };
        let has = |args: &[String], name: &str| args.iter().any(|a| a == name);
        let webm = pipe_arguments(FFmpegMovie::WebM, "a.wav", "o.webm", 640, 360, 30, 30, true, 8);
        assert_eq!((after(&webm, "-c:v", "-y"), after(&webm, "-c:a", "-y")), ("libvpx-vp9".into(), "libopus".into()));
        assert_eq!((after(&webm, "-pix_fmt", "-c:v"), after(&webm, "-colorspace", "-y"), after(&webm, "-f", "-c:v")), ("+yuva420p".into(), "bt709".into(), "webm".into()));
        assert!(has(&webm, "-row-mt") && webm.last().unwrap() == "o.webm");
        let opaque = pipe_arguments(FFmpegMovie::WebM, "", "o.webm", 640, 360, 30, 30, false, 8);
        assert!(has(&opaque, "-an") && has(&opaque, "+yuv420p"));
        let webp = pipe_arguments(FFmpegMovie::WebP, "a.wav", "o.webp", 65, 37, 24, 12, true, 8);
        assert!(has(&webp, "-an") && !has(&webp, "1:a:0") && has(&webp, "+bgra"));
        assert_eq!((after(&webp, "-c:v", "-y"), after(&webp, "-loop", "-y"), after(&webp, "-f", "-c:v")), ("libwebp_anim".into(), "0".into(), "webp".into()));
        let apng = pipe_arguments(FFmpegMovie::Apng, "", "o.png", 65, 37, 24, 12, true, 8);
        assert!(has(&apng, "-an") && has(&apng, "+rgba"));
        assert_eq!((after(&apng, "-c:v", "-y"), after(&apng, "-plays", "-y"), after(&apng, "-f", "-c:v")), ("apng".into(), "0".into(), "apng".into()));
    }

    /// The C++ test's round trip: a GIF, a WebM, an animated WebP and an APNG
    /// made down the pipe read back, every frame of each. Only where an FFmpeg
    /// is found (WAVY_TEST_FFMPEG, or where the program looks).
    #[test]
    fn made_down_the_pipe_and_read_back() {
        let found = std::env::var_os("WAVY_TEST_FFMPEG").map(PathBuf::from).or_else(footage_ffmpeg);
        let Some(program) = found.filter(|p| p.is_file()) else { return };
        let folder = std::env::temp_dir().join(format!("wavy-ffmpeg-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let read = |args: &[&str]| command(&program).args(args).output().unwrap().stdout;
        let frames_in = |file: &str, before: &[&str]| {
            let mut args = vec!["-hide_banner", "-loglevel", "error"];
            args.extend_from_slice(before);
            args.extend_from_slice(&["-i", file, "-map", "0:v", "-f", "framemd5", "-"]);
            String::from_utf8_lossy(&read(&args)).lines().filter(|l| l.starts_with("0,")).count()
        };
        // Three frames of a solid ellipse moving over a ground, 96 by 54.
        let make = |codec: FFmpegMovie, ground: [u8; 4]| -> PathBuf {
            let made = folder.join(format!("piped.{}", codec.container()));
            let mut pipe = FFmpegPipe::new(&program, codec, "", &made, 96, 54, 24, 3, true, 8).unwrap();
            for f in 0..3usize {
                let mut rgba = ground.repeat(96 * 54);
                for y in 0..54usize {
                    for x in 0..96usize {
                        let dx = (x as f32 + 0.5 - (50 + 8 * f) as f32) / 20.0;
                        let dy = (y as f32 + 0.5 - 27.0) / 19.0;
                        if dx * dx + dy * dy <= 1.0 {
                            rgba[(y * 96 + x) * 4..][..4].copy_from_slice(&[255, 60 * f as u8, 40, 255]);
                        }
                    }
                }
                pipe.write(&rgba, &|| false).unwrap();
            }
            pipe.finish(&|| false).unwrap();
            made
        };
        let gif = make(FFmpegMovie::Gif, [0; 4]);
        assert!(std::fs::read(&gif).unwrap().starts_with(b"GIF89a"));
        assert_eq!(frames_in(&gif.to_string_lossy(), &[]), 3, "GIF");
        for codec in [FFmpegMovie::WebM, FFmpegMovie::WebP, FFmpegMovie::Apng] {
            let made = make(codec, [40, 80, 200, 128]);
            let data = std::fs::read(&made).unwrap();
            // VP9 keeps its alpha beside the picture, read only by libvpx's
            // own decoder. FFmpeg reads no animated WebP: the file is walked,
            // its frames counted, and the first read as a still of its own.
            let before: &[&str] = if codec == FFmpegMovie::WebM { &["-c:v", "libvpx-vp9"] } else { &[] };
            let (mut decoded, mut loops, mut first) = (0usize, -1i64, made.clone());
            if codec == FFmpegMovie::WebP {
                let little = |at: usize, count: usize| (0..count).fold(0usize, |v, b| v | usize::from(data[at + b]) << (8 * b));
                assert!(data.len() > 30 && data.starts_with(b"RIFF") && &data[8..16] == b"WEBPVP8X" && data[20] & 0x12 == 0x12);
                let mut at = 12;
                while at + 8 <= data.len() {
                    let (name, size) = (&data[at..at + 4], little(at + 4, 4));
                    if at + 8 + size > data.len() {
                        break;
                    }
                    if name == b"ANIM" && size >= 6 {
                        loops = little(at + 12, 2) as i64;
                    }
                    if name == b"ANMF" && size > 16 {
                        decoded += 1;
                        if decoded == 1 {
                            // A VP8X saying there is alpha, the frame's size,
                            // then its own chunks (its alpha and its picture).
                            let mut body = b"VP8X\x0a\0\0\0\x10\0\0\0".to_vec();
                            body.extend_from_slice(&data[at + 14..at + 20]);
                            body.extend_from_slice(&data[at + 24..at + 8 + size]);
                            let mut still = b"RIFF".to_vec();
                            still.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
                            still.extend_from_slice(b"WEBP");
                            still.extend_from_slice(&body);
                            first = folder.join("first.webp");
                            std::fs::write(&first, still).unwrap();
                        }
                    }
                    at += 8 + size + (size & 1);
                }
            } else {
                decoded = frames_in(&made.to_string_lossy(), before);
                // An APNG says how many times it plays: 0, for ever.
                if codec == FFmpegMovie::Apng {
                    let at = data.windows(4).position(|w| w == b"acTL").unwrap();
                    loops = i64::from(u32::from_be_bytes([data[at + 8], data[at + 9], data[at + 10], data[at + 11]]));
                }
            }
            let first = first.to_string_lossy().into_owned();
            let mut args = vec!["-hide_banner", "-loglevel", "error"];
            args.extend_from_slice(before);
            args.extend_from_slice(&["-i", &first, "-map", "0:v", "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
            let pixels = read(&args);
            assert_eq!((decoded, pixels.len()), (3, 96 * 54 * 4), "{codec:?}");
            assert!(codec == FFmpegMovie::WebM || loops == 0, "{codec:?}: plays {loops} times");
            let (corner, middle) = (pixels[3], pixels[(20 * 96 + 45) * 4 + 3]);
            assert!((118..=138).contains(&corner) && middle >= 250, "{codec:?}: corner {corner}, middle {middle}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn licenses_and_listings() {
        let lgpl = "GNU Lesser General Public License version 2.1 or later";
        assert!(reports_lgpl(lgpl, "configuration: --enable-shared"));
        assert!(!reports_lgpl(lgpl, "configuration: --enable-gpl"));
        assert!(!reports_lgpl(lgpl, "configuration: --enable-nonfree"));
        assert!(!reports_lgpl("GNU General Public License", ""));
        assert!(!reports_lgpl("unknown", ""));
        assert!(has_encoder(" V..... qtrle QuickTime Animation\n A....D pcm_s16le PCM\n", "qtrle"));
        assert!(has_encoder(" V..... qtrle QuickTime Animation\n A....D pcm_s16le PCM\n", "pcm_s16le"));
        assert!(!has_encoder(" V..... qtrle_other other\n", "qtrle"));
        assert!(listed(" E mov             QuickTime / MOV\n", b"E", 0, "mov"));
        assert!(!listed(" E movie           x\n", b"E", 0, "mov"));
    }

    #[test]
    fn what_ffmpeg_says() {
        let line = "  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 4997 kb/s, 29.97 fps, 29.97 tbr, 30k tbn (default)";
        let at = line.find("Video:").unwrap();
        assert_eq!(frame_size_in(&line[at..]), Some((1920, 1080)));
        assert_eq!(rate_in(line), Some(29.97));
        assert_eq!(frame_size_in("0x31637661), 640x360"), Some((640, 360)));
        assert_eq!(rate_in("25 tbr, 12800 tbn"), Some(25.0));
    }
}

#[cfg(test)]
mod past_the_cpp_tests {
    use super::*;

    fn after(args: &[String], name: &str, from: &str) -> String {
        let start = args.iter().position(|a| a == from).unwrap_or(0);
        args[start..].iter().position(|a| a == name).map(|i| args[start + i + 1].clone()).unwrap_or_default()
    }

    /// AV1 in an MP4 with AAC, ProRes 422 HQ and DNxHR HQ in a MOV with PCM:
    /// each tagged Rec. 709, none keeping transparency; formats 10 to 12.
    #[test]
    fn av1_prores_422_and_dnxhr_arguments() {
        assert_eq!([10, 11, 12].map(FFmpegMovie::of_format), [FFmpegMovie::Av1, FFmpegMovie::ProRes422, FFmpegMovie::DnxHr]);
        assert_eq!(FFmpegMovie::of_format(8), FFmpegMovie::Apng);
        let has = |args: &[String], name: &str| args.iter().any(|a| a == name);
        let av1 = pipe_arguments(FFmpegMovie::Av1, "a.wav", "o.mp4", 640, 360, 30, 30, true, 8);
        assert_eq!((after(&av1, "-c:a", "-y"), after(&av1, "-f", "-c:v"), after(&av1, "-pix_fmt", "-c:v")), ("aac".into(), "mp4".into(), "+yuv420p".into()));
        assert!(has(&av1, "+faststart") && has(&av1, "-crf") && after(&av1, "-colorspace", "-y") == "bt709");
        let prores = pipe_arguments(FFmpegMovie::ProRes422, "a.wav", "o.mov", 640, 360, 30, 30, true, 8);
        assert_eq!((after(&prores, "-c:v", "-y"), after(&prores, "-profile:v", "-y"), after(&prores, "-pix_fmt", "-c:v")), ("prores_ks".into(), "3".into(), "+yuv422p10le".into()));
        assert_eq!((after(&prores, "-c:a", "-y"), after(&prores, "-f", "-c:v")), ("pcm_s16le".into(), "mov".into()));
        let dnx = pipe_arguments(FFmpegMovie::DnxHr, "", "o.mov", 640, 360, 30, 30, true, 8);
        assert_eq!((after(&dnx, "-c:v", "-y"), after(&dnx, "-profile:v", "-y"), after(&dnx, "-pix_fmt", "-c:v")), ("dnxhd".into(), "dnxhr_hq".into(), "+yuv422p".into()));
        assert!(has(&dnx, "-an"));
        assert!(!FFmpegMovie::Av1.keeps_alpha() && !FFmpegMovie::DnxHr.keeps_alpha() && FFmpegMovie::WebM.keeps_alpha() && FFmpegMovie::ProRes4444.keeps_alpha());
    }

    /// The three made down the pipe and read back, every frame, by whichever
    /// AV1 encoder the FFmpeg has. Only where an FFmpeg is found
    /// (WAVY_TEST_FFMPEG, or where the program looks).
    #[test]
    fn av1_prores_422_and_dnxhr_made_and_read_back() {
        let Some(program) = std::env::var_os("WAVY_TEST_FFMPEG").map(PathBuf::from).or_else(footage_ffmpeg) else { return };
        let folder = std::env::temp_dir().join(format!("wavy-past-cpp-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // DNxHR takes nothing smaller than 256 by 120.
        let (w, h) = (256usize, 128usize);
        for codec in [FFmpegMovie::Av1, FFmpegMovie::ProRes422, FFmpegMovie::DnxHr] {
            check_export_ffmpeg(&program, codec, false, &|| false).unwrap_or_else(|why| panic!("{codec:?}: {why}"));
            let made = folder.join(format!("made-{codec:?}.{}", codec.container()));
            let mut pipe = FFmpegPipe::new(&program, codec, "", &made, w as u32, h as u32, 24, 3, false, 8).unwrap();
            for f in 0..3usize {
                let mut rgba = [30u8, 60, 170, 255].repeat(w * h);
                for x in 0..(20 + 10 * f) {
                    for y in 20..34 {
                        rgba[(y * w + x) * 4..][..4].copy_from_slice(&[240, 220, 60, 255]);
                    }
                }
                pipe.write(&rgba, &|| false).unwrap();
            }
            pipe.finish(&|| false).unwrap_or_else(|why| panic!("{codec:?}: {why}"));
            let out = command(&program)
                .args(["-hide_banner", "-loglevel", "error", "-i", &made.to_string_lossy(), "-map", "0:v", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
                .output()
                .unwrap()
                .stdout;
            assert_eq!(out.len(), 3 * w * h * 4, "{codec:?}: three frames back");
            // The yellow bar of the last frame where it should be, the blue ground beside it.
            let at = |f: usize, x: usize, y: usize| &out[f * w * h * 4 + (y * w + x) * 4..][..3];
            let (bar, ground) = (at(2, 30, 27), at(2, 80, 27));
            assert!(bar[0] > 180 && bar[2] < 120 && ground[2] > 120 && ground[0] < 90, "{codec:?}: {bar:?} {ground:?}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// An H.265 MP4 made by Windows, as the H.264 one is: written and read
    /// back as HEVC where this computer has an encoder for it; where it has
    /// none, refused with words saying where to get one.
    #[cfg(windows)]
    #[test]
    fn an_hevc_movie_is_written_or_refused_in_words() {
        let file = std::env::temp_dir().join(format!("wavy-hevc-{}.mp4", std::process::id()));
        let path = file.to_string_lossy().replace('\\', "/");
        let mut media = crate::native::Media::new().unwrap();
        match media.begin_hevc_movie(&path, 320, 192, 30, 4_000_000, false) {
            Err(why) => {
                eprintln!("no H.265 encoder here: {why}");
                assert!(why.contains("no H.265 encoder") && why.contains("HEVC Video Extensions"), "{why}");
            }
            Ok(()) => {
                for f in 0..10i64 {
                    let mut bgra = [170u8, 60, 30, 255].repeat(320 * 192);
                    for y in 60..120 {
                        for x in (f as usize * 10)..(f as usize * 10 + 80) {
                            bgra[(y * 320 + x) * 4..][..4].copy_from_slice(&[60, 220, 240, 255]);
                        }
                    }
                    media.write_frame(&bgra, 320, 192, f, 30).unwrap();
                }
                media.finish_movie().unwrap();
                let data = std::fs::read(&file).unwrap();
                assert!(data.len() > 1000 && data.windows(4).any(|w| w == b"hvc1" || w == b"hev1"), "an HEVC sample entry");
                eprintln!("an H.265 movie written: {} bytes", data.len());
                let _ = std::fs::remove_file(&file);
            }
        }
    }
}
