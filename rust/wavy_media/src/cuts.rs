//! Find Cuts in Footage (scene_cuts.cpp): where footage cuts from one shot to
//! the next -- its picture changing all at once, far more than the pictures
//! round it change -- found by reading every picture small. A flash (one
//! picture unlike those either side of it, while they are alike) is no cut,
//! and two cuts are never nearer than a fifth of a second: the stronger is
//! kept.

use std::path::Path;

use crate::sequence::parse_image_sequence;
use crate::Picture;

const WIDE: usize = 64;
const TALL: usize = 36;

/// A picture small: its pixels, and how its brightness spreads in each colour.
struct Thumb {
    rgb: Vec<u8>,
    /// 16 steps a colour, each colour's adding to 1.
    spread: [f32; 48],
}

/// Which source pixels a small one covers along one side, and how much of
/// each.
fn covers(from: usize, to: usize) -> Vec<Vec<(usize, f64)>> {
    let scale = from as f64 / to as f64;
    (0..to)
        .map(|i| {
            let (low, high) = (i as f64 * scale, (i + 1) as f64 * scale);
            (low.floor() as usize..(high.ceil() as usize).min(from))
                .map(|p| (p, (high.min(p as f64 + 1.0) - low.max(p as f64)).max(0.0)))
                .collect()
        })
        .collect()
}

fn thumb_of(picture: &Picture) -> Thumb {
    let (w, h) = (picture.width as usize, picture.height as usize);
    let (across, down) = (covers(w, WIDE), covers(h, TALL));
    let mut t = Thumb { rgb: Vec::with_capacity(WIDE * TALL * 3), spread: [0.0; 48] };
    for rows in &down {
        for columns in &across {
            let (mut sum, mut weight) = ([0.0f64; 3], 0.0);
            for &(y, wy) in rows {
                for &(x, wx) in columns {
                    let at = (y * w + x) * 4;
                    let part = wx * wy;
                    for c in 0..3 {
                        // Red, green, blue out of BGRA.
                        sum[c] += f64::from(picture.data[at + 2 - c]) * part;
                    }
                    weight += part;
                }
            }
            for (c, total) in sum.iter().enumerate() {
                let v = (total / weight.max(1e-9)).round().clamp(0.0, 255.0) as u8;
                t.rgb.push(v);
                t.spread[c * 16 + usize::from(v >> 4)] += 1.0;
            }
        }
    }
    for v in &mut t.spread {
        *v /= (WIDE * TALL) as f32;
    }
    t
}

/// How unlike two pictures are, 0 (alike) to 1: their pixels, and how their
/// colours spread, half each -- a pan moves the pixels but keeps the spread, a
/// new shot changes both.
fn unlike(a: &Thumb, b: &Thumb) -> f64 {
    let pixels: f64 = a.rgb.iter().zip(&b.rgb).map(|(&x, &y)| f64::from((i32::from(x) - i32::from(y)).abs())).sum::<f64>() / (255.0 * a.rgb.len() as f64);
    // Each colour's differences add up to 2 at most.
    let spread: f64 = a.spread.iter().zip(&b.spread).map(|(&x, &y)| (f64::from(x) - f64::from(y)).abs()).sum::<f64>() / 6.0;
    (pixels + spread) / 2.0
}

#[derive(Debug, Default)]
pub struct FootageCuts {
    /// Each new shot's first picture, in 100 ns from the footage's start.
    pub times: Vec<i64>,
    /// How many pictures were read.
    pub pictures: usize,
}

/// findFootageCuts: `source` as footage_source gives it. `sensitivity`
/// 1..100: higher finds softer cuts. `progress` gets 0..1 and stops the
/// reading by answering false. Err says why the footage was not read through
/// ("Stopped." when stopped).
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub fn find_footage_cuts(source: &str, duration_ms: f64, sensitivity: f64, progress: &mut dyn FnMut(f64) -> bool) -> Result<FootageCuts, String> {
    let path = parse_image_sequence(source).map_or_else(|| source.to_string(), |run| run.name());
    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut times: Vec<i64> = Vec::new();
    // step[i]: how unlike picture i is to picture i - 1 (0 for the first).
    let mut step: Vec<f64> = Vec::new();
    // across[i]: how unlike pictures i - 1 and i + 1 are (1 where there is no
    // such pair).
    let mut across: Vec<f64> = Vec::new();
    let (mut before, mut last): (Option<Thumb>, Option<Thumb>) = (None, None);
    let mut stopped = false;
    let mut media = crate::native::Media::new()?;
    // A quarter of its size where the card decodes: read back a sixteenth.
    media.set_shrink(4);
    let read = media.read_video(source, 0, &mut |at, picture| {
        if picture.is_null() {
            return true;
        }
        let now = thumb_of(picture);
        times.push(at);
        step.push(last.as_ref().map_or(0.0, |l| unlike(l, &now)));
        across.push(1.0);
        if let Some(b) = &before {
            let k = across.len() - 2;
            across[k] = unlike(b, &now);
        }
        before = last.take();
        last = Some(now);
        if !progress(if duration_ms > 0.0 { (at as f64 / (duration_ms * 1e4)).clamp(0.0, 1.0) } else { 0.0 }) {
            stopped = true;
            return false;
        }
        true
    })?;
    if stopped {
        return Err("Stopped.".into());
    }
    if !read && times.is_empty() {
        return Err(format!("{name} could not be read."));
    }
    let mut out = FootageCuts { times: Vec::new(), pictures: times.len() };
    let n = step.len();
    if n < 2 {
        return Ok(out);
    }
    // Higher sensitivity: a smaller change is enough.
    let least = 0.40 - 0.30 * (sensitivity.clamp(1.0, 100.0) / 100.0);
    let picture_length = (times[n - 1] - times[0]) as f64 / (n - 1) as f64;
    // A fifth of a second.
    let fewest = 2.max((2e6 / picture_length.max(1.0)).round() as usize);
    // A flash: one picture unlike the ones either side of it, while they are
    // alike.
    let flash = |k: usize| k >= 1 && k + 1 < n && step[k] >= least && step[k + 1] >= least && across[k] < least / 2.0;
    let mut kept: Vec<usize> = Vec::new();
    for i in 1..n {
        let here = step[i];
        if here < least || flash(i) || flash(i - 1) {
            continue;
        }
        // How much the pictures round it change: a cut stands far above that.
        let near: Vec<f64> = (i.saturating_sub(6).max(1)..=(i + 6).min(n - 1)).filter(|&k| k.abs_diff(i) > 1).map(|k| step[k]).collect();
        let usual = if near.is_empty() { 0.0 } else { near.iter().sum::<f64>() / near.len() as f64 };
        if here < 3.0 * usual + 0.02 {
            continue;
        }
        match kept.last_mut() {
            Some(before) if i - *before < fewest => {
                if step[i] > step[*before] {
                    *before = i;
                }
            }
            _ => kept.push(i),
        }
    }
    out.times = kept.iter().map(|&i| times[i]).collect();
    Ok(out)
}

#[cfg(all(test, any(windows, target_vendor = "apple", target_os = "android")))]
mod tests {
    //! The Qt program's own check: two cuts found, the flash none.
    use super::*;
    use crate::native::Media;

    #[test]
    fn the_cuts_where_the_shots_change() {
        let file = std::env::temp_dir().join(format!("wavy-cuts-{}.mp4", std::process::id()));
        let movie = file.to_string_lossy().replace('\\', "/");
        let mut media = Media::new().unwrap();
        media.begin_movie(&movie, 160, 96, 30, 2_000_000, false).unwrap();
        for k in 0..60i32 {
            let mut bgra = vec![0u8; 160 * 96 * 4];
            for y in 0..96i32 {
                for x in 0..160i32 {
                    // Red, green, blue.
                    let c: [u8; 3] = if k < 20 {
                        let (dx, dy) = (x - (30 + k * 4), y - 48);
                        if dx * dx + dy * dy <= 14 * 14 {
                            [240, 220, 60]
                        } else {
                            [30, 60, 170]
                        }
                    } else if k < 35 {
                        let left = 10 + (k - 20) * 3;
                        if (left..left + 40).contains(&x) && (20..70).contains(&y) {
                            [60, 20, 10]
                        } else {
                            [200, 70, 40]
                        }
                    } else if k == 47 {
                        [255, 255, 255]
                    } else if ((k - 35) * 3..(k - 35) * 3 + 10).contains(&y) {
                        [180, 230, 190]
                    } else {
                        [40, 160, 80]
                    };
                    let at = ((y * 160 + x) * 4) as usize;
                    bgra[at..at + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
                }
            }
            media.write_frame(&bgra, 160, 96, i64::from(k), 30).unwrap();
        }
        media.finish_movie().unwrap();
        let found = find_footage_cuts(&movie, 2000.0, 50.0, &mut |_| true).unwrap();
        let at: Vec<f64> = found.times.iter().map(|&t| (t as f64 * 30.0 / 1e7).round()).collect();
        assert_eq!((found.pictures, at), (60, vec![20.0, 35.0]));
        let mut calls = 0;
        let stopped = find_footage_cuts(&movie, 2000.0, 50.0, &mut |_| {
            calls += 1;
            calls < 5
        });
        assert_eq!((stopped.err().as_deref(), calls), (Some("Stopped."), 5));
        let _ = std::fs::remove_file(file);
    }
}
