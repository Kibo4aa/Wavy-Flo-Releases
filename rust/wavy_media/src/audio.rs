//! An export's soundtrack (render_export.cpp's mix and wavHeader): every
//! sounding layer's sound, decoded once to a file of its own, summed at
//! 48 kHz in stereo and held to 16 bits.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Scene};

use crate::footage::add_remapped_sound;
use crate::soundfx::{add_straight_sound, has_sound_effects, SoundEffectsRun};
use crate::Error;

/// A layer's sound, decoded: 16-bit stereo at 48 kHz in `pcm`. A remapped
/// one is read along its curve, from anywhere in the footage, so it is
/// held whole in memory.
pub struct Track {
    pub li: usize,
    pub pcm: File,
    pub whole: Option<Vec<i16>>,
    /// Its Sound Effects, going from one frame's samples into the next.
    pub effects: SoundEffectsRun,
}

/// qRound64.
fn round64(d: f64) -> i64 {
    if d >= 0.0 {
        (d + 0.5) as i64
    } else {
        (d - 0.5) as i64
    }
}

/// Audio Levels as a gain (engine.cpp's audioLevelsGain): -96 dB and below,
/// or no number at all, is silence; at most +24 dB.
pub fn levels_gain(decibels: f64) -> f64 {
    if !(decibels > -96.0) {
        return 0.0;
    }
    10f64.powf(if decibels > 24.0 { 24.0 } else { decibels } / 20.0)
}

/// What layer `li`'s Audio Levels make of each of `count` samples from
/// composition sample `first` (engine.cpp's layerAudioGains); None where it
/// stands at 0 dB throughout.
pub fn layer_gains(scene: &Scene, frames: &Frames, li: usize, first: i64, count: i64) -> Option<Vec<f64>> {
    let l = &scene.layers[li];
    let levels = &l.p[slot::AUDIO_LEVELS];
    if count <= 0 || (!levels.has_expression() && levels.keys.is_empty() && levels.base == 0.0) {
        return None;
    }
    let at = |frame: f64| levels_gain(frames.value(li, slot::AUDIO_LEVELS as i32, frame - l.start));
    if !levels.varies() {
        let still = levels_gain(frames.value(li, slot::AUDIO_LEVELS as i32, 0.0));
        return Some(vec![still; count as usize]);
    }
    // The levels at each whole frame the samples fall between, eased linearly:
    // a value a frame alone would step, and a fade would be heard to.
    let per_sample = f64::from(scene.fps.max(1)) / 48000.0; // frames a sample lasts
    let mut gains = Vec::with_capacity(count as usize);
    let (mut have, mut whole, mut from, mut to) = (false, 0i64, 0.0f64, 0.0f64);
    for n in 0..count {
        let frame = (first + n) as f64 * per_sample;
        let here = frame.floor() as i64;
        if !have || here != whole {
            from = if have && here == whole + 1 { to } else { at(here as f64) };
            to = at((here + 1) as f64);
            whole = here;
            have = true;
        }
        gains.push(from + (to - from) * (frame - here as f64));
    }
    Some(gains)
}

/// A layer's own samples `own` added into the mix at its gains.
pub fn add_at_gains(own: &[i64], gains: &[f64], sum: &mut [i64]) {
    for ((pair, own), gain) in sum.chunks_exact_mut(2).zip(own.chunks_exact(2)).zip(gains) {
        // std::llround: halves away from nought.
        pair[0] += (own[0] as f64 * gain).round() as i64;
        pair[1] += (own[1] as f64 * gain).round() as i64;
    }
}

/// A track's own sound over `count` samples from composition sample `first`,
/// added into `into`: along its Time Remap curve, or straight from its cache.
#[allow(clippy::too_many_arguments)]
fn read_track(pcm: &mut File, whole: Option<&[i16]>, scene: &Scene, frames: &Frames, li: usize, first: i64, count: i64, into: &mut [i64]) -> Result<(), Error> {
    let fps = scene.fps.max(1);
    let l = &scene.layers[li];
    if l.time_remap {
        // Slowed, sped up, run backwards or held with the picture.
        if let Some(whole) = whole {
            add_remapped_sound(whole, l, frames, li, fps, first, count, into);
        }
        return Ok(());
    }
    let start = round64(l.start * 48000.0 / f64::from(fps));
    let stop = round64((l.start + l.duration) * 48000.0 / f64::from(fps));
    let (begin, end) = (first.max(start), (first + count).min(stop));
    if begin >= end {
        return Ok(());
    }
    let offset = round64(l.source_offset_ms * 48.0) + (begin - start);
    if offset < 0 || pcm.seek(SeekFrom::Start(offset as u64 * 4)).is_err() {
        return Err("Cannot seek audio cache".into());
    }
    let mut bytes = Vec::with_capacity((end - begin) as usize * 4);
    pcm.take((end - begin) as u64 * 4).read_to_end(&mut bytes).map_err(|_| "Cannot seek audio cache".to_string())?;
    let at = (begin - first) as usize * 2;
    for (n, pair) in bytes.chunks_exact(2).enumerate() {
        into[at + n] += i64::from(i16::from_le_bytes([pair[0], pair[1]]));
    }
    Ok(())
}

/// Samples [first, first + count) of the Main's sound, interleaved stereo
/// 16-bit little end first.
pub fn mix(tracks: &mut [Track], scene: &Scene, frames: &Frames, first: i64, count: i64) -> Result<Vec<u8>, Error> {
    let fps = scene.fps.max(1);
    let mut sum = vec![0i64; count.max(0) as usize * 2];
    let mut own = Vec::new();
    for track in tracks.iter_mut() {
        // Audio Levels: a layer not at 0 dB throughout is read on its own
        // first, then added in at its gain, a sample at a time.
        let gains = layer_gains(scene, frames, track.li, first, count);
        if gains.is_some() {
            own.clear();
            own.resize(sum.len(), 0i64);
        }
        let into: &mut [i64] = if gains.is_some() { &mut own } else { &mut sum };
        let l = &scene.layers[track.li];
        let Track { li, pcm, whole, effects } = track;
        let (li, whole) = (*li, whole.as_deref());
        if has_sound_effects(l) {
            // Through its Sound Effects, going on from the last frame's samples.
            let mut failed = None;
            let mut dry = |from: i64, n: i64, buffer: &mut [i64]| {
                if let Err(e) = read_track(pcm, whole, scene, frames, li, from, n, buffer) {
                    failed = Some(e);
                }
            };
            effects.add(l, fps, first, count, &mut dry, into, 48000 * 8);
            if let Some(e) = failed {
                return Err(e);
            }
        } else {
            read_track(pcm, whole, scene, frames, li, first, count, into)?;
        }
        if let Some(gains) = gains {
            add_at_gains(&own, &gains, &mut sum);
        }
    }
    let mut result = vec![0u8; sum.len() * 2];
    for (out, v) in result.chunks_exact_mut(2).zip(&sum) {
        out.copy_from_slice(&((*v).clamp(-32768, 32767) as i16).to_le_bytes());
    }
    Ok(result)
}

/// The same sum from sounds held in memory (the preview's): `tracks` are
/// layers by place with their whole sound, `runs` their Sound Effects carried
/// from one read to the next. Samples [first, first + count), interleaved
/// stereo, held to 16 bits. A run started afresh is fed up to `prime` samples
/// of what came before.
pub fn mix_samples(tracks: &[(usize, &[i16])], runs: &mut Vec<SoundEffectsRun>, scene: &Scene, frames: &Frames, first: i64, count: i64, prime: i64) -> Vec<i16> {
    let fps = scene.fps.max(1);
    let mut sum = vec![0i64; count.max(0) as usize * 2];
    let mut own = Vec::new();
    runs.resize_with(tracks.len(), SoundEffectsRun::default);
    for (&(li, pcm), effects) in tracks.iter().zip(runs.iter_mut()) {
        let gains = layer_gains(scene, frames, li, first, count);
        if gains.is_some() {
            own.clear();
            own.resize(sum.len(), 0i64);
        }
        let into: &mut [i64] = if gains.is_some() { &mut own } else { &mut sum };
        let l = &scene.layers[li];
        let mut dry = |from: i64, n: i64, buffer: &mut [i64]| {
            if l.time_remap {
                add_remapped_sound(pcm, l, frames, li, fps, from, n, buffer);
            } else {
                add_straight_sound(pcm, l, fps, from, n, buffer);
            }
        };
        if has_sound_effects(l) {
            // Carried on from the last read, or started afresh after a jump.
            effects.add(l, fps, first, count, &mut dry, into, prime);
        } else {
            dry(first, count, into);
        }
        if let Some(gains) = gains {
            add_at_gains(&own, &gains, &mut sum);
        }
    }
    sum.into_iter().map(|v| v.clamp(-32768, 32767) as i16).collect()
}

/// A WAV file's head for `bytes` of 16-bit stereo at 48 kHz.
pub fn wav_header(file: &mut dyn Write, bytes: u32) -> Result<(), Error> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(bytes.wrapping_add(36)).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&48000u32.to_le_bytes());
    h.extend_from_slice(&192000u32.to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&bytes.to_le_bytes());
    file.write_all(&h).map_err(|_| "Cannot write WAV header".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_head() {
        let mut h = Vec::new();
        wav_header(&mut h, 192000).unwrap();
        assert_eq!(h.len(), 44);
        assert_eq!(&h[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes([h[4], h[5], h[6], h[7]]), 192036);
        assert_eq!(&h[36..40], b"data");
    }

    /// The numbers the Qt program checks its Audio Levels with.
    #[test]
    fn audio_levels_in_decibels() {
        assert_eq!(levels_gain(0.0), 1.0);
        assert!((levels_gain(-20.0 * 2f64.log10()) - 0.5).abs() < 1e-12);
        assert_eq!((levels_gain(-96.0), levels_gain(-200.0), levels_gain(f64::NAN)), (0.0, 0.0, 0.0));
        assert!((levels_gain(40.0) - 10f64.powf(24.0 / 20.0)).abs() < 1e-9);
    }

    #[test]
    fn a_layer_is_mixed_at_its_levels() {
        let mut scene = Scene { fps: 30, ..Scene::default() };
        let mut l = wavy_core::project::Layer::new();
        l.kind = "audio".into();
        l.start = 0.0;
        l.duration = 300.0;
        scene.layers.push(std::sync::Arc::new(l));
        let pcm = vec![1000i16; 48000 * 2];
        let heard = |scene: &Scene| mix_samples(&[(0, &pcm)], &mut Vec::new(), scene, &Frames::new(scene), 0, 3200, 0);
        assert!(heard(&scene).iter().all(|&v| v == 1000), "0 dB leaves it as it was");
        std::sync::Arc::make_mut(&mut scene.layers[0]).p[slot::AUDIO_LEVELS].base = -20.0 * 2f64.log10();
        assert!(heard(&scene).iter().all(|&v| v == 500));
        // Keyed from silence up to full over two frames: eased sample by sample.
        std::sync::Arc::make_mut(&mut scene.layers[0]).p[slot::AUDIO_LEVELS].keys =
            wavy_core::project::KeyList::from_keys(&[
                wavy_core::keys::Key { frame: 0.0, value: -96.0, ..Default::default() },
                wavy_core::keys::Key { frame: 2.0, value: 0.0, ..Default::default() },
            ]);
        // 4,800 samples: a whole frame past the second key.
        let faded = mix_samples(&[(0, &pcm)], &mut Vec::new(), &scene, &Frames::new(&scene), 0, 4800, 0);
        assert_eq!(faded[0], 0, "silent at the first sample");
        assert!(faded.chunks_exact(2).zip(faded.chunks_exact(2).skip(1)).all(|(a, b)| a[0] <= b[0]), "never falls");
        assert_eq!(faded[faded.len() - 1], 1000, "full after the second key");
    }

    #[test]
    fn held_to_sixteen_bits() {
        let v: i64 = 40000;
        assert_eq!(v.clamp(-32768, 32767) as i16, 32767);
    }
}
