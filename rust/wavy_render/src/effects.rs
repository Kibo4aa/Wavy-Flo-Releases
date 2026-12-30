//! A layer's effects on its raster: engine.cpp's applyLayerEffects, the
//! chain in the layer's order -- the grades at its head over the 8-bit
//! pixels, the surface effects (surface.rs), the effect packs (packs.rs), a
//! run of pixel-by-pixel effects at its tail a strip at a time -- and
//! precision.cpp's passes: a Gaussian Blur, a Glow and a Drop Shadow on
//! premultiplied float pixels, through the very functions the Qt program
//! calls (wavy_core::soften), on this program's own workers.
//!
//! The raster comes in as the 8-bit premultiplied picture the layer was
//! drawn into and goes out the same; between the effects it is in the format
//! each takes, converted as QImage converts (pixels.rs).

use std::ffi::c_void;
use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::{settings, Json, Layer};
use wavy_core::soften;
use wavy_core::tracker::{Parallel, RowsFn};
use wavy_lanes::squares::SQUARE;

use crate::follow::{Asked, Stage};
use crate::packs::{self, PackEffect, Packs, When};
use crate::pixels::{Format, Image, Store};
use crate::Still;
use crate::raster::Rect;
use crate::surface;
use crate::wanted::Wanted;

/// Rows of a job shared out over the workers, a run of rows each.
unsafe extern "C" fn rows_on_pool(_host: *mut c_void, count: i32, rows: RowsFn, job: *mut c_void) {
    if count <= 0 {
        return;
    }
    let parts = crate::share::row_parts(count as usize) as i64;
    let job = job as usize;
    if parts == 1 {
        // SAFETY: the job's own rows, as the caller asked.
        unsafe { rows(job as *mut c_void, 0, count) };
        return;
    }
    crate::reserve::each(parts as usize, |k| {
        let begin = (i64::from(count) * k as i64 / parts) as i32;
        let end = (i64::from(count) * (k as i64 + 1) / parts) as i32;
        if begin < end {
            // SAFETY: rows begin..end, this worker's alone.
            unsafe { rows(job as *mut c_void, begin, end) };
        }
    });
}

/// Each part of a job to whichever worker is free (renderParallelEach).
unsafe extern "C" fn each_on_pool(_host: *mut c_void, count: i32, rows: RowsFn, job: *mut c_void) {
    let job = job as usize;
    crate::reserve::each(count.max(0) as usize, |i| {
        // SAFETY: part i, this worker's alone.
        unsafe { rows(job as *mut c_void, i as i32, i as i32 + 1) };
    });
}

pub fn rows() -> Parallel {
    Parallel { run: rows_on_pool, host: std::ptr::null_mut() }
}

/// Every row of a job on this thread.
unsafe extern "C" fn rows_here(_host: *mut c_void, count: i32, rows: RowsFn, job: *mut c_void) {
    if count > 0 {
        // SAFETY: the job's own rows, as the caller asked.
        unsafe { rows(job, 0, count) };
    }
}

/// rows(), or every row on this thread where the job is `work` pixels or so
/// -- a small layer laid -- and handing it round the workers would cost more
/// than it saves. The same pixels either way.
pub fn rows_for(work: usize) -> Parallel {
    if work < crate::share::WORK {
        Parallel { run: rows_here, host: std::ptr::null_mut() }
    } else {
        rows()
    }
}

pub fn each() -> Parallel {
    Parallel { run: each_on_pool, host: std::ptr::null_mut() }
}

/// Premultiplied float RGBA, four floats a pixel, rows one after another:
/// Qt's RGBA32FPx4_Premultiplied.
#[derive(Clone)]
pub struct Floats {
    pub width: i32,
    pub height: i32,
    pub px: Vec<f32>,
}

impl Floats {
    pub fn new(width: i32, height: i32) -> Floats {
        let (w, h) = (width.max(0) as usize, height.max(0) as usize);
        Floats { width, height, px: vec![0.0; w * h * 4] }
    }

    /// One as `write` makes it, from the pointer on, in memory not cleared first.
    ///
    /// # Safety
    /// It writes every pixel, and reads none it has not written.
    unsafe fn written(width: i32, height: i32, write: impl FnOnce(*mut f32, isize)) -> Floats {
        let count = width.max(0) as usize * height.max(0) as usize * 4;
        Floats { width, height, px: crate::pixels::written(count, |px| write(px, 4 * width as isize)) }
    }

    pub fn stride(&self) -> isize {
        4 * self.width as isize
    }

    /// A float premultiplied picture's pixels, moved.
    fn from_image(image: Image) -> Floats {
        let image = image.into_format(Format::F32Pm);
        let (width, height) = (image.width, image.height);
        match image.store {
            Store::Floats(px) => Floats { width, height, px },
            Store::Bytes(_) => unreachable!("float premultiplied is floats"),
        }
    }

    fn into_image(self) -> Image {
        Image { width: self.width, height: self.height, format: Format::F32Pm, store: Store::Floats(self.px) }
    }

    /// An 8-bit premultiplied picture as floats: QImage's conversion.
    pub fn from_pixmap(p: &Pixmap) -> Floats {
        const SCALE: f32 = 1.0 / 255.0;
        Floats { width: p.width() as i32, height: p.height() as i32, px: crate::pixels::mapped(p.data(), |&v| f32::from(v) * SCALE) }
    }

    /// Back to 8 bits, as QImage converts float premultiplied to 8-bit.
    pub fn to_pixmap(self) -> Option<Pixmap> {
        self.into_image().to_pixmap()
    }
}

/// Three box passes of half-width `r` (softenExact).
pub(crate) fn soften_exact(mut input: Floats, r: i32) -> Floats {
    let (w, h) = (input.width, input.height);
    if w.max(h) <= 8192 && w > 0 && h > 0 {
        // SAFETY: both pictures are w x h with the strides given, and all of the one
        // made is written.
        return unsafe { Floats::written(w, h, |out, stride| soften::soften_fused(input.px.as_ptr(), input.stride(), w, h, r, out, stride, rows(), each())) };
    }
    let mut scratch = Floats::new(w, h);
    let (a, b) = (input.stride(), scratch.stride());
    // SAFETY: as above.
    unsafe { soften::soften_interleaved(input.px.as_mut_ptr(), a, scratch.px.as_mut_ptr(), b, w, h, r, rows()) };
    input
}

/// fullResolutionBlur of a float picture: the three box passes at its own
/// size.
pub(crate) fn soften_full(input: Floats, radius: f64) -> Floats {
    soften_exact(input, box_radius(radius))
}

/// fullResolutionBlur: an 8-bit premultiplied picture blurred by the three
/// box passes at its own size, back to 8 bits.
pub fn full_resolution_blur(source: &Pixmap, radius: f64) -> Option<Pixmap> {
    if radius <= 0.0 {
        return Some(source.clone());
    }
    let blurred = soften_exact(Floats::from_pixmap(source), box_radius(radius));
    blurred.to_pixmap()
}

fn box_downsample(src: &Floats, k: i32) -> Floats {
    let (w, h) = ((src.width / k).max(1), (src.height / k).max(1));
    // SAFETY: the pictures are the sizes given, and all of the one made is written.
    unsafe { Floats::written(w, h, |out, stride| soften::box_downsample(src.px.as_ptr(), src.stride(), src.width, src.height, out, stride, w, h, rows())) }
}

fn bilinear_upsample(src: &Floats, w: i32, h: i32) -> Floats {
    // SAFETY: as above.
    unsafe { Floats::written(w, h, |out, stride| soften::bilinear_upsample(src.px.as_ptr(), src.stride(), src.width, src.height, out, stride, w, h, rows())) }
}

/// `std::clamp` as MSVC has it.
fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// The half-width of the box passes a blur of `radius` takes.
pub(crate) fn box_radius(radius: f64) -> i32 {
    clamp_i32((radius / 2.0).ceil() as i32, 1, 4096)
}

/// blurReduction: how much smaller a wide blur is worked out.
pub fn blur_reduction(radius: f64, width: i32, height: i32) -> i32 {
    let r = box_radius(radius);
    let room = width.min(height) / 64;
    clamp_i32((r / 12).min(room), 1, 16)
}

/// precision.cpp's soften: the three passes, on a smaller copy for a wide
/// blur, drawn back up between its pixels.
pub fn soften(input: Floats, radius: f64) -> Floats {
    let r = box_radius(radius);
    let k = blur_reduction(radius, input.width, input.height);
    if k <= 1 {
        return soften_exact(input, r);
    }
    let small = soften_exact(box_downsample(&input, k), 1.max((r + k / 2) / k));
    bilinear_upsample(&small, input.width, input.height)
}

/// What `soften` makes of a picture it leaves as it was.
enum Soft {
    /// At the picture's own size.
    Whole(Floats),
    /// A wide blur's smaller copy, not yet drawn back up to the picture's size.
    Small(Floats),
}

/// soften of `input`, leaving it as it is (no copy of it taken where the
/// passes only read it), a wide blur's smaller copy left for the pass that
/// reads it to read between its pixels (soften::halo_behind_upsampled).
fn soften_kept(input: &Floats, radius: f64) -> Soft {
    let r = box_radius(radius);
    let k = blur_reduction(radius, input.width, input.height);
    if k > 1 {
        return Soft::Small(soften_exact(box_downsample(input, k), 1.max((r + k / 2) / k)));
    }
    let (w, h) = (input.width, input.height);
    if w.max(h) <= 8192 && w > 0 && h > 0 {
        let mut out = Floats::new(w, h);
        // SAFETY: both pictures are w x h with the strides given.
        unsafe { soften::soften_fused(input.px.as_ptr(), input.stride(), w, h, r, out.px.as_mut_ptr(), out.stride(), rows(), each()) };
        return Soft::Whole(out);
    }
    Soft::Whole(soften_exact(input.clone(), r))
}

fn recode(image: &mut Floats, to_linear: bool) {
    let stride = image.stride();
    // SAFETY: the picture is width x height with that stride.
    unsafe { soften::recode(image.px.as_mut_ptr(), stride, image.width, image.height, to_linear, rows()) };
}

fn from_linear_as_light(image: &mut Floats) {
    let stride = image.stride();
    // SAFETY: as above.
    unsafe { soften::from_linear_as_light(image.px.as_mut_ptr(), stride, image.width, image.height, rows()) };
}

fn tint(image: &mut Floats, color: [f32; 4]) {
    let stride = image.stride();
    // SAFETY: as above.
    unsafe { soften::tint(image.px.as_mut_ptr(), stride, image.width, image.height, color, rows()) };
}

/// QColor(0, 0, 0, 200) as its floats: a drop shadow's colour.
pub const SHADOW: [f32; 4] = [0.0, 0.0, 0.0, 51400.0 / 65535.0];

pub use wavy_core::project::settings::{SHADOW_DIRECTION, SHADOW_DISTANCE, SHADOW_OPACITY};

/// A drop shadow's look, as After Effects' Drop Shadow sets it: Shadow
/// Color with its Opacity, Direction and Distance, and Shadow Only, kept
/// with the layer's settings for the effect. What the layer keeps none of
/// is the Qt program's own: black at 200 of 255, 5 right and 7 down, the
/// layer over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLook {
    pub color: [f32; 4],
    /// Where it falls from the layer, in the layer's pixels.
    pub offset: (f64, f64),
    /// The shadow alone, the layer left out.
    pub only: bool,
}

impl ShadowLook {
    /// How much further out than the Qt program's (7 pixels) it falls.
    pub fn beyond(&self) -> f64 {
        (self.offset.0.abs().max(self.offset.1.abs()) - 7.0).max(0.0)
    }
}

pub fn shadow_look(l: &Layer) -> ShadowLook {
    let s = surface::kept(l, "Drop Shadow");
    let has = |key: &str| s.is_some_and(|s| s.get(key).is_some());
    let number = |key: &str, default: f64| s.map_or(default, |s| s.double_or(key, default));
    let color = if has("color") || has("opacity") {
        let [r, g, b, a] = surface::colour_of(s, "color", "#000000").rgba_f();
        let opacity = (number("opacity", SHADOW_OPACITY) / 100.0).clamp(0.0, 1.0);
        [r, g, b, (f64::from(a) * opacity) as f32]
    } else {
        SHADOW
    };
    let offset = if has("direction") || has("distance") {
        let direction = number("direction", SHADOW_DIRECTION).to_radians();
        let distance = number("distance", SHADOW_DISTANCE).max(0.0);
        (distance * direction.sin(), -distance * direction.cos())
    } else {
        (5.0, 7.0)
    };
    let only = s.is_some_and(|s| s.get("shadowOnly").is_some_and(|v| v.to_bool(false)));
    ShadowLook { color, offset, only }
}

/// How much further than the Qt program's own a layer's shadow falls (none
/// where it has none): the room its picture keeps past what it always kept.
pub fn shadow_beyond(l: &Layer) -> f64 {
    if l.shadow == 0.0 {
        0.0
    } else {
        shadow_look(l).beyond()
    }
}

/// renderHaloOnly: the halo alone, soft and tinted (`None`: in the
/// source's own colour, a glow, worked in linear light when the Main is).
pub fn halo_only(mut source: Floats, radius: f64, color: Option<[f32; 4]>, linear_light: bool) -> Floats {
    let linear = linear_light && color.is_none();
    if linear {
        recode(&mut source, true);
    }
    let mut source = soften(source, radius);
    if linear {
        from_linear_as_light(&mut source);
    }
    if let Some(c) = color {
        tint(&mut source, c);
    }
    source
}

/// haloBehind: a soft copy laid behind the layer, shifted by `offset`
/// (in the layer's units, times `scale`) and tinted, or in place in the
/// layer's own colour.
fn halo_behind(image: &mut Floats, radius: f64, color: Option<[f32; 4]>, offset: (f64, f64), scale: f64) {
    let blur_radius = 0f64.max(radius * scale);
    let soft = soften_kept(image, blur_radius);
    let stride = image.stride();
    if offset.0 == 0.0 && offset.1 == 0.0 {
        match soft {
            // SAFETY: both are width x height.
            Soft::Whole(halo) => unsafe { soften::halo_behind(image.px.as_mut_ptr(), stride, halo.px.as_ptr(), halo.stride(), image.width, image.height, color, rows()) },
            // SAFETY: each picture with its own size and stride, neither empty
            // (a smaller copy is made only of a picture 128 pixels a side at
            // least, and has a pixel a side at least).
            Soft::Small(small) => unsafe {
                soften::halo_behind_upsampled(image.px.as_mut_ptr(), stride, image.width, image.height, small.px.as_ptr(), small.stride(), small.width, small.height, color, rows())
            },
        }
        return;
    }
    let mut halo = match soft {
        Soft::Whole(halo) => halo,
        Soft::Small(small) => bilinear_upsample(&small, image.width, image.height),
    };
    if let Some(c) = color {
        tint(&mut halo, c);
    }
    // SAFETY: each picture with its own size and stride.
    unsafe {
        soften::halo_behind_shifted(
            image.px.as_mut_ptr(),
            stride,
            image.width,
            image.height,
            halo.px.as_ptr(),
            halo.stride(),
            halo.width,
            halo.height,
            offset.0 * scale,
            offset.1 * scale,
            color.is_some(),
            rows(),
        )
    };
}

fn shadow_pass(image: &mut Floats, l: &Layer, scale: f64, linear: bool) {
    let look = shadow_look(l);
    if linear {
        recode(image, true);
    }
    if look.only {
        shadow_alone(image, l.shadow, look.color, look.offset, scale);
    } else {
        halo_behind(image, l.shadow, Some(look.color), look.offset, scale);
    }
    if linear {
        recode(image, false);
    }
}

/// Shadow Only: the soft, tinted copy where it falls, and nothing of the
/// layer over it.
fn shadow_alone(image: &mut Floats, radius: f64, color: [f32; 4], offset: (f64, f64), scale: f64) {
    let blur_radius = 0f64.max(radius * scale);
    let mut halo = match soften_kept(image, blur_radius) {
        Soft::Whole(halo) => halo,
        Soft::Small(small) => bilinear_upsample(&small, image.width, image.height),
    };
    tint(&mut halo, color);
    let mut alone = Floats::new(image.width, image.height);
    let stride = alone.stride();
    // SAFETY: each picture with its own size and stride.
    unsafe {
        soften::halo_behind_shifted(
            alone.px.as_mut_ptr(),
            stride,
            alone.width,
            alone.height,
            halo.px.as_ptr(),
            halo.stride(),
            halo.width,
            halo.height,
            offset.0 * scale,
            offset.1 * scale,
            true,
            rows(),
        )
    };
    *image = alone;
}

fn glow_pass(image: &mut Floats, l: &Layer, scale: f64, linear: bool) {
    // A glow is light: back from linear light as light.
    if linear {
        recode(image, true);
    }
    halo_behind(image, l.glow, None, (0.0, 0.0), scale);
    if linear {
        from_linear_as_light(image);
    }
}

/// A Gaussian Blur's Blur Dimensions and Repeat Edge Pixels. The edges are those
/// of a picture -- footage, a fill, a group -- or of the frame, under an Effect
/// Layer: a shape's or a text's box is where its drawing happens to end.
fn blur_way(l: &Layer) -> soften::Way {
    let kept = surface::kept(l, "Gaussian Blur");
    let dimensions = surface::int_of(kept.and_then(|s| s.get("dimensions")), 0);
    let edges = kept.is_some_and(|s| s.bool_or("repeatEdge", false)) && matches!(l.kind.as_bytes(), b"image" | b"video" | b"fill" | b"group" | b"effect");
    soften::Way { across: dimensions != 2, down: dimensions != 1, edges }
}

/// The radius of the Gaussian Blur a layer's effects end in, both ways; none
/// where it is another they end in, or there are none.
pub(crate) fn ends_blurred(l: &Layer) -> f64 {
    let runs = |name: &String| l.applied_effects.bool_or(name, false) && !l.hidden_effects.bool_or(name, false);
    let last = effect_order(l).into_iter().rev().find(runs);
    let way = blur_way(l);
    if last.is_some_and(|name| name == "Gaussian Blur") && way.across && way.down { l.blur.max(0.0) } else { 0.0 }
}

/// The blur of its own that is the last of a layer's effects to do anything at this
/// moment: both ways, all of it let through, over edges that end softly, and nothing
/// before it that would look otherwise on a smaller picture (softer.rs).
pub(crate) fn last_blur(l: &Layer, c: &Chain) -> Option<crate::softer::Blur> {
    let plain = || blur_way(l) == (soften::Way { across: true, down: true, edges: false }) && settings::opacity(l, "Gaussian Blur") >= 1.0;
    if !(l.blur > 0.0 && plain()) {
        return None;
    }
    let order = crate::recipe::order(l, c.frames, c.li);
    let mut awake = order.iter().rev().filter(|name| !matches!(step_of(l, name, c, &[]), Step::Nothing));
    awake.next().filter(|name| *name == "Gaussian Blur")?;
    let mut by_the_edges = false;
    for name in awake {
        by_the_edges |= crate::softer::at_any_size(l, name, c)?;
    }
    Some(crate::softer::Blur { radius: l.blur, by_the_edges })
}

/// How a blur of `radius` over a picture so large is worked out: the half-width of its
/// boxes, on a copy so many times smaller.
pub(crate) fn blur_boxes(radius: f64, (width, height): (i32, i32)) -> (i32, i32) {
    let (r, k) = (box_radius(radius), blur_reduction(radius, width, height));
    (if k > 1 { 1.max((r + k / 2) / k) } else { r }, k)
}

/// `input` blurred the way `way` says, the layer lying in it at `b`: its edges
/// kept solid where they are to be.
fn blurred_along(input: Floats, radius: f64, way: soften::Way, b: Rect) -> Floats {
    let along = |src: *const f32, stride: isize, w: i32, h: i32, r: i32| -> Floats {
        let mut out = Floats::new(w, h);
        // SAFETY: a w x h part of a picture `stride` floats a row, and one of that size.
        unsafe { soften::soften_along(src, stride, w, h, r, way, out.px.as_mut_ptr(), out.stride(), rows(), each()) };
        out
    };
    let (w, h) = (input.width, input.height);
    let r = box_radius(radius);
    if !way.edges {
        return along(input.px.as_ptr(), input.stride(), w, h, r);
    }
    // The pixels wholly inside the box; those its edges cut are worked out from
    // the nearest of them, as much of each as the box covers.
    let (x0, x1) = (((b.x - 1e-3).ceil() as i32).max(0), ((b.right() + 1e-3).floor() as i32).min(w));
    let (y0, y1) = (((b.y - 1e-3).ceil() as i32).max(0), ((b.bottom() + 1e-3).floor() as i32).min(h));
    if x1 <= x0 || y1 <= y0 {
        return soften(input, radius);
    }
    let (iw, ih) = (x1 - x0, y1 - y0);
    // SAFETY: within the picture.
    let from = unsafe { input.px.as_ptr().offset(y0 as isize * input.stride() + x0 as isize * 4) };
    // A wide blur both ways on a smaller copy, as `soften` has it.
    let k = if way.across && way.down { blur_reduction(radius, iw, ih) } else { 1 };
    let inside = if k > 1 {
        let (sw, sh) = ((iw / k).max(1), (ih / k).max(1));
        let mut small = Floats::new(sw, sh);
        // SAFETY: the part and the copy are the sizes given.
        unsafe { soften::box_downsample(from, input.stride(), iw, ih, small.px.as_mut_ptr(), small.stride(), sw, sh, rows()) };
        let small = along(small.px.as_ptr(), small.stride(), sw, sh, 1.max((r + k / 2) / k));
        bilinear_upsample(&small, iw, ih)
    } else {
        along(from, input.stride(), iw, ih, r)
    };
    drop(input);
    let covered = |at: i32, lo: f64, hi: f64| ((f64::from(at) + 1.0).min(hi) - f64::from(at).max(lo)).clamp(0.0, 1.0) as f32;
    let across: Vec<f32> = (0..w).map(|x| if (x0..x1).contains(&x) { 1.0 } else { covered(x, b.x, b.right()) }).collect();
    let mut out = Floats::new(w, h);
    let line = w as usize * 4;
    crate::share::each_row(&mut out.px, line, w as usize, |y, row| {
        let y = y as i32;
        let down = if (y0..y1).contains(&y) { 1.0 } else { covered(y, b.y, b.bottom()) };
        if down <= 0.0 {
            return;
        }
        let from = &inside.px[(y.clamp(y0, y1 - 1) - y0) as usize * iw as usize * 4..][..iw as usize * 4];
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let much = across[x] * down;
            if much > 0.0 {
                let at = ((x as i32).clamp(x0, x1 - 1) - x0) as usize * 4;
                for c in 0..4 {
                    px[c] = from[at + c] * much;
                }
            }
        }
    });
    out
}

fn blur_pass(image: &mut Floats, l: &Layer, scale: f64, linear: bool, b: Rect) {
    if linear {
        recode(image, true);
    }
    let way = blur_way(l);
    let input = std::mem::replace(image, Floats::new(0, 0));
    *image = if way == (soften::Way { across: true, down: true, edges: false }) {
        soften(input, l.blur * scale)
    } else {
        // An Effect Layer's edges are the frame's, where what is beneath ends.
        let b = if l.kind == "effect" { Rect::new(0.0, 0.0, f64::from(input.width), f64::from(input.height)) } else { b };
        blurred_along(input, l.blur * scale, way, b)
    };
    if linear {
        recode(image, false);
    }
}

/// An effect let through in part (Effect Opacity): what it made laid over what
/// it was given, `through` of it.
fn let_through(image: &mut Image, before: Image, through: f64) {
    let before = Floats::from_image(before);
    premultiplied_pass(image, |made| {
        if made.px.len() != before.px.len() {
            return;
        }
        let k = through as f32;
        let line = made.width.max(1) as usize * 4;
        crate::share::rows_read(&mut made.px, line, &before.px, line, line / 4, |_, made, before| {
            made.iter_mut().zip(before).for_each(|(m, &b)| *m = b + (*m - b) * k);
        });
    });
}

/// The effects every layer may carry, in the order they run unless the
/// layer keeps one of its own (layerEffectOrder).
const DEFAULT_ORDER: [&str; 25] = [
    "Fill",
    "Gradient",
    "Tint",
    "Exposure",
    "Levels",
    "Curves",
    "Brightness & Contrast",
    "HSL",
    "Vibrance",
    "Color Balance",
    "Three-Way Color Corrector",
    "Temperature & Tint",
    "Black & White",
    "RGB Split",
    "Film Grain",
    "Vignette",
    "Noise",
    "Turbulent Noise",
    "Displacement Map",
    "Linear Wipe",
    "Radial Wipe",
    "Stroke",
    "Drop Shadow",
    "Glow",
    "Gaussian Blur",
];

/// layerEffectOrder: the layer's own order first, as far as it names
/// effects there are, then the rest in the usual order.
pub fn effect_order(l: &Layer) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    for value in &l.effect_order {
        let Json::String(name) = value else { continue };
        let name = name.to_str().into_owned();
        if name.is_empty() || order.contains(&name) {
            continue;
        }
        if DEFAULT_ORDER.contains(&name.as_str()) || (name == "Text-Animation" && l.kind == "text") || l.applied_effects.bool_or(&name, false) {
            order.push(name);
        }
    }
    for name in DEFAULT_ORDER {
        if !order.iter().any(|o| o == name) {
            order.push(name.to_string());
        }
    }
    if l.kind == "text" && !order.iter().any(|o| o == "Text-Animation") {
        order.push("Text-Animation".to_string());
    }
    for m in l.applied_effects.members() {
        let key = m.key.to_str().into_owned();
        if m.value.to_bool(false) && key != "Text-Animation" && !order.contains(&key) {
            order.push(key);
        }
    }
    order
}

fn hidden(l: &Layer, name: &str) -> bool {
    l.hidden_effects.bool_or(name, false)
}

/// What the chain needs besides the layer: the packs, the layer's values
/// at its frame, and the Main's light.
#[derive(Clone, Copy)]
pub struct Chain<'a> {
    pub packs: &'a Packs,
    /// The program's own effects (OpenFX), when it has handed them over.
    pub host: Option<&'a dyn crate::host::HostEffects>,
    pub frames: &'a Frames<'a>,
    pub li: usize,
    /// The layer's own frame.
    pub t: f64,
    pub fps: i32,
    pub linear_light: bool,
    /// The layer drawn at another of its frames as its raster is drawn,
    /// before its effects -- for a host effect that reads the frames around
    /// this one; None where it cannot be had.
    pub source_at: Option<&'a (dyn Fn(f64) -> Option<std::sync::Arc<Still>> + Sync)>,
    /// Another layer's picture for a host effect's input
    /// (HostRender::other_layer).
    pub other_layer: Option<&'a (dyn Fn(&str, bool) -> Option<Pixmap> + Sync)>,
    /// Beneath an Effect Layer over a part of the frame: what each effect that goes by
    /// its layer's box is given of the picture, by its number (`PackEffect::serial`),
    /// where that is not all of it (`needs::beneath`). What it makes is put back in
    /// its place.
    pub(crate) boxed: &'a [(u64, wavy_gpu::Part)],
    /// What the picture is made of, followed as the effects run (follow.rs):
    /// what they ask for noted, and what a change will want again kept.
    pub(crate) follow: Option<&'a crate::follow::Follower<'a>>,
    /// The picture is made for an effect to read -- another layer's: a map, a
    /// texture, a matte --, not to be seen: the card keeps it in whole floats
    /// all the way to its bytes. (An effect that moves pixels by a map makes
    /// half a pixel's way of one level's difference in it.)
    pub(crate) read: bool,
    /// The scale the layer's own blur is told, where the raster is drawn no finer than
    /// that blur leaves it (`raster::plan`): its boxes are as wide on the layer then as
    /// over one as large as it shows. None: the raster's.
    pub(crate) soft: Option<f64>,
}

impl Chain<'_> {
    /// The scale the program's own effect `name` is told, over a raster of `scale`.
    fn scale_of(&self, name: &str, scale: f64) -> f64 {
        self.soft.filter(|_| name == "Gaussian Blur").unwrap_or(scale)
    }
}

/// What a chain makes: in memory, or on the card alone where the frame is put
/// together there.
pub(crate) enum Made {
    Here(Pixmap),
    There(Arc<Still>),
}

impl Made {
    pub(crate) fn still(self) -> Arc<Still> {
        match self {
            Made::Here(picture) => Arc::new(Still::from(picture)),
            Made::There(still) => still,
        }
    }

    pub(crate) fn pixels(self) -> Pixmap {
        match self {
            Made::Here(picture) => picture,
            Made::There(still) => Arc::try_unwrap(still).map_or_else(|still| still.pixels().clone(), Still::into_pixels),
        }
    }
}

/// What one step of the chain does (applyLayerEffects's stepOf).
enum Step<'a> {
    Nothing,
    PerPixel(&'a PackEffect, Vec<f32>),
    Other,
}

/// A float premultiplied pass over the picture.
fn premultiplied_pass(image: &mut Image, pass: impl FnOnce(&mut Floats)) {
    let taken = std::mem::replace(image, Image::new(0, 0, Format::Pm8));
    let mut f = Floats::from_image(taken);
    pass(&mut f);
    *image = f.into_image();
}

/// A straight float pass over the picture.
fn straight_pass(image: &mut Image, pass: impl FnOnce(&mut Image)) {
    let taken = std::mem::replace(image, Image::new(0, 0, Format::Pm8));
    let mut straight = taken.into_format(Format::F32);
    pass(&mut straight);
    *image = straight;
}

/// What the effect `name` does in the chain, `graded` being done already.
fn step_of<'c>(l: &Layer, name: &str, c: &Chain<'c>, graded: &[String]) -> Step<'c> {
    if graded.iter().any(|g| g == name) || crate::recipe::of(l, c.frames, c.li).is_some_and(|recipe| recipe.asleep(name)) {
        return Step::Nothing;
    }
    // Nothing of it let through, it need not run; let through in part, it is
    // run by itself.
    let through = settings::opacity(l, name);
    if through <= 0.0 {
        return Step::Nothing;
    }
    let applied = surface::on(l, name);
    match name {
        "Fill" => return if applied && !surface::vector_fill(l) { Step::Other } else { Step::Nothing },
        "Gradient" => return if applied && !surface::vector_gradient(l) { Step::Other } else { Step::Nothing },
        _ => {}
    }
    if let Some(e) = c.packs.effect(name) {
        if !applied {
            return Step::Nothing;
        }
        let values = packs::values(l, e, c.frames, c.li, c.t);
        if packs::idle(l, e, &values) {
            return Step::Nothing;
        }
        if through < 1.0 || !packs::per_pixel(e) {
            return Step::Other;
        }
        return Step::PerPixel(e, values);
    }
    match name {
        "Stroke" => if applied && !surface::vector_stroke(l) { Step::Other } else { Step::Nothing },
        "Drop Shadow" => if l.shadow != 0.0 && !hidden(l, name) { Step::Other } else { Step::Nothing },
        "Glow" => if l.glow != 0.0 && !hidden(l, name) { Step::Other } else { Step::Nothing },
        "Gaussian Blur" => if l.blur != 0.0 && !hidden(l, name) { Step::Other } else { Step::Nothing },
        // A host's effect (an OpenFX plug-in).
        _ => if applied && c.host.is_some_and(|h| h.has(name)) { Step::Other } else { Step::Nothing },
    }
}

/// The effect a layer's picture is all made by, whatever is drawn in it before: the last
/// of its chain that does anything, where it is one that `tells` of what it draws by
/// itself (`Effect::covers`, `Effect::draws`) -- and its values there.
pub(crate) fn made_by_one<'c>(l: &Layer, c: &Chain<'c>, tells: fn(&wavy_sdk::Effect) -> bool) -> Option<(&'c PackEffect, Vec<f32>)> {
    let order = crate::recipe::order(l, c.frames, c.li);
    let last = order.iter().rev().find(|name| !matches!(step_of(l, name, c, &[]), Step::Nothing))?;
    let e = c.packs.effect(last).filter(|e| tells(&e.api) && settings::opacity(l, last) >= 1.0)?;
    Some((e, packs::values(l, e, c.frames, c.li, c.t)))
}

/// The pixels of a raster so large, `b` the layer's box on it, that all lies in which the
/// layer's effects leave there: as the last of them that does anything tells
/// (`Effect::lies`), whether it draws by itself or cuts the layer's own drawing, nothing
/// else being done to that before. The left, top, right and bottom, a pixel more on each
/// side for those that are read between two.
pub(crate) fn lies(l: &Layer, b: Rect, scale: f64, (width, height): (u32, u32), c: &Chain) -> Option<[u32; 4]> {
    let order = crate::recipe::order(l, c.frames, c.li);
    let mut awake = order.iter().rev().filter(|name| !matches!(step_of(l, name, c, &[]), Step::Nothing));
    let last = awake.next()?;
    let e = c.packs.effect(last).filter(|e| e.api.lies.is_some() && settings::opacity(l, last) >= 1.0)?;
    let when = When { b, scale, seconds: c.t / f64::from(c.fps.max(1)), frame: c.t };
    let ([x0, y0, x1, y1], by_itself) = packs::lies_of(l, e, &packs::values(l, e, c.frames, c.li, c.t), when, (width, height))?;
    if width == 0 || height == 0 || (!by_itself && awake.next().is_some()) {
        return None;
    }
    let first = |v: f64, most: u32| (v.floor() - 1.0).clamp(0.0, f64::from(most - 1)) as u32;
    let last = |v: f64, from: u32, most: u32| ((v.ceil() + 1.0).clamp(0.0, f64::from(most)) as u32).max(from + 1);
    let (left, top) = (first(x0, width), first(y0, height));
    Some([left, top, last(x1, left, width), last(y1, top, height)])
}

/// applyLayerEffects: the layer's raster through its chain. `b` is the
/// box the layer covers in the raster's pixels, `scale` the raster's.
/// `None` when nothing in the chain ran (the raster stands as drawn); what
/// comes out is made of the raster's own memory otherwise.
pub fn apply(input: &mut Pixmap, l: &Layer, b: Rect, scale: f64, c: &Chain) -> Option<Pixmap> {
    apply_until(Begin::Taken(input), l, b, scale, c, None, None, false, None).map(Made::pixels)
}

/// The same over a picture that may be on the card, laid with its corner at
/// `at` of one `size` large, nothing round it; and what comes out may stay
/// there. Where every effect of the chain is the card's, nothing is carried
/// and nobody waits; else the picture is brought down for the processor.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_over(under: &Arc<Still>, at: (i32, i32), size: (u32, u32), l: &Layer, b: Rect, scale: f64, c: &Chain) -> Option<Arc<Still>> {
    let (width, height) = (size.0 as i32, size.1 as i32);
    let when = When { b, scale, seconds: c.t / f64::from(c.fps.max(1)), frame: c.t };
    if crate::card::usable().is_some() {
        let order = crate::recipe::order(l, c.frames, c.li);
        let nothing = |from: usize| order[from..].iter().all(|next| matches!(step_of(l, next, c, &[]), Step::Nothing));
        if nothing(0) {
            return None;
        }
        if let Some(mut run) = card_run(l, &order, 0, None, 0.0, (width, height, true), c, &[], when).filter(|run| nothing(run.end)) {
            let carried = crate::card::Carried { up: under.is_here().then_some(true), down: None };
            if crate::card::way(&run.drawings, width, height, carried, run.smaller) != crate::card::Way::Processor {
                let source = wavy_gpu::Source::Still { still: under.clone(), at, less: 1 };
                let told = told_of(l, &run.effects, &order);
                if let Ok(made) = crate::card::draw_staying(&mut run.drawings, source, width, height, told) {
                    return Some(made);
                }
            }
        }
    }
    let mut picture = Pixmap::new(size.0, size.1)?;
    crate::lay::put(&mut picture, under, at.0, at.1);
    apply_until(Begin::Taken(&mut picture), l, b, scale, c, None, None, true, None).map(Made::still)
}

/// What each effect of a run took put down by its name, once the card has told.
fn told_of(l: &Layer, effects: &[(usize, Member)], order: &[String]) -> impl FnOnce(Vec<f64>) + Send + 'static {
    let who = l.id.to_str().into_owned();
    let names: Vec<String> = if crate::timing::untimed() { Vec::new() } else { effects.iter().map(|(k, _)| order[*k].clone()).collect() };
    move |took| names.iter().zip(took).for_each(|(name, ms)| crate::timing::record(&who, name, ms))
}

/// Where a chain is run from: the layer's drawing, or the picture kept as it
/// reached one of its effects (`kept_stage`).
pub(crate) enum Begin<'a> {
    Drawn(&'a Pixmap),
    /// The same, to be made into what comes out where it lies: left as it was
    /// only when no effect ran.
    Taken(&'a mut Pixmap),
    /// The same, kept besides: what the card runs over it reads it where the card
    /// has it.
    Still(&'a Arc<Still>),
    Kept(&'a Stage),
}

/// `apply` from `from`, `chain` naming what the picture is made of at each
/// effect (Follower::chain): an effect that asked for more told on in it. What
/// comes out may stay on the card where `stays`.
pub(crate) fn apply_followed(from: Begin, l: &Layer, b: Rect, scale: f64, c: &Chain, chain: &mut Vec<Option<u64>>, stays: bool) -> Option<Made> {
    apply_until(from, l, b, scale, c, None, Some(chain), stays, None)
}

/// The same where no more than these squares of what comes out are looked at: the others
/// are clear, where the effects need not make them. What the card makes of it, where that
/// `stays` there, is no larger than the box they lie in (`Wanted::bounds`).
pub(crate) fn apply_wanted(from: Begin, l: &Layer, b: Rect, scale: f64, c: &Chain, chain: &mut Vec<Option<u64>>, stays: bool, wanted: &Wanted) -> Option<Made> {
    apply_until(from, l, b, scale, c, None, Some(chain), stays, Some(wanted))
}

/// Told to the steps of a run, the last of its chain, that no more than this is looked at
/// of what comes out: gone back through as `in_part` does.
fn seen_of(l: &Layer, run: &mut CardRun, (size, when): ((i32, i32), When), wanted: &Wanted) {
    let (mut made, mut rows) = (wanted.clone(), wanted.rows(size));
    for (drawing, (_, member)) in run.drawings.iter_mut().zip(&run.effects).rev() {
        let step = &mut drawing.step;
        let from = match (&step.work, member) {
            _ if step.through < 1.0 || step.work.part().is_some() => None,
            (wavy_gpu::Work::Soft(soft), _) => Some(soft_made_from(soft, &made)),
            (_, Member::Pack(e, values)) => packs::made_from_there(l, e, values, when, size, &made),
            (_, Member::Own) => None,
        };
        // (It makes no more all the same, though it may read all there is.)
        let mut given = from.unwrap_or_else(|| made.whole());
        given.join(&made);
        let given_rows = given.rows(size);
        if step.through >= 1.0 && step.work.part().is_none() {
            step.seen = Some(wavy_gpu::Within { given: given.bounds(size), made: made.bounds(size), given_rows: given_rows.clone(), made_rows: rows });
        }
        if given.share() >= 1.0 {
            break;
        }
        (made, rows) = (given, given_rows);
    }
}

/// What a blur of the card's makes these squares of its own from.
fn soft_made_from(soft: &wavy_gpu::Soft, made: &Wanted) -> Wanted {
    if soft.smaller > 1 {
        return made.whole();
    }
    let off = match soft.laid {
        wavy_gpu::Laid::Shadow { offset, .. } => offset.0.abs().max(offset.1.abs()) + 1.0,
        _ => 0.0,
    };
    made.grown(f64::from(soft.half) * 3.0 + off)
}

/// One of a chain's effects made in part: which it is, what it is given of its picture and
/// what is looked at of the one it makes.
struct Part {
    at: usize,
    given: Wanted,
    wanted: Wanted,
}

/// The effects at the end of a chain that need make no more than is wanted of what comes
/// out of it, gone back through from the last, each asked what of the picture it is given it
/// makes that from. None before `first`, and none before one that must have all of it, or
/// will.
fn in_part(l: &Layer, order: &[String], c: &Chain, graded: &[String], first: usize, (size, when): ((i32, i32), When), wanted: &Wanted) -> Vec<Part> {
    /// So much of the picture and it is made whole: that goes a little quicker.
    const NEARLY_ALL: f64 = 0.85;
    let mut parts = Vec::new();
    let mut wanted = wanted.clone();
    for at in (first..order.len()).rev() {
        let name = order[at].as_str();
        let step = step_of(l, name, c, graded);
        if matches!(step, Step::Nothing) {
            continue;
        }
        let from = match (step, c.packs.effect(name)) {
            _ if settings::opacity(l, name) < 1.0 => None,
            (Step::PerPixel(e, values), _) => packs::made_from(l, e, &values, when, size, &wanted),
            (_, Some(e)) => packs::made_from(l, e, &packs::values(l, e, c.frames, c.li, c.t), when, size, &wanted),
            _ if name == "Gaussian Blur" => blur_made_from(l, c.scale_of(name, when.scale), size, &wanted),
            _ => None,
        };
        let Some(mut given) = from else { break };
        given.join(&wanted);
        let next = given.clone();
        parts.push(Part { at, given, wanted: std::mem::replace(&mut wanted, next) });
        if wanted.share() >= 1.0 {
            break;
        }
    }
    while parts.last().is_some_and(|part| part.wanted.share() > NEARLY_ALL) {
        parts.pop();
    }
    parts.reverse();
    parts
}

/// Whether the last of the layer's effects that does anything over a picture so large is one
/// to be made in part: by the processor, or `there`, by the card, which draws no more of any
/// picture than is asked for. Of no use else: all of it would be made each time, and kept as
/// a part of it that nothing but this can be drawn from.
pub(crate) fn ends_in_part(l: &Layer, c: &Chain, (b, scale): (Rect, f64), size: (i32, i32), there: bool) -> bool {
    let order = crate::recipe::order(l, c.frames, c.li);
    let last = order.iter().rev().find_map(|name| match step_of(l, name, c, &[]) {
        Step::Nothing => None,
        step => Some((name.as_str(), step)),
    });
    let Some((name, step)) = last.filter(|(name, _)| settings::opacity(l, name) >= 1.0) else { return false };
    let when = When { b, scale, seconds: c.t / f64::from(c.fps.max(1)), frame: c.t };
    match (step, c.packs.effect(name)) {
        (_, Some(e)) if there && (e.own.is_some() || e.card.is_some()) => true,
        (Step::PerPixel(e, values), _) => packs::rounds_here(e, &values, size, when).is_some(),
        (_, Some(e)) => packs::rounds_here(e, &packs::values(l, e, c.frames, c.li, c.t), size, when).is_some(),
        _ if there && crate::card::blurs() && matches!(name, "Gaussian Blur" | "Glow" | "Drop Shadow") => true,
        _ => name == "Gaussian Blur" && blur_made_from(l, c.scale_of(name, scale), size, &Wanted::none(size)).is_some(),
    }
}

/// What the layer's own blur makes these squares of its own from; none where it is one not
/// to be made in part: on a smaller copy, one way only, or solid to its edges.
fn blur_made_from(l: &Layer, scale: f64, (width, height): (i32, i32), wanted: &Wanted) -> Option<Wanted> {
    let radius = l.blur * scale;
    let plain = blur_way(l) == (soften::Way { across: true, down: true, edges: false }) && width.max(height) <= 8192;
    (plain && blur_reduction(radius, width, height) <= 1).then(|| wanted.grown(soften::reaches(box_radius(radius)) as f64))
}

/// `blur_pass` where `blur_made_from` told what it needs.
fn blur_in_part(image: &mut Image, l: &Layer, scale: f64, linear: bool, given: &Wanted, wanted: &Wanted) {
    let taken = std::mem::replace(image, Image::new(0, 0, Format::Pm8));
    let (width, height) = (taken.width, taken.height);
    let mut working = taken.part_into_format(Format::F32Pm, given.squares());
    let line = width as usize * 4;
    let recode = |px: &mut [f32], of: &Wanted, to_linear: bool| {
        crate::share::chunks(px, line * SQUARE, |row, rows| {
            let (squares, high) = (of.squares(), (rows.len() / line) as i32);
            for (from, to) in squares.runs(row * SQUARE, width as usize) {
                let here = Parallel { run: rows_here, host: std::ptr::null_mut() };
                // SAFETY: rows of the picture, from one of its columns to another.
                unsafe { soften::recode(rows.as_mut_ptr().add(from * 4), line as isize, (to - from) as i32, high, to_linear, here) };
            }
        });
    };
    if linear {
        recode(working.floats_mut(), given, true);
    }
    let from = working.floats();
    let mut made = crate::pixels::as_left(from.len());
    // SAFETY: both pictures are that size, the squares those of one.
    unsafe { soften::soften_wanted(from.as_ptr(), line as isize, width, height, box_radius(l.blur * scale), made.as_mut_ptr(), line as isize, wanted.squares(), rows(), each()) };
    if linear {
        recode(&mut made, wanted, false);
    }
    *image = Image { width, height, format: Format::F32Pm, store: Store::Floats(made) };
}

/// The picture kept as it reached an effect of `chain`, all before which
/// stands as it was: run on from there, the chain comes out as run whole --
/// none where the change ahead has the effects behind run otherwise (the
/// pixel-by-pixel ones at a chain's tail are run as one).
pub(crate) fn kept_stage(l: &Layer, c: &Chain, chain: &[Option<u64>]) -> Option<std::sync::Arc<Stage>> {
    let follow = c.follow?;
    let stage = follow.stage(chain)?;
    let mut per_pixel = false;
    for name in &follow.order[..stage.at.min(follow.order.len())] {
        match step_of(l, name, c, &stage.graded) {
            Step::Other => per_pixel = false,
            Step::PerPixel(..) => per_pixel = true,
            Step::Nothing => {}
        }
    }
    let more = || follow.order[stage.at..].iter().any(|name| matches!(step_of(l, name, c, &stage.graded), Step::Other));
    (!per_pixel || more()).then_some(stage)
}

/// Effects one after another that the card may draw in one go (card.rs).
struct CardRun<'a> {
    drawings: Vec<crate::card::Drawing>,
    /// Which they are: their places in the order, and how the processor would
    /// draw them.
    effects: Vec<(usize, Member<'a>)>,
    /// The place after the last of them, and after what does nothing behind it.
    end: usize,
    /// How many times smaller the widest blur's copy is.
    smaller: i32,
    /// Whether it is the chain's head, over the raster as it was drawn.
    head: bool,
}

enum Member<'a> {
    Pack(&'a PackEffect, Vec<f32>),
    /// The program's own blur, glow or shadow.
    Own,
}

/// The run of the card's effects that begins at `at`: as far as the first that
/// is the processor's -- or the one being changed, `changed`, where what comes
/// before it takes long enough to be kept (`spent` milliseconds of it have gone
/// by). None where the effect at `at` is no effect of the card's. (`eight`: the
/// picture is in 8 bits.)
#[allow(clippy::too_many_arguments)]
fn card_run<'a>(l: &Layer, order: &[String], at: usize, changed: Option<usize>, spent: f64, (width, height, eight): (i32, i32, bool), c: &Chain<'a>, graded: &[String], when: When) -> Option<CardRun<'a>> {
    let mut run = CardRun { drawings: Vec::new(), effects: Vec::new(), end: at, smaller: 1, head: false };
    for (k, name) in order.iter().enumerate().skip(at) {
        if !matches!(step_of(l, name, c, graded), Step::Nothing) {
            let through = settings::opacity(l, name);
            let (mut drawing, member) = match c.packs.effect(name) {
                Some(e) => {
                    let values = packs::values(l, e, c.frames, c.li, c.t);
                    let drawing = match e.own {
                        Some(_) => crate::own::on_card(l, e, &values, when.scale, c.linear_light, (width, height)),
                        None => packs::on_card(e, &values, (width, height), part_for(e, c), when, through),
                    };
                    let Some(drawing) = drawing else { break };
                    (drawing, Member::Pack(e, values))
                }
                None => {
                    let Some(drawing) = own_drawing(l, name, c.scale_of(name, when.scale), c.linear_light, (width, height)) else { break };
                    (drawing, Member::Own)
                }
            };
            if let wavy_gpu::Work::Soft(soft) = &drawing.step.work {
                (run.smaller, drawing.step.through) = (run.smaller.max(soft.smaller), through as f32);
            }
            if c.read {
                (drawing.step.halves, drawing.step.exact) = (false, true);
            }
            if changed == Some(k) && k > at {
                let before = crate::card::estimate(&run.drawings, width, height, crate::card::Carried { up: Some(eight), down: Some(false) });
                if before.is_none_or(|ms| spent + ms > crate::follow::WORTH_KEEPING) {
                    break;
                }
            }
            run.drawings.push(drawing);
            run.effects.push((k, member));
        }
        run.end = k + 1;
    }
    (!run.effects.is_empty()).then_some(run)
}

/// The part of the picture the effect is given, where that is not all of it.
fn part_for(e: &PackEffect, c: &Chain) -> Option<wavy_gpu::Part> {
    c.boxed.iter().find(|(of, _)| *of == e.serial.number()).map(|&(_, part)| part)
}

/// The program's own soft effects, by the place their costs are kept in.
fn own_place(name: &str) -> u64 {
    match name {
        "Gaussian Blur" => 0,
        "Glow" => 1,
        _ => 2,
    }
}

/// The same as the card draws it over a picture of this size, all of it let through.
pub(crate) fn own_drawing(l: &Layer, name: &str, scale: f64, linear: bool, (width, height): (i32, i32)) -> Option<crate::card::Drawing> {
    let soft = own_on_card(l, name, scale, linear, width, height)?;
    let step = wavy_gpu::Step { work: wavy_gpu::Work::Soft(soft), through: 1.0, expected: None, halves: true, exact: false, seen: None };
    Some(crate::card::Drawing { serial: crate::card::own_serial(own_place(name), soft.smaller), step })
}

/// The program's own blur, glow or shadow as the card does it, where it may.
fn own_on_card(l: &Layer, name: &str, scale: f64, linear: bool, width: i32, height: i32) -> Option<wavy_gpu::Soft> {
    crate::card::blurs().then(|| own_soft(l, name, scale, linear, width, height)).flatten()
}

/// The same told to the card: not in linear light, nor a blur whose edges
/// repeat.
pub(crate) fn own_soft(l: &Layer, name: &str, scale: f64, linear: bool, width: i32, height: i32) -> Option<wavy_gpu::Soft> {
    if linear {
        return None;
    }
    let soft = |radius: f64, across: bool, down: bool, laid: wavy_gpu::Laid| {
        let r = box_radius(radius);
        let smaller = if across && down { blur_reduction(radius, width, height) } else { 1 };
        let half = if smaller > 1 { 1.max((r + smaller / 2) / smaller) } else { r };
        wavy_gpu::Soft { half, smaller, across, down, laid }
    };
    match name {
        "Gaussian Blur" => {
            let way = blur_way(l);
            (!way.edges).then(|| soft(l.blur * scale, way.across, way.down, wavy_gpu::Laid::Instead))
        }
        "Glow" => Some(soft(0f64.max(l.glow * scale), true, true, wavy_gpu::Laid::Behind)),
        "Drop Shadow" => {
            let look = shadow_look(l);
            let offset = (look.offset.0 * scale, look.offset.1 * scale);
            Some(soft(0f64.max(l.shadow * scale), true, true, wavy_gpu::Laid::Shadow { color: look.color, offset, alone: look.only }))
        }
        _ => None,
    }
}

/// The program's own blur, glow or shadow on the processor, what it took told
/// to the card's route where the card could have done it.
pub(crate) fn own_pass(image: &mut Image, l: &Layer, name: &str, scale: f64, linear: bool, b: Rect) {
    let began = std::time::Instant::now();
    let (width, height) = (image.width, image.height);
    premultiplied_pass(image, |f| match name {
        "Drop Shadow" => shadow_pass(f, l, scale, linear),
        "Glow" => glow_pass(f, l, scale, linear),
        _ => blur_pass(f, l, scale, linear, b),
    });
    if let Some(soft) = own_on_card(l, name, scale, linear, width, height) {
        crate::card::processor_took(crate::card::own_serial(own_place(name), soft.smaller), began.elapsed().as_secs_f64() * 1000.0, width, height, 1);
    }
}

/// Any of the effects drawn here over a picture on the processor, set as layer `l` keeps
/// it.
pub(crate) fn run_own(image: &mut Image, l: &Layer, name: &str, when: When, linear: bool) {
    match name {
        "Fill" => straight_pass(image, |i| surface::fill_pass(i, l)),
        "Gradient" => straight_pass(image, |i| surface::gradient_pass(i, l, when.b)),
        "Stroke" => straight_pass(image, |i| surface::stroke_pass(i, l, when.scale)),
        _ => own_pass(image, l, name, when.scale, linear, when.b),
    }
}

/// A piece of the picture's middle as the processor is timed on it, and what
/// it was cut away from.
fn trial_piece(image: &Image, smaller: i32) -> (Image, (i32, i32)) {
    let size = crate::card::trial_size(smaller);
    let (w, h) = (image.width.min(size.0), image.height.min(size.1));
    let at = ((image.width - w) / 2, (image.height - h) / 2);
    (image.part(wavy_gpu::Part { at, size: (w, h) }), at)
}

/// The effects of a run timed on the processor, on a piece of the picture.
fn trial(run: &CardRun, order: &[String], (mut piece, at): (Image, (i32, i32)), l: &Layer, c: &Chain, when: When) {
    let when = when.from(at);
    let graded = if run.head { grade_head(&mut piece, l, &order[..run.end], c, when) } else { Vec::new() };
    for (k, member) in &run.effects {
        if graded.iter().any(|name| *name == order[*k]) {
            continue;
        }
        match member {
            Member::Pack(e, values) => on_the_processor(&mut piece, None, l, e, values, when, None, false),
            Member::Own => own_pass(&mut piece, l, &order[*k], c.scale_of(&order[*k], when.scale), false, when.b),
        }
    }
}

/// Whether the layer's own drawing has the effect in it already.
fn in_the_drawing(l: &Layer, name: &str) -> bool {
    match name {
        "Fill" => surface::vector_fill(l),
        "Gradient" => surface::vector_gradient(l),
        "Stroke" => surface::vector_stroke(l),
        _ => false,
    }
}

/// The colour grades at the chain's head on the processor, over the raster's
/// 8-bit pixels themselves: which they were, what they took told to the card's
/// route where the card could have drawn them.
fn grade_head(image: &mut Image, l: &Layer, order: &[String], c: &Chain, when: When) -> Vec<String> {
    let began = std::time::Instant::now();
    let (w, h) = (image.width, image.height);
    let graded = packs::grade_leading_eight_bit(c.packs, image.bytes_mut(), w, h, l, order, c.frames, c.li, when, &|name| in_the_drawing(l, name));
    let ms = began.elapsed().as_secs_f64() * 1000.0;
    if !graded.is_empty() {
        let did: Vec<(&PackEffect, Vec<f32>)> = graded.iter().filter_map(|name| c.packs.effect(name)).map(|e| (e, packs::values(l, e, c.frames, c.li, c.t))).filter(|(e, values)| !packs::idle(l, e, values)).collect();
        for (e, values) in &did {
            told_to_card(e, values, ms / did.len() as f64, w, h, when);
        }
    }
    graded
}

/// An effect of a pack on the processor, over a `part` of the picture as though
/// there were no more of it where it is given one; what it took told to the card's
/// route where the card could have drawn it. (`linear`: the Main's light is, which
/// matters to the effects drawn here alone.)
#[allow(clippy::too_many_arguments)]
fn on_the_processor(image: &mut Image, part: Option<wavy_gpu::Part>, l: &Layer, e: &PackEffect, values: &[f32], when: When, asks: Option<&packs::Asks>, linear: bool) {
    if e.own.is_some() {
        return crate::own::run(image, l, e, values, when, linear);
    }
    let began = std::time::Instant::now();
    let ((width, height), when) = part.map_or(((image.width, image.height), when), |part| (part.size, when.from(part.at)));
    match part {
        Some(part) => packs::run_over_a_part(image, part, l, e, values, when, asks),
        None => packs::run_in_place_with(image, l, e, values, when, asks),
    }
    told_to_card(e, values, began.elapsed().as_secs_f64() * 1000.0, width, height, when);
}

fn told_to_card(e: &PackEffect, values: &[f32], ms: f64, width: i32, height: i32, when: When) {
    if let Some(on) = e.card.as_ref().filter(|_| crate::card::enabled() && !crate::timing::untimed()) {
        crate::card::processor_took(on.serial, ms, width, height, packs::rounds_for(e, values, width, height, when));
    }
}

/// The chain as far as effect `until`, that one left out (the picture as it
/// reaches it), or to its end; what it makes staying on the card where it is
/// made there and `stays`. `wanted`: what of it is looked at, where that is not all.
#[allow(clippy::too_many_arguments)]
fn apply_until(from: Begin, l: &Layer, b: Rect, scale: f64, c: &Chain, until: Option<&str>, mut chain: Option<&mut Vec<Option<u64>>>, stays: bool, wanted: Option<&Wanted>) -> Option<Made> {
    let when = When { b, scale, seconds: c.t / f64::from(c.fps.max(1)), frame: c.t };
    let order = crate::recipe::order(l, c.frames, c.li);
    let order = &order[..until.and_then(|stop| order.iter().position(|name| name == stop)).unwrap_or(order.len())];
    // Each effect timed where it runs, by the layer's id (timing.rs).
    let who = l.id.to_str();
    let who = who.as_ref();
    let began = std::time::Instant::now();
    // The effect whose settings are being changed, if any: what reaches it is
    // kept, so that the next change runs from there.
    let changed = match (c.follow, chain.as_deref()) {
        (Some(follow), Some(chain)) => follow.changed(chain),
        _ => None,
    };
    // The run of effects from `at` and how it goes, where the card may draw it.
    let judged = |at: usize, spent: f64, (width, height, eight): (i32, i32, bool), up: Option<bool>, graded: &[String]| -> Option<(CardRun, bool, crate::card::Way)> {
        crate::card::usable()?;
        // (Over the layer's own drawing the card keeps what it comes to in
        // between by itself: nothing is to be brought down for the next change.)
        let over_all = at == 0 && eight && graded.is_empty() && wavy_gpu::kept_between(width, height);
        let mut run = card_run(l, order, at, changed.filter(|_| !over_all), spent, (width, height, eight), c, graded, when)?;
        let to_bytes = order[run.end..].iter().all(|next| matches!(step_of(l, next, c, graded), Step::Nothing));
        if let Some(wanted) = wanted.filter(|_| to_bytes && stays) {
            seen_of(l, &mut run, ((width, height), when), wanted);
        }
        let carried = crate::card::Carried { up, down: if to_bytes && stays { None } else { Some(to_bytes) } };
        let way = crate::card::way(&run.drawings, width, height, carried, run.smaller);
        Some((run, to_bytes, way))
    };
    let of = |image: &Image| (image.width, image.height, !image.format.is_float());
    // Of a picture looked at in part, the effects that need make no more than that. (Not
    // those whose picture is to be kept for the next frame: that is one for all of it.)
    let key_at = |at: usize| chain.as_deref().and_then(|keys| keys.get(at).copied().flatten());
    let kept_from = changed.filter(|&at| c.follow.zip(key_at(at)).is_some_and(|(follow, key)| follow.may_be_kept(key)));
    let parts_of = |first: usize, graded: &[String], size: (i32, i32)| wanted.map_or_else(Vec::new, |wanted| in_part(l, order, c, graded, first.max(kept_from.unwrap_or(0)), (size, when), wanted));
    // Where a picture taken came from, to go back to if nothing runs.
    let mut home = None;
    // The run at its head, and how it goes; and to where it was run already.
    let mut head = None;
    let mut reached = 0;
    let (mut image, first, graded) = match from {
        Begin::Kept(stage) => {
            // (No more of it copied than is needed.)
            let parts = parts_of(stage.at, &stage.graded, (stage.image.width, stage.image.height));
            let first = parts.first().filter(|part| order[stage.at..part.at].iter().all(|name| matches!(step_of(l, name, c, &stage.graded), Step::Nothing)));
            (first.map_or_else(|| stage.image.clone(), |part| stage.image.copied_in(part.given.squares())), stage.at, stage.graded.clone())
        }
        Begin::Drawn(_) | Begin::Taken(_) | Begin::Still(_) => {
            let mut image = match from {
                Begin::Still(input) => {
                    head = judged(0, 0.0, (input.width() as i32, input.height() as i32, true), crate::card::carried_up(input), &[]);
                    let ran = head.as_mut().filter(|(.., way)| *way != crate::card::Way::Processor).and_then(|(run, to_bytes, way)| {
                        run.head = true;
                        draw_over(input, run, order, (*to_bytes, stays), *way == crate::card::Way::CardAndTrial, l, c, when)
                    });
                    match ran {
                        Some(Over::There(made)) => return Some(Made::There(made)),
                        Some(Over::Here(image, took)) => {
                            if let Some((run, ..)) = head.take() {
                                for ((k, _), ms) in run.effects.iter().zip(took) {
                                    crate::timing::record(who, &order[*k], ms);
                                }
                                reached = run.end;
                            }
                            image
                        }
                        None => Image::from_pixmap(input),
                    }
                }
                Begin::Taken(input) => {
                    let taken = std::mem::replace(input, Pixmap::new(1, 1).expect("a pixel"));
                    home = Some(input);
                    Image::owning(taken)
                }
                Begin::Drawn(input) => Image::from_pixmap(input),
                Begin::Kept(_) => unreachable!("run on from above"),
            };
            // The colour grades at its head go over the 8-bit pixels
            // themselves, where the card does not take them with the rest.
            if head.is_none() && reached == 0 {
                head = judged(0, 0.0, of(&image), Some(true), &[]);
            }
            let graded = match &mut head {
                _ if reached > 0 => Vec::new(),
                Some((run, _, way)) if *way != crate::card::Way::Processor => {
                    run.head = true;
                    Vec::new()
                }
                _ => grade_head(&mut image, l, order, c, when),
            };
            if !graded.is_empty() {
                // (What is left of the run is judged by itself.)
                head = None;
                let ms = began.elapsed().as_secs_f64() * 1000.0 / graded.len() as f64;
                for name in &graded {
                    crate::timing::record(who, name, ms);
                }
            }
            (image, 0, graded)
        }
    };
    let mut ran = first > 0 || reached > 0 || !graded.is_empty();
    let step_of = |name: &str| -> Step { step_of(l, name, c, &graded) };
    // (Not asked where the card is to do it all.)
    let there = stays && head.as_ref().is_some_and(|(_, to_bytes, way)| *to_bytes && *way != crate::card::Way::Processor);
    let parts = if there { Vec::new() } else { parts_of(first.max(reached), &graded, (image.width, image.height)) };
    // Whether an effect other than the grades at the head has run: what a
    // picture kept further on is the same after, whatever follows.
    let mut worked = first > 0 || reached > 0;
    // The effects before `drawn` are done, by the card; those before
    // `processors` are the processor's, as a run of them was judged.
    let (mut drawn, mut processors) = (first.max(reached), first.max(reached));
    for at in first..order.len() {
        let name = order[at].as_str();
        if at < drawn || graded.iter().any(|g| g == name) {
            continue;
        }
        if c.follow.is_some_and(crate::follow::Follower::stopped) {
            return None;
        }
        // The picture as it is here, kept for the next change of `changed`.
        let keep = |image: &Image| {
            if let (Some(follow), Some(key)) = (c.follow, chain.as_ref().and_then(|k| k.get(at).copied().flatten())) {
                if worked && at > first {
                    if follow.worth_keeping(image, began.elapsed().as_secs_f64() * 1000.0) {
                        follow.keep_stage(Stage { key, at, graded: graded.clone(), image: image.clone() });
                    } else {
                        follow.not_kept(key);
                    }
                }
            }
        };
        if changed == Some(at) {
            keep(&image);
        }
        // On the card, with as many after it as it can take in one go, where
        // that is the quicker way.
        if at >= processors {
            let judged = head.take().or_else(|| judged(at, began.elapsed().as_secs_f64() * 1000.0, of(&image), Some(!image.format.is_float()), &graded));
            if let Some((mut run, to_bytes, way)) = judged {
                processors = run.end;
                if way != crate::card::Way::Processor {
                    // The last of the chain, and nobody here is to read it: it
                    // stays there.
                    if to_bytes && stays {
                        if let Some(still) = draw_there(&mut image, &mut run, order, way == crate::card::Way::CardAndTrial, l, c, when) {
                            return Some(Made::There(still));
                        }
                    }
                    if let Some(took) = draw_on_card(&mut image, &mut run, order, to_bytes, way == crate::card::Way::CardAndTrial, l, c, when) {
                        for ((k, _), ms) in run.effects.iter().zip(took) {
                            crate::timing::record(who, &order[*k], ms);
                        }
                        (drawn, ran, worked) = (run.end, true, true);
                        continue;
                    }
                }
            }
        }
        // From here to the end no more than is looked at.
        if parts.first().is_some_and(|part| part.at == at) {
            for Part { at, given, wanted } in &parts {
                if c.follow.is_some_and(crate::follow::Follower::stopped) {
                    return None;
                }
                let name = order[*at].as_str();
                crate::timing::timed(who, &[name], || match (step_of(name), c.packs.effect(name)) {
                    (Step::PerPixel(e, values), _) => packs::run_in_part(&mut image, l, e, &values, when, given, wanted),
                    (_, Some(e)) => packs::run_in_part(&mut image, l, e, &packs::values(l, e, c.frames, c.li, c.t), when, given, wanted),
                    _ => blur_in_part(&mut image, l, c.scale_of(name, scale), c.linear_light, given, wanted),
                });
            }
            return image.part_into_format(Format::Pm8, parts.last()?.wanted.squares()).to_pixmap().map(Made::Here);
        }
        // From here to the end nothing but pixel-by-pixel effects: run as
        // one, a strip at a time, straight into the raster's own format.
        if let Step::PerPixel(..) = step_of(name) {
            let mut steps = Vec::new();
            let mut names = Vec::new();
            let mut tail = true;
            for next in &order[at..] {
                match step_of(next) {
                    Step::Other => {
                        tail = false;
                        break;
                    }
                    Step::PerPixel(e, values) => {
                        steps.push((e, values));
                        names.push(next.as_str());
                    }
                    Step::Nothing => {}
                }
            }
            if tail && changed.is_some_and(|d| d > at) {
                keep(&image);
            }
            let began = std::time::Instant::now();
            if tail && crate::timing::timed(who, &names, || packs::run_per_pixel(&mut image, Format::Pm8, &steps, l, when)) {
                let share = began.elapsed().as_secs_f64() * 1000.0 / steps.len() as f64;
                for (e, values) in &steps {
                    told_to_card(e, values, share, image.width, image.height, when);
                }
                return image.to_pixmap().map(Made::Here);
            }
        }
        let does = !matches!(step_of(name), Step::Nothing);
        worked |= does;
        let through = settings::opacity(l, name);
        if through <= 0.0 {
            continue;
        }
        // Let through in part: what it is given kept, to be laid under.
        let before = (does && through < 1.0).then(|| image.clone());
        let applied = surface::on(l, name);
        match name {
            "Fill" => {
                if applied && !surface::vector_fill(l) {
                    crate::timing::timed(who, &[name], || straight_pass(&mut image, |i| surface::fill_pass(i, l)));
                    ran = true;
                }
            }
            "Gradient" => {
                if applied && !surface::vector_gradient(l) {
                    crate::timing::timed(who, &[name], || straight_pass(&mut image, |i| surface::gradient_pass(i, l, b)));
                    ran = true;
                }
            }
            _ if c.packs.effect(name).is_some() => {
                let Some(e) = c.packs.effect(name).filter(|_| applied) else { continue };
                let values = packs::values(l, e, c.frames, c.li, c.t);
                if !packs::idle(l, e, &values) {
                    if e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0 {
                        // Another layer by its place in the Main.
                        let layer = |place: i32, stretched: bool| -> Option<Pixmap> {
                            let other = c.other_layer?;
                            let id = c.frames.scene.layers.get(usize::try_from(place).ok()?)?.id.to_str().into_owned();
                            if let Some(follow) = c.follow {
                                follow.note(Asked::Layer { id: id.clone(), stretched });
                            }
                            other(&id, stretched)
                        };
                        // Its own layer at another moment, as it reaches this
                        // effect then (currentOwnPictureAt).
                        let then = |offset: f64| -> Option<Arc<Still>> {
                            let then = (c.t + offset).max(0.0).min((l.duration - 1e-6).max(0.0));
                            reaching(l, b, scale, &Chain { t: then, ..*c }, name)
                        };
                        crate::timing::timed(who, &[name], || on_the_processor(&mut image, part_for(e, c), l, e, &values, when, Some(&packs::Asks { layer: &layer, at: &then }), false));
                        told_on(c, &mut chain, at);
                    } else {
                        crate::timing::timed(who, &[name], || on_the_processor(&mut image, part_for(e, c), l, e, &values, when, None, c.linear_light));
                    }
                    ran = true;
                }
            }
            "Stroke" if applied && !surface::vector_stroke(l) => {
                crate::timing::timed(who, &[name], || straight_pass(&mut image, |i| surface::stroke_pass(i, l, scale)));
                ran = true;
            }
            "Drop Shadow" | "Glow" | "Gaussian Blur" => {
                if does {
                    crate::timing::timed(who, &[name], || own_pass(&mut image, l, name, c.scale_of(name, scale), c.linear_light, b));
                    ran = true;
                }
            }
            _ => {
                // A host's effect (an OpenFX plug-in): the picture as it is,
                // premultiplied, where the layer's own lies in it.
                if let Some(host) = c.host.filter(|h| applied && h.has(name)) {
                    let taken = std::mem::replace(&mut image, Image::new(0, 0, Format::Pm8));
                    let mut picture = taken.into_format(Format::Pm8);
                    let (w, h) = (picture.width.max(0) as u32, picture.height.max(0) as u32);
                    // The picture as it reaches this effect at another time:
                    // the layer drawn then, through the effects before this
                    // one, read at that time (on the effect's own threads,
                    // perhaps: the frame's values worked out afresh there).
                    let (packs, hosts, li, fps, linear_light) = (c.packs, c.host, c.li, c.fps, c.linear_light);
                    let (scene, drawn, source_at, other_layer) = (c.frames.scene, c.frames.drawn, c.source_at, c.other_layer);
                    let (follow, read, boxed) = (c.follow, c.read, c.boxed);
                    let other_frame = move |at: f64| -> Option<Pixmap> {
                        let mut frames = Frames::new(scene);
                        frames.drawn = drawn;
                        let then = Chain { packs, host: hosts, frames: &frames, li, t: at, fps, linear_light, source_at, other_layer, follow, read, boxed, soft: None };
                        reaching(l, b, scale, &then, name).map(|reached| Arc::try_unwrap(reached).map_or_else(|kept| kept.pixels().clone(), Still::into_pixels))
                    };
                    let noted = move |id: &str, stretched: bool| -> Option<Pixmap> {
                        if let Some(follow) = follow {
                            follow.note(Asked::Layer { id: id.to_string(), stretched });
                        }
                        other_layer?(id, stretched)
                    };
                    let more = crate::host::HostRender {
                        other_frame: source_at.map(|_| &other_frame as &(dyn Fn(f64) -> Option<Pixmap> + Sync)),
                        other_layer: other_layer.map(|_| &noted as &(dyn Fn(&str, bool) -> Option<Pixmap> + Sync)),
                    };
                    crate::timing::timed(who, &[name], || host.apply(l, c.frames, c.li, c.t, c.fps, name, picture.bytes_mut(), w, h, b, scale, &more));
                    image = picture;
                    ran = true;
                    told_on(c, &mut chain, at);
                }
            }
        }
        if let Some(before) = before {
            crate::timing::timed(who, &[name], || let_through(&mut image, before, through));
        }
    }
    if !ran {
        if let Some(home) = home {
            if let Some(as_it_was) = image.to_pixmap() {
                *home = as_it_was;
            }
        }
        return None;
    }
    image.to_pixmap().map(Made::Here)
}

/// A picture as the card takes it: as it is handed over by the raster
/// (premultiplied bytes) or by the card's own runs (straight floats); any other
/// is made that.
fn for_the_card(image: &mut Image) -> Image {
    let taken = std::mem::replace(image, Image::new(0, 0, Format::Pm8));
    if matches!(taken.format, Format::Pm8 | Format::F32) {
        taken
    } else {
        taken.into_format(Format::F32)
    }
}

fn given(store: Store) -> wavy_gpu::Picture {
    match store {
        Store::Bytes(b) => wavy_gpu::Picture::Bytes(b),
        Store::Floats(f) => wavy_gpu::Picture::Floats(f),
    }
}

fn taken_back(picture: wavy_gpu::Picture, width: i32, height: i32) -> Image {
    match picture {
        wavy_gpu::Picture::Bytes(b) => Image { width, height, format: Format::Pm8, store: Store::Bytes(b) },
        wavy_gpu::Picture::Floats(f) => Image { width, height, format: Format::F32, store: Store::Floats(f) },
    }
}

/// The run drawn on the card, the last of its chain, with what it makes staying
/// there; none where the card does not take it (the picture then as it was).
/// With `timed` the processor is timed on a piece of it besides.
fn draw_there(image: &mut Image, run: &mut CardRun, order: &[String], timed: bool, l: &Layer, c: &Chain, when: When) -> Option<Arc<Still>> {
    let taken = for_the_card(image);
    let (width, height) = (taken.width, taken.height);
    let piece = timed.then(|| trial_piece(&taken, run.smaller));
    let told = told_of(l, &run.effects, order);
    // (No more of it carried there than something is made of.)
    let part = run.drawings.first().and_then(|d| d.step.seen.as_ref()).map(|seen| seen.given).filter(|part| part.size != (width, height));
    let (goes, stays) = match part {
        Some(part) => (taken.part(part), Some(taken)),
        None => (taken, None),
    };
    match crate::card::draw_staying(&mut run.drawings, wavy_gpu::Source::Given(given(goes.store)), width, height, told) {
        Ok(made) => {
            if let Some(piece) = piece {
                trial(run, order, piece, l, c, when);
            }
            Some(made)
        }
        Err(source) => {
            *image = match (stays, source) {
                (Some(stays), _) => stays,
                (None, wavy_gpu::Source::Given(as_it_was)) => taken_back(as_it_was, width, height),
                (None, _) => return None,
            };
            None
        }
    }
}

/// The run drawn on the card into `image`, 8 bits premultiplied when
/// `to_bytes`: what each effect of it took, or none where the card did not
/// draw it (the picture then as it was). With `timed` the processor is timed
/// on a piece of it besides.
#[allow(clippy::too_many_arguments)]
fn draw_on_card(image: &mut Image, run: &mut CardRun, order: &[String], to_bytes: bool, timed: bool, l: &Layer, c: &Chain, when: When) -> Option<Vec<f64>> {
    let taken = for_the_card(image);
    let (width, height) = (taken.width, taken.height);
    let piece = timed.then(|| trial_piece(&taken, run.smaller));
    let (made, took) = match crate::card::draw(&mut run.drawings, given(taken.store), width, height, to_bytes) {
        Ok((made, took)) => (made, Some(took)),
        Err(as_it_was) => (as_it_was, None),
    };
    *image = taken_back(made, width, height);
    if let Some(piece) = piece.filter(|_| took.is_some()) {
        trial(run, order, piece, l, c, when);
    }
    took
}

/// What a run over a picture that is kept came to: on the card, or here, and what
/// each effect of it took.
enum Over {
    There(Arc<Still>),
    Here(Image, Vec<f64>),
}

/// The run at a chain's head drawn on the card over a picture that is kept,
/// staying there where it is the whole of it (`to_bytes`) and `stays`; none where
/// the card does not take it. With `timed` the processor is timed on a piece of it
/// besides.
#[allow(clippy::too_many_arguments)]
fn draw_over(input: &Arc<Still>, run: &mut CardRun, order: &[String], (to_bytes, stays): (bool, bool), timed: bool, l: &Layer, c: &Chain, when: When) -> Option<Over> {
    let (width, height) = (input.width() as i32, input.height() as i32);
    let piece = timed.then(|| trial_piece(&Image::from_pixmap(input), run.smaller));
    let made = if to_bytes && stays {
        let told = told_of(l, &run.effects, order);
        let source = wavy_gpu::Source::Still { still: input.clone(), at: (0, 0), less: 1 };
        Over::There(crate::card::draw_staying(&mut run.drawings, source, width, height, told).ok()?)
    } else {
        let (made, took) = crate::card::draw_over(&mut run.drawings, input, to_bytes)?;
        Over::Here(taken_back(made, width, height), took)
    };
    if let Some(piece) = piece {
        trial(run, order, piece, l, c, when);
    }
    Some(made)
}

/// The effect at `at` has run: what it asked for remembered by what it was
/// given, and the chain told on past it.
fn told_on(c: &Chain, chain: &mut Option<&mut Vec<Option<u64>>>, at: usize) {
    if let (Some(follow), Some(chain)) = (c.follow, chain.as_deref_mut()) {
        let asks = follow.take_asked();
        // An effect that cannot ask for more is told on already, as is one
        // known to have asked just this.
        if chain.get(at + 1).copied().flatten().is_none() {
            follow.ran(chain, at, asks);
        }
    }
}

/// The layer at the chain's moment as it reaches the effect `name`: drawn
/// then, through the effects before that one -- kept with the layers'
/// pictures, so that a moment that comes out as another (a layer that stands
/// still) is worked out once, however many of them an effect asks for.
fn reaching(l: &Layer, b: Rect, scale: f64, c: &Chain, name: &str) -> Option<Arc<Still>> {
    // Its keyed settings as they are then.
    let l = &*settings::shown_at(l, c.frames, c.li, c.t);
    let key = c.follow.and_then(|follow| {
        follow.note(Asked::At { frame: c.t.to_bits(), before: name.to_string() });
        // Where an effect before asks for more itself, that is not all it is
        // made of: made each time.
        follow.reaches(c.t, name).filter(|&(_, all)| all).map(|(key, _)| crate::keys::mixed(key, 0x7265_6163_6865))
    });
    let shelf = c.follow.map(|follow| &follow.shelf);
    if let Some(kept) = key.and_then(|k| shelf?.get(k)) {
        return Some(kept);
    }
    let source = c.source_at?(c.t)?;
    let Some(reached) = apply_until(Begin::Drawn(&source), l, b, scale, c, Some(name), None, false, None) else { return Some(source) };
    let reached = reached.still();
    if let (Some(k), Some(shelf)) = (key, shelf) {
        shelf.put(k, reached.clone());
    }
    Some(reached)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blur_spreads_a_dot() {
        let mut p = Pixmap::new(32, 32).unwrap();
        p.pixels_mut()[16 * 32 + 16] = tiny_skia::PremultipliedColorU8::from_rgba(255, 255, 255, 255).unwrap();
        let mut f = Floats::from_pixmap(&p);
        let mut l = Layer::new();
        l.blur = 6.0;
        blur_pass(&mut f, &l, 1.0, false, Rect::new(0.0, 0.0, 0.0, 0.0));
        let total: f32 = f.px.iter().skip(3).step_by(4).sum();
        assert!((total - 1.0).abs() < 1e-3, "{total}");
    }

    /// A drop shadow falls as the Qt program's until its After Effects
    /// settings say otherwise: their colour, opacity, direction and distance,
    /// and Shadow Only leaving the layer out.
    #[test]
    fn a_shadow_falls_as_its_settings_say() {
        use wavy_core::project::{Object, Wtf8};
        let mut l = Layer::new();
        l.shadow = 2.0;
        assert_eq!(shadow_look(&l), ShadowLook { color: SHADOW, offset: (5.0, 7.0), only: false });
        assert_eq!(shadow_beyond(&l), 0.0);
        let mut settings = Object::new();
        settings.insert("color", Json::String(Wtf8::from("#ff0000")));
        settings.insert("opacity", Json::Double(50.0));
        settings.insert("direction", Json::Double(90.0));
        settings.insert("distance", Json::Double(20.0));
        settings.insert("shadowOnly", Json::Bool(true));
        l.surface_effects.insert("Drop Shadow", Json::Object(settings));
        let look = shadow_look(&l);
        assert!((look.offset.0 - 20.0).abs() < 1e-9 && look.offset.1.abs() < 1e-9, "{:?}", look.offset);
        assert_eq!(look.color, [1.0, 0.0, 0.0, 0.5]);
        assert!(look.only);
        assert!((shadow_beyond(&l) - 13.0).abs() < 1e-9);
        // A white square: its shadow alone, 20 pixels to its right.
        let mut f = Floats::new(80, 40);
        for y in 15..25 {
            for x in 10..20 {
                f.px[(y * 80 + x) * 4..(y * 80 + x) * 4 + 4].copy_from_slice(&[1.0; 4]);
            }
        }
        shadow_pass(&mut f, &l, 1.0, false);
        let at = |x: usize, y: usize| f.px[(y * 80 + x) * 4..(y * 80 + x) * 4 + 4].to_vec();
        assert!(at(14, 20)[3] < 0.01, "the square is left out: {:?}", at(14, 20));
        let s = at(34, 20);
        assert!(s[3] > 0.3 && s[0] > 0.3 && s[1] < 0.01, "the shadow, red at half: {s:?}");
        // The Qt program's own settings, given: the same shadow as none.
        let mut same = Layer::new();
        same.shadow = 2.0;
        let mut given = Object::new();
        given.insert("direction", Json::Double(SHADOW_DIRECTION));
        given.insert("distance", Json::Double(SHADOW_DISTANCE));
        same.surface_effects.insert("Drop Shadow", Json::Object(given));
        let o = shadow_look(&same).offset;
        assert!((o.0 - 5.0).abs() < 1e-9 && (o.1 - 7.0).abs() < 1e-9, "{o:?}");
    }
}
