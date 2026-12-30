//! Pictures on their way up to the card. Handed to the driver as they lie in
//! memory, macOS has the processor put every pixel in the card's own order, on
//! the card's one thread, and wait there for the card where it still reads the
//! texture. So there a picture is copied into memory the card reads for itself,
//! and the card puts it in order when its turn comes. (Windows' drivers do as
//! much on their own: there a picture is handed over as it is.)

use crate::Gl;

/// Memory the card reads a picture from, and the fence behind its last reading.
struct Lent {
    buffer: glow::Buffer,
    room: usize,
    read: Option<glow::Fence>,
}

/// What is kept for the next may take so many bytes.
const KEPT: usize = 192 << 20;

#[derive(Default)]
pub(crate) struct Ups {
    lent: Vec<Lent>,
    bytes: usize,
}

impl Ups {
    /// `pixels` put into the texture bound, `size` pixels of `layout` and
    /// `channel`.
    ///
    /// # Safety
    /// `gl` is current on this thread, here and in what follows, and `pixels`
    /// are as many as said.
    pub(crate) unsafe fn send(&mut self, gl: &Gl, size: (i32, i32), (layout, channel): (u32, u32), pixels: &[u8]) {
        unsafe {
            let from = if cfg!(target_vendor = "apple") { self.lend(gl, pixels) } else { None };
            let data = if from.is_some() { glow::PixelUnpackData::BufferOffset(0) } else { glow::PixelUnpackData::Slice(Some(pixels)) };
            gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, size.0, size.1, layout, channel, data);
            if let Some(mut lent) = from {
                gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
                lent.read = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).ok();
                if lent.read.is_some() && self.bytes + lent.room <= KEPT {
                    self.bytes += lent.room;
                    self.lent.push(lent);
                } else {
                    Self::end(gl, lent);
                }
            }
        }
    }

    /// The pixels in memory of the card's, bound to be read from.
    unsafe fn lend(&mut self, gl: &Gl, pixels: &[u8]) -> Option<Lent> {
        unsafe {
            // One the card is done with, not much larger than is needed.
            let done = |l: &Lent| l.read.is_none_or(|f| gl.get_sync_status(f) == glow::SIGNALED);
            let fits = |l: &Lent| l.room >= pixels.len() && l.room / 4 <= pixels.len();
            let lent = match self.lent.iter().position(|l| fits(l) && done(l)) {
                Some(at) => {
                    let mut lent = self.lent.remove(at);
                    self.bytes -= lent.room;
                    if let Some(read) = lent.read.take() {
                        gl.delete_sync(read);
                    }
                    gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, Some(lent.buffer));
                    lent
                }
                None => {
                    let room = pixels.len().next_power_of_two().min(pixels.len().next_multiple_of(4 << 20));
                    let length = i32::try_from(room).ok()?;
                    let buffer = gl.create_buffer().ok()?;
                    gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, Some(buffer));
                    gl.buffer_data_size(glow::PIXEL_UNPACK_BUFFER, length, glow::STREAM_DRAW);
                    // (Room for it among those kept, the oldest gone.)
                    while self.bytes + room > KEPT && !self.lent.is_empty() {
                        let old = self.lent.remove(0);
                        self.bytes -= old.room;
                        Self::end(gl, old);
                    }
                    Lent { buffer, room, read: None }
                }
            };
            // Nothing reads it any more: no need for the driver to look.
            let to = gl.map_buffer_range(glow::PIXEL_UNPACK_BUFFER, 0, pixels.len() as i32, glow::MAP_WRITE_BIT | glow::MAP_UNSYNCHRONIZED_BIT | glow::MAP_INVALIDATE_RANGE_BIT);
            if to.is_null() {
                gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
                Self::end(gl, lent);
                return None;
            }
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), to, pixels.len());
            gl.unmap_buffer(glow::PIXEL_UNPACK_BUFFER);
            Some(lent)
        }
    }

    /// (The card reads to the end what it was told to before it lets go.)
    unsafe fn end(gl: &Gl, lent: Lent) {
        unsafe {
            if let Some(read) = lent.read {
                gl.delete_sync(read);
            }
            gl.delete_buffer(lent.buffer);
        }
    }

    /// All let go.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl) {
        self.bytes = 0;
        for lent in self.lent.drain(..) {
            unsafe { Self::end(gl, lent) };
        }
    }
}
