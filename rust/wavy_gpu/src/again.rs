//! What a chain of effects comes to before the first of them that is told
//! something new. A layer drawn at eight moments of a shutter, or frame after
//! frame, goes through all its effects each time, though most often only the
//! last of them, or one in the middle, moves: the same picture is carried up
//! and the same shaders are run over it for the same pixels. So a chain is told
//! of by its picture and what each step is given, one by one, and where another
//! before it began alike, what that came to is kept, whole floats as they
//! were, and it is run on from there.
//!
//! Nothing is asked of an effect for it: what its shader does not read (the
//! moment, for most) makes no difference to it, and the card's own program
//! says what that is. Any effect has it, a plug-in's shader too.

use std::collections::VecDeque;

use crate::still::Pictures;
use crate::{plain_texture, Gl, Program, Step, Work};

/// By what a picture is told from any other.
pub(crate) type Mark = u128;

const ODD: [u64; 4] = [0x9e37_79b9_7f4a_7c15, 0xc2b2_ae3d_27d4_eb4f, 0x1656_67b1_9e37_79f9, 0xd6e8_feb8_6659_fd93];

/// The mark of some bytes: each eight of them told into one of four sums by
/// steps that can be undone, so that no single change goes unseen.
pub(crate) fn mark_of(bytes: &[u8], and: &[u64]) -> Mark {
    let mut sums = ODD;
    let tell = |sum: &mut u64, word: u64, odd: u64| *sum = (sum.rotate_left(29) ^ word).wrapping_mul(odd);
    let whole = bytes.chunks_exact(32);
    let rest = whole.remainder();
    for four in whole {
        for ((sum, word), odd) in sums.iter_mut().zip(four.chunks_exact(8)).zip(ODD) {
            tell(sum, u64::from_le_bytes(word.try_into().expect("eight bytes")), odd);
        }
    }
    let more = rest.iter().map(|&b| u64::from(b)).chain(and.iter().copied()).chain([bytes.len() as u64]);
    more.enumerate().for_each(|(k, word)| tell(&mut sums[k % 4], word, ODD[k % 4]));
    // Every sum brought into both halves.
    let half = |seed: u64| {
        sums.iter().fold(seed, |h, &s| {
            let h = (h ^ s ^ (s >> 32)).wrapping_mul(ODD[1]);
            h ^ (h >> 29)
        })
    };
    Mark::from(half(1)) << 64 | Mark::from(half(ODD[2]))
}

/// The mark of what a step makes of the picture `before` marks: by all that it
/// is told and its `program` reads.
pub(crate) fn after(before: Mark, step: &Step, program: Option<&Program>) -> Mark {
    let bits = |v: f32| u64::from(v.to_bits());
    let mut told = vec![before as u64, (before >> 64) as u64, bits(step.through), u64::from(step.halves)];
    match &step.work {
        Work::Shader { shader, uniforms, rounds, part } => {
            let read = |at: Option<bool>, v: f32| if at == Some(true) { bits(v) } else { u64::MAX };
            told.extend([1, shader.mark, *rounds as u64, uniforms.depth as u64, bits(uniforms.scale)]);
            told.push(read(program.map(|p| p.seconds.is_some()), uniforms.seconds));
            told.push(read(program.map(|p| p.frame.is_some()), uniforms.frame));
            told.extend(uniforms.box_.map(bits));
            told.extend(part.map_or([u64::MAX; 4], |part| [part.at.0, part.at.1, part.size.0, part.size.1].map(|v| v as u64)));
            told.extend(uniforms.values.iter().map(|&v| bits(v)));
        }
        Work::Soft(soft) => {
            told.extend([2, soft.half as u64, soft.smaller as u64, u64::from(soft.across), u64::from(soft.down)]);
            match soft.laid {
                crate::Laid::Instead => told.push(0),
                crate::Laid::Behind => told.push(1),
                crate::Laid::Shadow { color, offset, alone } => {
                    told.extend([2, offset.0.to_bits(), offset.1.to_bits(), u64::from(alone)]);
                    told.extend(color.map(bits));
                }
            }
        }
    }
    mark_of(&[], &told)
}

struct Kept {
    mark: Mark,
    texture: glow::Texture,
    /// Its size, and whether it is in half floats.
    size: ((i32, i32), bool),
    used: u64,
}

fn bytes_of(((width, height), halves): ((i32, i32), bool)) -> usize {
    width as usize * height as usize * if halves { 8 } else { 16 }
}

/// The most kept, in bytes and in pictures; and marks of what was seen but not
/// kept.
const MOST: usize = 256 << 20;
const MANY: usize = 32;
const SEEN: usize = 1024;

/// Whether what a chain over a picture of that size comes to in between may be
/// kept there, for the next that begins alike to be run on from.
pub fn kept_between(width: i32, height: i32) -> bool {
    bytes_of(((width.max(0), height.max(0)), false)) <= MOST / 2
}

/// Whether a picture of that size is kept there now.
pub(crate) fn takes(held: &Pictures, size: (i32, i32), halves: bool) -> bool {
    !held.tight() && bytes_of((size, halves)) <= MOST / 2
}

#[derive(Default)]
pub(crate) struct Again {
    kept: Vec<Kept>,
    bytes: usize,
    clock: u64,
    seen: VecDeque<Mark>,
    /// How many steps were not drawn again.
    pub(crate) spared: u64,
}

impl Again {
    /// Of what comes after each step (`marks`), the last that is there: after
    /// how many steps, and its texture.
    pub(crate) fn found(&mut self, marks: &[Mark]) -> Option<(usize, glow::Texture)> {
        self.clock += 1;
        let (at, kept) = marks.iter().enumerate().rev().find_map(|(k, mark)| self.kept.iter().position(|o| o.mark == *mark).map(|at| (k + 1, at)))?;
        self.kept[kept].used = self.clock;
        self.spared += at as u64;
        Some((at, self.kept[kept].texture))
    }

    /// After how many of the steps, more than `done`, it is worth keeping what
    /// they came to: another chain came to the same before.
    pub(crate) fn worth(&mut self, marks: &[Mark], done: usize) -> Option<usize> {
        let worth = (done..marks.len()).rev().find(|&k| self.seen.contains(&marks[k])).map(|k| k + 1);
        for mark in &marks[done.min(marks.len())..] {
            if !self.seen.contains(mark) {
                self.seen.push_back(*mark);
            }
        }
        while self.seen.len() > SEEN {
            self.seen.pop_front();
        }
        worth
    }

    /// What the framebuffer bound has, `halves` or whole floats, kept under
    /// `mark`, where there is room.
    /// (What cannot be kept is drawn again.)
    ///
    /// # Safety
    /// `gl` is current on this thread, here and in what follows.
    pub(crate) unsafe fn keep(&mut self, gl: &Gl, held: &mut Pictures, mark: Mark, (width, height): (i32, i32), halves: bool) {
        let size = ((width, height), halves);
        let bytes = bytes_of(size);
        if !takes(held, (width, height), halves) || self.kept.iter().any(|k| k.mark == mark) {
            return;
        }
        unsafe {
            // In the place of the one longest unused where there are enough:
            // in its very texture, if that is as large.
            let mut texture = None;
            while self.bytes + bytes > MOST || self.kept.len() >= MANY {
                let Some(oldest) = (0..self.kept.len()).min_by_key(|&k| self.kept[k].used) else { break };
                let old = self.kept.swap_remove(oldest);
                self.bytes -= bytes_of(old.size);
                if old.size == size && texture.is_none() {
                    texture = Some(old.texture);
                } else {
                    gl.delete_texture(old.texture);
                    held.given_back(bytes_of(old.size));
                }
            }
            let texture = match texture {
                Some(texture) => texture,
                None => {
                    if held.room_for(gl, bytes).is_err() {
                        return;
                    }
                    match plain_texture(gl, if halves { glow::RGBA16F } else { glow::RGBA32F }, (width, height)) {
                        Ok(texture) => texture,
                        Err(_) => return held.given_back(bytes),
                    }
                }
            };
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, width, height);
            self.bytes += bytes;
            self.kept.push(Kept { mark, texture, size, used: self.clock });
        }
    }

    /// All let go.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl, held: &mut Pictures) {
        for kept in self.kept.drain(..) {
            unsafe { gl.delete_texture(kept.texture) };
            held.given_back(bytes_of(kept.size));
        }
        self.bytes = 0;
    }

    /// None of it counted on: the card may have had no room for it.
    pub(crate) fn forget(&mut self) {
        // (The textures stay to be given back, under marks nothing has.)
        self.kept.iter_mut().for_each(|k| (k.mark, k.used) = (0, 0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_changed_anywhere_has_another_mark() {
        let bytes: Vec<u8> = (0..4099u32).map(|k| (k * 7 % 251) as u8).collect();
        let was = mark_of(&bytes, &[1]);
        assert_eq!(was, mark_of(&bytes, &[1]));
        assert_ne!(was, mark_of(&bytes, &[2]));
        for at in 0..bytes.len() {
            let mut other = bytes.clone();
            other[at] ^= 1;
            assert_ne!(was, mark_of(&other, &[1]), "byte {at}");
        }
        assert_ne!(mark_of(&[0; 32], &[]), mark_of(&[0; 64], &[]));
    }

    /// Chains that begin alike and end each their own way come out, to the last
    /// bit, as their steps one by one do, whether what they share was drawn
    /// again or not; and a shader that reads the moment is drawn anew at each.
    #[test]
    fn what_is_run_on_from_is_what_would_be_drawn() {
        use crate::{Laid, Picture, Shader, Soft, Uniforms};
        let Some(card) = crate::card() else { return };
        assert!(card.blurs(), "its own blur is not made");
        let shader = |line: &str| {
            Shader::new(format!(
                "#version 330 core\nuniform sampler2D src;\nuniform float values[256];\nuniform float wavySeconds;\nout vec4 result;\nvoid main() {{\n  vec4 p = texelFetch(src, ivec2(gl_FragCoord.xy), 0);\n  {line}\n}}\n"
            ))
        };
        let step = |shader: &Shader, v: f32, seconds: f32| Step {
            work: Work::Shader { shader: shader.clone(), uniforms: Uniforms { values: vec![v], seconds, ..Default::default() }, rounds: 2, part: None },
            through: 0.75,
            expected: None,
            halves: false,
            exact: false,
            seen: None,
        };
        let (still, moves) = (shader("result = vec4(p.rgb * 0.83 + values[0] * 0.07, p.a);"), shader("result = vec4(p.rgb * 0.91 + sin(wavySeconds) * 0.05, p.a * 0.98);"));
        let soft = Step { work: Work::Soft(Soft { half: 3, smaller: 1, across: true, down: true, laid: Laid::Behind }), through: 1.0, expected: None, halves: false, exact: false, seen: None };
        let (w, h) = (97, 61);
        let given: Vec<f32> = (0..w * h * 4).map(|k| (k * 37 % 211) as f32 / 210.0).collect();
        for k in 0..12 {
            let seconds = k as f32 * 0.3;
            let steps = [step(&still, 1.0, seconds), soft.clone(), step(&moves, 0.0, seconds), step(&still, k as f32, seconds)];
            let (Picture::Floats(whole), _) = card.chain(Picture::Floats(given.clone()), w, h, &steps, false).expect("drawn") else { panic!("floats") };
            let mut each = given.clone();
            for one in &steps {
                let (Picture::Floats(made), _) = card.chain(Picture::Floats(each), w, h, std::slice::from_ref(one), false).expect("drawn") else { panic!("floats") };
                each = made;
            }
            assert!(whole.iter().zip(&each).all(|(a, b)| a.to_bits() == b.to_bits()), "at {k}");
        }
    }
}
