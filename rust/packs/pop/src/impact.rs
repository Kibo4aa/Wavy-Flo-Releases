// ---- Impact Frame --------------------------------------------------------------------
// The anime impact frame: flat ink and paper cut at Threshold with rough edges,
// under a burst of speed lines toward the Centre drawn in the other tone.
use super::*;
use wavy_sdk::{toggle, point};
use wavy_lanes::*;
use wavy_sdk::noise::{self, any, run, Run, RUN};
use wavy_sdk::{quick, WFX_CONTROL_DIMMED};

const IF_THRESHOLD: usize = 1;
const IF_SOFTNESS: usize = 2;
const IF_ROUGH: usize = 3;
const IF_INVERT: usize = 4;
const IF_FLIP: usize = 5;
const IF_FILL: usize = 6;
const IF_INK: usize = 7;
const IF_PAPER: usize = IF_INK + 4;
const IF_ACCENT: usize = IF_PAPER + 4;
const IF_BAND: usize = IF_ACCENT + 4;
const IF_LINES: usize = IF_BAND + 1;
const IF_COUNT: usize = IF_BAND + 2;
const IF_CENTRE: usize = IF_BAND + 3;
const IF_CLEAR: usize = IF_CENTRE + 2;
const IF_WIDTH: usize = IF_CLEAR + 1;
const IF_BOIL: usize = IF_CLEAR + 2;
const IF_SEED: usize = IF_CLEAR + 3;
/// One of the slices of the turn the speed lines are drawn in: how far out its line
/// begins (never, where it has none), where in the slice its middle is, how thick it
/// grows and how thick it may be.
#[derive(Clone, Copy)]
struct Slice {
    start: f32,
    middle: f32,
    thick: f32,
    room: f32,
}
/// smooth01, without a choice the processor cannot make for several at once.
#[inline(always)]
fn eased(t: f32) -> f32 {
    let t = if t < 0.0 { 0.0 } else { t };
    let t = if 1.0 < t { 1.0 } else { t };
    t * t * (3.0 - 2.0 * t)
}
pub(crate) unsafe extern "C" fn impact_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), 0, 100.0), 0.0, 100.0) > 0.0))
}
pub(crate) unsafe extern "C" fn impact_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        value(v, IF_FLIP, 0.0) > 0.5
            || (clamp(value(v, IF_BOIL, 12.0), 0.0, 60.0) > 0.0
                && (clamp(value(v, IF_LINES, 100.0), 0.0, 100.0) > 0.0 || clamp(value(v, IF_ROUGH, 25.0), 0.0, 100.0) > 0.0)),
    )
}
pub(crate) unsafe extern "C" fn impact_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let no_lines = !(clamp(value(v, IF_LINES, 100.0), 0.0, 100.0) > 0.0);
    // The controls by their place in the panel, where a colour or a point is one.
    let dimmed = match parameter {
        9 => !(clamp(value(v, IF_BAND, 0.0), 0.0, 50.0) > 0.0),
        12 | 13 | 14 | 15 => no_lines,
        16 => no_lines && !(clamp(value(v, IF_ROUGH, 25.0), 0.0, 100.0) > 0.0),
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
pub(crate) unsafe extern "C" fn impact_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(value(v, 0, 100.0), 0.0, 100.0) / 100.0;
    if !(amount > 0.0) {
        return 0;
    }
    let area = box_of(&context, width, height);
    if area.w < 1.0 || area.h < 1.0 {
        return 0;
    }
    let scale = scale_of(&context) as f32;
    let threshold = clamp(value(v, IF_THRESHOLD, 50.0), 0.0, 100.0) / 100.0;
    let softness = max(clamp(value(v, IF_SOFTNESS, 4.0), 0.0, 50.0) / 100.0, 1e-4);
    let rough = clamp(value(v, IF_ROUGH, 25.0), 0.0, 100.0) / 100.0;
    let fill = value(v, IF_FILL, 0.0) > 0.5;
    let mut invert = value(v, IF_INVERT, 0.0) > 0.5;
    if value(v, IF_FLIP, 0.0) > 0.5 && (trunc_i32((context.frame as f32 + 0.5).floor()) & 1) == 1 {
        invert = !invert;
    }
    let ink = colour_at(v, IF_INK, Colour { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let paper = colour_at(v, IF_PAPER, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let accent = colour_at(v, IF_ACCENT, Colour { r: 0.9, g: 0.1, b: 0.15, a: 1.0 });
    let ink_c = [ink.r, ink.g, ink.b, ink.a];
    let paper_c = [paper.r, paper.g, paper.b, paper.a];
    let accent_c = [accent.r, accent.g, accent.b, accent.a];
    let band = clamp(value(v, IF_BAND, 0.0), 0.0, 50.0) / 100.0;
    let lines = clamp(value(v, IF_LINES, 100.0), 0.0, 100.0) / 100.0;
    let count = clamp(whole(v, IF_COUNT, 120), 4, 720);
    let cx = area.x + area.w * clamp(value(v, IF_CENTRE, 50.0), -100.0, 200.0) / 100.0;
    let cy = area.y + area.h * clamp(value(v, IF_CENTRE + 1, 50.0), -100.0, 200.0) / 100.0;
    let clear_r = clamp(value(v, IF_CLEAR, 30.0), 0.0, 100.0) / 100.0 * 0.5 * min(area.w, area.h);
    let line_width = clamp(value(v, IF_WIDTH, 50.0), 0.0, 100.0) / 100.0;
    let boil = clamp(value(v, IF_BOIL, 12.0), 0.0, 60.0);
    let drawn = (max(0, whole(v, IF_SEED, 1)) as u32).wrapping_add(if boil > 0.0 {
        (max(0.0, (context.seconds as f32 * boil).floor()) as u32).wrapping_mul(7919)
    } else {
        0
    });
    let reach_out = 0.5 * (area.w * area.w + area.h * area.h).sqrt();
    let grain = 8.0 * scale;
    // The rough edge's wobble is laid on the layer from its middle, so it
    // stays where it is on the layer however the raster round it is framed.
    let (mid_x, mid_y) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    let place = raster_place(&context, width, height);
    let slices: Vec<Slice> = (0..count)
        .map(|i| {
            let middle = 0.5 + (hashed(i, 0, drawn, 1) - 0.5) * 0.5;
            Slice {
                start: if hashed(i, 0, drawn, 3) < 0.8 { clear_r * (1.0 + 0.8 * hashed(i, 0, drawn, 4)) } else { f32::INFINITY },
                middle,
                thick: 0.5 * line_width * (0.15 + 0.85 * hashed(i, 0, drawn, 2)),
                room: min(middle, 1.0 - middle),
            }
        })
        .collect();
    let slices = &slices[..];
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let py = (place.y + y) as f32 + 0.5;
        for (block, line) in p.chunks_mut(RUN * 4).enumerate() {
            if !fill && line.chunks_exact(4).all(|d| !(d[3] > 0.0)) {
                continue;
            }
            let first = place.x + (block * RUN) as i32;
            let px = run(#[inline(always)] |k| (first + k as i32) as f32 + 0.5);
            let mut own = [[0.0f32; RUN]; 4];
            for (k, d) in line.chunks_exact(4).enumerate() {
                (own[0][k], own[1][k], own[2][k], own[3][k]) = (d[0], d[1], d[2], d[3]);
            }
            let a = own[3];
            // Light or dark: cut at Threshold, the edge roughened; a clear part
            // is paper when filled.
            let mut light = run(#[inline(always)] |k| {
                let there = a[k] > 0.0;
                let by = if there { a[k] } else { 1.0 };
                let light = 0.2126 * (own[0][k] / by) + 0.7152 * (own[1][k] / by) + 0.0722 * (own[2][k] / by);
                if there { light } else { 0.0 }
            });
            if rough > 0.0 {
                let wobble = noise::hashed(&run(#[inline(always)] |k| (px[k] - mid_x) / grain), &[(py - mid_y) / grain; RUN], #[inline(always)] |i, j| hashed(i, j, drawn, 21));
                for k in 0..RUN {
                    light[k] += rough * 0.3 * (wobble[k] - 0.5);
                }
            }
            let mut t = run(#[inline(always)] |k| eased((light[k] - threshold) / softness + 0.5));
            if fill {
                t = run(#[inline(always)] |k| t[k] * a[k] + (1.0 - a[k]));
            }
            if invert {
                t = run(#[inline(always)] |k| 1.0 - t[k]);
            }
            let (mut tone, mut other) = ([[0.0f32; RUN]; 4], [[0.0f32; RUN]; 4]);
            for ch in 0..4 {
                let (dark, bright) = (ink_c[ch], paper_c[ch]);
                tone[ch] = run(#[inline(always)] |k| dark + (bright - dark) * t[k]);
                other[ch] = run(#[inline(always)] |k| bright + (dark - bright) * t[k]);
            }
            if band > 0.0 {
                let near = run(#[inline(always)] |k| 1.0 - eased((light[k] - threshold).abs() / band));
                for ch in 0..4 {
                    for k in 0..RUN {
                        tone[ch][k] += (accent_c[ch] - tone[ch][k]) * near[k];
                    }
                }
            }
            // The speed lines, in the other tone.
            if lines > 0.0 {
                let dy = py - cy;
                let r = run(#[inline(always)] |k| ((px[k] - cx) * (px[k] - cx) + dy * dy).sqrt());
                if any(#[inline(always)] |k| r[k] > clear_r) {
                    let u = run(#[inline(always)] |k| (quick::atan2_f32(dy, px[k] - cx) / TAU + 0.5) * count as f32);
                    let (mut start, mut middle, mut thick, mut room): (Run, Run, Run, Run) = ([0.0; RUN], [0.0; RUN], [0.0; RUN], [0.0; RUN]);
                    for k in 0..RUN {
                        // (A turn that comes out a hair beyond a whole one is the first again.)
                        let i = noise::whole(u[k]);
                        let slice = slices[if (0..count).contains(&i) { i as usize } else { 0 }];
                        (start[k], middle[k], thick[k], room[k]) = (slice.start, slice.middle, slice.thick, slice.room);
                    }
                    let cover = run(#[inline(always)] |k| {
                        let drawn = r[k] > start[k];
                        let taper = eased((r[k] - if drawn { start[k] } else { 0.0 }) / (0.35 * reach_out));
                        let half = thick[k] * taper;
                        let half = if room[k] < half { room[k] } else { half };
                        let cell = TAU * r[k] / count as f32;
                        let within = (half - (u[k] - u[k].floor() - middle[k]).abs()) * cell + 0.5;
                        let within = if within < 0.0 { 0.0 } else { within };
                        let within = if 1.0 < within { 1.0 } else { within };
                        let wide = 2.0 * half * cell;
                        let wide = if 1.0 < wide { 1.0 } else { wide };
                        if drawn { within * wide * lines } else { 0.0 }
                    });
                    for ch in 0..4 {
                        for k in 0..RUN {
                            tone[ch][k] += (other[ch][k] - tone[ch][k]) * cover[k];
                        }
                    }
                }
            }
            // The drawing, premultiplied, mixed with the layer by Amount.
            for (k, d) in line.chunks_exact_mut(4).enumerate() {
                if !fill && !(a[k] > 0.0) {
                    continue;
                }
                let alpha = tone[3][k] * (if fill { 1.0 } else { a[k] });
                // SAFETY: a pixel read and written; SSE is part of x86-64.
                unsafe {
                    let own = _mm_loadu_ps(d.as_ptr());
                    let made = _mm_mul_ps(_mm_setr_ps(tone[0][k], tone[1][k], tone[2][k], 1.0), _mm_set1_ps(alpha));
                    _mm_storeu_ps(d.as_mut_ptr(), _mm_add_ps(own, _mm_mul_ps(_mm_sub_ps(made, own), _mm_set1_ps(amount))));
                }
            }
        }
    });
    0
}

pub(crate) static IMPACT_PARAMETERS: Shared<[Parameter; 18]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"threshold", c"Threshold", 0.0, 100.0, 50.0, 0.5, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 50.0, 4.0, 0.5, Some(c" %"), None),
    number(c"rough", c"Rough Edges", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    toggle(c"invert", c"Invert", false, None),
    toggle(c"flip", c"Flip Every Frame", false, None),
    toggle(c"fill", c"Fill Clear Parts", false, None),
    color(c"ink", c"Ink", 0.0, 0.0, 0.0, 1.0),
    color(c"paper", c"Paper", 1.0, 1.0, 1.0, 1.0),
    color(c"accent", c"Accent", 0.9, 0.1, 0.15, 1.0),
    number(c"band", c"Accent Band", 0.0, 50.0, 0.0, 0.5, Some(c" %"), None),
    number(c"lines", c"Speed Lines", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"count", c"Line Count", 4.0, 720.0, 120.0, 1.0, None, None),
    point(c"center", c"Centre", 50.0, 50.0, None),
    number(c"clear", c"Clear Middle", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"width", c"Line Width", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"boil", c"Boil", 0.0, 60.0, 12.0, 0.5, Some(c" /s"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
]);
pub(crate) static IMPACT_HELP: Shared<[*const c_char; 18]> = Shared([
    c"How much of the impact frame is laid over the layer".as_ptr(),
    c"Where the picture is cut into ink (darker) and paper (lighter)".as_ptr(),
    c"How soft the cut between ink and paper is".as_ptr(),
    c"How much the cut wobbles, as an edge inked by hand does".as_ptr(),
    c"Paper where the picture is dark and ink where it is light".as_ptr(),
    c"Swap ink and paper on every other frame, the flicker of an impact".as_ptr(),
    c"Make the layer's clear parts paper too, so the frame fills the whole box".as_ptr(),
    c"The colour of the dark parts".as_ptr(),
    c"The colour of the light parts".as_ptr(),
    c"The colour of the band round the cut, with Accent Band".as_ptr(),
    c"How wide a band of tones round the cut takes the accent colour (0 for none)".as_ptr(),
    c"How strongly the speed lines are drawn, in the other tone from what they cross".as_ptr(),
    c"How many slices of the turn round the Centre the lines are drawn in".as_ptr(),
    c"Where the speed lines point to".as_ptr(),
    c"How big the clear middle round the Centre is, against the box's smaller side".as_ptr(),
    c"How thick the lines are".as_ptr(),
    c"How many times a second the lines and the rough edges are drawn afresh (0 holds them)".as_ptr(),
    c"Another set of lines and edges".as_ptr(),
]);
pub(crate) const IMPACT_SHADER: &str = concat!(
    pop_glsl!(),
    "float ifNoise(vec2 q,uint seed){vec2 f=floor(q);int i=int(f.x),j=int(f.y);vec2 t=q-f;t=t*t*(3.-2.*t);",
    "float a=popHashed(i,j,seed,21u),b=popHashed(i+1,j,seed,21u),c=popHashed(i,j+1,seed,21u),d=popHashed(i+1,j+1,seed,21u);",
    "float top=a+(b-a)*t.x,bottom=c+(d-c)*t.x;return top+(bottom-top)*t.y;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0],0.,100.)/100.;if(!(amount>0.))return v;",
    "vec4 box=popBox(s);if(box.z<1.||box.w<1.)return v;",
    "bool fill=values[6]>.5;if(!fill&&!(v.a>0.))return v;",
    "float scale=wavyScale>0.?wavyScale:1.;float threshold=clamp(values[1],0.,100.)/100.;",
    "float softness=max(clamp(values[2],0.,50.)/100.,1e-4);float rough=clamp(values[3],0.,100.)/100.;",
    "bool invert=values[4]>.5;if(values[5]>.5&&(int(floor(wavyFrame+.5))&1)==1)invert=!invert;",
    "vec4 ink=clamp(vec4(values[7],values[8],values[9],values[10]),0.,1.);",
    "vec4 paper=clamp(vec4(values[11],values[12],values[13],values[14]),0.,1.);",
    "vec4 accent=clamp(vec4(values[15],values[16],values[17],values[18]),0.,1.);",
    "float band=clamp(values[19],0.,50.)/100.,lines=clamp(values[20],0.,100.)/100.;int count=clamp(popWhole(values[21]),4,720);",
    "float cx=box.x+box.z*clamp(values[22],-100.,200.)/100.,cy=box.y+box.w*clamp(values[23],-100.,200.)/100.;",
    "float clearR=clamp(values[24],0.,100.)/100.*.5*min(box.z,box.w);float lineWidth=clamp(values[25],0.,100.)/100.;",
    "float boil=clamp(values[26],0.,60.);",
    "uint drawn=uint(max(0,popWhole(values[27])))+(boil>0.?uint(max(0.,floor(wavySeconds*boil)))*7919u:0u);",
    "float reachOut=.5*sqrt(box.z*box.z+box.w*box.w);float grain=8.*scale;vec2 mid=box.xy+box.zw/2.;",
    "float a=v.a;vec3 c=a>0.?v.rgb:vec3(0.);",
    "float light=.2126*c.r+.7152*c.g+.0722*c.b;",
    "if(rough>0.)light+=rough*.3*(ifNoise(vec2((p.x-mid.x)/grain,(p.y-mid.y)/grain),drawn)-.5);",
    "float t=popSmooth((light-threshold)/softness+.5);if(fill)t=t*a+(1.-a);if(invert)t=1.-t;",
    "vec4 tone=ink+(paper-ink)*t,other=paper+(ink-paper)*t;",
    "if(band>0.){float near=1.-popSmooth(abs(light-threshold)/band);tone+=(accent-tone)*near;}",
    "if(lines>0.){float dx=p.x-cx,dy=p.y-cy;float r=sqrt(dx*dx+dy*dy);",
    "if(r>clearR){float u=(atan(dy,dx)/6.28318531+.5)*float(count);float fu=floor(u);int i=int(fu);float f=u-fu;",
    "if(i>=count)i-=count;if(i<0)i+=count;float start=clearR*(1.+.8*popHashed(i,0,drawn,4u));",
    "if(popHashed(i,0,drawn,3u)<.8&&r>start){float middle=.5+(popHashed(i,0,drawn,1u)-.5)*.5;",
    "float taper=popSmooth((r-start)/(.35*reachOut));",
    "float half1=min(.5*lineWidth*(.15+.85*popHashed(i,0,drawn,2u))*taper,min(middle,1.-middle));",
    "float cell=6.28318531*r/float(count);",
    "float cover=clamp((half1-abs(f-middle))*cell+.5,0.,1.)*clamp(2.*half1*cell,0.,1.)*lines;",
    "tone+=(other-tone)*cover;}}}",
    "float alpha=tone.a*(fill?1.:a);vec4 d=vec4(v.rgb*v.a,v.a);",
    "d.rgb+=(tone.rgb*alpha-d.rgb)*amount;d.a+=(alpha-d.a)*amount;",
    "return popStraight(d);}",
    "\0"
);
