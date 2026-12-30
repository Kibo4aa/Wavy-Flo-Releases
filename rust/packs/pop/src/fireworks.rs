// ---- Fireworks -------------------------------------------------------------------------
// A night of fireworks over the layer: shells climbing on short tails and
// bursting into balls of sparks that fly apart, slow, sink and burn out.
use super::*;
use wavy_sdk::{group, group_end};
use wavy_sdk::WFX_CONTROL_DIMMED;

const FW_RATE: usize = 0;
const FW_SEED: usize = 1;
const FW_HEIGHT: usize = 2;
const FW_HEIGHT_SPREAD: usize = 3;
const FW_WIDTH_SPREAD: usize = 4;
const FW_RISE: usize = 5;
const FW_SIZE: usize = 6;
const FW_SIZE_SPREAD: usize = 7;
const FW_SPARKS: usize = 8;
const FW_SPARK_SIZE: usize = 9;
const FW_TRAIL: usize = 10;
const FW_LIFE: usize = 11;
const FW_GRAVITY: usize = 12;
const FW_TWINKLE: usize = 13;
const FW_COLOUR: usize = 14;
const FW_SECOND: usize = FW_COLOUR + 4;
const FW_COLOURS: usize = FW_SECOND + 4;
const FW_HEAT: usize = 23;
const FW_BRIGHTNESS: usize = 24;
const FW_GLOW: usize = 25;
const FW_FLASH: usize = 26;
const FW_BACKGROUND: usize = 27;
const FW_AMOUNT: usize = 28;
const MOST_SHELLS: i32 = 96;
const MOST_SPARKS: i32 = 120;

pub(crate) unsafe extern "C" fn fireworks_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if clamp(divided(v, FW_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0 {
        return 1;
    }
    i32::from(
        clamp(whole(v, FW_BACKGROUND, 0), 0, 3) == 0
            && (value(v, FW_RATE, 1.2) <= 0.0 || value(v, FW_BRIGHTNESS, 100.0) <= 0.0),
    )
}
pub(crate) unsafe extern "C" fn fireworks_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, FW_RATE, 1.2) > 0.0 && value(v, FW_BRIGHTNESS, 100.0) > 0.0)
}
pub(crate) unsafe extern "C" fn fireworks_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    // The Second Colour, by its place in the panel's list.
    if parameter == 20 && clamp(whole(v, FW_COLOURS, 2), 0, 3) != 1 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// A bright hue, 0 to 1 round the wheel, no channel quite dark.
fn bright_hue(h: f32) -> [f32; 3] {
    [
        0.15 + 0.85 * clamp((h * 6.0 - 3.0).abs() - 1.0, 0.0, 1.0),
        0.15 + 0.85 * clamp(2.0 - (h * 6.0 - 2.0).abs(), 0.0, 1.0),
        0.15 + 0.85 * clamp(2.0 - (h * 6.0 - 4.0).abs(), 0.0, 1.0),
    ]
}
/// One shell as it is on this frame: a rocket still climbing, or a burst.
#[derive(Clone, Copy, Default)]
struct Shell {
    burst: bool,
    x: f32,
    y: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    extent: f32,
    head_y: f32,
    tail_y: f32,
    flash: f32,
    flash_radius: f32,
    light: [f32; 3],
    flash_light: [f32; 3],
    first_spark: usize,
}
#[derive(Clone, Copy, Default)]
struct Spark {
    dir_x: f32,
    dir_y: f32,
    head: f32,
    tail: f32,
    shine: f32,
    light: [f32; 3],
}
struct Show {
    sparks: i32,
    background: i32,
    spark: f32,
    reach: f32,
    window_sin: f32,
    shells: Vec<Shell>,
    lights: Vec<Spark>,
}
/// Everything a frame of the show needs, in the order the shader works it out.
fn fireworks_show(v: &[f32], context: &Context, width: i32, height: i32) -> Show {
    let area = box_of(context, width, height);
    let scale = scale_of(context) as f32;
    let t = context.seconds as f32;
    let rate = clamp(value(v, FW_RATE, 1.2), 0.0, 10.0);
    let seed = max(0, whole(v, FW_SEED, 1)) as u32;
    let up = clamp(value(v, FW_HEIGHT, 62.0), 0.0, 150.0) / 100.0;
    let height_spread = clamp(value(v, FW_HEIGHT_SPREAD, 25.0), 0.0, 100.0) / 100.0;
    let width_spread = clamp(value(v, FW_WIDTH_SPREAD, 70.0), 0.0, 200.0) / 100.0;
    let rise = clamp(value(v, FW_RISE, 0.9), 0.0, 3.0);
    let size = clamp(value(v, FW_SIZE, 24.0), 1.0, 200.0) / 100.0 * area.h;
    let size_spread = clamp(value(v, FW_SIZE_SPREAD, 30.0), 0.0, 100.0) / 100.0;
    let sparks = clamp(whole(v, FW_SPARKS, 56), 8, MOST_SPARKS);
    let spark_size = clamp(value(v, FW_SPARK_SIZE, 2.4), 0.5, 40.0) * scale;
    let trail = clamp(value(v, FW_TRAIL, 0.3), 0.0, 2.0);
    let life = clamp(value(v, FW_LIFE, 1.8), 0.2, 6.0);
    let gravity = clamp(value(v, FW_GRAVITY, 120.0), -2000.0, 2000.0) * scale;
    let twinkle = clamp(value(v, FW_TWINKLE, 35.0), 0.0, 100.0) / 100.0;
    let first = colour_at(v, FW_COLOUR, Colour { r: 1.0, g: 0.6, b: 0.25, a: 1.0 });
    let second = colour_at(v, FW_SECOND, Colour { r: 0.35, g: 0.6, b: 1.0, a: 1.0 });
    let colours = clamp(whole(v, FW_COLOURS, 2), 0, 3);
    let heat = clamp(value(v, FW_HEAT, 30.0), 0.0, 100.0) / 100.0;
    let brightness = clamp(value(v, FW_BRIGHTNESS, 100.0), 0.0, 400.0) / 100.0;
    let glow = clamp(value(v, FW_GLOW, 10.0), 0.0, 200.0) * scale;
    let flash = clamp(value(v, FW_FLASH, 60.0), 0.0, 400.0) / 100.0;
    let mut k = Show {
        sparks,
        background: clamp(whole(v, FW_BACKGROUND, 0), 0, 3),
        spark: spark_size,
        reach: spark_size + glow,
        // Past this share of a pixel's distance from a burst's middle, the
        // sparks more than two either side by angle cannot reach it.
        window_sin: min(2.1 * TAU / sparks as f32, TAU / 4.0).sin(),
        shells: Vec::new(),
        lights: Vec::new(),
    };
    if rate <= 0.0 {
        return k;
    }
    let last = trunc_i32((t * rate).floor());
    let mut earliest = trunc_i32(((t - rise - life) * rate - 0.85).floor());
    if last.wrapping_sub(earliest) >= MOST_SHELLS {
        earliest = last.wrapping_sub(MOST_SHELLS - 1);
    }
    let tick = trunc_i32((t * 18.0).floor()).wrapping_add(1048576);
    let mut s = earliest;
    while s <= last {
        let this = s;
        s = s.wrapping_add(1);
        let id = this.wrapping_add(1048576);
        let launch = (this as f32 + 0.85 * hashed(id, 1, seed, 40)) / rate;
        let age = t - launch - rise;
        if !(age >= life || age < -rise) {
            let cx = area.x + area.w * (0.5 + (hashed(id, 2, seed, 41) - 0.5) * width_spread);
            let cy = area.y + area.h * (1.0 - up + (hashed(id, 3, seed, 42) - 0.5) * height_spread);
            let big = size * (1.0 - size_spread * hashed(id, 4, seed, 43));
            let mut c = first;
            if colours == 1 && id % 2 == 1 {
                c = second;
            } else if colours == 2 {
                let hue = bright_hue(hashed(id, 5, seed, 44));
                c = Colour { r: hue[0], g: hue[1], b: hue[2], a: first.a };
            }
            let mut shell = Shell { x: cx, flash_radius: 1.0, ..Shell::default() };
            if age < 0.0 {
                // Still climbing, slowing toward the top, its tail behind it.
                let u = (age + rise) / rise;
                let base = area.y + area.h;
                let e = 1.0 - (1.0 - u) * (1.0 - u);
                let ut = max(0.0, u - 0.2);
                let et = 1.0 - (1.0 - ut) * (1.0 - ut);
                shell.head_y = base + (cy - base) * e;
                shell.tail_y = base + (cy - base) * et;
                let shown = smooth01(u * 10.0) * c.a * brightness * 0.8;
                shell.light = [
                    (c.r * 0.35 + 1.0 * 0.65) * shown,
                    (c.g * 0.35 + 0.72 * 0.65) * shown,
                    (c.b * 0.35 + 0.4 * 0.65) * shown,
                ];
                shell.left = cx - k.reach;
                shell.right = cx + k.reach;
                shell.top = min(shell.head_y, shell.tail_y) - k.reach;
                shell.bottom = max(shell.head_y, shell.tail_y) + k.reach;
                k.shells.push(shell);
                continue;
            }
            // Burst: fast out, slowing, sinking; a flash for a quarter second.
            shell.burst = true;
            let radius = big * (1.0 - (-3.0 * age / life).exp()) / 0.950213;
            shell.y = cy + 0.5 * gravity * age * age;
            let fading = max(0.0, 1.0 - age * 4.0);
            shell.flash = flash * fading * fading;
            shell.flash_radius = 0.5 * big;
            shell.extent = max(radius + k.reach, if shell.flash > 0.0 { shell.flash_radius } else { 0.0 });
            shell.left = cx - shell.extent;
            shell.right = cx + shell.extent;
            shell.top = shell.y - shell.extent;
            shell.bottom = shell.y + shell.extent;
            // White-hot at first, its colour showing as it cools.
            let heat_now = heat * smooth01(1.0 - age / (0.45 * life));
            let lit = c.a * brightness;
            shell.light = [
                (c.r + (1.0 - c.r) * heat_now) * lit,
                (c.g + (1.0 - c.g) * heat_now) * lit,
                (c.b + (1.0 - c.b) * heat_now) * lit,
            ];
            let flash_lit = c.a * brightness * shell.flash;
            shell.flash_light = [
                (c.r + (1.0 - c.r) * 0.6) * flash_lit,
                (c.g + (1.0 - c.g) * 0.6) * flash_lit,
                (c.b + (1.0 - c.b) * 0.6) * flash_lit,
            ];
            let tail_radius = big * (1.0 - (-3.0 * max(0.0, age - trail) / life).exp()) / 0.950213;
            let twinkle_now = twinkle * clamp(2.0 * age / life - 0.6, 0.0, 1.0);
            shell.first_spark = k.lights.len();
            for i in 0..k.sparks {
                let sid = id.wrapping_mul(128).wrapping_add(i);
                let mut spark = Spark::default();
                let lasts = life * (0.75 + 0.25 * hashed(sid, 8, seed, 47));
                let remaining = clamp(1.0 - age / lasts, 0.0, 1.0);
                let ang = (i as f32 + (hashed(sid, 6, seed, 45) - 0.5) * 0.7) / k.sparks as f32;
                let turn = TAU * (ang - ang.floor());
                spark.dir_x = turn.cos();
                spark.dir_y = turn.sin();
                // Seen flat, a ball's sparks crowd toward its rim.
                let cs = hashed(sid, 7, seed, 46);
                let fly = (1.0 - cs * cs).sqrt();
                spark.head = fly * radius;
                spark.tail = fly * tail_radius;
                spark.shine = smooth01(remaining * 1.43);
                if twinkle_now > 0.0 && hashed(sid, tick, seed, 49) < 0.5 {
                    spark.shine *= 1.0 - twinkle_now;
                }
                if colours == 3 {
                    let hue = bright_hue(hashed(sid, 9, seed, 48));
                    let own = first.a * brightness;
                    for ch in 0..3 {
                        spark.light[ch] = (hue[ch] + (1.0 - hue[ch]) * heat_now) * own;
                    }
                } else {
                    spark.light = shell.light;
                }
                k.lights.push(spark);
            }
            k.shells.push(shell);
        }
    }
    k
}
/// The light reaching a pixel from the shells that can reach its row.
#[inline(always)]
fn fireworks_shine(k: &Show, live: &[usize], px: f32, py: f32) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    for &j in live {
        let shell = &k.shells[j];
        if px < shell.left || px > shell.right {
            continue;
        }
        if !shell.burst {
            // A rocket: the nearest point of its tail, brighter toward its head.
            let span = max(shell.tail_y - shell.head_y, 1e-4);
            let w = clamp((shell.tail_y - py) / span, 0.0, 1.0);
            let ex = px - shell.x;
            let ey = py - (shell.tail_y - w * span);
            let d = (ex * ex + ey * ey).sqrt();
            if d < k.reach {
                let g = 1.0 - d / k.reach;
                let f = (max(0.0, 1.0 - d / k.spark) + 0.4 * g * g * g) * (0.12 + 0.88 * w * w);
                for ch in 0..3 {
                    sum[ch] += shell.light[ch] * f;
                }
            }
            continue;
        }
        let (dx, dy) = (px - shell.x, py - shell.y);
        let rho = (dx * dx + dy * dy).sqrt();
        if rho > shell.extent {
            continue;
        }
        if shell.flash > 0.0 {
            let q = max(0.0, 1.0 - rho / shell.flash_radius);
            for ch in 0..3 {
                sum[ch] += shell.flash_light[ch] * (q * q);
            }
        }
        // Far enough out, only the five sparks nearest by angle can reach.
        let (mut lo, mut count) = (0, k.sparks);
        if rho * k.window_sin >= k.reach {
            lo = trunc_i32((dy.atan2(dx) / TAU * k.sparks as f32 + 0.5).floor()).wrapping_sub(2);
            count = 5;
        }
        for m in 0..count {
            let mut i = lo.wrapping_add(m).wrapping_add(k.sparks);
            if i >= k.sparks {
                i -= k.sparks;
            }
            let spark = &k.lights[(shell.first_spark as isize + i as isize) as usize];
            if spark.shine <= 0.0 {
                continue;
            }
            // The nearest point of its trail, brighter toward its head.
            let len = spark.head - spark.tail;
            let along = dx * spark.dir_x + dy * spark.dir_y;
            let across = dx * spark.dir_y - dy * spark.dir_x;
            let w = if len > 1e-6 { clamp((along - spark.tail) / len, 0.0, 1.0) } else { 1.0 };
            let ex = along - (spark.tail + w * len);
            let d = (ex * ex + across * across).sqrt();
            if d >= k.reach {
                continue;
            }
            let g = 1.0 - d / k.reach;
            let f = (max(0.0, 1.0 - d / k.spark) + 0.4 * g * g * g) * (0.12 + 0.88 * w * w) * spark.shine;
            for ch in 0..3 {
                sum[ch] += spark.light[ch] * f;
            }
        }
    }
    sum
}
pub(crate) unsafe extern "C" fn fireworks_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, FW_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let k = fireworks_show(v, &context, width, height);
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let wide = width as usize;
    for_rows(&context, height, #[inline(always)] |from_row, to_row| {
        let mut live: Vec<usize> = Vec::with_capacity(k.shells.len());
        for y in from_row..to_row {
            // SAFETY: row y of the layer, this worker's alone.
            let p = unsafe { rows.floats(y, wide * 4) };
            let py = (place.y + y) as f32 + 0.5;
            live.clear();
            for (j, shell) in k.shells.iter().enumerate() {
                if py >= shell.top && py <= shell.bottom {
                    live.push(j);
                }
            }
            for (x, q) in p.chunks_exact_mut(4).enumerate() {
                let sum = fireworks_shine(&k, &live, (place.x + x as i32) as f32 + 0.5, py);
                let l = [min(1.0, sum[0]), min(1.0, sum[1]), min(1.0, sum[2])];
                let most = max(l[0], max(l[1], l[2]));
                let mut lit = [0.0f32; 4];
                if k.background == 0 {
                    for c in 0..3 {
                        lit[c] = q[c] + l[c] * (1.0 - q[c]);
                    }
                    lit[3] = min(1.0, max(max(q[3], lit[0]), max(lit[1], lit[2])));
                } else if k.background == 1 {
                    lit = [l[0], l[1], l[2], 1.0];
                } else {
                    let inside = if k.background == 3 { q[3] } else { 1.0 };
                    lit = [l[0] * inside, l[1] * inside, l[2] * inside, most * inside];
                }
                for c in 0..4 {
                    q[c] = q[c] * (1.0 - amount) + lit[c] * amount;
                }
            }
        }
    });
    0
}

pub(crate) static FIREWORKS_PARAMETERS: Shared<[Parameter; 29]> = Shared([
    number(c"rate", c"Rate", 0.0, 10.0, 1.2, 0.05, Some(c" /s"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group(c"Where", false),
    number(c"height", c"Burst Height", 0.0, 150.0, 62.0, 0.5, Some(c" %"), None),
    number(c"heightSpread", c"Height Spread", 0.0, 100.0, 25.0, 0.5, Some(c" %"), None),
    number(c"widthSpread", c"Width Spread", 0.0, 200.0, 70.0, 0.5, Some(c" %"), None),
    number(c"rise", c"Rise Time", 0.0, 3.0, 0.9, 0.01, Some(c" s"), None),
    group_end(),
    group(c"Bursts", false),
    number(c"size", c"Burst Size", 1.0, 200.0, 24.0, 0.5, Some(c" %"), None),
    number(c"sizeSpread", c"Size Spread", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"sparks", c"Sparks", 8.0, 120.0, 56.0, 1.0, None, None),
    number(c"sparkSize", c"Spark Size", 0.5, 40.0, 2.4, 0.1, Some(c" px"), None),
    number(c"trail", c"Trail Length", 0.0, 2.0, 0.3, 0.01, Some(c" s"), None),
    number(c"life", c"Life", 0.2, 6.0, 1.8, 0.01, Some(c" s"), None),
    number(c"gravity", c"Gravity", -2000.0, 2000.0, 120.0, 1.0, Some(c" px/s²"), None),
    number(c"twinkle", c"Twinkle", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Light", false),
    color(c"color", c"Colour", 1.0, 0.6, 0.25, 1.0),
    color(c"second", c"Second Colour", 0.35, 0.6, 1.0, 1.0),
    choice(c"colours", c"Colours", c"One\nTwo in Turn\nRandom Hues\nEach Spark", 4, 2),
    number(c"heat", c"White Heat", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"brightness", c"Brightness", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"glow", c"Glow", 0.0, 200.0, 10.0, 0.5, Some(c" px"), None),
    number(c"flash", c"Flash", 0.0, 400.0, 60.0, 1.0, Some(c" %"), None),
    group_end(),
    choice(c"background", c"Background", c"Over the Layer\nOn Black\nFireworks Only\nInside the Layer", 4, 0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static FIREWORKS_HELP: Shared<[*const c_char; 29]> = Shared([
    c"How many shells go up a second".as_ptr(),
    c"Another show: where the shells burst, how big, and the sparks and colours they throw".as_ptr(),
    std::ptr::null(),
    c"How high the shells burst, as a share of the box's height above its bottom edge".as_ptr(),
    c"How much higher or lower than that each shell bursts, as a share of the box's height".as_ptr(),
    c"How wide across the box the shells burst, as a share of its width".as_ptr(),
    c"How long each shell climbs from the bottom edge before it bursts, in seconds; 0 bursts it where it is".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How far the sparks fly, as a share of the box's height".as_ptr(),
    c"How much smaller some bursts are than others".as_ptr(),
    c"How many sparks each shell throws".as_ptr(),
    c"How big each spark is, in layer pixels".as_ptr(),
    c"How long a streak each spark leaves behind it, in seconds of its flight".as_ptr(),
    c"How long the sparks burn after the burst, in seconds".as_ptr(),
    c"How fast each burst sinks, in layer pixels a second, a second; below 0 it floats up".as_ptr(),
    c"How much the sparks flicker as they burn out".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The shells' colour".as_ptr(),
    c"The second colour, for Two in Turn".as_ptr(),
    c"One colour; two, shell by shell in turn; a hue of its own for each shell; or for each spark".as_ptr(),
    c"How white the sparks burn just after the burst, before their colour shows".as_ptr(),
    c"How bright the fireworks are".as_ptr(),
    c"How far the soft glow round each spark reaches, in layer pixels".as_ptr(),
    c"How bright the flash is as each shell opens".as_ptr(),
    std::ptr::null(),
    c"What the fireworks are laid on: the layer, screened over it; black; nothing; or nothing, but only inside the layer".as_ptr(),
    c"How much of the fireworks' picture replaces the layer's".as_ptr(),
]);
pub(crate) const FIREWORKS_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    "vec3 fwHue(float h){return vec3(.15+.85*clamp(abs(h*6.-3.)-1.,0.,1.),.15+.85*clamp(2.-abs(h*6.-2.),0.,1.),",
    ".15+.85*clamp(2.-abs(h*6.-4.),0.,1.));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[28]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=popBox(s);float sc=wavyScale>0.?wavyScale:1.,t=wavySeconds;",
    "float rate=clamp(values[0],0.,10.);uint seed=uint(max(0,popWhole(values[1])));",
    "float up=clamp(values[2],0.,150.)/100.,hSpread=clamp(values[3],0.,100.)/100.,wSpread=clamp(values[4],0.,200.)/100.;",
    "float rise=clamp(values[5],0.,3.),size=clamp(values[6],1.,200.)/100.*box.w,sSpread=clamp(values[7],0.,100.)/100.;",
    "int sparks=clamp(popWhole(values[8]),8,120);float ss=clamp(values[9],.5,40.)*sc;",
    "float trail=clamp(values[10],0.,2.),life=clamp(values[11],.2,6.),gravity=clamp(values[12],-2000.,2000.)*sc;",
    "float twinkle=clamp(values[13],0.,100.)/100.;vec4 first=popColour(14),second=popColour(18);",
    "int colours=clamp(popWhole(values[22]),0,3);float heat=clamp(values[23],0.,100.)/100.;",
    "float brightness=clamp(values[24],0.,400.)/100.,glow=clamp(values[25],0.,200.)*sc;",
    "float flash=clamp(values[26],0.,400.)/100.;int background=clamp(popWhole(values[27]),0,3);",
    "float reach=ss+glow,windowSin=sin(min(2.1*6.28318531/float(sparks),1.5707963));",
    "vec3 sum=vec3(0.);",
    "if(rate>0.){int last=int(floor(t*rate)),earliest=int(floor((t-rise-life)*rate-.85));",
    "if(last-earliest>=96)earliest=last-95;int tk=int(floor(t*18.))+1048576;",
    "for(int k=earliest;k<=last;++k){int id=k+1048576;",
    "float launch=(float(k)+.85*popHashed(id,1,seed,40u))/rate,a=t-launch-rise;",
    "if(a>=life||a<-rise)continue;",
    "float cx=box.x+box.z*(.5+(popHashed(id,2,seed,41u)-.5)*wSpread);",
    "float cy=box.y+box.w*(1.-up+(popHashed(id,3,seed,42u)-.5)*hSpread);",
    "float big=size*(1.-sSpread*popHashed(id,4,seed,43u));",
    "vec4 c=first;if(colours==1&&id-id/2*2==1)c=second;",
    "else if(colours==2)c=vec4(fwHue(popHashed(id,5,seed,44u)),first.a);",
    "if(a<0.){float u=(a+rise)/rise,base=box.y+box.w;",
    "float e=1.-(1.-u)*(1.-u),ut=max(0.,u-.2),et=1.-(1.-ut)*(1.-ut);",
    "float hy=base+(cy-base)*e,ty=base+(cy-base)*et;",
    "float span=max(ty-hy,1e-4),w=clamp((ty-p.y)/span,0.,1.);",
    "float ex=p.x-cx,ey=p.y-(ty-w*span),d=sqrt(ex*ex+ey*ey);",
    "if(d<reach){float g=1.-d/reach;",
    "sum+=(c.rgb*.35+vec3(1.,.72,.4)*.65)*(popSmooth(u*10.)*c.a*brightness*.8)*",
    "((max(0.,1.-d/ss)+.4*g*g*g)*(.12+.88*w*w));}",
    "continue;}",
    "float rad=big*(1.-exp(-3.*a/life))/.950213,by=cy+.5*gravity*a*a;",
    "float dx=p.x-cx,dy=p.y-by,rho=sqrt(dx*dx+dy*dy);",
    "float fading=max(0.,1.-a*4.),fl=flash*fading*fading,flashR=.5*big;",
    "if(rho>max(rad+reach,fl>0.?flashR:0.))continue;",
    "float heatNow=heat*popSmooth(1.-a/(.45*life));",
    "vec3 lc=(c.rgb+(vec3(1.)-c.rgb)*heatNow)*(c.a*brightness);",
    "if(fl>0.){float q=max(0.,1.-rho/flashR);sum+=(c.rgb+(vec3(1.)-c.rgb)*.6)*(c.a*brightness*fl)*(q*q);}",
    "float tailR=big*(1.-exp(-3.*max(0.,a-trail)/life))/.950213;",
    "float twNow=twinkle*clamp(2.*a/life-.6,0.,1.);",
    "int lo=0,count=sparks;",
    "if(rho*windowSin>=reach){lo=int(floor(atan(dy,dx)/6.28318531*float(sparks)+.5))-2;count=5;}",
    "for(int m=0;m<count;++m){int i=lo+m+sparks;if(i>=sparks)i-=sparks;int sid=id*128+i;",
    "float lasts=life*(.75+.25*popHashed(sid,8,seed,47u)),left=clamp(1.-a/lasts,0.,1.);if(left<=0.)continue;",
    "float ang=(float(i)+(popHashed(sid,6,seed,45u)-.5)*.7)/float(sparks),turn=popTurn(ang);",
    "float ux=cos(turn),uy=sin(turn),cs=popHashed(sid,7,seed,46u),fly=sqrt(1.-cs*cs);",
    "float head=fly*rad,tail=fly*tailR,len=head-tail,along=dx*ux+dy*uy,across=dx*uy-dy*ux;",
    "float w=len>1e-6?clamp((along-tail)/len,0.,1.):1.;",
    "float ex=along-(tail+w*len),d=sqrt(ex*ex+across*across);if(d>=reach)continue;",
    "float shine=popSmooth(left*1.43);if(twNow>0.&&popHashed(sid,tk,seed,49u)<.5)shine*=1.-twNow;",
    "vec3 tint=lc;if(colours==3){vec3 h=fwHue(popHashed(sid,9,seed,48u));",
    "tint=(h+(vec3(1.)-h)*heatNow)*(first.a*brightness);}",
    "float g=1.-d/reach;sum+=tint*((max(0.,1.-d/ss)+.4*g*g*g)*(.12+.88*w*w)*shine);}}}",
    "vec4 pre=vec4(v.rgb*v.a,v.a);vec3 l=min(vec3(1.),sum);float most=max(l.r,max(l.g,l.b));vec4 lit;",
    "if(background==0){lit.rgb=pre.rgb+l*(1.-pre.rgb);lit.a=min(1.,max(max(pre.a,lit.r),max(lit.g,lit.b)));}",
    "else if(background==1)lit=vec4(l,1.);",
    "else{float inside=background==3?pre.a:1.;lit=vec4(l*inside,most*inside);}",
    "return popStraight(pre*(1.-amount)+lit*amount);}",
    "\0"
);
