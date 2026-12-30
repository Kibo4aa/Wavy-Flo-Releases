//! The window's picture laid by the processor: what egui wants shown, triangle
//! over triangle as a graphics card would put them, to the same pixels.
//!
//! A card paints all of a window every time. Here that would be most of what a slow
//! processor has, so only what changed is painted: the window is cut into tiles of
//! 64 x 32, and for each a number is made of all that lies in it -- where the corners
//! are, their colours, which picture and which part of it, how it is cut off. A tile
//! whose number is that of the last time stands as it is. While a Main plays those are
//! nearly all but the ones under the preview and the playhead.
//!
//! What covers a tile altogether, a panel's ground or the frame in the viewer, makes
//! what lies under it not count: it is neither painted nor looked at for a change.

use std::collections::HashMap;
use std::sync::Arc;

use egui::epaint::{ClippedPrimitive, ImageData, ImageDelta, Mesh, Primitive, Vertex, WHITE_UV};
use egui::{Color32, ColorImage, TextureFilter, TextureId, TextureWrapMode, TexturesDelta};
use rayon::prelude::*;
use wavy_lanes::at_best;

/// A tile, in pixels.
const WIDE: usize = 64;
const HIGH: usize = 32;
/// So many pixels to paint, and other threads help.
const MANY: usize = 900_000;

/// A picture egui paints with.
struct Texture {
    image: Arc<ColorImage>,
    /// Enlarged, and reduced: the nearest pixel, not one mixed of four.
    nearest: [bool; 2],
    repeats: bool,
    /// Nothing shows through any of it.
    solid: bool,
    /// Some of it is brighter than its alpha says.
    bright: bool,
    /// Another for each picture there ever was.
    stamp: u64,
}

impl Texture {
    fn of(delta: &ImageDelta, stamp: u64) -> Texture {
        let ImageData::Color(image) = &delta.image;
        let o = delta.options;
        let nearest = |f: TextureFilter| f == TextureFilter::Nearest;
        let solid = solid(&image.pixels);
        Texture {
            image: image.clone(),
            nearest: [nearest(o.magnification), nearest(o.minification)],
            // (Turned over at every other edge is not used here, and shown as repeated.)
            repeats: o.wrap_mode != TextureWrapMode::ClampToEdge,
            solid,
            bright: !solid && bright(&image.pixels),
            stamp,
        }
    }

    /// Part of it is another now.
    fn put(&mut self, delta: &ImageDelta, [x, y]: [usize; 2]) {
        let ImageData::Color(part) = &delta.image;
        let whole = Arc::make_mut(&mut self.image);
        let ([w, h], across) = (part.size, whole.size[0]);
        if x + w > across || y + h > whole.size[1] || w == 0 {
            return;
        }
        for (row, from) in part.pixels.chunks_exact(w).enumerate() {
            whole.pixels[(y + row) * across + x..][..w].copy_from_slice(from);
        }
        self.solid = false;
        self.bright |= bright(&part.pixels);
    }
}

fn solid(pixels: &[Color32]) -> bool {
    pixels.chunks(1024).all(|some| some.iter().fold(255u8, |all, p| all & p.a()) == 255)
}

fn bright(pixels: &[Color32]) -> bool {
    pixels.chunks(1024).any(|some| some.iter().fold(false, |any, p| any | light(*p)))
}

/// A corner: where it is in 256ths of a pixel, and a number made of all it is.
#[derive(Clone, Copy, Default, Debug)]
struct Point {
    x: i32,
    y: i32,
    told: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    /// An upright rect of one colour.
    Fill,
    /// An upright rect with a picture on it: a letter, the frame in the viewer.
    Sprite,
    /// A triangle: of one colour, of a colour for each corner, with a picture.
    Flat,
    Shaded,
    Textured,
}

/// One of these: from the triangle at `at` in the mesh, in the pixels from `area[0]`
/// and `area[1]` to before `area[2]` and `area[3]`.
#[derive(Clone, Copy)]
struct Item {
    mesh: u32,
    at: u32,
    what: What,
    area: [i32; 4],
}

/// A mesh of the paint under way: where its corners begin among all of them.
struct Lying<'a> {
    mesh: &'a Mesh,
    texture: &'a Texture,
    points: usize,
}

#[derive(Default)]
pub struct Painter {
    textures: HashMap<TextureId, Texture>,
    stamps: u64,
    size: [usize; 2],
    /// What each tile held when it was painted last.
    held: Vec<u64>,
    /// Kept for their room: what each holds now, and all that lies in them.
    now: Vec<u64>,
    lists: Vec<Vec<u32>>,
    items: Vec<Item>,
    points: Vec<Point>,
}

#[inline(always)]
fn mixed(a: u64, b: u64) -> u64 {
    let m = u128::from(a ^ 0xA076_1D64_78BD_642F) * u128::from(b ^ 0xE703_7ED1_A0B4_28DB);
    m as u64 ^ (m >> 64) as u64
}

#[inline(always)]
fn both(a: i32, b: i32) -> u64 {
    u64::from(a as u32) | u64::from(b as u32) << 32
}

/// The nearest whole number; for what is none, or far away, one far away.
#[inline(always)]
fn whole(v: f32) -> i32 {
    let v = if v > -4.0e6 { v } else { -4.0e6 };
    let v = if v < 4.0e6 { v } else { 4.0e6 };
    // SAFETY: there on every processor this program runs on.
    #[allow(unused_unsafe)]
    unsafe {
        wavy_lanes::_mm_cvtsi128_si32(wavy_lanes::_mm_cvtps_epi32(wavy_lanes::_mm_set1_ps(v)))
    }
}

/// A number without its fraction.
#[inline(always)]
fn cut(v: f64) -> i32 {
    // SAFETY: there on every processor this program runs on.
    #[allow(unused_unsafe)]
    unsafe {
        wavy_lanes::_mm_cvttsd_si32(wavy_lanes::_mm_set_sd(v))
    }
}

/// The rect that two triangles make up between them, where it is upright: left, top,
/// right and bottom.
#[inline(always)]
fn upright(p: &[Point; 6]) -> Option<[i32; 4]> {
    let (l, r) = (p[0].x.min(p[1].x).min(p[2].x), p[0].x.max(p[1].x).max(p[2].x));
    let (t, b) = (p[0].y.min(p[1].y).min(p[2].y), p[0].y.max(p[1].y).max(p[2].y));
    let mut corners = [0u32; 2];
    for (k, q) in p.iter().enumerate() {
        if (q.x != l && q.x != r) || (q.y != t && q.y != b) {
            return None;
        }
        corners[k / 3] |= 1 << corner(q, [l, t, r, b]);
    }
    // Three corners each, and the ones they are without across from each other.
    let without = |c: u32| (!c & 15).trailing_zeros();
    (l < r && t < b && corners.iter().all(|c| c.count_ones() == 3) && without(corners[0]) ^ without(corners[1]) == 3).then_some([l, t, r, b])
}

/// Which corner of the rect a point is: 1 to the right, 2 at the bottom.
#[inline(always)]
fn corner(p: &Point, [_, _, r, b]: [i32; 4]) -> usize {
    usize::from(p.x == r) | usize::from(p.y == b) << 1
}

/// The first pixel whose middle is not before `at`.
#[inline(always)]
fn pixel(at: i32) -> i32 {
    (at + 127) >> 8
}

impl Painter {
    /// The pictures that are new, and those that are gone.
    pub fn take(&mut self, mut delta: TexturesDelta) {
        for (id, deltas) in delta.set.drain() {
            for d in deltas {
                match (d.pos, self.textures.get_mut(&id)) {
                    (Some(at), Some(there)) => {
                        there.put(&d, at);
                        // (Letters are only added to egui's own: those there are stay.)
                        if id != TextureId::default() {
                            self.stamps += 1;
                            there.stamp = self.stamps;
                        }
                    }
                    (Some(_), None) => {}
                    (None, _) => {
                        self.stamps += 1;
                        self.textures.insert(id, Texture::of(&d, self.stamps));
                    }
                }
            }
        }
        for id in delta.free.drain() {
            self.textures.remove(&id);
        }
    }

    /// Everything is to be painted anew: the pixels are others.
    pub fn forget(&mut self) {
        self.held.clear();
    }

    /// `shapes` painted over `ground` into `pixels`, `size` across and down (a byte each
    /// of blue, green, red and 255; on Android red is first and blue third), which are as
    /// they were left the last time. The areas that changed: left, top, right, bottom.
    pub fn paint(&mut self, pixels: &mut [u32], size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive], ground: Color32) -> Vec<[usize; 4]> {
        let mut held = std::mem::take(&mut self.held);
        if std::mem::replace(&mut self.size, size) != size {
            held.clear();
        }
        let areas = self.paint_one(size, per_point, shapes, ground, |_| Some((pixels, &mut held)));
        self.held = held;
        areas
    }

    /// The same where there are several pictures of the window, painted by turns: one is
    /// up while another is painted. `choose` is told what each tile holds now, and gives
    /// the pixels to paint into with what theirs held when they were painted last (nothing,
    /// for new ones); or None, and nothing is painted.
    pub fn paint_one<'p>(&mut self, size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive], ground: Color32, choose: impl FnOnce(&[u64]) -> Option<(&'p mut [u32], &'p mut Vec<u64>)>) -> Vec<[usize; 4]> {
        self.paint_as::<RED_FIRST>(size, per_point, shapes, ground, choose)
    }

    /// The same for a screen whose pixels begin with red (`RED`), or with blue.
    fn paint_as<'p, const RED: bool>(&mut self, size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive], ground: Color32, choose: impl FnOnce(&[u64]) -> Option<(&'p mut [u32], &'p mut Vec<u64>)>) -> Vec<[usize; 4]> {
        let [w, h] = size;
        let (across, down) = (w.div_ceil(WIDE), h.div_ceil(HIGH));
        let ground = turned::<RED>(u32::from_le_bytes(ground.to_opaque().to_array()));
        let bare = mixed(u64::from(ground), 1);
        self.now.clear();
        self.now.resize(across * down, bare);
        self.lists.resize_with(across * down, Vec::new);
        self.lists.iter_mut().for_each(Vec::clear);
        self.items.clear();
        self.points.clear();
        let mut lying = Vec::with_capacity(shapes.len());
        for shape in shapes {
            let Primitive::Mesh(mesh) = &shape.primitive else { continue };
            let Some(texture) = self.textures.get(&mesh.texture_id) else { continue };
            let edge = |v: f32, most: usize| (v * per_point).round().clamp(0.0, most as f32) as i32;
            let clip = [edge(shape.clip_rect.min.x, w), edge(shape.clip_rect.min.y, h), edge(shape.clip_rect.max.x, w), edge(shape.clip_rect.max.y, h)];
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                continue;
            }
            lying.push(Lying { mesh, texture, points: self.points.len() });
            let into = Into { across, now: &mut self.now, lists: &mut self.lists, items: &mut self.items, bare };
            sort(lying.last().unwrap(), lying.len() as u32 - 1, clip, per_point, &mut self.points, into);
        }
        let Some((pixels, held)) = choose(&self.now) else { return Vec::new() };
        assert!(pixels.len() == w * h);
        // What is another than it was.
        let fresh = held.len() != across * down;
        let changed: Vec<bool> = if fresh { vec![true; across * down] } else { self.now.iter().zip(held.iter()).map(|(a, b)| a != b).collect() };
        let count = changed.iter().filter(|c| **c).count();
        held.clone_from(&self.now);
        let (lists, items, points) = (&self.lists, &self.items, &self.points);
        let band = |(row, band): (usize, &mut [u32])| {
            let marks = &changed[row * across..][..across];
            if !marks.contains(&true) {
                return;
            }
            at_best(
                #[inline(always)]
                || {
                    for x in (0..across).filter(|&x| marks[x]) {
                        let area = [(x * WIDE) as i32, (row * HIGH) as i32, ((x + 1) * WIDE).min(w) as i32, ((row + 1) * HIGH).min(h) as i32];
                        let mut tile = Tile::<RED> { pixels: &mut *band, width: w, top: row * HIGH, area };
                        tile.lay(&lists[row * across + x], items, points, &lying, ground);
                    }
                },
            );
        };
        if count * WIDE * HIGH >= MANY {
            pixels.par_chunks_mut(w * HIGH).enumerate().for_each(band);
        } else if count > 0 {
            pixels.chunks_mut(w * HIGH).enumerate().for_each(band);
        }
        joined(&changed, across, size)
    }
}

/// The tiles that changed as few areas: those beside each other as one, and the same
/// ones in the next row with them.
fn joined(changed: &[bool], across: usize, [w, h]: [usize; 2]) -> Vec<[usize; 4]> {
    let mut areas: Vec<[usize; 4]> = Vec::new();
    for (row, marks) in changed.chunks(across.max(1)).enumerate() {
        let mut x = 0;
        while x < marks.len() {
            let n = marks[x..].iter().take_while(|m| **m).count();
            if n > 0 {
                let area = [x * WIDE, row * HIGH, ((x + n) * WIDE).min(w), ((row + 1) * HIGH).min(h)];
                match areas.iter_mut().rev().take(across).find(|a| a[0] == area[0] && a[2] == area[2] && a[3] == area[1]) {
                    Some(above) => above[3] = area[3],
                    None => areas.push(area),
                }
            }
            x += n.max(1);
        }
    }
    areas
}

/// What the tiles hold, as it is being found out.
struct Into<'a> {
    across: usize,
    now: &'a mut [u64],
    lists: &'a mut [Vec<u32>],
    items: &'a mut Vec<Item>,
    bare: u64,
}

/// A mesh's triangles put down in the tiles they lie in.
fn sort(lying: &Lying, number: u32, clip: [i32; 4], per_point: f32, points: &mut Vec<Point>, into: Into) {
    let (mesh, texture) = (lying.mesh, lying.texture);
    let scale = per_point * 256.0;
    points.extend(mesh.vertices.iter().map(|v| {
        let (x, y) = (whole(v.pos.x * scale), whole(v.pos.y * scale));
        let uv = u64::from(v.uv.x.to_bits()) | u64::from(v.uv.y.to_bits()) << 32;
        let colour = u64::from(u32::from_le_bytes(v.color.to_array())).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        Point { x, y, told: mixed(both(x, y), uv ^ colour) }
    }));
    let mine = &points[lying.points..];
    let picture = mixed(texture.stamp, 2);
    let plain = mesh.texture_id == TextureId::default();
    let Into { across, now, lists, items, bare } = into;
    let edges = mixed(both(clip[0], clip[1]), both(clip[2], clip[3]));
    let mut at = 0;
    while at + 3 <= mesh.indices.len() {
        let corners = |n: usize| mesh.indices[at + n] as usize;
        // (Said by the mesh's own numbers: none beyond its corners.)
        let three = [corners(0), corners(1), corners(2)];
        if three.iter().any(|&i| i >= mine.len()) {
            break;
        }
        let v = three.map(|i| &mesh.vertices[i]);
        let p = three.map(|i| mine[i]);
        let mut told = mixed(mixed(p[0].told, p[1].told), p[2].told ^ picture);
        let mut what = kind(&v, plain);
        let mut rect = None;
        // The next with it, where the two are an upright rect of one colour.
        if what != What::Shaded && at + 6 <= mesh.indices.len() {
            let next = [corners(3), corners(4), corners(5)];
            if next.iter().all(|&i| i < mine.len()) {
                let q = next.map(|i| mine[i]);
                if let Some(whole) = upright(&[p[0], p[1], p[2], q[0], q[1], q[2]]) {
                    let six = [v[0], v[1], v[2], &mesh.vertices[next[0]], &mesh.vertices[next[1]], &mesh.vertices[next[2]]];
                    if six.iter().all(|s| s.color == v[0].color) && (what == What::Flat && next.iter().all(|&i| mesh.vertices[i].uv == WHITE_UV) || straight(&six, &[p[0], p[1], p[2], q[0], q[1], q[2]], whole)) {
                        what = if what == What::Flat { What::Fill } else { What::Sprite };
                        told = mixed(told, mixed(mixed(q[0].told, q[1].told), q[2].told));
                        rect = Some(whole);
                    }
                }
            }
        }
        let first = at;
        at += if rect.is_some() { 6 } else { 3 };
        let [l, t, r, b] = rect.unwrap_or_else(|| {
            let (x, y) = (p.map(|p| p.x), p.map(|p| p.y));
            [x[0].min(x[1]).min(x[2]), y[0].min(y[1]).min(y[2]), x[0].max(x[1]).max(x[2]), y[0].max(y[1]).max(y[2])]
        });
        let area = [pixel(l).max(clip[0]), pixel(t).max(clip[1]), pixel(r).min(clip[2]), pixel(b).min(clip[3])];
        let clear = v.iter().all(|v| v.color == Color32::TRANSPARENT);
        if area[0] >= area[2] || area[1] >= area[3] || clear {
            continue;
        }
        let item = items.len() as u32;
        items.push(Item { mesh: number, at: first as u32, what, area });
        let covers = match what {
            What::Fill => v[0].color.a() == 255,
            What::Sprite => v[0].color.a() == 255 && texture.solid,
            _ => false,
        };
        for row in area[1] as usize / HIGH..=(area[3] as usize - 1) / HIGH {
            let (top, bottom) = ((row * HIGH) as i32, ((row + 1) * HIGH) as i32);
            for col in area[0] as usize / WIDE..=(area[2] as usize - 1) / WIDE {
                let (left, right) = ((col * WIDE) as i32, ((col + 1) * WIDE) as i32);
                let tile = row * across + col;
                if covers && area[0] <= left && area[1] <= top && area[2] >= right && area[3] >= bottom {
                    lists[tile].clear();
                    now[tile] = bare;
                }
                // Cut off within the tile, that is part of what it shows.
                let within = clip[0] <= left && clip[1] <= top && clip[2] >= right && clip[3] >= bottom;
                now[tile] = mixed(now[tile], if within { told } else { told ^ edges });
                lists[tile].push(item);
            }
        }
    }
}

/// What a triangle is painted with. (`plain`: its picture is egui's own, white where
/// nothing is to be seen of it.)
#[inline(always)]
fn kind(v: &[&Vertex; 3], plain: bool) -> What {
    let one = v[0].color == v[1].color && v[0].color == v[2].color;
    match (plain && v.iter().all(|v| v.uv == WHITE_UV), one) {
        (true, true) => What::Flat,
        (true, false) => What::Shaded,
        (false, _) => What::Textured,
    }
}

/// Whether a picture lies upright on the rect: its left at one side, its top at one end.
#[inline(always)]
fn straight(v: &[&Vertex; 6], p: &[Point; 6], rect: [i32; 4]) -> bool {
    let (mut u, mut w) = ([f32::NAN; 2], [f32::NAN; 2]);
    v.iter().zip(p).all(|(v, p)| {
        let at = corner(p, rect);
        let same = |there: &mut f32, uv: f32| {
            if there.is_nan() {
                *there = uv;
            }
            *there == uv
        };
        same(&mut u[at & 1], v.uv.x) && same(&mut w[at >> 1], v.uv.y)
    })
}

/// Whether the screen's pixels begin with red, as egui's do: those of Android. The others'
/// begin with blue. (Whatever puts a colour down asks this, by `RED`, and the tests paint
/// both on any computer.)
const RED_FIRST: bool = cfg!(target_os = "android");

/// From egui's order to the screen's: red and blue changed over, unless red is first there.
#[inline(always)]
fn turned<const RED: bool>(p: u32) -> u32 {
    if RED {
        return p;
    }
    (p & 0xFF00_FF00) | (p >> 16 & 0xFF) | (p & 0xFF) << 16
}

/// `s`, its colours multiplied by its alpha, over `d`: two of the four at once, each
/// rounded to the nearest.
#[inline(always)]
fn over(d: u32, s: u32) -> u32 {
    let keep = 255 - (s >> 24);
    let some = (d & 0x00FF_00FF) * keep + 0x0080_0080;
    let some = (some + (some >> 8 & 0x00FF_00FF)) >> 8 & 0x00FF_00FF;
    let rest = (d >> 8 & 0x00FF_00FF) * keep + 0x0080_0080;
    let rest = (rest + (rest >> 8 & 0x00FF_00FF)) & 0xFF00_FF00;
    s.wrapping_add(some | rest)
}

/// The same for a colour brighter than its alpha says, which is light put on top.
#[inline(always)]
fn light_over(d: u32, s: u32) -> u32 {
    let keep = 255 - (s >> 24);
    let (d, s) = (d.to_le_bytes(), s.to_le_bytes());
    u32::from_le_bytes([0, 1, 2, 3].map(|k| {
        let t = u32::from(d[k]) * keep + 128;
        s[k].saturating_add(((t + (t >> 8)) >> 8) as u8)
    }))
}

/// Whether a colour is brighter than its alpha says.
#[inline(always)]
fn light(c: Color32) -> bool {
    c.r().max(c.g()).max(c.b()) > c.a()
}

/// `a` times `b`, 255 being one, each of the four.
#[inline(always)]
fn times(a: u32, b: u32) -> u32 {
    let one = |by: u32| {
        let t = (a >> by & 255) * (b >> by & 255) + 128;
        ((t + (t >> 8)) >> 8) << by
    };
    one(0) | one(8) | one(16) | one(24)
}

/// Between `a` and `b`, `f` 256ths of the way.
#[inline(always)]
fn between(a: u32, b: u32, f: u32) -> u32 {
    let g = 256 - f;
    let some = ((a & 0x00FF_00FF) * g + (b & 0x00FF_00FF) * f + 0x0080_0080) >> 8 & 0x00FF_00FF;
    let rest = ((a >> 8 & 0x00FF_00FF) * g + (b >> 8 & 0x00FF_00FF) * f + 0x0080_0080) & 0xFF00_FF00;
    some | rest
}

/// Pixels of a picture as numbers: red first.
#[inline(always)]
fn numbers(pixels: &[Color32]) -> &[u32] {
    const _: () = assert!(std::mem::size_of::<Color32>() == 4 && std::mem::align_of::<Color32>() == 4);
    // SAFETY: a colour is four bytes laid out as a number is, and any four are one.
    unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast::<u32>(), pixels.len()) }
}

/// A place in a picture along one side, in 65,536ths of a pixel of it, and how much
/// further it is for each pixel of the window.
#[derive(Clone, Copy)]
struct Along {
    at: i64,
    by: i64,
}

impl Along {
    fn new(at: f64, by: f64) -> Along {
        let whole = |v: f64| (v.clamp(-1.0e9, 1.0e9) * 65536.0).round() as i64;
        Along { at: whole(at), by: whole(by) }
    }
}

/// The picture along a line of the window: `into` its pixels, from `x` and `y` on.
#[inline(always)]
fn read(texture: &Texture, x: Along, y: Along, nearest: bool, into: &mut [u32]) {
    let ([w, h], from) = (texture.image.size, numbers(&texture.image.pixels));
    if w == 0 || h == 0 {
        return into.fill(0);
    }
    // Mixed of four, those whose middles are about it, to a 256th.
    let first = |a: Along, n: usize| {
        let a = if nearest { a } else { Along { at: a.at - 32768 + 128, by: a.by } };
        let round = (n as i64) << 16;
        // (Repeated: into the picture, and each step no more than once round it.)
        if texture.repeats { Along { at: a.at.rem_euclid(round), by: a.by.rem_euclid(round) } } else { a }
    };
    let (mut x, mut y) = (first(x, w), first(y, h));
    let step = |a: &mut Along, n: usize| {
        a.at += a.by;
        if texture.repeats && a.at >= (n as i64) << 16 {
            a.at -= (n as i64) << 16;
        }
    };
    let inside = |i: i64, n: usize| if texture.repeats { i as usize } else { i.clamp(0, n as i64 - 1) as usize };
    // The one after it, or itself at the end: round again where it repeats.
    let after = |i: i64, n: usize| if i + 1 < n as i64 { (i + 1).max(0) as usize } else if texture.repeats { 0 } else { n - 1 };
    if nearest {
        if y.by == 0 {
            let row = &from[inside(y.at >> 16, h) * w..][..w];
            for t in into {
                *t = row[inside(x.at >> 16, w)];
                step(&mut x, w);
            }
        } else {
            for t in into {
                *t = from[inside(y.at >> 16, h) * w + inside(x.at >> 16, w)];
                step(&mut x, w);
                step(&mut y, h);
            }
        }
        return;
    }
    if y.by == 0 {
        let (top, bottom) = (&from[inside(y.at >> 16, h) * w..][..w], &from[after(y.at >> 16, h) * w..][..w]);
        let down = (y.at >> 8 & 255) as u32;
        // One to one: a row as it lies, or two mixed.
        let (i, n) = (x.at >> 16, into.len());
        if x.by == 65536 && x.at >> 8 & 255 == 0 && i >= 0 && i as usize + n <= w {
            let (top, bottom) = (&top[i as usize..][..n], &bottom[i as usize..][..n]);
            if down == 0 {
                into.copy_from_slice(top);
            } else {
                for ((t, a), b) in into.iter_mut().zip(top).zip(bottom) {
                    *t = between(*a, *b, down);
                }
            }
            return;
        }
        for t in into {
            let (i, right) = (x.at >> 16, (x.at >> 8 & 255) as u32);
            let (a, b) = (inside(i, w), after(i, w));
            *t = between(between(top[a], top[b], right), between(bottom[a], bottom[b], right), down);
            step(&mut x, w);
        }
        return;
    }
    for t in into {
        let (i, j) = (x.at >> 16, y.at >> 16);
        let (right, down) = ((x.at >> 8 & 255) as u32, (y.at >> 8 & 255) as u32);
        let (a, b) = (inside(i, w), after(i, w));
        let (top, bottom) = (inside(j, h) * w, after(j, h) * w);
        *t = between(between(from[top + a], from[top + b], right), between(from[bottom + a], from[bottom + b], right), down);
        step(&mut x, w);
        step(&mut y, h);
    }
}

/// A picture made larger or smaller, upright: where each pixel of a line lies between
/// two of the picture's is the same for every line, so it is found out once.
struct Columns {
    /// The first of the picture's pixels that are looked at, and how many.
    from: usize,
    span: usize,
    /// For each pixel the one to its left, counted from there, and how far it is past
    /// that one's middle.
    left: [u8; WIDE],
    right: [u32; WIDE],
}

/// So many of a picture's pixels in a row are looked at for one of a tile's.
const SPAN: usize = 256;

impl Columns {
    /// None where a row as it lies is all it takes, or too much of the picture lies in it.
    #[inline(always)]
    fn of(x: Along, count: usize, w: usize) -> Option<Columns> {
        if x.by == 65536 && x.at + 128 & 0xFF00 == 0x8000 || x.by <= 0 || w == 0 || count == 0 {
            return None;
        }
        let first = x.at - 32768 + 128;
        let at = |n: usize| (first + x.by * n as i64) >> 16;
        let from = at(0).clamp(0, w as i64 - 1);
        let to = (at(count - 1) + 2).clamp(from + 1, w as i64);
        let span = (to - from) as usize;
        if span >= SPAN {
            return None;
        }
        let mut c = Columns { from: from as usize, span, left: [0; WIDE], right: [0; WIDE] };
        for n in 0..count {
            let v = first + x.by * n as i64;
            let i = v >> 16;
            // (Before its first pixel and after its last the picture goes on as those are.)
            c.left[n] = (i.clamp(from, to - 1) - from) as u8;
            c.right[n] = if i < from || i >= to - 1 { 0 } else { (v >> 8 & 255) as u32 };
        }
        Some(c)
    }

    /// A line: two rows of the picture mixed, and of that the pixels.
    #[inline(always)]
    fn read(&self, texture: &Texture, y: Along, into: &mut [u32]) {
        let ([w, h], from) = (texture.image.size, numbers(&texture.image.pixels));
        let at = y.at - 32768 + 128;
        let row = |j: i64| &from[j.clamp(0, h as i64 - 1) as usize * w + self.from..][..self.span];
        let (top, bottom, down) = (row(at >> 16), row((at >> 16) + 1), (at >> 8 & 255) as u32);
        let mut mix = [0u32; SPAN];
        if down == 0 {
            mix[..self.span].copy_from_slice(top);
        } else {
            for ((m, a), b) in mix[..self.span].iter_mut().zip(top).zip(bottom) {
                *m = between(*a, *b, down);
            }
        }
        let (mut a, mut b) = ([0u32; WIDE], [0u32; WIDE]);
        for ((a, b), i) in a.iter_mut().zip(&mut b).zip(&self.left).take(into.len()) {
            // (One more there is always, if only a nought that counts for nothing.)
            (*a, *b) = (mix[usize::from(*i)], mix[usize::from(i.wrapping_add(1))]);
        }
        for (((t, a), b), right) in into.iter_mut().zip(&a).zip(&b).zip(&self.right) {
            *t = between(*a, *b, *right);
        }
    }
}

/// `texels` of a picture tinted `tint` laid over a line.
#[inline(always)]
fn lay_picture<const RED: bool>(line: &mut [u32], texels: &mut [u32], tint: Color32, bright: bool) {
    if tint != Color32::WHITE {
        let by = u32::from_le_bytes(tint.to_array());
        for t in texels.iter_mut() {
            *t = times(*t, by);
        }
    }
    if bright || light(tint) {
        for (d, t) in line.iter_mut().zip(&*texels) {
            *d = light_over(*d, turned::<RED>(*t));
        }
    } else {
        for (d, t) in line.iter_mut().zip(&*texels) {
            *d = over(*d, turned::<RED>(*t));
        }
    }
}

/// A tile being painted, in a band of the window.
struct Tile<'a, const RED: bool> {
    pixels: &'a mut [u32],
    width: usize,
    top: usize,
    area: [i32; 4],
}

impl<const RED: bool> Tile<'_, RED> {
    #[inline(always)]
    fn line(&mut self, y: i32, from: i32, to: i32) -> &mut [u32] {
        let row = (y as usize - self.top) * self.width;
        &mut self.pixels[row + from as usize..row + to as usize]
    }

    #[inline(always)]
    fn lay(&mut self, list: &[u32], items: &[Item], points: &[Point], lying: &[Lying], ground: u32) {
        let [x0, y0, x1, y1] = self.area;
        // Bare, unless the first of all covers it.
        let covered = list.first().is_some_and(|&i| {
            let (item, [l, t, r, b]) = (&items[i as usize], items[i as usize].area);
            matches!(item.what, What::Fill | What::Sprite) && l <= x0 && t <= y0 && r >= x1 && b >= y1 && {
                let of = &lying[item.mesh as usize];
                of.mesh.vertices[of.mesh.indices[item.at as usize] as usize].color.a() == 255 && (item.what == What::Fill || of.texture.solid)
            }
        });
        if !covered {
            for y in y0..y1 {
                self.line(y, x0, x1).fill(ground);
            }
        }
        for &i in list {
            let item = &items[i as usize];
            let of = &lying[item.mesh as usize];
            let corners = |n: usize| of.mesh.indices[item.at as usize + n] as usize;
            let point = |n: usize| points[of.points + corners(n)];
            let vertex = |n: usize| &of.mesh.vertices[corners(n)];
            let [l, t, r, b] = item.area;
            let area = [l.max(x0), t.max(y0), r.min(x1), b.min(y1)];
            if area[0] >= area[2] || area[1] >= area[3] {
                continue;
            }
            match item.what {
                What::Fill => {
                    for y in area[1]..area[3] {
                        self.flat(y, area[0], area[2], vertex(0).color);
                    }
                }
                What::Sprite => {
                    let six = [0, 1, 2, 3, 4, 5].map(point);
                    let Some(rect) = upright(&six) else { continue };
                    // Its corners at the top left and at the bottom right.
                    let uv = |of: usize| (0..6).find(|&n| corner(&six[n], rect) == of).map_or(WHITE_UV, |n| vertex(n).uv);
                    self.sprite(area, rect, [uv(0).x, uv(0).y, uv(3).x, uv(3).y], of.texture, vertex(0).color);
                }
                What::Flat | What::Shaded | What::Textured => self.triangle(area, [point(0), point(1), point(2)], [vertex(0), vertex(1), vertex(2)], item.what, of.texture),
            }
        }
    }

    #[inline(always)]
    fn flat(&mut self, y: i32, from: i32, to: i32, colour: Color32) {
        let c = turned::<RED>(u32::from_le_bytes(colour.to_array()));
        let line = self.line(y, from, to);
        if colour.a() == 255 {
            line.fill(c);
        } else if light(colour) {
            line.iter_mut().for_each(|d| *d = light_over(*d, c));
        } else {
            line.iter_mut().for_each(|d| *d = over(*d, c));
        }
    }

    #[inline(always)]
    fn sprite(&mut self, area: [i32; 4], rect: [i32; 4], uv: [f32; 4], texture: &Texture, tint: Color32) {
        let [w, h] = texture.image.size;
        // From the middle of the window's pixels to the picture's.
        let along = |from: i32, to: i32, a: f32, b: f32, n: usize, first: i32| {
            let by = f64::from(b - a) * n as f64 * 256.0 / f64::from(to - from);
            Along::new(f64::from(a) * n as f64 + (f64::from(first) + 0.5 - f64::from(from) / 256.0) * by, by)
        };
        let x = settled(along(rect[0], rect[2], uv[0], uv[2], w, area[0]), area[2] - area[0]);
        let y = settled(along(rect[1], rect[3], uv[1], uv[3], h, area[1]), area[3] - area[1]);
        let nearest = texture.nearest[usize::from(x.by.abs() > 65536 || y.by.abs() > 65536)];
        let count = (area[2] - area[0]) as usize;
        let mut texels = [0u32; WIDE];
        let texels = &mut texels[..count];
        let columns = Columns::of(x, count, w).filter(|_| !nearest && !texture.repeats);
        for row in area[1]..area[3] {
            let y = Along { at: y.at + y.by * i64::from(row - area[1]), by: 0 };
            match &columns {
                Some(columns) => columns.read(texture, y, texels),
                None => read(texture, x, y, nearest, texels),
            }
            let line = self.line(row, area[0], area[2]);
            if texture.solid && tint == Color32::WHITE {
                for (d, t) in line.iter_mut().zip(&*texels) {
                    *d = turned::<RED>(*t);
                }
            } else {
                lay_picture::<RED>(line, texels, tint, texture.bright);
            }
        }
    }

    #[inline(always)]
    fn triangle(&mut self, area: [i32; 4], mut p: [Point; 3], mut v: [&Vertex; 3], what: What, texture: &Texture) {
        let twice = |p: &[Point; 3]| i64::from(p[1].x - p[0].x) * i64::from(p[2].y - p[0].y) - i64::from(p[1].y - p[0].y) * i64::from(p[2].x - p[0].x);
        let mut whole = twice(&p);
        if whole < 0 {
            p.swap(1, 2);
            v.swap(1, 2);
            whole = -whole;
        }
        if whole == 0 {
            return;
        }
        // For each side, how far inside it the middle of a pixel is: nought is, on a side
        // to the left or at the top, and on the others is not.
        let side = |a: Point, b: Point| {
            let (dx, dy) = (i64::from(b.x - a.x), i64::from(b.y - a.y));
            let on = dy < 0 || (dy == 0 && dx > 0);
            let at = dx * (i64::from(area[1]) * 256 + 128 - i64::from(a.y)) - dy * (128 - i64::from(a.x)) - i64::from(!on);
            (at, dx * 256, dy * 256)
        };
        let mut sides = [side(p[0], p[1]), side(p[1], p[2]), side(p[2], p[0])];
        // How a value given at the corners goes on across and down, in pixels.
        let slope = |f: [f64; 3]| {
            let (a, b) = (f[1] - f[0], f[2] - f[0]);
            let x = (a * f64::from(p[2].y - p[0].y) - b * f64::from(p[1].y - p[0].y)) * 256.0 / whole as f64;
            let y = (b * f64::from(p[1].x - p[0].x) - a * f64::from(p[2].x - p[0].x)) * 256.0 / whole as f64;
            // At the middle of the pixel at nought.
            (f[0] + x * (0.5 - f64::from(p[0].x) / 256.0) + y * (0.5 - f64::from(p[0].y) / 256.0), x, y)
        };
        let shaded = v[0].color != v[1].color || v[0].color != v[2].color;
        let colours = if shaded {
            let c = v.map(|v| v.color.to_array());
            // (In the screen's order.)
            (if RED { [0, 1, 2, 3] } else { [2, 1, 0, 3] }).map(|k| slope(c.map(|c| f64::from(c[k]))))
        } else {
            [(0.0, 0.0, 0.0); 4]
        };
        let [w, h] = texture.image.size;
        let (u, t) = if what == What::Textured { (slope(v.map(|v| f64::from(v.uv.x) * w as f64)), slope(v.map(|v| f64::from(v.uv.y) * h as f64))) } else { Default::default() };
        let nearest = texture.nearest[usize::from(u.1.abs().max(u.2.abs()) > 1.0 || t.1.abs().max(t.2.abs()) > 1.0)];
        let mut texels = [0u32; WIDE];
        for y in area[1]..area[3] {
            let (mut from, mut to) = (f64::from(area[0]), f64::from(area[2]));
            let mut none = false;
            for (at, down, across) in &mut sides {
                if *across == 0 {
                    none |= *at < 0;
                } else {
                    // Where it is nought, from the left end of the window.
                    let edge = *at as f64 / *across as f64;
                    if *across > 0 {
                        // The last pixel is the whole number before that, or it.
                        let after = edge + 1.0;
                        to = if after < to { after } else { to };
                    } else {
                        from = if edge > from { edge } else { from };
                    }
                }
                *at += *down;
            }
            // (Neither is below nought here: up, and down, to a whole number.)
            let (from, to) = (upwards(from), if to > 0.0 { cut(to) } else { 0 });
            if none || from >= to {
                continue;
            }
            let start = |(at, x, down): (f64, f64, f64)| at + x * f64::from(from) + down * f64::from(y);
            match what {
                What::Flat => self.flat(y, from, to, v[0].color),
                What::Textured => {
                    let texels = &mut texels[..(to - from) as usize];
                    read(texture, Along::new(start(u), u.1), Along::new(start(t), t.1), nearest, texels);
                    if shaded {
                        let (at, by) = (colours.map(|c| start(c) as f32), colours.map(|c| c.1 as f32));
                        let line = self.line(y, from, to);
                        for (n, (d, t)) in line.iter_mut().zip(&*texels).enumerate() {
                            let c = colour_at(at, by, n);
                            let t = turned::<RED>(*t).to_le_bytes();
                            *d = shade(*d, [0, 1, 2, 3].map(|k| c[k] * f32::from(t[k]) * (1.0 / 255.0)));
                        }
                    } else {
                        lay_picture::<RED>(self.line(y, from, to), texels, v[0].color, texture.bright);
                    }
                }
                _ => {
                    let (at, by) = (colours.map(|c| start(c) as f32), colours.map(|c| c.1 as f32));
                    for (n, d) in self.line(y, from, to).iter_mut().enumerate() {
                        *d = shade(*d, colour_at(at, by, n));
                    }
                }
            }
        }
    }
}

/// The whole number at or after `v`, which is not below nought.
#[inline(always)]
fn upwards(v: f64) -> i32 {
    let down = cut(v);
    down + i32::from(f64::from(down) < v)
}

/// The colour `n` pixels on.
#[inline(always)]
fn colour_at(at: [f32; 4], by: [f32; 4], n: usize) -> [f32; 4] {
    let n = n as f32;
    [at[0] + by[0] * n, at[1] + by[1] * n, at[2] + by[2] * n, at[3] + by[3] * n]
}

/// A colour of broken numbers over `d`.
#[inline(always)]
fn shade(d: u32, c: [f32; 4]) -> u32 {
    let there = d.to_le_bytes();
    let keep = 1.0 - c[3] * (1.0 / 255.0);
    u32::from_le_bytes([0, 1, 2, 3].map(|k| {
        let v = c[k] + f32::from(there[k]) * keep;
        let v = if v > 0.0 { v } else { 0.0 };
        let v = if v < 255.0 { v } else { 255.0 };
        // (Rounded by adding what leaves no room for a fraction.)
        (v + 12_582_912.0).to_bits() as u8
    }))
}

/// Pixels that fall on a picture's own to a 256th all along `n` of them: just on them.
/// (Letters are put down like that, and the frame in the viewer.)
#[inline(always)]
fn settled(a: Along, n: i32) -> Along {
    let off = |at: i64| ((at + 32768) & 0xFFFF) - 32768;
    let (first, last) = (off(a.at - 32768), off(a.at + a.by * i64::from(n.max(1) - 1) - 32768));
    let whole = (a.by - 65536).abs() * i64::from(n.max(1)) < 512;
    if whole && first.abs() <= 256 && last.abs() <= 256 { Along { at: a.at - first, by: 65536 } } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Pos2, Rect, TextureOptions};

    /// Numbers with no order to them, the same ones every time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 32) * u64::from(sides) >> 32) as u32
        }
        fn between(&mut self, a: f32, b: f32) -> f32 {
            a + (b - a) * self.roll(1 << 20) as f32 / (1 << 20) as f32
        }
        /// Anywhere about a window `size` across and down, on a pixel now and then.
        fn place(&mut self, size: [usize; 2], per_point: f32) -> Pos2 {
            let at = |d: &mut Dice, n: usize| {
                let v = d.between(-20.0, n as f32 + 20.0);
                (if d.roll(3) == 0 { v.round() } else { v }) / per_point
            };
            pos2(at(self, size[0]), at(self, size[1]))
        }
        /// Opaque, seen through, clear, or light put on top.
        fn colour(&mut self) -> Color32 {
            let c = [0; 3].map(|_: u8| self.roll(256) as u8);
            match self.roll(8) {
                0..=3 => Color32::from_rgb(c[0], c[1], c[2]),
                4..=5 => Color32::from_rgba_unmultiplied(c[0], c[1], c[2], self.roll(256) as u8),
                6 => Color32::TRANSPARENT,
                _ => Color32::from_rgb_additive(c[0] / 2, c[1] / 2, c[2] / 2),
            }
        }
        fn picture(&mut self, size: [usize; 2], solid: bool) -> ColorImage {
            let pixels = (0..size[0] * size[1]).map(|_| if solid { Color32::from_rgb(self.roll(256) as u8, self.roll(256) as u8, self.roll(256) as u8) } else { self.colour() }).collect();
            ColorImage::new(size, pixels)
        }
    }

    const PICTURES: [(u64, [usize; 2], bool, TextureOptions); 4] = [
        (1, [90, 40], true, TextureOptions::LINEAR),
        (2, [17, 23], false, TextureOptions::LINEAR),
        (3, [9, 5], false, TextureOptions::NEAREST),
        (4, [20, 20], true, TextureOptions::LINEAR_REPEAT),
    ];

    /// egui's letters, white at the corner, and the pictures above.
    fn pictures(dice: &mut Dice) -> Vec<(TextureId, ImageDelta)> {
        let mut letters = dice.picture([64, 48], false);
        letters.pixels[0] = Color32::WHITE;
        let mut all = vec![(TextureId::default(), ImageDelta::full(letters, TextureOptions::LINEAR))];
        all.extend(PICTURES.map(|(id, size, solid, how)| (TextureId::User(id), ImageDelta::full(dice.picture(size, solid), how))));
        all
    }

    fn painter(pictures: &[(TextureId, ImageDelta)]) -> Painter {
        let mut p = Painter::default();
        for (id, delta) in pictures {
            p.take(given(*id, delta.clone()));
        }
        p
    }

    fn given(id: TextureId, delta: ImageDelta) -> TexturesDelta {
        let mut all = TexturesDelta::default();
        all.set.entry(id).or_default().push(delta);
        all
    }

    /// A few shapes as egui makes them: rects of a colour, letters and pictures, and
    /// triangles of all kinds.
    fn scene(dice: &mut Dice, size: [usize; 2], per_point: f32) -> Vec<ClippedPrimitive> {
        (0..1 + dice.roll(9)).map(|_| shape(dice, size, per_point)).collect()
    }

    fn shape(dice: &mut Dice, size: [usize; 2], per_point: f32) -> ClippedPrimitive {
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(size[0] as f32 / per_point, size[1] as f32 / per_point));
        let clip_rect = if dice.roll(2) == 0 { whole } else { Rect::from_two_pos(dice.place(size, per_point), dice.place(size, per_point)) };
        let mut mesh = Mesh { texture_id: if dice.roll(3) == 0 { TextureId::User(1 + u64::from(dice.roll(4))) } else { TextureId::default() }, ..Default::default() };
        for _ in 0..1 + dice.roll(4) {
            let plain = mesh.texture_id == TextureId::default() && dice.roll(4) != 0;
            let uv = |d: &mut Dice| if plain { WHITE_UV } else { pos2(d.between(-0.2, 1.2), d.between(-0.2, 1.2)) };
            let rect = Rect::from_two_pos(dice.place(size, per_point), dice.place(size, per_point));
            match dice.roll(5) {
                0 => mesh.add_colored_rect(rect, dice.colour()),
                // One to one, as letters are put down.
                1 if !plain => {
                    let of = if mesh.texture_id == TextureId::default() { [64, 48] } else { PICTURES.iter().find(|p| mesh.texture_id == TextureId::User(p.0)).unwrap().1 };
                    let (w, h) = (1 + dice.roll(of[0] as u32), 1 + dice.roll(of[1] as u32));
                    let at = dice.place(size, per_point);
                    let at = pos2((at.x * per_point).round() / per_point, (at.y * per_point).round() / per_point);
                    let part = Rect::from_min_max(pos2(0.0, 0.0), pos2(w as f32 / of[0] as f32, h as f32 / of[1] as f32));
                    mesh.add_rect_with_uv(Rect::from_min_size(at, egui::vec2(w as f32, h as f32) / per_point), part, dice.colour());
                }
                1 | 2 => {
                    let uv = Rect::from_two_pos(uv(dice), uv(dice));
                    mesh.add_rect_with_uv(rect, uv, dice.colour());
                }
                _ => {
                    let first = mesh.vertices.len() as u32;
                    let one = (dice.roll(2) == 0).then(|| dice.colour());
                    for _ in 0..3 {
                        let (pos, uv) = (dice.place(size, per_point), uv(dice));
                        let color = one.unwrap_or_else(|| dice.colour());
                        mesh.vertices.push(Vertex { pos, uv, color });
                    }
                    mesh.add_triangle(first, first + 1, first + 2);
                }
            }
        }
        ClippedPrimitive { clip_rect, primitive: Primitive::Mesh(mesh) }
    }

    /// The same, slowly: each pixel by itself in each triangle, as the rules of a card
    /// have it, in numbers with room for every fraction. (None where a picture's nearest
    /// pixel is as good as either of two.)
    fn slowly(pictures: &[(TextureId, ImageDelta)], size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive], ground: Color32) -> Vec<Option<[f64; 3]>> {
        let mut out = vec![Some([ground.r(), ground.g(), ground.b()].map(f64::from)); size[0] * size[1]];
        for shape in shapes {
            let Primitive::Mesh(mesh) = &shape.primitive else { continue };
            let delta = &pictures.iter().find(|p| p.0 == mesh.texture_id).unwrap().1;
            let ImageData::Color(image) = &delta.image;
            let [w, h] = image.size;
            let (nearest, repeats) = (delta.options.magnification == TextureFilter::Nearest, delta.options.wrap_mode != TextureWrapMode::ClampToEdge);
            let texel = |x: f64, y: f64| {
                let at = |v: f64, n: usize| if repeats { v.rem_euclid(n as f64) as usize } else { v.clamp(0.0, n as f64 - 1.0) as usize };
                image.pixels[at(y, h) * w + at(x, w)].to_array().map(f64::from)
            };
            let sample = |u: f64, v: f64| {
                let (x, y) = (u * w as f64, v * h as f64);
                if nearest {
                    return texel(x.floor(), y.floor());
                }
                let (x, y) = (x - 0.5, y - 0.5);
                let (i, j) = (x.floor(), y.floor());
                let (a, b, c, d) = (texel(i, j), texel(i + 1.0, j), texel(i, j + 1.0), texel(i + 1.0, j + 1.0));
                [0, 1, 2, 3].map(|k| (a[k] * (1.0 - x + i) + b[k] * (x - i)) * (1.0 - y + j) + (c[k] * (1.0 - x + i) + d[k] * (x - i)) * (y - j))
            };
            let clip = [shape.clip_rect.min.x, shape.clip_rect.min.y, shape.clip_rect.max.x, shape.clip_rect.max.y].map(|v| (v * per_point).round());
            for three in mesh.indices.chunks_exact(3) {
                let mut v = [0, 1, 2].map(|n| mesh.vertices[three[n] as usize]);
                let at = |v: &Vertex| [v.pos.x, v.pos.y].map(|c| i64::from(whole(c * per_point * 256.0)));
                let cross = |a: [i64; 2], b: [i64; 2], c: [i64; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                if cross(at(&v[0]), at(&v[1]), at(&v[2])) < 0 {
                    v.swap(0, 1);
                }
                let p = [at(&v[0]), at(&v[1]), at(&v[2])];
                let all = cross(p[0], p[1], p[2]);
                if all == 0 {
                    continue;
                }
                for y in 0..size[1] {
                    for x in 0..size[0] {
                        if (x as f32) < clip[0] || (y as f32) < clip[1] || x as f32 >= clip[2] || y as f32 >= clip[3] {
                            continue;
                        }
                        let here = [x as i64 * 256 + 128, y as i64 * 256 + 128];
                        // How much each corner counts; on a side only one to the left or at the top.
                        let share = [0, 1, 2].map(|n| {
                            let (a, b) = (p[(n + 1) % 3], p[(n + 2) % 3]);
                            let (to, s) = ([b[0] - a[0], b[1] - a[1]], cross(a, b, here));
                            (s, s > 0 || s == 0 && (to[1] < 0 || to[1] == 0 && to[0] > 0))
                        });
                        if !share.iter().all(|s| s.1) {
                            continue;
                        }
                        let mix = |f: &dyn Fn(&Vertex) -> f64| (0..3).map(|n| f(&v[n]) * share[n].0 as f64).sum::<f64>() / all as f64;
                        let (u, down) = (mix(&|v| f64::from(v.uv.x)), mix(&|v| f64::from(v.uv.y)));
                        let of = sample(u, down);
                        let c = [0, 1, 2, 3].map(|k| mix(&|v| f64::from(v.color.to_array()[k])) * of[k] / 255.0);
                        let d = &mut out[y * size[0] + x];
                        if nearest && [u * w as f64, down * h as f64].iter().any(|v| (v - v.round()).abs() < 0.001) {
                            *d = None;
                        }
                        let Some(d) = d else { continue };
                        for k in 0..3 {
                            d[k] = (c[k] + d[k] * (1.0 - c[3] / 255.0)).min(255.0);
                        }
                    }
                }
            }
        }
        out
    }

    fn painted_as<const RED: bool>(p: &mut Painter, size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive]) -> Vec<u32> {
        let (mut pixels, mut held) = (vec![0; size[0] * size[1]], Vec::new());
        p.paint_as::<RED>(size, per_point, shapes, GROUND, |_| Some((&mut pixels[..], &mut held)));
        pixels
    }

    fn painted(p: &mut Painter, size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive]) -> Vec<u32> {
        let mut pixels = vec![0; size[0] * size[1]];
        p.forget();
        p.paint(&mut pixels, size, per_point, shapes, GROUND);
        pixels
    }

    const GROUND: Color32 = Color32::from_rgb(30, 60, 90);

    /// On a screen whose pixels begin with blue, and on one where red is first: whatever kind
    /// of a triangle it is, and in both what the painter of this system's makes is among them.
    #[test]
    fn what_is_painted_is_what_a_card_paints() {
        as_a_card_paints::<false>([16, 8, 0]);
        as_a_card_paints::<true>([0, 8, 16]);
        let mut dice = Dice(5);
        let all = pictures(&mut dice);
        let shapes = scene(&mut dice, [90, 50], 1.0);
        assert_eq!(painted(&mut painter(&all), [90, 50], 1.0, &shapes), painted_as::<RED_FIRST>(&mut painter(&all), [90, 50], 1.0, &shapes));
    }

    /// `places`: where red, green and blue are in a pixel of it.
    fn as_a_card_paints<const RED: bool>(places: [u32; 3]) {
        let mut dice = Dice(0x1234_5678_9ABC_DEF1);
        let all = pictures(&mut dice);
        let (mut far, mut most, mut count) = (0usize, 0.0f64, 0usize);
        for round in 0..150 {
            let size = [1 + dice.roll(170) as usize, 1 + dice.roll(90) as usize];
            let per_point = [1.0, 1.25, 1.5, 2.0][dice.roll(4) as usize];
            let shapes = scene(&mut dice, size, per_point);
            let (fast, slow) = (painted_as::<RED>(&mut painter(&all), size, per_point, &shapes), slowly(&all, size, per_point, &shapes, GROUND));
            for (n, (f, s)) in fast.iter().zip(&slow).enumerate() {
                let Some(s) = s else { continue };
                let off = places.iter().zip(s).map(|(by, s)| (f64::from(f >> by & 255) - s).abs()).fold(0.0, f64::max);
                assert!(off < 4.0, "red first {RED}, round {round}, {size:?} at {per_point}: pixel {},{} is {f:08X} and not {s:?}", n % size[0], n / size[0]);
                (far, most, count) = (far + usize::from(off > 1.5), most.max(off), count + 1);
            }
        }
        assert!(far * 100 < count, "{far} of {count} are further off than they are by rounding, at most {most}");
    }

    #[test]
    fn only_what_changed_is_painted_and_it_is_as_if_all_were() {
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
        let all = pictures(&mut dice);
        for round in 0..120 {
            let size = [200 + dice.roll(250) as usize, 100 + dice.roll(150) as usize];
            let per_point = [1.0, 1.25, 1.5, 2.0][dice.roll(4) as usize];
            let mut shapes = scene(&mut dice, size, per_point);
            let mut p = painter(&all);
            let mut pixels = painted(&mut p, size, per_point, &shapes);
            // Nothing is another: nothing is painted, whatever lies there.
            let before = pixels.clone();
            pixels.iter_mut().for_each(|p| *p ^= 0x00FF_FFFF);
            let nothing = p.paint(&mut pixels, size, per_point, &shapes, GROUND);
            assert!(nothing.is_empty(), "round {round}: {nothing:?} changed");
            assert!(pixels.iter().zip(&before).all(|(a, b)| *a == b ^ 0x00FF_FFFF), "round {round}: painted all the same");
            pixels.copy_from_slice(&before);
            for _ in 0..4 {
                // One of them moved, of another colour, gone, or a new one among them.
                let n = dice.roll(shapes.len() as u32) as usize;
                match dice.roll(4) {
                    0 => shapes[n] = shape(&mut dice, size, per_point),
                    1 => shapes.insert(n, shape(&mut dice, size, per_point)),
                    2 if shapes.len() > 1 => drop(shapes.remove(n)),
                    2 => shapes[n].clip_rect = Rect::from_two_pos(dice.place(size, per_point), dice.place(size, per_point)),
                    _ => {
                        let Primitive::Mesh(mesh) = &mut shapes[n].primitive else { unreachable!() };
                        let v = dice.roll(mesh.vertices.len() as u32) as usize;
                        mesh.vertices[v].pos.x += 1.0 / 128.0 / per_point;
                    }
                }
                let before = pixels.clone();
                let got = p.paint(&mut pixels, size, per_point, &shapes, GROUND);
                assert!(pixels == painted(&mut painter(&all), size, per_point, &shapes), "round {round}: not as if all were painted");
                // What changed lies in the areas told.
                for (n, _) in pixels.iter().zip(&before).enumerate().filter(|(_, (a, b))| a != b) {
                    let (x, y) = (n % size[0], n / size[0]);
                    assert!(got.iter().any(|a| a[0] <= x && x < a[2] && a[1] <= y && y < a[3]), "round {round}: {x},{y} is told of nowhere");
                }
                let apart = |a: &[usize; 4], b: &[usize; 4]| a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1];
                assert!((0..got.len()).all(|n| got[..n].iter().all(|a| apart(a, &got[n]))), "round {round}: areas over each other");
            }
        }
    }

    /// A letter added to egui's own picture touches none that are there; another picture
    /// in the place of one is seen wherever that is.
    #[test]
    fn a_picture_that_changes_is_seen_and_letters_added_are_not() {
        let mut dice = Dice(77);
        let all = pictures(&mut dice);
        let size = [640, 320];
        let put = |id: TextureId, at: [f32; 2]| {
            let mut mesh = Mesh { texture_id: id, ..Default::default() };
            mesh.add_rect_with_uv(Rect::from_min_size(pos2(at[0], at[1]), egui::vec2(30.0, 20.0)), Rect::from_min_max(pos2(0.1, 0.1), pos2(0.5, 0.5)), Color32::WHITE);
            ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Mesh(mesh) }
        };
        let shapes = [put(TextureId::default(), [10.0, 5.0]), put(TextureId::User(1), [400.0, 200.0])];
        let mut p = painter(&all);
        let mut pixels = painted(&mut p, size, 1.0, &shapes);
        p.take(given(TextureId::default(), ImageDelta::partial([40, 40], dice.picture([5, 5], false), TextureOptions::LINEAR)));
        assert!(p.paint(&mut pixels, size, 1.0, &shapes, GROUND).is_empty());
        let new = ImageDelta::full(dice.picture([90, 40], true), TextureOptions::LINEAR);
        p.take(given(TextureId::User(1), new));
        assert_eq!(p.paint(&mut pixels, size, 1.0, &shapes, GROUND), [[384, 192, 448, 224]]);
        p.take(given(TextureId::User(1), ImageDelta::partial([20, 10], dice.picture([5, 5], true), TextureOptions::LINEAR)));
        assert_eq!(p.paint(&mut pixels, size, 1.0, &shapes, GROUND), [[384, 192, 448, 224]]);
        // The ground of another colour is seen everywhere.
        assert_eq!(p.paint(&mut pixels, size, 1.0, &shapes, Color32::RED), [[0, 0, 640, 320]]);
    }
}
