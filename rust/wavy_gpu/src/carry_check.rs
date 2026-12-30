//! How long pictures take to and from the card, each way there is.
#[test]
#[ignore = "run by hand"]
fn carry_costs() {
    let (gl, _beside) = unsafe { crate::context::make() }.expect("a card");
    unsafe {
        println!("{}", gl.get_parameter_string(glow::RENDERER));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        for (w, h) in [(1920i32, 1080i32), (3757, 3757)] {
            let n = (w * h) as usize;
            let bytes: Vec<u8> = (0..n * 4).map(|i| (i * 7 % 251) as u8).collect();
            let floats: Vec<f32> = bytes.iter().map(|&b| f32::from(b) / 255.0).collect();
            let fbo = gl.create_framebuffer().unwrap();
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            let ms = |f: &mut dyn FnMut()| {
                let mut all: Vec<f64> = (0..6)
                    .map(|_| {
                        let began = std::time::Instant::now();
                        f();
                        began.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect();
                let first = all[0];
                all.sort_by(f64::total_cmp);
                format!("{:.2} (first {:.2})", all[2], first)
            };
            let part = |v: &[f32]| std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), v.len() * 4).to_vec();
            let fb = part(&floats);
            for (what, inner, layout, kind, data) in [
                ("RGBA8", glow::RGBA8, glow::RGBA, glow::UNSIGNED_BYTE, &bytes),
                ("RGBA8 as BGRA rev", glow::RGBA8, glow::BGRA, glow::UNSIGNED_INT_8_8_8_8_REV, &bytes),
                ("RGBA8UI", glow::RGBA8UI, glow::RGBA_INTEGER, glow::UNSIGNED_BYTE, &bytes),
                ("RGBA32F", glow::RGBA32F, glow::RGBA, glow::FLOAT, &fb),
            ] {
                let t = gl.create_texture().unwrap();
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
                gl.tex_image_2d(glow::TEXTURE_2D, 0, inner as i32, w, h, 0, layout, kind, glow::PixelUnpackData::Slice(None));
                gl.finish();
                let up = ms(&mut || {
                    gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w, h, layout, kind, glow::PixelUnpackData::Slice(Some(data)));
                    gl.finish();
                });
                let whole = ms(&mut || {
                    gl.tex_image_2d(glow::TEXTURE_2D, 0, inner as i32, w, h, 0, layout, kind, glow::PixelUnpackData::Slice(Some(data)));
                    gl.finish();
                });
                // Through a buffer the card shares with us.
                let pbo = gl.create_buffer().unwrap();
                gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, Some(pbo));
                gl.buffer_data_size(glow::PIXEL_UNPACK_BUFFER, data.len() as i32, glow::STREAM_DRAW);
                let by_buffer = ms(&mut || {
                    let p = gl.map_buffer_range(glow::PIXEL_UNPACK_BUFFER, 0, data.len() as i32, glow::MAP_WRITE_BIT | glow::MAP_INVALIDATE_BUFFER_BIT);
                    let parts = 8;
                    let each = data.len().div_ceil(parts);
                    let base = p as usize;
                    std::thread::scope(|s| {
                        for (k, piece) in data.chunks(each).enumerate() {
                            s.spawn(move || std::ptr::copy_nonoverlapping(piece.as_ptr(), (base + k * each) as *mut u8, piece.len()));
                        }
                    });
                    gl.unmap_buffer(glow::PIXEL_UNPACK_BUFFER);
                    gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w, h, layout, kind, glow::PixelUnpackData::BufferOffset(0));
                    gl.finish();
                });
                gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t), 0);
                let mut out = vec![0u8; data.len()];
                let down = ms(&mut || {
                    gl.read_pixels(0, 0, w, h, layout, kind, glow::PixelPackData::Slice(Some(&mut out)));
                });
                let fresh = ms(&mut || {
                    let mut out = vec![0u8; data.len()];
                    gl.read_pixels(0, 0, w, h, layout, kind, glow::PixelPackData::Slice(Some(&mut out)));
                    std::hint::black_box(&out);
                });
                let pack = gl.create_buffer().unwrap();
                gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(pack));
                gl.buffer_data_size(glow::PIXEL_PACK_BUFFER, data.len() as i32, glow::STREAM_READ);
                let packed = ms(&mut || {
                    gl.read_pixels(0, 0, w, h, layout, kind, glow::PixelPackData::BufferOffset(0));
                    let p = gl.map_buffer_range(glow::PIXEL_PACK_BUFFER, 0, data.len() as i32, glow::MAP_READ_BIT) as usize;
                    let parts = 8;
                    let each = out.len().div_ceil(parts);
                    std::thread::scope(|s| {
                        for (k, piece) in out.chunks_mut(each).enumerate() {
                            s.spawn(move || std::ptr::copy_nonoverlapping((p + k * each) as *const u8, piece.as_mut_ptr(), piece.len()));
                        }
                    });
                    gl.unmap_buffer(glow::PIXEL_PACK_BUFFER);
                });
                gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
                println!("{w}x{h} {what:<18} up {up}, made anew {whole}, through a buffer {by_buffer}; down {down}, into fresh memory {fresh}, through a buffer {packed}; error {:x}", gl.get_error());
                gl.delete_texture(t);
                gl.delete_buffer(pbo);
                gl.delete_buffer(pack);
            }
            gl.delete_framebuffer(fbo);
        }
    }
}

/// The program's own blur by its width: what the card draws a megapixel in,
/// at two sizes, in textures made for the larger.
#[test]
#[ignore = "run by hand"]
fn widths_cost() {
    use crate::{Laid, Picture, Soft, Step, Work};
    let card = crate::card().expect("a card");
    for half in [2, 5, 9, 16, 24, 30, 60] {
        let mut line = format!("half {half}:");
        for size in [1200, 300] {
            let step = Step { work: Work::Soft(Soft { half, smaller: 1, across: true, down: true, laid: Laid::Instead }), through: 1.0, expected: None, halves: false, exact: false, seen: None };
            let mut least = f64::MAX;
            for _ in 0..12 {
                let picture = Picture::Bytes(vec![200u8; (size * size * 4) as usize]);
                let (_, took) = card.chain(picture, size, size, std::slice::from_ref(&step), true).expect("drawn");
                least = least.min(took.steps[0]);
            }
            line += &format!("  {size}: {:.2} ms/MP", least / f64::from(size * size) * 1e6);
        }
        println!("{line}");
    }
}

/// The program's own blur at the sizes of a tunnel's rings, frame after frame:
/// what each run took, all in all, on the card's thread, and drawing.
#[test]
#[ignore = "run by hand"]
fn soft_costs() {
    use crate::{Laid, Picture, Soft, Step, Work};
    let card = crate::card().expect("a card");
    println!("{} blurs {}", card.description(), card.blurs());
    for frame in 0..7 {
        let first = if frame >= 3 { 3270 } else { 2747 };
        let mut line = format!("frame {frame}:");
        for size in [first, 1374, 971, 687, 487, 409, 344, 243, 122] {
            let step = Step { work: Work::Soft(Soft { half: 9, smaller: 1, across: true, down: true, laid: Laid::Instead }), through: 1.0, expected: None, halves: false, exact: false, seen: None };
            let picture = Picture::Bytes(vec![200u8; (size * size * 4) as usize]);
            let began = std::time::Instant::now();
            let (_, took) = card.chain(picture, size, size, &[step], true).expect("drawn");
            let all = began.elapsed().as_secs_f64() * 1000.0;
            line += &format!("  {size}: {all:.1} ({:.1}, {:.2}{})", took.whole, took.steps[0], if took.fresh { ", fresh" } else { "" });
        }
        println!("{line}");
    }
}
