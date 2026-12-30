// ---- Hologram ---------------------------------------------------------------------------
// The layer as light thrown into the air: recoloured by brightness, lit along
// its own outline, seen through rolling scan lines with a brighter band
// sweeping up it and grain over it; now and then it flickers or a band of
// rows tears sideways. The card reads the very same pixels.
use super::*;
use wavy_sdk::trunc_f64_i32;

const HO_COLOR: usize = 0;
const HO_TINT: usize = HO_COLOR + 4;
const HO_CLEAR: usize = 5;
const HO_SPACING: usize = 6;
const HO_LINES: usize = 7;
const HO_LINE_SPEED: usize = 8;
const HO_GLOW: usize = 9;
const HO_WIDTH: usize = 10;
const HO_FLICKER: usize = 11;
const HO_GLITCH: usize = 12;
const HO_SHIFT: usize = 13;
const HO_SWEEP: usize = 14;
const HO_SWEEP_SPEED: usize = 15;
const HO_NOISE: usize = 16;
const HO_RATE: usize = 17;
const HO_SEED: usize = 18;
const HO_OPACITY: usize = 19;

/// Rounded half away from nought, as popWhole() on the card.
fn ho_whole(v: f32) -> i32 {
    if v < 0.0 {
        trunc_i32((-v + 0.5).floor()).wrapping_neg()
    } else {
        trunc_i32((v + 0.5).floor())
    }
}
fn holo_off(v: &[f32]) -> bool {
    let tinted = value(v, HO_TINT, 85.0) > 0.0 && value(v, HO_COLOR + 3, 1.0) > 0.0;
    let outlined = value(v, HO_GLOW, 100.0) > 0.0 && value(v, HO_WIDTH, 6.0) > 0.0;
    let torn = value(v, HO_GLITCH, 25.0) > 0.0 && value(v, HO_SHIFT, 24.0) > 0.0;
    !(tinted
        || value(v, HO_CLEAR, 50.0) > 0.0
        || value(v, HO_LINES, 45.0) > 0.0
        || outlined
        || value(v, HO_FLICKER, 20.0) > 0.0
        || torn
        || value(v, HO_SWEEP, 60.0) > 0.0
        || value(v, HO_NOISE, 15.0) > 0.0
        || value(v, HO_OPACITY, 85.0) < 100.0)
}
pub(crate) unsafe extern "C" fn holo_inert(v: *const f32, n: i32) -> i32 {
    i32::from(holo_off(values(v, n)))
}
pub(crate) unsafe extern "C" fn holo_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        (value(v, HO_LINES, 45.0) > 0.0 && value(v, HO_LINE_SPEED, 20.0) != 0.0)
            || value(v, HO_FLICKER, 20.0) > 0.0
            || (value(v, HO_GLITCH, 25.0) > 0.0 && value(v, HO_SHIFT, 24.0) > 0.0)
            || (value(v, HO_SWEEP, 60.0) > 0.0 && value(v, HO_SWEEP_SPEED, 0.5) != 0.0)
            || value(v, HO_NOISE, 15.0) > 0.0,
    )
}
/// Room for a torn band to jump into, rounded up.
pub(crate) unsafe extern "C" fn holo_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let density = clamp(f64::from(value(v, HO_GLITCH, 25.0)), 0.0, 100.0);
    let shift = clamp(f64::from(value(v, HO_SHIFT, 24.0)), 0.0, 200.0);
    if density > 0.0 && shift > 0.0 {
        ((shift * 1.25 + 2.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// How far from a pixel it reads: a torn band as far as it jumps, and the
/// outline there its width.
pub(crate) unsafe extern "C" fn holo_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let shift = if value(v, HO_GLITCH, 25.0) > 0.0 { clamp(f64::from(value(v, HO_SHIFT, 24.0)), 0.0, 200.0) } else { 0.0 };
    let width = if value(v, HO_GLOW, 100.0) > 0.0 { clamp(f64::from(value(v, HO_WIDTH, 6.0)), 0.0, 50.0) } else { 0.0 };
    1.25 * shift + width
}
pub(crate) unsafe extern "C" fn holo_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || holo_off(v) {
        return 0;
    }
    // Everything worked out as the shader works it out, in floats, step by step.
    let sc = scale_of(&context) as f32;
    let seconds = context.seconds as f32;
    let area = box_of(&context, width, height);
    let color = [
        clamp(value(v, HO_COLOR, 0.25), 0.0, 1.0),
        clamp(value(v, HO_COLOR + 1, 0.85), 0.0, 1.0),
        clamp(value(v, HO_COLOR + 2, 1.0), 0.0, 1.0),
    ];
    let tint = clamp(value(v, HO_TINT, 85.0), 0.0, 100.0) / 100.0 * clamp(value(v, HO_COLOR + 3, 1.0), 0.0, 1.0);
    let clear = clamp(value(v, HO_CLEAR, 50.0), 0.0, 100.0) / 100.0;
    let spacing_set = clamp(value(v, HO_SPACING, 4.0), 1.0, 100.0);
    let spacing = max(spacing_set * sc, 0.001);
    let mut cycle = clamp(value(v, HO_LINE_SPEED, 20.0), -200.0, 200.0) * seconds / spacing_set;
    cycle -= cycle.floor();
    let lines = clamp(value(v, HO_LINES, 45.0), 0.0, 100.0) / 100.0;
    let glow = clamp(value(v, HO_GLOW, 100.0), 0.0, 300.0) / 100.0;
    let reach = clamp(value(v, HO_WIDTH, 6.0), 0.0, 50.0) * sc;
    let ring = ho_whole(reach);
    let inner = ho_whole(reach * 0.5);
    let ring_diagonal = ho_whole(ring as f32 * 0.70710678);
    let inner_diagonal = ho_whole(inner as f32 * 0.70710678);
    let rate = clamp(value(v, HO_RATE, 15.0), 1.0, 60.0);
    let x = seconds * rate;
    let step = trunc_i32((x + max(1e-6, x.abs() * 4e-7)).floor());
    let seed = clamp(whole(v, HO_SEED, 1), 0, 1000000) as u32;
    // A faint unrest every step, and now and then a deep dip.
    let (u1, u2, u3) = (hashed(step, 0, seed, 21), hashed(step, 1, seed, 21), hashed(step, 2, seed, 21));
    let flicker = clamp(value(v, HO_FLICKER, 20.0), 0.0, 100.0) / 100.0;
    let m = 1.0 - flicker * (0.3 * u1 + if u2 < 0.12 { 0.7 * u3 } else { 0.0 });
    let density = clamp(value(v, HO_GLITCH, 25.0), 0.0, 100.0) / 100.0;
    let shift_max = clamp(value(v, HO_SHIFT, 24.0), 0.0, 200.0) * sc;
    let band_h = max(1.0, area.h / 24.0);
    let band_offset = hashed(step, 3, seed, 23);
    let sweep = clamp(value(v, HO_SWEEP, 60.0), 0.0, 300.0) / 100.0;
    let mut sy = clamp(value(v, HO_SWEEP_SPEED, 0.5), -5.0, 5.0) * seconds + 0.5;
    sy -= sy.floor();
    // The sweep's middle, down from the box's top.
    let centre = area.h * (1.15 - 1.3 * sy);
    let half = max(1.0, area.h * 0.1);
    // The scan lines are laid from the box's middle: they stay put on the
    // layer, and Line Spacing spreads them out of its middle.
    let mid_y = area.y + area.h * 0.5;
    let noise = clamp(value(v, HO_NOISE, 15.0), 0.0, 100.0) / 100.0;
    let opacity = clamp(value(v, HO_OPACITY, 85.0), 0.0, 100.0) / 100.0;

    let place = raster_place(&context, width, height);
    let wide = width as usize;
    let count = wide * height as usize;
    let outlined = ring >= 1 && glow > 0.0;
    // The layer's alpha on its own, read round each pixel for the outline.
    let mut kept_alpha = Scratch::new(if outlined { count } else { 0 });
    let rows = Pixels::new(pixels, stride);
    if outlined {
        let out = Shared32(kept_alpha.as_mut_ptr());
        each_row(rows, width, height, &context, #[inline(always)] |y, s| {
            // SAFETY: row y of the alpha, this worker's alone.
            let a = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * wide), wide) };
            for (a, s) in a.iter_mut().zip(s.chunks_exact(4)) {
                *a = s[3];
            }
        });
    }
    let alpha: &[f32] = if outlined { &kept_alpha.as_slice()[..count] } else { &[] };
    // The sixteen steps, in the order the shader adds them up.
    let (big, bd, small, sd) = (ring, ring_diagonal, inner, inner_diagonal);
    let steps: [(i32, i32); 16] = [
        (big, 0),
        (bd, bd),
        (0, big),
        (-bd, bd),
        (-big, 0),
        (-bd, -bd),
        (0, -big),
        (bd, -bd),
        (small, 0),
        (sd, sd),
        (0, small),
        (-sd, sd),
        (-small, 0),
        (-sd, -sd),
        (0, -small),
        (sd, -sd),
    ];
    for_rows(&context, height, #[inline(always)] |from_row, to_row| {
        // A row of the hologram before it tears: straight colour and alpha.
        let mut made = vec![0.0f32; wide * 4];
        for y in from_row..to_row {
            // SAFETY: row y of the layer, this worker's alone.
            let p = unsafe { rows.floats(y, wide * 4) };
            for (x, (o, c)) in p.chunks_exact(4).zip(made.chunks_exact_mut(4)).enumerate() {
                if !(o[3] > 0.0) {
                    c.fill(0.0);
                    continue;
                }
                let t = (0.299 * o[0] + 0.587 * o[1] + 0.114 * o[2]) * 1.4;
                let over = clamp((t - 1.0) / 0.4, 0.0, 1.0);
                let under = min(t, 1.0);
                for ch in 0..3 {
                    let holo = color[ch] * under + (1.0 - color[ch]) * over;
                    c[ch] = o[ch] + (holo - o[ch]) * tint;
                }
                let mut a = o[3] * (1.0 - clear * (1.0 - under));
                if outlined {
                    let mut sum = 0.0f32;
                    for &(sx, sy) in &steps {
                        let (ax, ay) = (x as i32 + sx, y + sy);
                        sum += if ax < 0 || ay < 0 || ax >= width || ay >= height {
                            0.0
                        } else {
                            alpha[ay as usize * wide + ax as usize]
                        };
                    }
                    let e = clamp(2.0 * (1.0 - sum / 16.0), 0.0, 1.0);
                    let lit = e * glow;
                    for ch in 0..3 {
                        c[ch] += (color[ch] * 0.65 + 0.35) * lit;
                    }
                    // The glowing outline stays solid however dark it was.
                    a = max(a, o[3] * min(lit, 1.0));
                }
                c[3] = a;
            }
            let py = (place.y + y) as f32 + 0.5;
            // A torn band: the row moved by whole pixels, red one way and blue the other.
            let (mut shift, mut fringe) = (0i32, 0i32);
            let mut torn = false;
            if density > 0.0 && shift_max > 0.0 {
                let slice = trunc_i32(((py - area.y) / band_h + band_offset).floor());
                if hashed(slice, step, seed, 25) < density * 0.35 {
                    shift = ho_whole((2.0 * hashed(slice, step, seed, 27) - 1.0) * shift_max);
                    fringe = ho_whole((shift as f32).abs() * 0.25);
                    torn = true;
                }
            }
            let phase = (py - mid_y) / spacing + cycle;
            let band = 0.5 + 0.5 * (TAU * (phase - phase.floor())).cos();
            let line_kept = 1.0 - lines * (1.0 - band);
            let swept = if sweep > 0.0 { sweep * smooth01(1.0 - (py - area.y - centre).abs() / half) } else { 0.0 };
            let grain_seed = seed.wrapping_add((step as u32).wrapping_mul(7919));
            let grain_row = trunc_f64_i32(f64::from((py - area.y).floor()));
            let at = |x: i32| -> [f32; 4] {
                if x < 0 || x >= width {
                    [0.0; 4]
                } else {
                    let s = &made[x as usize * 4..x as usize * 4 + 4];
                    [s[0], s[1], s[2], s[3]]
                }
            };
            for (x, o) in p.chunks_exact_mut(4).enumerate() {
                let x = x as i32;
                let mut rgb;
                let a;
                if torn {
                    let c1 = at(x.wrapping_sub(shift).wrapping_sub(fringe));
                    let c2 = at(x.wrapping_sub(shift));
                    let c3 = at(x.wrapping_sub(shift).wrapping_add(fringe));
                    a = max(c1[3], max(c2[3], c3[3]));
                    if !(a > 0.0) {
                        o.fill(0.0);
                        continue;
                    }
                    rgb = [
                        c1[0] * c1[3] / a + color[0] * 0.12,
                        c2[1] * c2[3] / a + color[1] * 0.12,
                        c3[2] * c3[3] / a + color[2] * 0.12,
                    ];
                } else {
                    let c = at(x);
                    a = c[3];
                    if !(a > 0.0) {
                        o.fill(0.0);
                        continue;
                    }
                    rgb = [c[0], c[1], c[2]];
                }
                if swept > 0.0 {
                    for ch in 0..3 {
                        rgb[ch] += (color[ch] * 0.5 + 0.5) * swept;
                    }
                }
                if noise > 0.0 {
                    let px = (place.x + x) as f32 + 0.5;
                    let grain = noise * 0.3 * (2.0 * hashed(trunc_i32((px - area.x).floor()), grain_row, grain_seed, 29) - 1.0);
                    for ch in 0..3 {
                        rgb[ch] += grain;
                    }
                }
                let alpha_out = a * line_kept * m * opacity;
                if !(alpha_out > 0.0) {
                    o.fill(0.0);
                    continue;
                }
                for ch in 0..3 {
                    o[ch] = clamp(rgb[ch], 0.0, 1.0);
                }
                o[3] = alpha_out;
            }
        }
    });
    0
}

pub(crate) static HOLO_PARAMETERS: Shared<[Parameter; 17]> = Shared([
    color(c"color", c"Colour", 0.25, 0.85, 1.0, 1.0),
    number(c"tint", c"Tint", 0.0, 100.0, 85.0, 1.0, Some(c" %"), None),
    number(c"clear", c"Clear Darks", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"spacing", c"Line Spacing", 1.0, 100.0, 4.0, 0.5, Some(c" px"), None),
    number(c"lines", c"Line Strength", 0.0, 100.0, 45.0, 1.0, Some(c" %"), None),
    number(c"lineSpeed", c"Line Speed", -200.0, 200.0, 20.0, 1.0, Some(c" px/s"), None),
    number(c"glow", c"Edge Glow", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"width", c"Edge Width", 0.0, 50.0, 6.0, 0.5, Some(c" px"), None),
    number(c"flicker", c"Flicker", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"glitch", c"Glitch", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"shift", c"Glitch Shift", 0.0, 200.0, 24.0, 1.0, Some(c" px"), None),
    number(c"sweep", c"Sweep", 0.0, 300.0, 60.0, 1.0, Some(c" %"), None),
    number(c"sweepSpeed", c"Sweep Speed", -5.0, 5.0, 0.5, 0.05, None, None),
    number(c"noise", c"Noise", 0.0, 100.0, 15.0, 1.0, Some(c" %"), None),
    number(c"rate", c"Rate", 1.0, 60.0, 15.0, 1.0, Some(c" fps"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 85.0, 1.0, Some(c" %"), None),
]);
pub(crate) static HOLO_HELP: Shared<[*const c_char; 17]> = Shared([
    c"The hologram's colour: the picture is recoloured in it by brightness, its brightest parts running to white. A clearer colour leaves more of the layer's own colours".as_ptr(),
    c"How much the picture takes the hologram's colour: 0 keeps its own colours under the lines and the glow".as_ptr(),
    c"How far the dark parts turn clear, as light thrown into the air would: 0 keeps them solid".as_ptr(),
    c"How far apart the scan lines are, in layer pixels".as_ptr(),
    c"How much the gaps between the scan lines fade away".as_ptr(),
    c"How fast the scan lines roll up the layer, in layer pixels a second: below nought they roll down".as_ptr(),
    c"How brightly the layer's outline glows".as_ptr(),
    c"How far in from the outline the glow reaches, in layer pixels".as_ptr(),
    c"How much the hologram flickers: a faint unrest, and now and then a deep dip".as_ptr(),
    c"How often bands of rows tear sideways, their colours pulled apart".as_ptr(),
    c"How far a torn band can jump sideways, in layer pixels".as_ptr(),
    c"How bright the band sweeping along the hologram is".as_ptr(),
    c"How many times a second the band sweeps up the layer's box: below nought it sweeps down, at nought it rests in the middle".as_ptr(),
    c"How much fine grain sparkles over the hologram".as_ptr(),
    c"How many times a second the grain, the flicker and the tears change".as_ptr(),
    c"Another projector: the same look, flickering and tearing at other moments".as_ptr(),
    c"How solid the hologram is: lower lets more of what lies behind show through".as_ptr(),
]);
pub(crate) const HOLO_SHADER: &str = concat!(
    pop_glsl!(),
    "vec4 hoMade(ivec2 q,vec3 col,float tint,float clr,ivec4 rings,float glow){",
    "vec4 o=wavyPixel(q);if(!(o.a>0.))return vec4(0.);",
    "float t=(.299*o.r+.587*o.g+.114*o.b)*1.4;float over=clamp((t-1.)/.4,0.,1.),under=min(t,1.);",
    "vec3 holo=col*under+(1.-col)*over;vec3 c=o.rgb+(holo-o.rgb)*tint;float a=o.a*(1.-clr*(1.-under));",
    "if(rings.x>=1&&glow>0.){int R=rings.x,D=rings.y,r=rings.z,d=rings.w;float sum=0.;",
    "sum+=wavyPixel(q+ivec2(R,0)).a;sum+=wavyPixel(q+ivec2(D,D)).a;sum+=wavyPixel(q+ivec2(0,R)).a;",
    "sum+=wavyPixel(q+ivec2(-D,D)).a;sum+=wavyPixel(q+ivec2(-R,0)).a;sum+=wavyPixel(q+ivec2(-D,-D)).a;",
    "sum+=wavyPixel(q+ivec2(0,-R)).a;sum+=wavyPixel(q+ivec2(D,-D)).a;",
    "sum+=wavyPixel(q+ivec2(r,0)).a;sum+=wavyPixel(q+ivec2(d,d)).a;sum+=wavyPixel(q+ivec2(0,r)).a;",
    "sum+=wavyPixel(q+ivec2(-d,d)).a;sum+=wavyPixel(q+ivec2(-r,0)).a;sum+=wavyPixel(q+ivec2(-d,-d)).a;",
    "sum+=wavyPixel(q+ivec2(0,-r)).a;sum+=wavyPixel(q+ivec2(d,-d)).a;",
    "float e=clamp(2.*(1.-sum/16.),0.,1.);float lit=e*glow;c+=(col*.65+.35)*lit;a=max(a,o.a*min(lit,1.));}",
    "return vec4(c,a);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float sc=wavyScale>0.?wavyScale:1.;vec4 box=popBox(s);",
    "vec3 col=clamp(vec3(values[0],values[1],values[2]),0.,1.);",
    "float tint=clamp(values[4],0.,100.)/100.*clamp(values[3],0.,1.),clr=clamp(values[5],0.,100.)/100.;",
    "float spacing=clamp(values[6],1.,100.);float sp=max(spacing*sc,.001);",
    "float cyc=clamp(values[8],-200.,200.)*wavySeconds/spacing;cyc-=floor(cyc);",
    "float lines=clamp(values[7],0.,100.)/100.,glow=clamp(values[9],0.,300.)/100.;",
    "float reach=clamp(values[10],0.,50.)*sc;int R=popWhole(reach),r=popWhole(reach*.5);",
    "ivec4 rings=ivec4(R,popWhole(float(R)*.70710678),r,popWhole(float(r)*.70710678));",
    "float rate=clamp(values[17],1.,60.);float x=wavySeconds*rate;int tick=int(floor(x+max(1e-6,abs(x)*4e-7)));",
    "uint seed=uint(clamp(popWhole(values[18]),0,1000000));",
    "float u1=popHashed(tick,0,seed,21u),u2=popHashed(tick,1,seed,21u),u3=popHashed(tick,2,seed,21u);",
    "float m=1.-clamp(values[11],0.,100.)/100.*(.3*u1+(u2<.12?.7*u3:0.));",
    "float density=clamp(values[12],0.,100.)/100.,shiftMax=clamp(values[13],0.,200.)*sc;",
    "int shift=0,fringe=0;bool torn=false;",
    "if(density>0.&&shiftMax>0.){float bandH=max(1.,box.w/24.);",
    "int slice=int(floor((p.y-box.y)/bandH+popHashed(tick,3,seed,23u)));",
    "if(popHashed(slice,tick,seed,25u)<density*.35){",
    "shift=popWhole((2.*popHashed(slice,tick,seed,27u)-1.)*shiftMax);fringe=popWhole(abs(float(shift))*.25);torn=true;}}",
    "ivec2 at=ivec2(p);vec3 rgb;float a;",
    "if(torn){vec4 c1=hoMade(at-ivec2(shift+fringe,0),col,tint,clr,rings,glow),c2=hoMade(at-ivec2(shift,0),col,tint,clr,rings,glow),",
    "c3=hoMade(at-ivec2(shift-fringe,0),col,tint,clr,rings,glow);",
    "a=max(c1.a,max(c2.a,c3.a));if(!(a>0.))return vec4(0.);",
    "rgb=vec3(c1.r*c1.a/a,c2.g*c2.a/a,c3.b*c3.a/a)+col*.12;}",
    "else{vec4 c=hoMade(at,col,tint,clr,rings,glow);a=c.a;if(!(a>0.))return vec4(0.);rgb=c.rgb;}",
    "float sweep=clamp(values[14],0.,300.)/100.;",
    "if(sweep>0.){float sy=clamp(values[15],-5.,5.)*wavySeconds+.5;sy-=floor(sy);",
    "float centre=box.w*(1.15-1.3*sy),hh=max(1.,box.w*.1);",
    "rgb+=(col*.5+.5)*(sweep*popSmooth(1.-abs(p.y-box.y-centre)/hh));}",
    "float grain=clamp(values[16],0.,100.)/100.;",
    "if(grain>0.)rgb+=vec3(grain*.3*(2.*popHashed(int(floor(p.x-box.x)),int(floor(p.y-box.y)),seed+uint(tick)*7919u,29u)-1.));",
    "float ph=(p.y-(box.y+box.w*.5))/sp+cyc;float band=.5+.5*cos(popTurn(ph));float kept=1.-lines*(1.-band);",
    "float alpha=a*kept*m*(clamp(values[19],0.,100.)/100.);",
    "if(!(alpha>0.))return vec4(0.);return vec4(clamp(rgb,0.,1.),alpha);}",
    "\0"
);
