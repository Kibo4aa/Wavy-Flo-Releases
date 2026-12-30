//! What the card drew on its way back into memory. The card writes it there by
//! itself while the next thing is asked of it, and a fence says when it is
//! there; then it is copied out. Read straight into a picture's own memory
//! instead, the card and whoever asks it would wait for each other in turns.

use crate::{clear_errors, Gl};

/// Memory the card writes a picture into.
pub(crate) struct Pack {
    buffer: glow::Buffer,
    room: usize,
    /// How much of it was asked for.
    bytes: usize,
}

/// One larger than this, in bytes, is not kept.
const LARGE: usize = 64 << 20;

/// Those done with, kept for the next.
#[derive(Default)]
pub(crate) struct Packs(Vec<Pack>);

impl Packs {
    /// What lies in the framebuffer that is bound asked for, `width` x `height`
    /// pixels of it, in bytes or in floats.
    ///
    /// # Safety
    /// `gl` is current on this thread, here and in what follows.
    pub(crate) unsafe fn ask(&mut self, gl: &Gl, (width, height): (i32, i32), floats: bool) -> Result<Pack, String> {
        let bytes = width as usize * height as usize * if floats { 16 } else { 4 };
        let fits = self.0.iter().enumerate().filter(|(_, p)| p.room >= bytes).min_by_key(|(_, p)| p.room).map(|(at, _)| at);
        unsafe {
            let pack = match fits {
                Some(at) => Pack { bytes, ..self.0.swap_remove(at) },
                None => {
                    // (Rounded up, for the pictures a little larger that follow.)
                    let room = bytes.next_multiple_of(1 << 20);
                    let buffer = gl.create_buffer()?;
                    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer));
                    gl.buffer_data_size(glow::PIXEL_PACK_BUFFER, i32::try_from(room).map_err(|_| "a picture too large to read back")?, glow::STREAM_READ);
                    Pack { buffer, room, bytes }
                }
            };
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(pack.buffer));
            gl.read_pixels(0, 0, width, height, glow::RGBA, if floats { glow::FLOAT } else { glow::UNSIGNED_BYTE }, glow::PixelPackData::BufferOffset(0));
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            Ok(pack)
        }
    }

    /// The same of a texture of bytes, read through `fbo`.
    pub(crate) unsafe fn ask_texture(&mut self, gl: &Gl, fbo: glow::Framebuffer, texture: glow::Texture, size: (i32, i32)) -> Result<Pack, String> {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            let pack = self.ask(gl, size, false);
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, None, 0);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            pack
        }
    }

    /// What was asked for, copied into `out`: waited for where it is not there
    /// yet.
    pub(crate) unsafe fn take(&mut self, gl: &Gl, pack: Pack, out: &mut [u8]) -> Result<(), String> {
        unsafe { self.take_to(gl, pack, out.as_mut_ptr(), out.len()) }
    }

    /// The same into memory of its own, `count` numbers: not cleared before,
    /// which takes as long again as the copy.
    pub(crate) unsafe fn take_new<T: Copy>(&mut self, gl: &Gl, pack: Pack, count: usize) -> Result<Vec<T>, String> {
        let mut out = Vec::<T>::with_capacity(count);
        unsafe {
            if pack.bytes < count * std::mem::size_of::<T>() {
                self.0.push(pack);
                return Err("a picture smaller than was asked for".into());
            }
            self.take_to(gl, pack, out.as_mut_ptr().cast(), count * std::mem::size_of::<T>())?;
            // All of it was written, bytes that are any T's (u8 or f32).
            out.set_len(count);
        }
        Ok(out)
    }

    unsafe fn take_to(&mut self, gl: &Gl, pack: Pack, out: *mut u8, room: usize) -> Result<(), String> {
        unsafe {
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(pack.buffer));
            let from = gl.map_buffer_range(glow::PIXEL_PACK_BUFFER, 0, pack.bytes as i32, glow::MAP_READ_BIT);
            let there = !from.is_null() && room >= pack.bytes;
            if there {
                std::ptr::copy_nonoverlapping(from.cast_const(), out, pack.bytes);
            }
            if !from.is_null() {
                gl.unmap_buffer(glow::PIXEL_PACK_BUFFER);
            }
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            if pack.room > LARGE {
                gl.delete_buffer(pack.buffer);
            } else {
                self.0.push(pack);
            }
            // (The card is asked what went wrong only where something did.)
            if there {
                return Ok(());
            }
            Err(format!("a picture did not come back from the card (OpenGL error 0x{:x})", clear_errors(gl).unwrap_or(0)))
        }
    }

    /// One nobody waits for any more.
    pub(crate) fn extend(&mut self, pack: Option<Pack>) {
        self.0.extend(pack);
    }

    /// All let go.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl) {
        for pack in self.0.drain(..) {
            unsafe { gl.delete_buffer(pack.buffer) };
        }
    }
}
