//! A numbered run of pictures (image_files.cpp): "shot_[0001-0120].png", a
//! frame rate after "|" or not, served by time like footage.

use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::footage::Shown;
use crate::Picture;

/// ImageSequence.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSequence {
    pub folder: String,
    pub prefix: String,
    /// With its dot, and whatever comes before it.
    pub suffix: String,
    pub first: i64,
    pub last: i64,
    pub digits: usize,
    /// The rate after the bar; 0 when there is none.
    pub fps: f64,
}

/// writtenNumber.
fn written(number: i64, digits: usize) -> String {
    if digits > 1 {
        format!("{number:0digits$}")
    } else {
        number.to_string()
    }
}

impl ImageSequence {
    pub fn count(&self) -> i64 {
        self.last - self.first + 1
    }

    pub fn file(&self, number: i64) -> String {
        format!("{}/{}{}{}", self.folder, self.prefix, written(number, self.digits), self.suffix)
    }

    /// The run's name, without a rate.
    pub fn name(&self) -> String {
        format!("{}/{}[{}-{}]{}", self.folder, self.prefix, written(self.first, self.digits), written(self.last, self.digits), self.suffix)
    }
}

fn run_of_digits(text: &str) -> bool {
    !text.is_empty() && text.len() <= 12 && text.bytes().all(|b| b.is_ascii_digit())
}

/// A dot and an extension of letters and digits at the end of `text`.
fn extension_after_dot(text: &str) -> bool {
    text.rsplit_once('.').is_some_and(|(_, e)| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// parseImageSequence: whether `path` names a run (with or without its
/// rate), and which.
pub fn parse_image_sequence(path: &str) -> Option<ImageSequence> {
    if !path.contains('[') {
        return None;
    }
    let mut name = path;
    let mut fps = 0.0;
    if let Some(bar) = name.rfind('|') {
        fps = name[bar + 1..].trim().parse::<f64>().ok()?;
        if !(fps > 0.0) || fps > 1000.0 {
            return None;
        }
        name = &name[..bar];
    }
    let slash = name.rfind(['/', '\\']);
    let file = &name[slash.map_or(0, |s| s + 1)..];
    let open = file.rfind('[')?;
    let close = open + file[open..].find(']')?;
    let (from, to) = file[open + 1..close].split_once('-')?;
    let tail = &file[close + 1..];
    if !run_of_digits(from) || !run_of_digits(to) || tail.contains(['[', ']']) || !extension_after_dot(tail) {
        return None;
    }
    let run = ImageSequence {
        folder: slash.map_or_else(|| ".".to_string(), |s| name[..s].replace('\\', "/")),
        prefix: file[..open].to_string(),
        suffix: tail.to_string(),
        first: from.parse().ok()?,
        last: to.parse().ok()?,
        // Written with leading zeros: padded to that many digits.
        digits: if from.len() > 1 && from.starts_with('0') { from.len() } else { 1 },
        fps,
    };
    if run.last < run.first || run.count() > 1_000_000 {
        return None;
    }
    Some(run)
}

pub fn is_image_sequence_name(path: &str) -> bool {
    parse_image_sequence(path).is_some()
}

/// "shot_v2_0001.png": what comes before its last number, the number as
/// written, and what comes after it.
fn numbered_name(name: &str) -> Option<(&str, &str, &str)> {
    if !extension_after_dot(name) {
        return None;
    }
    let stem = &name[..name.rfind('.')?];
    let end = stem.rfind(|c: char| c.is_ascii_digit())? + 1;
    let start = stem[..end].rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + stem[i..].chars().next().map_or(1, char::len_utf8));
    if end - start > 12 {
        return None;
    }
    Some((&name[..start], &name[start..end], &name[end..]))
}

/// The files of `folder`, by their names.
fn files_in(folder: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut names: Vec<String> = entries.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// runNumbers: the numbers of the pictures named `prefix` + a number +
/// `suffix` in `folder`, the number written as `digits` writes it.
fn run_numbers(folder: &str, prefix: &str, suffix: &str, digits: usize) -> Vec<i64> {
    let (prefix, suffix) = (prefix.to_lowercase(), suffix.to_lowercase());
    let mut numbers: Vec<i64> = files_in(folder)
        .iter()
        .filter_map(|name| {
            let lower = name.to_lowercase();
            let middle = lower.strip_prefix(&prefix)?.strip_suffix(&suffix)?;
            if !run_of_digits(middle) {
                return None;
            }
            let number: i64 = middle.parse().ok()?;
            (middle == written(number, digits)).then_some(number)
        })
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

/// imageSequenceOf: the run the numbered picture `file` is one of, and how
/// many of its pictures are there; none when the file has no number or is
/// the only picture of its run.
pub fn image_sequence_of(file: &str) -> Option<(String, usize)> {
    let full = std::path::absolute(file).ok()?;
    let name = full.file_name()?.to_string_lossy().into_owned();
    let (prefix, written_digits, suffix) = numbered_name(&name)?;
    let folder = full.parent()?.to_string_lossy().replace('\\', "/");
    let folder = folder.trim_end_matches('/').to_string();
    let mut digits = if written_digits.len() > 1 && written_digits.starts_with('0') { written_digits.len() } else { 1 };
    let mut numbers = run_numbers(&folder, prefix, suffix, digits);
    // 1005 of 0990 to 1010 is written without a zero, and its run is padded.
    if digits == 1 && written_digits.len() > 1 {
        let padded = run_numbers(&folder, prefix, suffix, written_digits.len());
        if padded.len() > numbers.len() {
            numbers = padded;
            digits = written_digits.len();
        }
    }
    if numbers.len() < 2 {
        return None;
    }
    let run = ImageSequence {
        folder,
        prefix: prefix.to_string(),
        suffix: suffix.to_string(),
        first: numbers[0],
        last: numbers[numbers.len() - 1],
        digits,
        fps: 0.0,
    };
    (run.count() <= 1_000_000).then(|| (run.name(), numbers.len()))
}

/// imageSequencesIn: every run of two or more pictures in `folder` (not in
/// its folders), the one of most pictures first.
pub fn image_sequences_in(folder: &str) -> Vec<String> {
    let kinds = crate::images::import_image_suffixes();
    let mut asked = std::collections::HashSet::new();
    let mut runs: Vec<(usize, String)> = Vec::new();
    let folder = folder.replace('\\', "/");
    let folder = folder.trim_end_matches('/');
    for name in files_in(folder) {
        let Some((prefix, digits, suffix)) = numbered_name(&name) else { continue };
        let kind = Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !kinds.contains(&kind.as_str()) {
            continue;
        }
        // Each run asked for once: by what is around its number, and how it is
        // padded.
        let key = format!("{}|{}", format!("{prefix}|{suffix}").to_lowercase(), if digits.starts_with('0') { digits.len() } else { 0 });
        if !asked.insert(key) {
            continue;
        }
        let Some((run, count)) = image_sequence_of(&format!("{folder}/{name}")) else { continue };
        if !runs.iter().any(|r| r.1 == run) {
            runs.push((count, run));
        }
    }
    runs.sort_by(|a, b| b.0.cmp(&a.0));
    runs.into_iter().map(|r| r.1).collect()
}

/// imageSequenceFiles: the pictures of a run that are there, in order.
pub fn image_sequence_files(path: &str) -> Vec<String> {
    let Some(run) = parse_image_sequence(path) else { return Vec::new() };
    run_numbers(&run.folder, &run.prefix, &run.suffix, run.digits).into_iter().filter(|n| (run.first..=run.last).contains(n)).map(|n| run.file(n)).collect()
}

/// footageFirstFile: the file of a footage to look for, show or reveal.
pub fn footage_first_file(path: &str) -> String {
    let Some(run) = parse_image_sequence(path) else { return path.to_string() };
    // Most runs start where they say; a folder is listed only when not.
    for number in run.first..=run.last.min(run.first + 7) {
        let file = run.file(number);
        if Path::new(&file).exists() {
            return file;
        }
    }
    image_sequence_files(path).into_iter().next().unwrap_or_else(|| run.file(run.first))
}

/// footageFileExists: for a run, any of its pictures.
pub fn footage_file_exists(path: &str) -> bool {
    Path::new(&footage_first_file(path)).is_file()
}

/// runPicture: premultiplied, 1/shrink the size.
fn run_picture(file: &str, shrink: u32) -> Picture {
    let Ok(read) = crate::images::read_image_file(file) else { return Picture::new(0, 0, Vec::new(), true) };
    let data = if read.premultiplied {
        let mut data = read.rgba;
        for p in data.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        data
    } else {
        crate::animated::premultiplied(&read.rgba)
    };
    let picture = Picture::new(read.width, read.height, data, true);
    if shrink > 1 {
        return crate::footage::resized_picture(&picture, 1.max(picture.width / shrink), 1.max(picture.height / shrink));
    }
    picture
}

enum Slot {
    Reading(JoinHandle<Picture>),
    Read(Picture),
}

struct Kept {
    number: i64,
    shrink: u32,
    slot: Slot,
    used: u64,
}

/// ImageSequenceFootage.
pub struct ImageSequenceFootage {
    run: ImageSequence,
    size: (u32, u32),
    fps: f64,
    shrink: u32,
    /// The numbers whose pictures are there, in order.
    there: Vec<i64>,
    kept: Vec<Kept>,
    clock: u64,
    last_index: i64,
}

impl ImageSequenceFootage {
    pub fn open(path: &str) -> Option<ImageSequenceFootage> {
        let run = parse_image_sequence(path)?;
        let there: Vec<i64> = run_numbers(&run.folder, &run.prefix, &run.suffix, run.digits).into_iter().filter(|n| (run.first..=run.last).contains(n)).collect();
        let first = run_picture(&run.file(*there.first()?), 1);
        if first.is_null() {
            return None;
        }
        let fps = if run.fps > 0.0 { run.fps } else { 30.0 };
        let size = (first.width, first.height);
        let kept = vec![Kept { number: there[0], shrink: 1, slot: Slot::Read(first), used: 0 }];
        Some(ImageSequenceFootage { run, size, fps, shrink: 1, there, kept, clock: 0, last_index: -1 })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn set_shrink(&mut self, divisor: u32) {
        self.shrink = divisor.clamp(1, 4);
    }

    /// The picture shown at a place in the run: its own, or where it is
    /// missing the one before it (the first there, before any).
    fn shown_number(&self, index: i64) -> i64 {
        let after = self.there.partition_point(|&n| n <= self.run.first + index);
        if after == 0 {
            self.there[0]
        } else {
            self.there[after - 1]
        }
    }

    /// Where `number` at this size is kept, asked for when it is not.
    fn ask(&mut self, number: i64) -> usize {
        self.clock += 1;
        if let Some(at) = self.kept.iter().position(|k| k.number == number && k.shrink == self.shrink) {
            self.kept[at].used = self.clock;
            return at;
        }
        let (file, by) = (self.run.file(number), self.shrink);
        let slot = Slot::Reading(std::thread::spawn(move || run_picture(&file, by)));
        self.kept.push(Kept { number, shrink: by, slot, used: self.clock });
        self.kept.len() - 1
    }

    /// No more than a few kept: the longest unused of those already read go.
    fn trim(&mut self) {
        while self.kept.len() > 8 {
            let done = |k: &Kept| match &k.slot {
                Slot::Read(_) => true,
                Slot::Reading(handle) => handle.is_finished(),
            };
            let oldest = self.kept.iter().enumerate().filter(|(_, k)| done(k)).min_by_key(|(_, k)| k.used).map(|(i, _)| i);
            let Some(oldest) = oldest else { break };
            self.kept.remove(oldest);
        }
    }

    fn picture(&mut self, index: i64) -> Picture {
        let number = self.shown_number(index);
        // Going on from one picture to the next, as playing and rendering do:
        // the next few read meanwhile, each on a thread of its own.
        let onward = self.last_index >= 0 && index > self.last_index && index - self.last_index <= 2;
        self.last_index = index;
        self.ask(number);
        if onward {
            for ahead in 1..=3 {
                if index + ahead < self.run.count() {
                    let next = self.shown_number(index + ahead);
                    self.ask(next);
                }
            }
        }
        self.trim();
        let at = self.ask(number);
        let kept = &mut self.kept[at];
        let picture = match std::mem::replace(&mut kept.slot, Slot::Read(Picture::new(0, 0, Vec::new(), true))) {
            Slot::Read(picture) => picture,
            Slot::Reading(handle) => handle.join().unwrap_or_else(|_| Picture::new(0, 0, Vec::new(), true)),
        };
        kept.slot = Slot::Read(Picture { data: Arc::clone(&picture.data), ..picture });
        picture
    }

    /// The picture on screen at `time` (100 ns), and when it starts and how
    /// long it lasts. Past the end, the last picture.
    pub fn frame(&mut self, time: i64) -> Shown {
        let wanted = ((time as f64 * self.fps / 1e7 + 1e-6).floor() as i64).max(0);
        let index = wanted.min(self.run.count() - 1);
        let from = (index as f64 * 1e7 / self.fps).round() as i64;
        let mut until = ((index + 1) as f64 * 1e7 / self.fps).round() as i64;
        // Past the end: the last picture, lasting past the time asked for.
        if until <= time {
            until = time + 1;
        }
        Shown { picture: self.picture(index), start: from, length: until - from }
    }

    /// Every picture from `from` on, in order; `picture` returning false stops.
    pub fn read_on(&mut self, from: i64, picture: &mut dyn FnMut(i64, &Picture) -> bool) -> bool {
        let count = self.run.count();
        let first = ((from as f64 * self.fps / 1e7 + 1e-6).floor() as i64).clamp(0, count - 1);
        for index in first..count {
            let start = (index as f64 * 1e7 / self.fps).round() as i64;
            if !picture(start, &self.picture(index)) {
                return true;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_runs() {
        let run = parse_image_sequence("D:/a/shot_[0001-0012].png|24").unwrap();
        assert_eq!((run.folder.as_str(), run.prefix.as_str(), run.suffix.as_str()), ("D:/a", "shot_", ".png"));
        assert_eq!((run.first, run.last, run.digits, run.fps), (1, 12, 4, 24.0));
        assert_eq!(run.file(7), "D:/a/shot_0007.png");
        assert_eq!(run.name(), "D:/a/shot_[0001-0012].png");
        for no in ["D:/a/shot_0001.png", "D:/a/shot_[12-3].png", "D:/a/shot_[1-3]", "x_[1-3].png|0", "x_[1-3].png|fast", "[1-2]/x.png"] {
            assert!(parse_image_sequence(no).is_none(), "{no}");
        }
        assert_eq!(numbered_name("shot_v2_0001.png"), Some(("shot_v2_", "0001", ".png")));
        assert_eq!(numbered_name("12.mp4"), Some(("", "12", ".mp4")));
        assert_eq!(numbered_name("notes.png"), None);
        assert_eq!(numbered_name("v2.001"), Some(("v", "2", ".001")));
    }

    #[test]
    fn a_folder_of_pictures() {
        let folder = std::env::temp_dir().join(format!("wavy-sequence-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let pad = folder.to_string_lossy().replace('\\', "/");
        for n in [998, 999, 1000, 1001] {
            let file = format!("{pad}/pad_{n:04}.png");
            let shade = (n - 990) as u8;
            image::save_buffer(file, &[shade, 0, 0, 255].repeat(8), 4, 2, image::ColorType::Rgba8).unwrap();
        }
        let run = format!("{pad}/pad_[0998-1001].png");
        assert_eq!(image_sequence_of(&format!("{pad}/pad_1000.png")), Some((run.clone(), 4)));
        assert_eq!(image_sequences_in(&pad), [run.clone()]);
        assert_eq!(image_sequence_files(&run).len(), 4);
        std::fs::remove_file(format!("{pad}/pad_0999.png")).unwrap();
        let mut footage = ImageSequenceFootage::open(&format!("{run}|10")).unwrap();
        assert_eq!(footage.size(), (4, 2));
        let red = |footage: &mut ImageSequenceFootage, time: i64| {
            let shown = footage.frame(time);
            (shown.picture.data[2], shown.start, shown.length)
        };
        assert_eq!(red(&mut footage, 0), (8, 0, 1_000_000));
        // The missing one holds the one before it.
        assert_eq!(red(&mut footage, 1_000_000), (8, 1_000_000, 1_000_000));
        assert_eq!(red(&mut footage, 2_000_000), (10, 2_000_000, 1_000_000));
        // Past the end: the last, lasting past the time asked for.
        assert_eq!(red(&mut footage, 9_000_000), (11, 3_000_000, 6_000_001));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
