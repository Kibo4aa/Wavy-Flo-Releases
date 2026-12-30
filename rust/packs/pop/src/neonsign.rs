// ---- Neon Sign --------------------------------------------------------------------------
// The layer's outlines made glass tubes full of light. The outline is found to a
// fraction of a pixel by two exact passes, along the rows and then down the
// columns; a piece is a run of solid pixels touching, side or corner; the glow
// is the tubes' light spread on grids as coarse as its spread allows.
use super::*;
use wavy_lanes::*;
use wavy_sdk::toggle;
use wavy_sdk::{trunc_f64_i32, Slots};

const NS_COLOUR: usize = 0;
const NS_COLOUR_FROM: usize = NS_COLOUR + 4;
const NS_WIDTH: usize = 5;
const NS_PLACE: usize = 6;
const NS_CORE: usize = 7;
const NS_GLOW_SIZE: usize = 8;
const NS_GLOW: usize = 9;
const NS_POWER: usize = 10;
const NS_APART: usize = 11;
const NS_ORDER: usize = 12;
const NS_FLICKER: usize = 13;
const NS_FLICKER_RATE: usize = 14;
const NS_FAULTY: usize = 15;
const NS_HUM: usize = 16;
const NS_UNLIT: usize = 17;
const NS_INSIDE: usize = 18;
const NS_SEED: usize = 19;
const NS_INSIDE_EDGE: i32 = 0;
const NS_ON_EDGE: i32 = 1;
const NS_OUTSIDE_EDGE: i32 = 2;
const NS_NOTHING: i32 = 0;
const NS_PICTURE: i32 = 2;
const NS_AT_RANDOM: i32 = 0;
const NS_LEFT_TO_RIGHT: i32 = 1;
const NS_RIGHT_TO_LEFT: i32 = 2;
/// A cover this thin counts as none (and this near whole as whole).
const FAINT: f32 = 0.002;

fn share(v: &[f32], index: usize, fallback: f32, most: f32) -> f32 {
    clamp(value(v, index, fallback), 0.0, most) / 100.0
}
fn sign_off(v: &[f32]) -> bool {
    if clamp(whole(v, NS_INSIDE, NS_NOTHING), 0, 2) != NS_PICTURE {
        return false;
    }
    let tube = clamp(value(v, NS_WIDTH, 6.0), 0.0, 100.0) > 0.0;
    let seen = share(v, NS_POWER, 100.0, 100.0) > 0.0 || share(v, NS_UNLIT, 30.0, 100.0) > 0.0;
    !(tube && seen)
}
pub(crate) unsafe extern "C" fn sign_inert(v: *const f32, n: i32) -> i32 {
    i32::from(sign_off(values(v, n)))
}
pub(crate) unsafe extern "C" fn sign_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let power = share(v, NS_POWER, 100.0, 100.0);
    i32::from(
        (power > 0.0 && power < 1.0)
            || share(v, NS_FLICKER, 0.0, 100.0) > 0.0
            || share(v, NS_FAULTY, 0.0, 100.0) > 0.0
            || share(v, NS_HUM, 0.0, 100.0) > 0.0,
    )
}
/// Room past the layer for a tube outside its edge and the glow round it.
pub(crate) unsafe extern "C" fn sign_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if sign_off(v) {
        return 0.0;
    }
    let width = clamp(f64::from(value(v, NS_WIDTH, 6.0)), 0.0, 100.0);
    let place = clamp(whole(v, NS_PLACE, NS_ON_EDGE), 0, 2);
    let tube = if place == NS_OUTSIDE_EDGE {
        width
    } else if place == NS_ON_EDGE {
        0.5 * width
    } else {
        0.0
    };
    let glow = if share(v, NS_GLOW, 100.0, 400.0) > 0.0 {
        clamp(f64::from(value(v, NS_GLOW_SIZE, 40.0)), 0.0, 400.0)
    } else {
        0.0
    };
    ((tube + glow + 2.0) / 8.0).ceil() * 8.0
}
/// How far the centre of a pixel lies outside a straight edge covering `cover`
/// of it, the edge facing along (gx, gy).
fn edge_offset(gx: f32, gy: f32, cover: f32) -> f32 {
    let (mut gx, mut gy) = (gx.abs(), gy.abs());
    let length = (gx * gx + gy * gy).sqrt();
    if !(length > 1e-6) {
        return 0.5 - cover;
    }
    gx /= length;
    gy /= length;
    if gx < gy {
        std::mem::swap(&mut gx, &mut gy);
    }
    let corner = 0.5 * gy / gx; // the cover of the corner's triangle
    if cover < corner {
        return 0.5 * (gx + gy) - (2.0 * gx * gy * cover).sqrt();
    }
    if cover > 1.0 - corner {
        return (2.0 * gx * gy * (1.0 - cover)).sqrt() - 0.5 * (gx + gy);
    }
    (0.5 - cover) * gx
}
/// How far the centre of pixel (x, y) lies from the outline, measured to the
/// short straight stretches of it round `site`.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn outline_distance(cover: &[f32], width: i32, height: i32, x: i32, y: i32, site: i32, inner: bool, rough: f32) -> f32 {
    let cover_at = |cx: i32, cy: i32| {
        let c = if cx >= 0 && cy >= 0 && cx < width && cy < height {
            cover[cy as usize * width as usize + cx as usize]
        } else {
            0.0
        };
        if inner {
            1.0 - c
        } else {
            c
        }
    };
    let (site_x, site_y) = (site % width, site / width);
    let mut best = 1e30f32;
    for sy in site_y - 1..=site_y + 1 {
        for sx in site_x - 1..=site_x + 1 {
            if sx < 0 || sy < 0 || sx >= width || sy >= height {
                continue;
            }
            let c = cover_at(sx, sy);
            if !(c > 0.0) {
                continue;
            }
            // Outward, from the more covered to the less.
            let gx = cover_at(sx - 1, sy - 1) + 2.0 * cover_at(sx - 1, sy) + cover_at(sx - 1, sy + 1)
                - cover_at(sx + 1, sy - 1)
                - 2.0 * cover_at(sx + 1, sy)
                - cover_at(sx + 1, sy + 1);
            let gy = cover_at(sx - 1, sy - 1) + 2.0 * cover_at(sx, sy - 1) + cover_at(sx + 1, sy - 1)
                - cover_at(sx - 1, sy + 1)
                - 2.0 * cover_at(sx, sy + 1)
                - cover_at(sx + 1, sy + 1);
            let length = (gx * gx + gy * gy).sqrt();
            if !(length > 1e-3) {
                continue;
            }
            let (nx, ny) = (gx / length, gy / length);
            let offset = edge_offset(gx, gy, c);
            let vx = (x - sx) as f32 + offset * nx;
            let vy = (y - sy) as f32 + offset * ny;
            let across = nx * vx + ny * vy;
            let along = (nx * vy - ny * vx).abs();
            let beyond = max(0.0, along - 0.35 / max(nx.abs(), ny.abs()));
            best = min(best, (across * across + beyond * beyond).sqrt());
        }
    }
    if best < 1e29 {
        best
    } else {
        rough
    }
}
/// Further from the outline than any tube goes.
const AFAR: f32 = 1e9;
/// Whether eight pixels all lie `AFAR`, the picture covering them at all or not, by
/// what is `nearest` them.
#[inline(always)]
fn all_afar(cover: &[f32], covered_at: &[i32], clear_at: &[i32]) -> bool {
    let mut afar = true;
    for k in 0..8 {
        let a = cover[k];
        afar &= (a <= 0.0 && covered_at[k] == -1) | (a >= 1.0 && clear_at[k] == -1);
    }
    afar
}
/// No site near enough in this row.
const FAR: i32 = i32::MIN;
/// Columns searched at a time: those that lie in one line of the processor's cache.
const SIDE: usize = 16;
/// What a column may be nearest to: the site `aside` of it in a row, `squared` being
/// that across, from the row on where it is nearer than the one before.
#[derive(Clone, Copy)]
struct Site {
    row: i32,
    aside: i32,
    squared: i32,
    from: i32,
}
/// Puts one more on a column's sites, which are those that are the nearest somewhere,
/// going down.
#[inline(always)]
fn add_site(sites: &mut Vec<Site>, row: i32, aside: i32) {
    let squared = aside * aside;
    let mut from = i32::MIN;
    while let Some(last) = sites.last() {
        let nearer = (squared - last.squared + row * row - last.row * last.row).div_euclid(2 * (row - last.row)) + 1;
        if nearer > last.from {
            from = nearer;
            break;
        }
        sites.pop();
    }
    sites.push(Site { row, aside, squared, from });
}
/// Where from `x` on a row stops being what it is there.
#[inline(always)]
fn run_end(row: &[i32], x: usize) -> usize {
    let (what, mut x) = (row[x], x + 1);
    while x + SIDE <= row.len() && row[x..x + SIDE].iter().fold(0, |other, p| other | (p ^ what)) == 0 {
        x += SIDE;
    }
    while x < row.len() && row[x] == what {
        x += 1;
    }
    x
}
/// For each pixel that is no site the nearest that is one, no further off than
/// `reach`, by its index: a site is a pixel the picture covers at all (`to_covered`),
/// or one it does not wholly cover, beyond the raster counted so. -1 where there is
/// none so near, and -2 less the squared distance where it lies beyond the raster. Of
/// those equally near it is the one furthest up, and of that row's the left one.
///
/// The outlines take up little of a picture, and only what is near them is asked for:
/// what is far from any, inside or outside, is passed over many pixels at a time.
fn nearest(cover: &[f32], width: i32, height: i32, to_covered: bool, reach: i32, site_of: &mut [i32], context: &Context) {
    let (wide, tall, near) = (width as usize, height as usize, reach as usize);
    let beyond = !to_covered;
    let out = Slots::new(site_of);
    // How far aside the nearest in the same row is.
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin as usize..end as usize {
            // SAFETY: row y, this worker's alone.
            let row = unsafe { std::slice::from_raw_parts_mut(out.at(y * wide), wide) };
            for (o, &c) in row.iter_mut().zip(&cover[y * wide..][..wide]) {
                let site = if to_covered { c > 0.0 } else { c < 1.0 };
                *o = if site { 0 } else { FAR };
            }
            let mut start = 0;
            while start < wide {
                let end = run_end(row, start);
                if row[start] == FAR {
                    if start > 0 || beyond {
                        for x in start..min(end, start + near) {
                            row[x] = start as i32 - 1 - x as i32;
                        }
                    }
                    if end < wide || beyond {
                        for x in max(start, end.saturating_sub(near))..end {
                            let right = (end - x) as i32;
                            if row[x] == FAR || right < -row[x] {
                                row[x] = right;
                            }
                        }
                    }
                }
                start = end;
            }
        }
    });
    // And of those of all rows the nearest.
    for_rows(context, (width + SIDE as i32 - 1) / SIDE as i32, #[inline(always)] |begin, end| {
        let mut asides = vec![[FAR; SIDE]; tall];
        let mut sites: [Vec<Site>; SIDE] = Default::default();
        for block in begin as usize..end as usize {
            let first = block * SIDE;
            let across = min(SIDE, wide - first);
            for (y, asides) in asides.iter_mut().enumerate() {
                // SAFETY: these columns, this worker's alone.
                let row = unsafe { std::slice::from_raw_parts_mut(out.at(y * wide + first), across) };
                asides[..across].copy_from_slice(row);
                row.fill(-1);
            }
            // Of a run of sites down a column only the ends are the nearest of others.
            let mut run_from = [-1i32; SIDE];
            let mut in_run = [beyond; SIDE];
            for sites in &mut sites {
                sites.clear();
                if beyond {
                    add_site(sites, -1, 0);
                }
            }
            let mut before = if beyond { 0 } else { FAR };
            for (y, asides) in asides.iter().enumerate() {
                let y = y as i32;
                let (any, every) = asides[..across].iter().fold((0, -1), |(any, every), a| (any | a, every & a));
                let alike = if any == 0 || (any == FAR && every == FAR) { any } else { 1 };
                if alike != 1 && alike == before {
                    continue;
                }
                before = alike;
                for (k, &aside) in asides[..across].iter().enumerate() {
                    if aside == 0 {
                        if !in_run[k] {
                            in_run[k] = true;
                            run_from[k] = y;
                            add_site(&mut sites[k], y, 0);
                        }
                        continue;
                    }
                    if in_run[k] {
                        in_run[k] = false;
                        if y - 1 > run_from[k] {
                            add_site(&mut sites[k], y - 1, 0);
                        }
                    }
                    if aside != FAR {
                        add_site(&mut sites[k], y, aside);
                    }
                }
            }
            for (k, sites) in sites[..across].iter_mut().enumerate() {
                if beyond && !in_run[k] {
                    add_site(sites, height, 0);
                }
                let x = (first + k) as i32;
                for (n, site) in sites.iter().enumerate() {
                    let to = sites.get(n + 1).map_or(height, |next| next.from);
                    let column = x + site.aside;
                    let inside = site.row >= 0 && site.row < height && column >= 0 && column < width;
                    for y in max(0, max(site.from, site.row - reach))..min(height, min(to, site.row + reach + 1)) {
                        if asides[y as usize][k] == 0 {
                            continue;
                        }
                        let down = y - site.row;
                        // SAFETY: as above.
                        unsafe { *out.at(y as usize * wide + first + k) = if inside { site.row * width + column } else { -2 - (down * down + site.squared) } };
                    }
                }
            }
        }
    });
}
/// How much of a pixel `t` from a tube's middle the tube covers.
#[inline(always)]
fn tube_cover(t: f32, half: f32) -> f32 {
    if half >= 0.5 {
        return clamp(half + 0.5 - t, 0.0, 1.0);
    }
    2.0 * half * max(0.0, 1.0 - t)
}
/// The most solid pixel within two pixels of `from`; -1 where there is none.
fn solid_near(cover: &[f32], width: i32, height: i32, from: i32) -> i32 {
    let (fx, fy) = (from % width, from / width);
    let mut best = -1;
    let mut best_cover = 0.5f32;
    for y in max(0, fy - 2)..=min(height - 1, fy + 2) {
        for x in max(0, fx - 2)..=min(width - 1, fx + 2) {
            let c = cover[y as usize * width as usize + x as usize];
            if c > best_cover || (best < 0 && c >= best_cover) {
                best = y * width + x;
                best_cover = c;
            }
        }
    }
    best
}
/// The tubes' light gathered into cells `cell` pixels square and spread.
/// The first cell starts at (start_x, start_y) in the raster, a cell or less
/// before its corner: the cells are laid from the layer's middle, so the glow
/// stays put on the layer however its raster is framed.
struct Grid {
    cell: i32,
    start_x: i32,
    start_y: i32,
    across: i32,
    down: i32,
    gain: f32,
    light: Vec<f32>, // three a cell, a dark one all round them and a number to spare
}
impl Grid {
    fn none() -> Grid {
        Grid { cell: 1, start_x: 0, start_y: 0, across: 0, down: 0, gain: 0.0, light: Vec::new() }
    }
    /// Which cells a line of pixels is read between, by the first of the two and how
    /// far on the second each pixel lies, `start` being where the first cell does.
    fn places(&self, start: i32, pixels: i32) -> Vec<(usize, f32)> {
        let place = |x: i32| {
            let u = (x as f32 + 0.5 - start as f32) / self.cell as f32 - 0.5;
            let first = trunc_i32(u.floor());
            // (Counted from the dark cells all round the grid.)
            ((first + 1) as usize, u - first as f32)
        };
        if self.gain > 0.0 { (0..pixels).map(place).collect() } else { Vec::new() }
    }
    /// The light at a pixel, read between the four cells round it, on top of `light`.
    /// # Safety
    /// The places are this grid's.
    #[inline(always)]
    unsafe fn add_at(&self, (i, fu): (usize, f32), (j, fw): (usize, f32), light: __m128) -> __m128 {
        let row = (self.across as usize + 2) * 3;
        let at = self.light.as_ptr().add(j * row + i * 3);
        let (above, below) = (1.0 - fw, fw);
        let of = |k: f32, cell: *const f32| _mm_mul_ps(_mm_set1_ps(k * self.gain), _mm_loadu_ps(cell));
        let light = _mm_add_ps(light, of((1.0 - fu) * above, at));
        let light = _mm_add_ps(light, of(fu * above, at.add(3)));
        let light = _mm_add_ps(light, of((1.0 - fu) * below, at.add(row)));
        _mm_add_ps(light, of(fu * below, at.add(row + 3)))
    }
}
pub(crate) unsafe extern "C" fn sign_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || sign_off(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let seconds = context.seconds;
    // The pixel at the layer's middle, which the glow's cells are laid from.
    let area = box_of(&context, width, height);
    let anchor_x = trunc_i32((area.x + area.w / 2.0).floor());
    let anchor_y = trunc_i32((area.y + area.h / 2.0).floor());
    let colour = colour_at(v, NS_COLOUR, Colour { r: 1.0, g: 0.2, b: 0.6, a: 1.0 });
    let own_colours = clamp(whole(v, NS_COLOUR_FROM, 0), 0, 1) == 1;
    let half = (clamp(f64::from(value(v, NS_WIDTH, 6.0)), 0.0, 100.0) * scale * 0.5) as f32;
    let place = clamp(whole(v, NS_PLACE, NS_ON_EDGE), 0, 2);
    // From the edge, outward.
    let middle = if place == NS_INSIDE_EDGE {
        -half
    } else if place == NS_OUTSIDE_EDGE {
        half
    } else {
        0.0
    };
    let core = share(v, NS_CORE, 60.0, 100.0);
    let glow_size = clamp(f64::from(value(v, NS_GLOW_SIZE, 40.0)), 0.0, 400.0) * scale;
    let glow = share(v, NS_GLOW, 100.0, 400.0);
    let power = share(v, NS_POWER, 100.0, 100.0);
    let apart = value(v, NS_APART, 1.0) > 0.5;
    let order = clamp(whole(v, NS_ORDER, NS_AT_RANDOM), 0, 2);
    let flicker = share(v, NS_FLICKER, 0.0, 100.0);
    let flicker_rate = clamp(f64::from(value(v, NS_FLICKER_RATE, 6.0)), 0.1, 60.0);
    let faulty = share(v, NS_FAULTY, 0.0, 100.0);
    let hum = share(v, NS_HUM, 0.0, 100.0);
    let unlit = share(v, NS_UNLIT, 30.0, 100.0);
    let inside = clamp(whole(v, NS_INSIDE, NS_NOTHING), 0, 2);
    let seed = max(0, whole(v, NS_SEED, 1)) as u32;
    let tint = [colour.r, colour.g, colour.b];
    let strength = if own_colours { 1.0 } else { colour.a };
    let wide = width as usize;
    let count = wide * height as usize;
    // What lies inside the outlines, on a premultiplied pixel.
    let fill_pixel = |o: &mut [f32]| {
        if inside == NS_PICTURE {
            return;
        }
        if inside == NS_NOTHING {
            o.fill(0.0);
            return;
        }
        let a = o[3];
        let glass = 0.85 * a;
        for k in 0..3 {
            let c = if own_colours {
                if a > 0.0 {
                    clamp(o[k] / a, 0.0, 1.0)
                } else {
                    0.0
                }
            } else {
                tint[k]
            };
            o[k] = 0.12 * c * glass;
        }
        o[3] = glass;
    };
    let rows = Pixels::new(pixels, stride);
    // The picture's most solid pixel.
    let mut most = 0.0f32;
    {
        let mut row_most = vec![0.0f32; height as usize];
        {
            let slots = Slots::new(&mut row_most);
            each_row(rows, width, height, &context, #[inline(always)] |y, p| {
                let mut m = 0.0f32;
                for p in p.chunks_exact(4) {
                    m = max(m, p[3]);
                }
                // SAFETY: row y's entry, this worker's alone.
                unsafe { *slots.at(y as usize) = m };
            });
        }
        for m in row_most {
            most = max(most, m);
        }
    }
    // No outline, no tube, or none of it lit or seen: only the inside changes.
    if !(most > 1e-4) || !(half > 0.0) || (!(power > 0.0) && !(unlit > 0.0)) {
        if inside != NS_PICTURE {
            each_row(rows, width, height, &context, #[inline(always)] |_, p| {
                for o in p.chunks_exact_mut(4) {
                    fill_pixel(o);
                }
            });
        }
        return 0;
    }
    // How much of each pixel the picture covers, the faintest as none.
    let mut cover_buffer = vec![0.0f32; count];
    {
        let out = Shared32(cover_buffer.as_mut_ptr());
        each_row(rows, width, height, &context, #[inline(always)] |y, p| {
            // SAFETY: row y of the cover, this worker's alone.
            let c = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * wide), wide) };
            for (c, p) in c.iter_mut().zip(p.chunks_exact(4)) {
                let a = clamp(p[3] / most, 0.0, 1.0);
                *c = if a <= FAINT {
                    0.0
                } else if a >= 1.0 - FAINT {
                    1.0
                } else {
                    a
                };
            }
        });
    }
    let cover: &[f32] = &cover_buffer;
    // The nearest pixel covered at all and the nearest not wholly covered, as far off as
    // the tube goes from the outline: an outline lies less than a pixel from its middle.
    let mut covered_at = vec![0i32; count];
    let mut clear_at = vec![0i32; count];
    let off = |to_middle: f32| max(1, trunc_i32((to_middle + half).ceil()) + 5);
    nearest(cover, width, height, true, off(middle), &mut covered_at, &context);
    nearest(cover, width, height, false, off(-middle), &mut clear_at, &context);
    // Each pixel's distance outside the outline, below nought inside it, as far as the
    // tube goes.
    let mut outward = vec![AFAR; count];
    {
        let out = Shared32(outward.as_mut_ptr());
        let (covered_at, clear_at) = (&covered_at, &clear_at);
        for_rows(&context, height, #[inline(always)] |begin_at, end| {
            let mut passed = false;
            let cover_at = |x: i32, y: i32| {
                if x >= 0 && y >= 0 && x < width && y < height {
                    cover[y as usize * wide + x as usize]
                } else {
                    0.0
                }
            };
            for y in begin_at..end {
                // SAFETY: row y of the distances, this worker's alone.
                let outward = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * wide), wide) };
                let row = y as usize * wide;
                for x in 0..width {
                    let i = row + x as usize;
                    // Far from any outline, inside or outside, eight at a time.
                    if x % 8 == 0 && x + 8 <= width {
                        passed = all_afar(&cover[i..i + 8], &covered_at[i..i + 8], &clear_at[i..i + 8]);
                    } else if x % 8 == 0 {
                        passed = false;
                    }
                    if passed {
                        continue;
                    }
                    let a = cover[i];
                    outward[x as usize] = if a <= 0.0 {
                        let q = covered_at[i];
                        if q < 0 {
                            AFAR
                        } else {
                            let (dx, dy) = ((q % width - x) as f32, (q / width - y) as f32);
                            let rough = (dx * dx + dy * dy).sqrt() + edge_offset(dx, dy, cover[q as usize]);
                            if (rough - middle).abs() < half + 3.0 {
                                outline_distance(cover, width, height, x, y, q, false, rough)
                            } else {
                                rough
                            }
                        }
                    } else if a >= 1.0 {
                        let q = clear_at[i];
                        if q == -1 {
                            AFAR
                        } else if q < 0 {
                            // The raster's own edge, past which nothing is covered.
                            0.5 - ((-2 - q) as f32).sqrt()
                        } else {
                            let (dx, dy) = ((q % width - x) as f32, (q / width - y) as f32);
                            let rough = (dx * dx + dy * dy).sqrt() + edge_offset(dx, dy, 1.0 - cover[q as usize]);
                            -(if (rough + middle).abs() < half + 3.0 {
                                outline_distance(cover, width, height, x, y, q, true, rough)
                            } else {
                                rough
                            })
                        }
                    } else {
                        // On the outline itself, the edge facing the way the cover falls.
                        let gx = cover_at(x - 1, y - 1) + 2.0 * cover_at(x - 1, y) + cover_at(x - 1, y + 1)
                            - cover_at(x + 1, y - 1)
                            - 2.0 * cover_at(x + 1, y)
                            - cover_at(x + 1, y + 1);
                        let gy = cover_at(x - 1, y - 1) + 2.0 * cover_at(x, y - 1) + cover_at(x + 1, y - 1)
                            - cover_at(x - 1, y + 1)
                            - 2.0 * cover_at(x, y + 1)
                            - cover_at(x + 1, y + 1);
                        edge_offset(gx, gy, a)
                    };
                }
            }
        });
    }
    let outward: &[f32] = &outward;
    // Each piece's light this moment.
    let need_pieces = apart && ((power > 0.0 && power < 1.0) || flicker > 0.0 || faulty > 0.0);
    let hum_now = 1.0 - 0.3 * hum * hashed(0, trunc_f64_i32((seconds * 60.0).floor()), seed, 71);
    let piece_light = |piece: i32, start: f32| -> f32 {
        if !(power > 0.0) {
            return 0.0;
        }
        let mut b = 1.0f32;
        if power < 1.0 {
            let u = (power - start) / (if apart { 0.3 } else { 1.0 });
            if u <= 0.0 {
                return 0.0;
            }
            if u < 1.0 {
                if hashed(piece, trunc_f64_i32((seconds * 15.0).floor()), seed, 61) >= u {
                    return 0.0;
                }
                b = 0.55 + 0.45 * u;
            }
        }
        if flicker > 0.0 {
            let slice = trunc_f64_i32((seconds * flicker_rate + f64::from(hashed(piece, 1, seed, 62))).floor());
            if hashed(piece, slice, seed, 63) < 0.5 * flicker {
                b *= 1.0 - flicker * (0.35 + 0.65 * hashed(piece, slice, seed, 64));
            }
        }
        // A faulty piece: now and then a dead spell, between them stuttering.
        let fault = if apart {
            if hashed(piece, 2, seed, 65) < faulty {
                1.0
            } else {
                0.0
            }
        } else {
            faulty
        };
        if fault > 0.0 {
            let spell = trunc_f64_i32((seconds * 1.5 + f64::from(hashed(piece, 3, seed, 66))).floor());
            if hashed(piece, spell, seed, 67) < 0.3 * fault {
                b *= 0.04;
            } else {
                let slice = trunc_f64_i32((seconds * 14.0 + f64::from(hashed(piece, 4, seed, 68))).floor());
                if hashed(piece, slice, seed, 69) < 0.45 * fault {
                    b *= 0.06 + 0.2 * hashed(piece, slice, seed, 70);
                }
            }
        }
        b * hum_now
    };
    let mut lights = vec![piece_light(0, 0.0)];
    let piece_of = &mut clear_at; // free again, the distances taken
    let mut pieces = 0i32;
    if need_pieces {
        for i in 0..count {
            piece_of[i] = if cover[i] >= 0.5 { i as i32 } else { -1 };
        }
        fn root_of(piece_of: &mut [i32], mut i: i32) -> i32 {
            while piece_of[i as usize] != i {
                piece_of[i as usize] = piece_of[piece_of[i as usize] as usize];
                i = piece_of[i as usize];
            }
            i
        }
        fn join(piece_of: &mut [i32], a: i32, b: i32) {
            let a = root_of(piece_of, a);
            let b = root_of(piece_of, b);
            if a < b {
                piece_of[b as usize] = a;
            } else if b < a {
                piece_of[a as usize] = b;
            }
        }
        for y in 0..height {
            for x in 0..width {
                let i = y * width + x;
                if piece_of[i as usize] < 0 {
                    continue;
                }
                if x > 0 && piece_of[(i - 1) as usize] >= 0 {
                    join(piece_of, i, i - 1);
                }
                if y == 0 {
                    continue;
                }
                let up = i - width;
                if x > 0 && piece_of[(up - 1) as usize] >= 0 {
                    join(piece_of, i, up - 1);
                }
                if piece_of[up as usize] >= 0 {
                    join(piece_of, i, up);
                }
                if x + 1 < width && piece_of[(up + 1) as usize] >= 0 {
                    join(piece_of, i, up + 1);
                }
            }
        }
        let (mut lefts, mut rights) = (Vec::<i32>::new(), Vec::<i32>::new());
        for i in 0..count {
            let parent = piece_of[i];
            if parent == -1 {
                continue;
            }
            let piece = if parent == i as i32 {
                lefts.push(width);
                rights.push(-1);
                pieces += 1;
                pieces - 1
            } else {
                -piece_of[parent as usize] - 2
            };
            piece_of[i] = -piece - 2;
            let x = (i % wide) as i32;
            lefts[piece as usize] = min(lefts[piece as usize], x);
            rights[piece as usize] = max(rights[piece as usize], x);
        }
        // Where each piece starts to catch as Power rises.
        let (mut first_left, mut last_left, mut first_right, mut last_right) = (width, -1, width, -1);
        for k in 0..pieces as usize {
            first_left = min(first_left, lefts[k]);
            last_left = max(last_left, lefts[k]);
            first_right = min(first_right, rights[k]);
            last_right = max(last_right, rights[k]);
        }
        lights = vec![0.0; pieces as usize + 1];
        for k in 0..=pieces {
            let mut start = 0.7 * hashed(k, 0, seed, 60);
            if k < pieces && order == NS_LEFT_TO_RIGHT {
                start = if last_left > first_left {
                    0.7 * (lefts[k as usize] - first_left) as f32 / (last_left - first_left) as f32
                } else {
                    0.0
                };
            }
            if k < pieces && order == NS_RIGHT_TO_LEFT {
                start = if last_right > first_right {
                    0.7 * (last_right - rights[k as usize]) as f32 / (last_right - first_right) as f32
                } else {
                    0.0
                };
            }
            lights[k as usize] = piece_light(k, start);
        }
    }
    // Each tube pixel's light -- that of the piece of the solid pixel it lies
    // nearest -- and, The Layer's Own, that pixel's colour.
    let mut lit = vec![0.0f32; count];
    let mut tube_colours = vec![0.0f32; if own_colours { count * 3 } else { 0 }];
    let tube_reach = half + 1.0;
    {
        let out = Shared32(lit.as_mut_ptr());
        let colours = Shared32(tube_colours.as_mut_ptr());
        let (covered_at, piece_of, lights) = (&covered_at, &clear_at, &lights);
        for_rows(&context, height, #[inline(always)] |begin_at, end| {
            for y in begin_at..end {
                // SAFETY: row y of the light, this worker's alone.
                let lit = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * wide), wide) };
                for x in 0..width {
                    let i = y as usize * wide + x as usize;
                    if !((outward[i] - middle).abs() < tube_reach) {
                        continue;
                    }
                    let mut from = if cover[i] > 0.0 { i as i32 } else { covered_at[i] };
                    if from >= 0 && cover[from as usize] < 0.5 {
                        let solid = solid_near(cover, width, height, from);
                        if solid >= 0 {
                            from = solid;
                        }
                    }
                    let mut b = lights[0];
                    if need_pieces {
                        let code = if from >= 0 { piece_of[from as usize] } else { -1 };
                        b = lights[if code <= -2 { -code - 2 } else { pieces } as usize];
                    }
                    lit[x as usize] = b;
                    if !own_colours {
                        continue;
                    }
                    // SAFETY: pixel i's colour, this worker's alone.
                    let tc = unsafe { std::slice::from_raw_parts_mut(colours.at(i * 3), 3) };
                    if from >= 0 {
                        // SAFETY: a pixel of the picture, which no worker writes now.
                        let p = unsafe {
                            std::slice::from_raw_parts(rows.row_ptr(from / width).add((from % width) as usize * 4), 4)
                        };
                        for k in 0..3 {
                            tc[k] = if p[3] > 0.0 { clamp(p[k] / p[3], 0.0, 1.0) } else { 0.0 };
                        }
                    } else {
                        tc.fill(0.0);
                    }
                }
            }
        });
    }
    let lit: &[f32] = &lit;
    let tube_colours: &[f32] = &tube_colours;
    let colour_of = |i: usize| -> [f32; 3] {
        if own_colours {
            [tube_colours[i * 3], tube_colours[i * 3 + 1], tube_colours[i * 3 + 2]]
        } else {
            tint
        }
    };
    // A tube pixel's light, as it glows.
    let light_at = |i: usize| -> Option<[f32; 3]> {
        let b = lit[i];
        if !(b > 0.0) {
            return None;
        }
        let k = tube_cover((outward[i] - middle).abs(), half) * b * strength;
        if !(k > 0.0) {
            return None;
        }
        let c = colour_of(i);
        Some([c[0] * k, c[1] * k, c[2] * k])
    };
    // A glow: the tubes' light gathered into cells at most half its sigma wide,
    // spread along the rows and down the columns.
    let spread_glow = |sigma: f64, part: f32| -> Grid {
        let mut g = Grid::none();
        if !(sigma >= 0.3) || !(part > 0.0) {
            return g;
        }
        g.cell = max(1, trunc_f64_i32(sigma / 2.0));
        g.start_x = anchor_x.rem_euclid(g.cell) - g.cell;
        g.start_y = anchor_y.rem_euclid(g.cell) - g.cell;
        g.across = (width - g.start_x + g.cell - 1) / g.cell;
        g.down = (height - g.start_y + g.cell - 1) / g.cell;
        let cell = f64::from(g.cell);
        let in_cells = max(sigma * sigma - 0.25 * cell * cell, 0.09).sqrt() / cell;
        let taps = max(1, trunc_f64_i32((3.0 * in_cells).ceil()));
        let mut weights = vec![0.0f32; 2 * taps as usize + 1];
        let mut total = 0.0f64;
        for j in -taps..=taps {
            let w = (-f64::from(j) * f64::from(j) / (2.0 * in_cells * in_cells)).exp() as f32;
            weights[(j + taps) as usize] = w;
            total += f64::from(w);
        }
        for w in &mut weights {
            *w = (f64::from(*w) / total) as f32;
        }
        let per_cell = 1.0 / (g.cell * g.cell) as f32;
        let row_floats = g.across as usize * 3;
        let bordered = row_floats + 6;
        g.light = vec![0.0; bordered * (g.down as usize + 2) + 1];
        let mut along = vec![0.0f32; row_floats * g.down as usize];
        let (across, down, size) = (g.across, g.down, g.cell);
        let (start_x, start_y) = (g.start_x, g.start_y);
        {
            let out = Shared32(along.as_mut_ptr());
            let weights = &weights;
            for_rows(&context, down, #[inline(always)] |begin_at, end| {
                let mut cells = vec![0.0f32; row_floats];
                for gy in begin_at..end {
                    cells.fill(0.0);
                    let y0 = max(0, gy * size + start_y);
                    let y1 = min(height, (gy + 1) * size + start_y);
                    for y in y0..y1 {
                        let row = &lit[y as usize * wide..][..wide];
                        let mut dark = false;
                        for x in 0..width {
                            let at = x as usize;
                            if at % 8 == 0 {
                                dark = at + 8 <= wide && row[at..at + 8].iter().fold(true, |dark, b| dark & (*b == 0.0));
                            }
                            if dark {
                                continue;
                            }
                            let Some(rgb) = light_at(y as usize * wide + at) else { continue };
                            let c = &mut cells[((x - start_x) / size) as usize * 3..][..3];
                            c[0] += rgb[0];
                            c[1] += rgb[1];
                            c[2] += rgb[2];
                        }
                    }
                    // SAFETY: cell row gy, this worker's alone.
                    let o = unsafe { std::slice::from_raw_parts_mut(out.at(gy as usize * row_floats), row_floats) };
                    for gx in 0..across {
                        let mut sum = [0.0f32; 3];
                        for j in max(-taps, -gx)..=min(taps, across - 1 - gx) {
                            let w = weights[(j + taps) as usize];
                            let c = &cells[(gx + j) as usize * 3..][..3];
                            sum[0] += w * c[0];
                            sum[1] += w * c[1];
                            sum[2] += w * c[2];
                        }
                        for k in 0..3 {
                            o[gx as usize * 3 + k] = sum[k] * per_cell;
                        }
                    }
                }
            });
        }
        {
            let out = Shared32(g.light.as_mut_ptr());
            let (weights, along) = (&weights, &along);
            for_rows(&context, down, #[inline(always)] |begin_at, end| {
                for gy in begin_at..end {
                    // SAFETY: cell row gy, this worker's alone.
                    let o = unsafe { std::slice::from_raw_parts_mut(out.at((gy as usize + 1) * bordered + 3), row_floats) };
                    for j in max(-taps, -gy)..=min(taps, down - 1 - gy) {
                        let w = weights[(j + taps) as usize];
                        let a = &along[(gy + j) as usize * row_floats..][..row_floats];
                        for (o, a) in o.iter_mut().zip(a) {
                            *o += w * a;
                        }
                    }
                }
            });
        }
        // A thin tube's light spread wide is faint: brought back up.
        g.gain = part * glow * max(1.0, sigma * 2.5066282746 / max(2.0 * f64::from(half), 1.0)) as f32;
        g
    };
    let near_glow = if glow > 0.0 { spread_glow(glow_size / 10.0, 0.32) } else { Grid::none() };
    let wide_glow = if glow > 0.0 { spread_glow(glow_size / 3.0, 0.22) } else { Grid::none() };
    // The inside, then the unlit glass over it, then the light added.
    let (near_columns, near_rows) = (near_glow.places(near_glow.start_x, width), near_glow.places(near_glow.start_y, height));
    let (wide_columns, wide_rows) = (wide_glow.places(wide_glow.start_x, width), wide_glow.places(wide_glow.start_y, height));
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        for (x, o) in p.chunks_exact_mut(4).enumerate() {
            let i = y as usize * wide + x;
            fill_pixel(o);
            let mut light = [0.0f32; 4];
            let t = (outward[i] - middle).abs();
            let tube = tube_cover(t, half);
            if tube > 0.0 {
                let b = clamp(lit[i], 0.0, 1.0);
                let c = colour_of(i);
                let glass = unlit * tube * (1.0 - b);
                if glass > 0.0 {
                    for k in 0..3 {
                        o[k] = (0.45 + 0.25 * c[k]) * glass + o[k] * (1.0 - glass);
                    }
                    o[3] = glass + o[3] * (1.0 - glass);
                }
                if b > 0.0 {
                    let u = min(t / max(half, 0.5), 1.0);
                    let bulge = 1.0 - u * u;
                    let white = core * bulge * bulge;
                    let k = tube * b * strength * (0.8 + 0.2 * bulge);
                    for ch in 0..3 {
                        light[ch] = (c[ch] + (1.0 - c[ch]) * white) * k;
                    }
                }
            }
            // SAFETY: the grids' own places, and a pixel of four floats; SSE is part of
            // x86-64.
            unsafe {
                let mut sum = _mm_loadu_ps(light.as_ptr());
                if near_glow.gain > 0.0 {
                    sum = near_glow.add_at(near_columns[x], near_rows[y as usize], sum);
                }
                if wide_glow.gain > 0.0 {
                    sum = wide_glow.add_at(wide_columns[x], wide_rows[y as usize], sum);
                }
                _mm_storeu_ps(light.as_mut_ptr(), sum);
                if !(light[0] > 0.0) && !(light[1] > 0.0) && !(light[2] > 0.0) {
                    continue;
                }
                let alpha = o[3];
                _mm_storeu_ps(o.as_mut_ptr(), _mm_min_ps(_mm_add_ps(_mm_loadu_ps(o.as_ptr()), sum), _mm_set1_ps(1.0)));
                o[3] = min(1.0, max(max(max(alpha, o[0]), o[1]), o[2]));
            }
        }
    });
    0
}

pub(crate) static SIGN_PARAMETERS: Shared<[Parameter; 17]> = Shared([
    color(c"color", c"Colour", 1.0, 0.2, 0.6, 1.0),
    choice(c"colourFrom", c"Tube Colours", c"Colour\nThe Layer's Own", 2, 0),
    number(c"width", c"Tube Width", 0.0, 100.0, 6.0, 0.1, Some(c" px"), None),
    choice(c"place", c"Tube On", c"Inside the Edge\nThe Edge\nOutside the Edge", 3, 1),
    number(c"core", c"White Core", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"glowSize", c"Glow Size", 0.0, 400.0, 40.0, 1.0, Some(c" px"), None),
    number(c"glow", c"Glow Strength", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"power", c"Power", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"apart", c"Pieces Apart", true, None),
    choice(c"order", c"Switch-On Order", c"At Random\nLeft to Right\nRight to Left", 3, 0),
    number(c"flicker", c"Flicker", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"flickerRate", c"Flicker Speed", 0.1, 60.0, 6.0, 0.1, Some(c" /s"), None),
    number(c"faulty", c"Faulty Pieces", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"hum", c"Hum", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"unlit", c"Unlit Glass", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    choice(c"inside", c"Inside", c"Nothing\nDark Glass\nThe Picture", 3, 0),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
]);
pub(crate) static SIGN_HELP: Shared<[*const c_char; 17]> = Shared([
    c"The light the tubes give, and how strong it is (its opacity)".as_ptr(),
    c"Every tube in Colour, or each part of it in the colour of the picture beside it: a rainbow title makes a rainbow sign".as_ptr(),
    c"How thick the tubes are, in layer pixels".as_ptr(),
    c"Where the tubes run: just inside the picture's edge, on it, or just outside it".as_ptr(),
    c"How white the middle of each tube burns, as a real tube's does where it is brightest".as_ptr(),
    c"How far the glow reaches from the tubes, in layer pixels".as_ptr(),
    c"How bright the glow is: past 100% the light floods the space round the sign".as_ptr(),
    c"Switches the sign on: key it from 0 to 100 and the pieces catch one after another, stuttering as they do; held between the two, the last ones keep stuttering".as_ptr(),
    c"Each piece (a letter, the dot on an i) catches, flickers and fails on its own; off, the whole sign does as one".as_ptr(),
    c"Which pieces catch first as Power rises: any, the leftmost, or the rightmost".as_ptr(),
    c"How often, and how deep, the light dips at random".as_ptr(),
    c"How many times a second the light may dip".as_ptr(),
    c"The share of the pieces that keep stuttering and dying for good; with Pieces Apart off, how badly the sign does".as_ptr(),
    c"A slight shiver in the whole sign's light, every frame".as_ptr(),
    c"How plainly the glass of a tube shows where its light is out".as_ptr(),
    c"What fills the outlines: nothing (the tubes alone), dark glass, or the picture as it was".as_ptr(),
    c"Another pattern of catching, flickering and failing".as_ptr(),
]);

#[cfg(test)]
mod tests {
    use super::*;

    /// The nearest site of a pixel, looked for among all there are, and its distance squared.
    fn looked_for(cover: &[f32], width: i32, height: i32, to_covered: bool, x: i32, y: i32) -> (i32, i32) {
        let (mut found, mut least) = (-1, i32::MAX);
        for row in -1..=height {
            for column in -1..=width {
                let inside = (0..height).contains(&row) && (0..width).contains(&column);
                let c = if inside { cover[(row * width + column) as usize] } else { 0.0 };
                let far = (row - y).pow(2) + (column - x).pow(2);
                if (if to_covered { c > 0.0 } else { c < 1.0 }) && far < least {
                    (found, least) = (if inside { row * width + column } else { -2 - far }, far);
                }
            }
        }
        (found, least)
    }

    /// Whatever lies on the picture, and however far is looked, what is found near is
    /// what looking everywhere finds.
    #[test]
    fn the_nearest_site_is_the_nearest_of_all() {
        let mut context: Context = unsafe { std::mem::zeroed() };
        context.struct_size = std::mem::size_of::<Context>() as u32;
        let mut seed = 7u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i32
        };
        for (width, height) in [(1, 1), (3, 50), (50, 3), (16, 16), (37, 29), (67, 41)] {
            for blobs in [0, 1, 4, 14] {
                // Boxes at random, solid, thin and half covered.
                let mut cover = vec![0.0f32; (width * height) as usize];
                for _ in 0..blobs {
                    let (x0, y0) = (random() % width, random() % height);
                    let (x1, y1) = (x0 + 1 + random() % 17, y0 + 1 + random() % 13);
                    let c = [1.0, 1.0, 0.4, 0.0][(random() % 4) as usize];
                    for y in y0..y1.min(height) {
                        for x in x0..x1.min(width) {
                            cover[(y * width + x) as usize] = c;
                        }
                    }
                }
                for to_covered in [true, false] {
                    for reach in [1, 4, 30, 100] {
                        let mut found = vec![0; cover.len()];
                        nearest(&cover, width, height, to_covered, reach, &mut found, &context);
                        for y in 0..height {
                            for x in 0..width {
                                let at = (y * width + x) as usize;
                                let c = cover[at];
                                if if to_covered { c > 0.0 } else { c < 1.0 } {
                                    continue;
                                }
                                let (whole, far) = looked_for(&cover, width, height, to_covered, x, y);
                                if whole != -1 && far <= reach * reach {
                                    assert_eq!(found[at], whole, "{width}x{height}, {blobs} boxes, reach {reach}, at {x},{y}");
                                } else if found[at] >= 0 {
                                    let away = (found[at] / width - y).pow(2) + (found[at] % width - x).pow(2);
                                    assert!(away >= far, "nothing is nearer than the nearest: at {x},{y}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
