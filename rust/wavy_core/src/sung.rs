//! Sung (character_animation.h's addSungSweep, lyric_motion.cpp's sungShares
//! and sungPieceStarts) and Layer > Karaoke from Markers: a colour running
//! along a text as it is sung, the way a karaoke line fills.

use unicode_segmentation::UnicodeSegmentation;
use crate::edit;
use crate::keys;
use crate::project::{text_animation_curve, Json, Layer, Property, Scene, Wtf8};

/// A word (or letter) and when it begins: seconds into the line, and the
/// text position (a byte offset) where it starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SungMark {
    pub seconds: f64,
    pub at: usize,
}

/// textLettersBefore: how many letters of `text` come before position `at`,
/// as a Text Animation counts them: a letter with its marks is one, spaces
/// and line breaks none.
pub fn letters_before(text: &str, at: usize) -> usize {
    let mut letters = 0;
    for (start, grapheme) in text.grapheme_indices(true) {
        if start + grapheme.len() > at {
            break;
        }
        if !grapheme.trim().is_empty() {
            letters += 1;
        }
    }
    letters
}

/// sungPieceStarts: where each word of `text` begins -- or, with `letters`,
/// each letter.
pub fn piece_starts(text: &str, letters: bool) -> Vec<usize> {
    let (mut words, mut each) = (Vec::new(), Vec::new());
    let mut in_word = false;
    for (start, grapheme) in text.grapheme_indices(true) {
        let blank = grapheme.trim().is_empty();
        if !blank {
            each.push(start);
            if !in_word {
                words.push(start);
            }
        }
        in_word = !blank;
    }
    if letters {
        each
    } else {
        words
    }
}

/// sungShares: (a time in seconds, how much of the text is sung by then, 0 to
/// 100) from the marks, in time order; the words after the last mark take as
/// long as a letter has taken so far, by the line's `end`. Empty when it
/// cannot be told.
pub fn shares(text: &str, mut marks: Vec<SungMark>, start: f64, end: f64) -> Vec<(f64, f64)> {
    let mut keys: Vec<(f64, f64)> = Vec::new();
    let total = letters_before(text, text.len());
    if total < 1 || marks.is_empty() {
        return keys;
    }
    // A first word with no time of its own is sung as the line begins.
    if marks[0].at > 0 && start >= 0.0 && start < marks[0].seconds {
        marks.insert(0, SungMark { seconds: start, at: 0 });
    }
    for mark in &marks {
        let share = 100.0 * letters_before(text, mark.at) as f64 / total as f64;
        if let Some(last) = keys.last_mut() {
            if mark.seconds <= last.0 + 1e-9 {
                // Two times at one moment: the singing is where the later one says.
                if mark.seconds >= last.0 - 1e-9 && share > last.1 {
                    last.1 = share;
                }
                continue;
            }
            if share < last.1 {
                continue;
            }
        }
        keys.push((mark.seconds, share));
    }
    // The words after the last time take as long a letter has taken so far.
    let (first, last) = (keys[0], keys[keys.len() - 1]);
    if last.1 < 100.0 - 1e-9 {
        let sung = (last.1 - first.1) / 100.0 * total as f64;
        let pace = (if sung > 0.5 { (last.0 - first.0) / sung } else { 0.2 }).clamp(0.04, 0.6);
        let mut finish = last.0 + (100.0 - last.1) / 100.0 * total as f64 * pace;
        if end > last.0 {
            finish = finish.min(end);
        }
        keys.push((finish, 100.0));
    }
    if keys.len() < 2 {
        keys.clear();
    }
    keys
}

/// addSungSweep: the Sung animation of `l` -- its Range End keyed to `keys`
/// (a frame of the layer's own, how much of the text is sung by then), run
/// straight between, so each letter takes `colour` while it is sung. Its In
/// and Out are held flat and it moves nothing. A text with an animation named
/// "Sung" has that one's keys replaced, its colour and the rest kept;
/// otherwise a new one goes at the bottom of the stack (the animation being
/// edited staying so) -- on a text with none, it is the first. Its uid; None
/// with fewer than two keys or no letters.
pub fn add_sweep(l: &mut Layer, keys_given: &[(f64, f64)], colour: &str) -> Option<Wtf8> {
    if keys_given.len() < 2 || letters_before(&l.text.to_string(), l.text.to_string().len()) < 1 {
        return None;
    }
    let existing = edit::text_animator_list(l, true).into_iter().find(|(_, settings)| settings.text("name").to_string() == "Sung").map(|(uid, _)| uid);
    let uid = if let Some(uid) = existing {
        edit::set_text_animator_off(l, &uid, false);
        uid
    } else {
        let uid;
        if l.character_animation.members().is_empty() {
            uid = Wtf8::from("1");
            l.character_animation.insert("enabled", Json::Bool(true));
            l.p[crate::project::slot::STRENGTH_IN] = Property::default();
            l.p[crate::project::slot::STRENGTH_OUT] = Property::default();
        } else {
            let before = l.character_animation.clone();
            // A stack switched off as a whole stays off: each of its own is.
            if !before.bool_or("enabled", false) {
                for other in edit::text_animator_order(&before) {
                    edit::set_text_animator_off(l, &other, true);
                }
            }
            let edited = edit::text_animator_uid(&before);
            uid = edit::add_text_animator(l);
            edit::select_text_animator(l, &edited);
            if let Some(at) = l.find_extra(&text_animation_curve(&uid, "In")) {
                if let Some(curve) = l.at_mut(at) {
                    *curve = Property::default();
                }
            }
        }
        for (key, value) in [
            ("name", Json::String(Wtf8::from("Sung"))),
            ("y", Json::Integer(0)),
            ("opacity", Json::Integer(100)),
            ("colorAmount", Json::Integer(100)),
            ("fillColor", Json::String(Wtf8::from(colour))),
        ] {
            edit::set_text_animator_setting(l, &uid, key, Some(value));
        }
        uid
    };
    let at = l.add_extra(&text_animation_curve(&uid, "Range End"), 100.0);
    let sweep = l.at_mut(at)?;
    *sweep = Property::with_base(100.0);
    sweep.keys.edit(|list| {
        for &(when, share) in keys_given {
            keys::set(list, when, share.clamp(0.0, 100.0));
        }
        for k in list.keys_mut() {
            k.ease = keys::ease_by_name("linear");
            k.custom = false;
        }
    });
    Some(uid)
}

/// The times (frames of the Main) a text's markers give: its own, counted
/// from where its source begins, or else the Main's within its time, beats
/// left out.
fn moments_of(scene: &Scene, l: &Layer) -> Vec<f64> {
    let fps = scene.fps.max(1) as f64;
    let source_start = l.start - l.source_offset_ms * fps / 1000.0;
    let mut moments: Vec<f64> = match l.extra.get("markers") {
        Some(Json::Array(list)) => list.iter().filter_map(Json::as_object).map(|o| (source_start + o.double_or("frame", 0.0) - l.start) / fps).collect(),
        _ => Vec::new(),
    };
    if moments.len() < 2 {
        moments = scene.markers.iter().filter(|m| !m.beat && m.frame >= l.start - 1e-9 && m.frame <= l.start + l.duration + 1e-9).map(|m| (m.frame - l.start) / fps).collect();
    }
    moments.sort_by(f64::total_cmp);
    moments.dedup_by(|a, b| (*a - *b).abs() == 0.0);
    moments
}

/// Layer > Karaoke from Markers (karaokeFromMarkersCore): each text layer's
/// markers say when its words are sung -- one as each word begins and one
/// more where the last one ends -- and its Sung animation colours them in
/// that time. More markers than that and the text is sung letter by letter,
/// the way a line written without spaces is tapped in. Words past the last
/// marker run on at the pace of the ones before. How many texts were timed;
/// `scene` is left alone when none was.
pub fn karaoke_from_markers(scene: &mut Scene, layers: &[usize]) -> usize {
    let fps = scene.fps.max(1) as f64;
    let mut timed: Vec<(usize, Vec<(f64, f64)>)> = Vec::new();
    for &index in layers {
        let Some(l) = scene.layers.get(index) else { continue };
        if l.kind != "text" {
            continue;
        }
        let moments = moments_of(scene, l);
        if moments.len() < 2 {
            continue;
        }
        let text = l.text.to_string();
        let mut pieces = piece_starts(&text, false);
        if moments.len() > pieces.len() + 1 {
            pieces = piece_starts(&text, true);
        }
        if pieces.is_empty() {
            continue;
        }
        let marks: Vec<SungMark> = moments.iter().take(pieces.len() + 1).enumerate().map(|(i, &seconds)| SungMark { seconds, at: pieces.get(i).copied().unwrap_or(text.len()) }).collect();
        let mut keys = shares(&text, marks, moments[0], l.duration / fps);
        for k in keys.iter_mut() {
            k.0 = (k.0 * fps).round();
        }
        if keys.len() >= 2 {
            timed.push((index, keys));
        }
    }
    for (index, keys) in &timed {
        add_sweep(std::sync::Arc::make_mut(&mut scene.layers[*index]), keys, "#ff7fae");
    }
    timed.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use crate::project::Marker;

    fn text(words: &str, start: f64, duration: f64, markers: &[f64]) -> Layer {
        let mut l = Layer::new();
        l.kind = "text".into();
        l.text = words.into();
        l.name = words.into();
        l.start = start;
        l.duration = duration;
        if !markers.is_empty() {
            let list = markers
                .iter()
                .map(|&f| {
                    let mut o = crate::project::Object::new();
                    o.insert("frame", Json::Double(f));
                    Json::Object(o)
                })
                .collect();
            l.extra.insert("markers", Json::Array(list));
        }
        l
    }

    fn sung_ends(l: &Layer) -> String {
        let Some((uid, _)) = edit::text_animator_list(l, true).into_iter().find(|(_, s)| s.text("name").to_string() == "Sung") else { return String::new() };
        let at = l.find_extra(&text_animation_curve(&uid, "Range End")).expect("a Range End");
        l.at(at).unwrap().keys.keys().iter().map(|k| format!("{}:{:.1}", k.frame, k.value)).collect::<Vec<_>>().join(" ")
    }

    fn scene_of(layers: Vec<Layer>) -> Scene {
        let mut s = Scene { width: 640, height: 360, fps: 30, frames: 120, ..Scene::default() };
        s.layers = layers.into_iter().map(Arc::new).collect();
        s
    }

    #[test]
    fn letters_and_pieces_are_counted_the_way_the_animation_counts() {
        assert_eq!(letters_before("Sing it now", 11), 9);
        assert_eq!(letters_before("Sing it now", 5), 4);
        assert_eq!(piece_starts("Sing it now", false), vec![0, 5, 8]);
        assert_eq!(piece_starts("Sing it", true), vec![0, 1, 2, 3, 5, 6]);
    }

    /// The C++ test's own cases: a marker as each word begins and one where the
    /// last ends; more than that, letter by letter.
    #[test]
    fn each_word_is_timed_at_its_marker_and_letters_when_there_are_more() {
        let mut s = scene_of(vec![
            text("Sing it now", 0.0, 90.0, &[40.0, 10.0, 20.0, 30.0]),
            text("Sunshine", 0.0, 90.0, &[0.0, 5.0, 10.0, 15.0, 20.0]),
            text("Unmarked", 0.0, 90.0, &[]),
        ]);
        assert_eq!(karaoke_from_markers(&mut s, &[2]), 0);
        assert_eq!(karaoke_from_markers(&mut s, &[0, 1, 2]), 2);
        assert_eq!(sung_ends(&s.layers[0]), "10:0.0 20:44.4 30:66.7 40:100.0");
        assert_eq!(sung_ends(&s.layers[1]), "0:0.0 5:12.5 10:25.0 15:37.5 20:50.0 40:100.0");
        assert_eq!(s.layers[0].character_animation.text("name").to_string(), "Sung");
        assert_eq!(edit::text_animator_list(&s.layers[0], true).len(), 1);
        // Timed again: the same Sung animation takes the new times and keeps its colour.
        edit::set_text_animator_setting(Arc::make_mut(&mut s.layers[0]), &Wtf8::from("1"), "fillColor", Some(Json::String("#00ff00".into())));
        let again = text("", 0.0, 0.0, &[40.0, 10.0, 20.0, 25.0]).extra.get("markers").unwrap().clone();
        Arc::make_mut(&mut s.layers[0]).extra.insert("markers", again);
        assert_eq!(karaoke_from_markers(&mut s, &[0]), 1);
        assert_eq!(sung_ends(&s.layers[0]), "10:0.0 20:44.4 25:66.7 40:100.0");
        assert_eq!(edit::text_animator_list(&s.layers[0], true).len(), 1);
        assert_eq!(s.layers[0].character_animation.text("fillColor").to_string(), "#00ff00");
    }

    #[test]
    fn a_text_with_no_markers_takes_the_mains_within_its_time_beats_left_out() {
        let mut s = scene_of(vec![text("Sing it now", 0.0, 90.0, &[])]);
        s.markers = vec![Marker { frame: 5.0, beat: true, ..Marker::default() }, Marker { frame: 12.0, ..Marker::default() }, Marker { frame: 24.0, ..Marker::default() }];
        assert_eq!(karaoke_from_markers(&mut s, &[0]), 1);
        assert_eq!(sung_ends(&s.layers[0]), "12:0.0 24:44.4 39:100.0");
    }
}
