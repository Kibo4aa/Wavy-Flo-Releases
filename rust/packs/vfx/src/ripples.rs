// ---- Rain Ripples ----------------------------------------------------------------------
// Raindrops landing on the layer as on a pond: each sends out a few rings that
// bend the picture under them and catch the light, spreading and fading until
// they are gone. Drops per Second land somewhere in the layer's box each
// second; a ripple lasts Ring Life seconds, its front running out at Spread
// Speed with Rings crests Wavelength apart behind it. Refraction is how far
// the crests bend the picture, Highlight how brightly they catch a light from
// Light Direction (and darken on its far side). The water is the layer's box:
// nothing outside it changes, and Edges says what a crest by the box's edge
// bends in from beyond it -- nothing, the box's edge, or its far side.
//
// Where the drops fall: the box cut into cells as wide as a ripple ever grows,
// laid from its middle, so a pixel feels only the drops of its own cell and
// the eight round it. Each
// cell keeps as many drop slots as its share of the rain fills -- and one more,
// kept that share of the time -- every slot dropping again each Ring Life at a
// fresh place and a phase of its own, so the rain is already falling at the
// first frame. On the processor the rings are laid row by row over just the
// pixels they cover; the card asks each pixel's nine cells.
use super::*;

const RR_RATE: usize = 0;
const RR_LIFE: usize = 1;
const RR_SPEED: usize = 2;
const RR_RINGS: usize = 3;
const RR_WAVELENGTH: usize = 4;
const RR_REFRACTION: usize = 5;
const RR_HIGHLIGHT: usize = 6;
const RR_LIGHT: usize = 7;
const RR_SEED: usize = 8;
const RR_EDGE: usize = 9;
fn ripples_still(v: &[f32]) -> bool {
    !(clamp(value(v, RR_RATE, 6.0), 0.0, 2000.0) > 0.0)
        || (!(clamp(value(v, RR_REFRACTION, 6.0), 0.0, 200.0) > 0.0) && !(clamp(value(v, RR_HIGHLIGHT, 40.0), 0.0, 300.0) > 0.0))
}
pub(crate) unsafe extern "C" fn ripples_inert(v: *const f32, n: i32) -> i32 {
    i32::from(ripples_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn ripples_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!ripples_still(values(v, n)))
}
/// How far from a pixel the crests read: the host's room round what it hands over.
pub(crate) unsafe extern "C" fn ripples_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let refraction = clamp(f64::from(value(v, RR_REFRACTION, 6.0)), 0.0, 200.0);
    if ripples_still(v) || !(refraction > 0.0) {
        0.0
    } else {
        (refraction / 8.0).ceil() * 8.0
    }
}
/// As far as the crests bend the picture; round the far side of the water, which
/// is all of the layer, where Edges wrap.
pub(crate) unsafe extern "C" fn ripples_reads(v: *const f32, n: i32, scale: f64, _: *const Context) -> f64 {
    let far = ripples_reach(v, n, scale);
    if far > 0.0 && clamp(whole(values(v, n), RR_EDGE, 1), 0, 2) == 2 {
        f64::INFINITY
    } else {
        far
    }
}
/// What every drop shares, in raster pixels and seconds, in floats as the card has them.
#[derive(Clone, Copy, Default)]
struct RippleRain {
    life: f32,
    speed: f32,
    cell: f32,
    wavelength: f32,
    band: f32,
    per_cell: f32,
    part: f32,
    seconds: f32,
    lx: f32,
    ly: f32,
    refraction: f32,
    highlight: f32,
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
    /// The middle of the box, which the cells are laid from: the drops stay
    /// put on the layer however its raster is framed, and a longer Ring Life
    /// or a faster Spread Speed spreads them out of its middle.
    mid_x: f32,
    mid_y: f32,
    slots: i32,
    seed: u32,
}
fn ripple_rain(v: &[f32], context: &Context, area: &Rect) -> RippleRain {
    let mut r = RippleRain::default();
    let scale = scale_of(context) as f32;
    r.life = clamp(value(v, RR_LIFE, 2.5), 0.1, 20.0);
    r.speed = clamp(value(v, RR_SPEED, 90.0), 5.0, 5000.0) * scale;
    r.cell = max(2.0, r.speed * r.life);
    r.wavelength = clamp(value(v, RR_WAVELENGTH, 14.0), 2.0, 400.0) * scale;
    r.band = clamp(whole(v, RR_RINGS, 3), 1, 12) as f32 * r.wavelength;
    r.bx = area.x as f32;
    r.by = area.y as f32;
    r.bw = area.w as f32;
    r.bh = area.h as f32;
    r.mid_x = r.bx + r.bw * 0.5;
    r.mid_y = r.by + r.bh * 0.5;
    let rate = clamp(value(v, RR_RATE, 6.0), 0.0, 2000.0);
    r.per_cell = rate * r.life * r.cell * r.cell / max(1.0, r.bw * r.bh);
    r.slots = trunc_i32(min(r.per_cell, 32.0).floor());
    r.part = if r.per_cell >= 32.0 { 0.0 } else { r.per_cell - r.slots as f32 };
    r.seconds = context.seconds as f32;
    let turns = f64::from(value(v, RR_LIGHT, -45.0)) / 360.0;
    let angle = (turns - turns.floor()) * 2.0 * PI;
    r.lx = angle.sin() as f32;
    r.ly = (-angle.cos()) as f32;
    r.refraction = clamp(value(v, RR_REFRACTION, 6.0), 0.0, 200.0) * scale;
    r.highlight = clamp(value(v, RR_HIGHLIGHT, 40.0), 0.0, 300.0) / 100.0;
    r.seed = scramble((max(0, whole(v, RR_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(23));
    r
}
/// The water: the pixels of the raster whose middles lie in the box, first and
/// last column and row. Empty where the box misses the raster.
#[derive(Clone, Copy)]
struct RipplePool {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
fn ripple_pool(r: &RippleRain, width: i32, height: i32) -> RipplePool {
    let x0 = (r.bx - 0.5).ceil();
    let y0 = (r.by - 0.5).ceil();
    let x1 = (r.bx + r.bw - 0.5).ceil() - 1.0;
    let y1 = (r.by + r.bh - 0.5).ceil() - 1.0;
    RipplePool {
        x0: trunc_i32(clamp(x0, 0.0, width as f32)),
        y0: trunc_i32(clamp(y0, 0.0, height as f32)),
        x1: trunc_i32(clamp(x1, -1.0, (width - 1) as f32)),
        y1: trunc_i32(clamp(y1, -1.0, (height - 1) as f32)),
    }
}
/// A count of steps from the pool's first column (or row) taken round its width.
fn ripple_round(d: i32, across: i32) -> i32 {
    if d >= 0 {
        d % across
    } else {
        (across - 1) - ((-d - 1) % across)
    }
}
/// The drop in slot k of cell (i, j) now: where it fell, how far its front has
/// run, how much of it is left. None when the slot is empty or the drop fell
/// outside the box.
#[derive(Clone, Copy)]
struct RippleDrop {
    x: f32,
    y: f32,
    front: f32,
    fade: f32,
}
fn ripple_drop(r: &RippleRain, i: i32, j: i32, k: i32) -> Option<RippleDrop> {
    let h0 = scramble(r.seed ^ (i as u32).wrapping_mul(0x8DA6B343) ^ (j as u32).wrapping_mul(0xD8163841) ^ (k as u32).wrapping_mul(0xCB1AB31F));
    let phase = (h0 >> 8) as f32 / 16777216.0 * r.life;
    let shifted = r.seconds + phase;
    let m = (shifted / r.life).floor();
    let age = shifted - m * r.life;
    let h1 = scramble(h0 ^ (trunc_i32(m) as u32).wrapping_mul(0x9E3779B9));
    if k == r.slots && !((h1 >> 8) as f32 / 16777216.0 < r.part) {
        return None;
    }
    let h2 = scramble(h1.wrapping_add(0x6C8E9CF5));
    let h3 = scramble(h2.wrapping_add(0x6C8E9CF5));
    let x = r.mid_x + (i as f32 + (h2 >> 8) as f32 / 16777216.0) * r.cell;
    let y = r.mid_y + (j as f32 + (h3 >> 8) as f32 / 16777216.0) * r.cell;
    if !(x >= r.bx && y >= r.by && x < r.bx + r.bw && y < r.by + r.bh) {
        return None;
    }
    let front = r.speed * age;
    let left = 1.0 - age / r.life;
    let fade = left * left;
    if front > 0.0 && fade > 0.0 {
        Some(RippleDrop { x, y, front, fade })
    } else {
        None
    }
}
/// One drop's ring at a pixel's middle: its slope added along the way out, and
/// the light the slope catches. False where the ring does not reach.
#[inline]
fn ripple_at(r: &RippleRain, d: &RippleDrop, px: f32, py: f32, sx: &mut f32, sy: &mut f32, lit: &mut f32) -> bool {
    let dx = px - d.x;
    let dy = py - d.y;
    let dist = (dx * dx + dy * dy).sqrt();
    let x = d.front - dist;
    if !(x > 0.0 && x < r.band) {
        return false;
    }
    let u = x / r.band;
    let e = 2.0 * u - 1.0;
    let envelope = (1.0 - e * e) * (1.0 - e * e);
    let turns = x / r.wavelength;
    let slope = d.fade * envelope * (TAU * (turns - turns.floor())).cos();
    let nx = if dist > 1e-4 { dx / dist } else { 0.0 };
    let ny = if dist > 1e-4 { dy / dist } else { 0.0 };
    *sx += nx * slope;
    *sy += ny * slope;
    *lit += slope * (nx * r.lx + ny * r.ly);
    true
}
pub(crate) unsafe extern "C" fn ripples_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else {
        return 1;
    };
    if width <= 0 || height <= 0 || ripples_still(v) {
        return 0;
    }
    let area = box_of(&context, width, height);
    let r = ripple_rain(v, &context, &area);
    let pool = ripple_pool(&r, width, height);
    if pool.x1 < pool.x0 || pool.y1 < pool.y0 {
        return 0;
    }
    // Every drop whose ring can reach the pool's pixels here, cell row by cell
    // row as the card adds them up.
    let mut drops: Vec<RippleDrop> = Vec::new();
    {
        // The cells that hold any of the box, first and last each way.
        let cell = f64::from(r.cell);
        let (first_i, last_i) = ((-0.5 * f64::from(r.bw) / cell).floor(), (0.5 * f64::from(r.bw) / cell).ceil() - 1.0);
        let (first_j, last_j) = ((-0.5 * f64::from(r.bh) / cell).floor(), (0.5 * f64::from(r.bh) / cell).ceil() - 1.0);
        let (mx, my) = (f64::from(r.mid_x), f64::from(r.mid_y));
        let i0 = trunc_f64_i32(clamp(((f64::from(pool.x0) - mx) / cell).floor() - 1.0, first_i, last_i + 1.0));
        let i1 = trunc_f64_i32(clamp(((f64::from(pool.x1 + 1) - mx) / cell).floor() + 1.0, first_i - 1.0, last_i));
        let j0 = trunc_f64_i32(clamp(((f64::from(pool.y0) - my) / cell).floor() - 1.0, first_j, last_j + 1.0));
        let j1 = trunc_f64_i32(clamp(((f64::from(pool.y1 + 1) - my) / cell).floor() + 1.0, first_j - 1.0, last_j));
        for j in j0..=j1 {
            for i in i0..=i1 {
                for k in 0..=r.slots {
                    if let Some(d) = ripple_drop(&r, i, j, k) {
                        drops.push(d);
                    }
                }
            }
        }
    }
    if drops.is_empty() {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    // The pool as it came, for the crests to bend: only when they do.
    let pool_width = pool.x1 - pool.x0 + 1;
    let pool_height = pool.y1 - pool.y0 + 1;
    let (pwu, phu) = (pool_width as usize, pool_height as usize);
    let mut kept = Scratch::new(if r.refraction > 0.0 { pwu * phu * 4 } else { 0 });
    let source = Shared32(kept.as_mut_ptr());
    if r.refraction > 0.0 {
        for_rows(&context, pool_height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the copy is this worker's alone; the picture is only read.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        rows.row_ptr(pool.y0 + y).add(pool.x0 as usize * 4) as *const f32,
                        source.at(y as usize * pwu * 4),
                        pwu * 4,
                    );
                }
            }
        });
    }
    let source: &[f32] = if r.refraction > 0.0 { std::slice::from_raw_parts(source.at(0) as *const f32, pwu * phu * 4) } else { &[] };
    let edge = clamp(whole(v, RR_EDGE, 1), 0, 2);
    // The picture between pixels, as on the card: Edges says what lies beyond the box.
    let sample = {
        #[inline(always)]
        |sx: f32, sy: f32, out: &mut [f32; 4]| {
            let qx = sx - 0.5;
            let qy = sy - 0.5;
            let fx = qx.floor();
            let fy = qy.floor();
            let x0 = trunc_i32(fx);
            let y0 = trunc_i32(fy);
            let tx = qx - fx;
            let ty = qy - fy;
            let w = [(1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty];
            let xs = [x0, x0 + 1, x0, x0 + 1];
            let ys = [y0, y0, y0 + 1, y0 + 1];
            *out = [0.0; 4];
            for k in 0..4 {
                let mut x = xs[k] - pool.x0;
                let mut y = ys[k] - pool.y0;
                if edge == 2 {
                    x = ripple_round(x, pool_width);
                    y = ripple_round(y, pool_height);
                } else if edge == 1 {
                    x = clamp(x, 0, pool_width - 1);
                    y = clamp(y, 0, pool_height - 1);
                } else if x < 0 || y < 0 || x >= pool_width || y >= pool_height {
                    continue;
                }
                let t = &source[(y as usize * pwu + x as usize) * 4..][..4];
                for c in 0..4 {
                    out[c] += t[c] * w[k];
                }
            }
        }
    };
    let wu = width as usize;
    let drops = &drops;
    for_rows(&context, pool_height, #[inline(always)] |begin, end| {
        let top = pool.y0 + begin;
        let bottom = pool.y0 + end;
        // The drops whose rings cross these rows.
        let mut crossing: Vec<&RippleDrop> = Vec::new();
        for d in drops {
            if d.y + d.front > top as f32 && d.y - d.front < bottom as f32 {
                crossing.push(d);
            }
        }
        if crossing.is_empty() {
            return;
        }
        let mut slope_x = vec![0.0f32; wu];
        let mut slope_y = vec![0.0f32; wu];
        let mut light = vec![0.0f32; wu];
        let mut hit = vec![false; wu];
        for y in top..bottom {
            let py = y as f32 + 0.5;
            let mut lo = width;
            let mut hi = -1i32;
            for d in &crossing {
                let dy = py - d.y;
                if !(dy.abs() < d.front) {
                    continue;
                }
                let outer = (d.front * d.front - dy * dy).sqrt();
                let xa = max(pool.x0, trunc_i32((d.x - outer - 0.5).floor()));
                let xb = min(pool.x1, trunc_i32((d.x + outer - 0.5).ceil()));
                if xa > xb {
                    continue;
                }
                // The pixels well inside the ring's inner edge, which it cannot reach.
                let mut skip_from = xb + 1;
                let mut skip_to = xb;
                let inner = d.front - r.band;
                if inner > dy.abs() {
                    let hole = (inner * inner - dy * dy).sqrt();
                    if hole > 2.0 {
                        skip_from = trunc_i32((d.x - hole + 0.5).floor()) + 1;
                        skip_to = trunc_i32((d.x + hole - 1.5).ceil()) - 1;
                    }
                }
                let mut x = xa;
                while x <= xb {
                    if x >= skip_from && x <= skip_to {
                        x = skip_to;
                        x += 1;
                        continue;
                    }
                    let xi = x as usize;
                    if ripple_at(&r, d, x as f32 + 0.5, py, &mut slope_x[xi], &mut slope_y[xi], &mut light[xi]) {
                        hit[xi] = true;
                        lo = min(lo, x);
                        hi = max(hi, x);
                    }
                    x += 1;
                }
            }
            if hi < lo {
                continue;
            }
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, wu * 4) };
            for x in lo..=hi {
                let xi = x as usize;
                if !hit[xi] {
                    continue;
                }
                let o = &mut line[xi * 4..xi * 4 + 4];
                let mut out = [o[0], o[1], o[2], o[3]];
                // Where rings cross the water tilts no steeper than one alone can.
                let mut sx = slope_x[xi];
                let mut sy = slope_y[xi];
                let steep = sx * sx + sy * sy;
                if steep > 1.0 {
                    let k = 1.0 / steep.sqrt();
                    sx *= k;
                    sy *= k;
                }
                if r.refraction > 0.0 {
                    sample(x as f32 + 0.5 - sx * r.refraction, py - sy * r.refraction, &mut out);
                }
                let add = light[xi] * r.highlight;
                for c in 0..3 {
                    o[c] = clamp(out[c] + add * out[3], 0.0, out[3]);
                }
                o[3] = out[3];
                slope_x[xi] = 0.0;
                slope_y[xi] = 0.0;
                light[xi] = 0.0;
                hit[xi] = false;
            }
        }
    });
    0
}
pub(crate) static RIPPLES_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    number(c"rate", c"Drops per Second", 0.0, 2000.0, 6.0, 0.5, Some(c" /s"), None),
    number(c"life", c"Ring Life", 0.1, 20.0, 2.5, 0.05, Some(c" s"), None),
    number(c"speed", c"Spread Speed", 5.0, 5000.0, 90.0, 1.0, Some(c" px/s"), None),
    number(c"rings", c"Rings", 1.0, 12.0, 3.0, 1.0, None, None),
    number(c"wavelength", c"Wavelength", 2.0, 400.0, 14.0, 0.5, Some(c" px"), None),
    number(c"refraction", c"Refraction", 0.0, 200.0, 6.0, 0.5, Some(c" px"), None),
    number(c"highlight", c"Highlight", 0.0, 300.0, 40.0, 1.0, Some(c" %"), None),
    angle(c"light", c"Light Direction", -45.0, None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    choice(c"edges", c"Edges", c"Transparent\nClamp\nWrap", 3, 1),
]);

pub(crate) static RIPPLES_HELP: Shared<[*const c_char; 10]> = Shared([
    c"How many drops land on the layer each second".as_ptr(),
    c"How long a ripple lasts before it has faded away, in seconds".as_ptr(),
    c"How fast a ripple's front runs out, in layer pixels a second".as_ptr(),
    c"How many crests each ripple has".as_ptr(),
    c"How far apart a ripple's crests are, in layer pixels".as_ptr(),
    c"How far the crests bend the picture under them, in layer pixels".as_ptr(),
    c"How brightly the crests catch the light, darkening on its far side".as_ptr(),
    c"Where the light comes from: 0 is from above, 90 from the right".as_ptr(),
    c"Another rain".as_ptr(),
    c"What a crest by the layer's edge bends in from beyond it: nothing, the edge, or the far side".as_ptr(),
]);

// The same on the card: each pixel's nine cells (none wholly past the box),
// the drops added in the processor's order, every cosine of a turn taken
// round to one turn.
pub(crate) const RIPPLES_SHADER: &str = concat!(
    r#"
uint rrScramble(uint h) { h ^= h >> 16u; h *= 0x7feb352du; h ^= h >> 15u; h *= 0x846ca68bu; h ^= h >> 16u; return h; }
int rrWhole(float v) { return int(v < 0. ? -floor(-v + .5) : floor(v + .5)); }
int rrRound(int d, int across) { return d >= 0 ? d % across : (across - 1) - ((-d - 1) % across); }
vec4 rrTexel(int x, int y, int edge, ivec4 pool) {
  int across = pool.z - pool.x + 1, down = pool.w - pool.y + 1;
  x -= pool.x;
  y -= pool.y;
  if (edge == 2) { x = rrRound(x, across); y = rrRound(y, down); }
  else if (edge == 1) { x = clamp(x, 0, across - 1); y = clamp(y, 0, down - 1); }
  else if (x < 0 || y < 0 || x >= across || y >= down) return vec4(0.);
  vec4 t = wavyPixel(ivec2(pool.x + x, pool.y + y));
  return vec4(t.rgb * t.a, t.a);
}
vec4 rrSample(vec2 at, int edge, ivec4 pool) {
  vec2 q = at - .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(f);
  vec2 t = q - f;
  return (rrTexel(i.x, i.y, edge, pool) * (1. - t.x) + rrTexel(i.x + 1, i.y, edge, pool) * t.x) * (1. - t.y) +
         (rrTexel(i.x, i.y + 1, edge, pool) * (1. - t.x) + rrTexel(i.x + 1, i.y + 1, edge, pool) * t.x) * t.y;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float rate = clamp(param_rate, 0., 2000.);
  float scale = wavyScale > 0. ? wavyScale : 1.;
  float refraction = clamp(param_refraction, 0., 200.) * scale;
  float highlight = clamp(param_highlight, 0., 300.) / 100.;
  if (!(rate > 0.) || (!(refraction > 0.) && !(highlight > 0.))) return v;
  vec4 b = wavyBox;
  if (!(b.z > 0. && b.w > 0.)) b = vec4(0., 0., s);
  vec2 first = ceil(b.xy - .5), last = ceil(b.xy + b.zw - .5) - 1.;
  ivec4 pool = ivec4(int(clamp(first.x, 0., s.x)), int(clamp(first.y, 0., s.y)),
                     int(clamp(last.x, -1., s.x - 1.)), int(clamp(last.y, -1., s.y - 1.)));
  ivec2 at = ivec2(floor(p));
  if (at.x < pool.x || at.y < pool.y || at.x > pool.z || at.y > pool.w) return v;
  float life = clamp(param_life, .1, 20.);
  float speed = clamp(param_speed, 5., 5000.) * scale;
  float cell = max(2., speed * life);
  float wavelength = clamp(param_wavelength, 2., 400.) * scale;
  float band = float(clamp(rrWhole(param_rings), 1, 12)) * wavelength;
  float perCell = rate * life * cell * cell / max(1., b.z * b.w);
  int slots = int(floor(min(perCell, 32.)));
  float part = perCell >= 32. ? 0. : perCell - float(slots);
  float lightTurns = param_light / 360.;
  lightTurns -= floor(lightTurns);
  float lx = sin(lightTurns * 6.28318531), ly = -cos(lightTurns * 6.28318531);
  uint seed = rrScramble(uint(max(0, rrWhole(param_seed))) * 7919u + 23u);
  vec2 boxMid = b.xy + b.zw * .5;
  ivec2 home = ivec2(floor((p - boxMid) / cell));
  vec2 slope = vec2(0.);
  float lit = 0.;
  bool touched = false;
  for (int dj = -1; dj <= 1; ++dj) {
    for (int di = -1; di <= 1; ++di) {
      int i = home.x + di, j = home.y + dj;
      if (float(i + 1) * cell <= -.5 * b.z || float(j + 1) * cell <= -.5 * b.w || float(i) * cell >= .5 * b.z || float(j) * cell >= .5 * b.w)
        continue;
      for (int k = 0; k <= slots; ++k) {
        uint h0 = rrScramble(seed ^ (uint(i) * 0x8DA6B343u) ^ (uint(j) * 0xD8163841u) ^ (uint(k) * 0xCB1AB31Fu));
        float phase = float(h0 >> 8u) / 16777216. * life;
        float shifted = wavySeconds + phase;
        float m = floor(shifted / life);
        float age = shifted - m * life;
        uint h1 = rrScramble(h0 ^ (uint(int(m)) * 0x9E3779B9u));
        if (k == slots && !(float(h1 >> 8u) / 16777216. < part)) continue;
        uint h2 = rrScramble(h1 + 0x6C8E9CF5u), h3 = rrScramble(h2 + 0x6C8E9CF5u);
        vec2 c = vec2(boxMid.x + (float(i) + float(h2 >> 8u) / 16777216.) * cell, boxMid.y + (float(j) + float(h3 >> 8u) / 16777216.) * cell);
        if (!(c.x >= b.x && c.y >= b.y && c.x < b.x + b.z && c.y < b.y + b.w)) continue;
        float front = speed * age;
        float left = 1. - age / life;
        float fade = left * left;
        if (!(front > 0. && fade > 0.)) continue;
        vec2 d = p - c;
        float dist = sqrt(d.x * d.x + d.y * d.y);
        float x = front - dist;
        if (!(x > 0. && x < band)) continue;
        float u = x / band, e = 2. * u - 1.;
        float envelope = (1. - e * e) * (1. - e * e);
        float turns = x / wavelength;
        float wave = fade * envelope * cos(6.28318531 * (turns - floor(turns)));
        vec2 nrm = dist > 1e-4 ? d / dist : vec2(0.);
        slope += nrm * wave;
        lit += wave * (nrm.x * lx + nrm.y * ly);
        touched = true;
      }
    }
  }
  if (!touched) return v;
  float steep = slope.x * slope.x + slope.y * slope.y;
  if (steep > 1.) slope *= 1. / sqrt(steep);
  vec4 c4 = refraction > 0. ? rrSample(p - slope * refraction, clamp(rrWhole(param_edges), 0, 2), pool) : vec4(v.rgb * v.a, v.a);
  c4.rgb = clamp(c4.rgb + lit * highlight * c4.a, vec3(0.), vec3(c4.a));
  return c4.a > 0. ? vec4(c4.rgb / c4.a, c4.a) : vec4(0.);
}"#,
    "\0"
);

