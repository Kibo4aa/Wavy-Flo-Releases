//! Where a picture that is on the card holds anything.
//!
//! Most of what is laid on a frame is clear: a ring as wide as the frame fills a
//! hundredth of its box, a line of letters a tenth. The card went over all of it, read
//! four of the picture's pixels for each of the frame's and found nothing in them, once
//! for every moment of a shutter. The processor passes over what is clear (wavy_render's
//! filled.rs), but only of a picture it has in memory; one the card has made by itself --
//! any layer with an effect on it -- nobody has seen.
//!
//! So the card looks for itself, at whatever picture, whoever made it: once it has been
//! laid for as many pixels as it has a few times over, each block of its pixels is noted
//! to hold something or not. The stage draws the box a picture goes in cell by cell then,
//! and the cells that would read blocks with nothing in them are left out before any of
//! their pixels is drawn (stage.rs's `PICTURE_VERTEX`): the frame comes out the same, bit
//! for bit.
//!
//! A picture never changes, so its notes are taken once; and of one that is full the first
//! pixels of its blocks tell as much.

use crate::still::Pictures;
use crate::{plain_texture, Gl, Named};

/// The blocks a picture is looked at in: no more of them than so many a side, each
/// `BLOCK` pixels a side at the least.
const SIDE: i32 = 256;
const BLOCK: i32 = 16;

/// A picture of fewer pixels is drawn as it is.
pub(crate) const WORTH: u64 = 128 * 128;

/// Textures notes were in, kept for the next.
const SPARE: usize = 64;

/// A picture's notes: the texture they are in, the side of a block, and how many blocks
/// there are across and down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Noted {
    pub(crate) texture: glow::Texture,
    pub(crate) block: i32,
    pub(crate) many: (i32, i32),
}

/// The side of the blocks a picture so large is looked at in, and how many there are.
fn blocks((w, h): (i32, i32)) -> (i32, (i32, i32)) {
    let mut block = BLOCK;
    while (w.max(h) + block - 1) / block > SIDE {
        block *= 2;
    }
    (block, ((w + block - 1) / block, (h + block - 1) / block))
}

/// A block's note. (Any of its channels: what only adds light has no alpha. Read four by
/// four pixels at a time, which lie together in the card's memory: row by row it took seven
/// times as long.)
const LOOKED: &str = "#version 330 core
uniform sampler2D picture;
uniform ivec2 wide;
uniform int block;
out vec4 color;
void main() {
  ivec2 from = ivec2(gl_FragCoord.xy) * block, last = wide - 1;
  int across = block / 4;
  vec4 all = vec4(0.0);
  for (int k = 0; k < across * across && all == vec4(0.0); ++k) {
    ivec2 at = from + ivec2(k % across, k / across) * 4;
    if (at.x > last.x || at.y > last.y) continue;
    for (int n = 0; n < 16; ++n) all += texelFetch(picture, min(at + ivec2(n & 3, n >> 2), last), 0);
  }
  color = all == vec4(0.0) ? vec4(0.0) : vec4(1.0);
}";

const EVERYWHERE: &str = "#version 330 core
void main(){ vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }";

/// What notes are taken with, made for the first.
#[derive(Default)]
pub(crate) struct Holds {
    made: Option<(Named, glow::Framebuffer)>,
    spare: Vec<glow::Texture>,
    /// It could not be done: every picture is drawn as it is.
    failed: bool,
}

impl Holds {
    /// Where a picture of that size holds anything, looked for now; None where the card
    /// does not say. The state of the card is left to whoever asked: nothing blended or cut.
    ///
    /// # Safety
    /// `gl` is current on this thread, with a vertex array bound and nothing blended.
    pub(crate) unsafe fn look(&mut self, gl: &Gl, held: &mut Pictures, picture: glow::Texture, size: (i32, i32)) -> Option<Noted> {
        if self.failed {
            return None;
        }
        let noted = unsafe { self.looked(gl, held, picture, size) };
        self.failed = noted.is_err();
        noted.ok()
    }

    unsafe fn looked(&mut self, gl: &Gl, held: &mut Pictures, picture: glow::Texture, size: (i32, i32)) -> Result<Noted, String> {
        unsafe {
            if self.made.is_none() {
                let looked = Named::new(gl, &[(glow::VERTEX_SHADER, EVERYWHERE), (glow::FRAGMENT_SHADER, LOOKED)], &["picture", "wide", "block"])?;
                self.made = Some((looked, gl.create_framebuffer()?));
            }
            let Some((looked, fbo)) = &self.made else { return Err(String::new()) };
            let texture = match self.spare.pop() {
                Some(texture) => texture,
                None => {
                    held.room_for(gl, (SIDE * SIDE) as usize)?;
                    plain_texture(gl, glow::R8, (SIDE, SIDE))?
                }
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(*fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("the card cannot draw into pictures of one channel".into());
            }
            let (block, many) = blocks(size);
            gl.only(many.0, many.1);
            gl.viewport(0, 0, many.0, many.1);
            gl.use_program(Some(looked.program));
            looked.int(gl, "picture", 0);
            looked.two_ints(gl, "wide", size);
            looked.int(gl, "block", block);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(picture));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_texture(glow::TEXTURE_2D, None);
            Ok(Noted { texture, block, many })
        }
    }

    /// Notes nobody reads any more.
    ///
    /// # Safety
    /// As the rest.
    pub(crate) unsafe fn give_back(&mut self, gl: &Gl, noted: Noted) {
        if self.spare.len() < SPARE {
            self.spare.push(noted.texture);
        } else {
            unsafe { gl.delete_texture(noted.texture) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_any_size_has_room_for_its_notes() {
        for (size, block, many) in [((128, 128), 16, (8, 8)), ((1920, 1080), 16, (120, 68)), ((4096, 17), 16, (256, 2)), ((4097, 17), 32, (129, 1)), ((16384, 16384), 64, (256, 256))] {
            assert_eq!(blocks(size), (block, many), "{size:?}");
        }
    }
}
