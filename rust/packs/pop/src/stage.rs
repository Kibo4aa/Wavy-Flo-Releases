// ---- Stage Lights -------------------------------------------------------------------------
// The lights of a concert stage: a row of moving heads, each throwing a beam
// through hazy air that sweeps to and fro, screened over the layer, laid on
// black, drawn alone, or only where the layer is. Each pixel on its own.
use super::*;
use wavy_sdk::noise::{any, run, whole as whole_of, Run, RUN};
use wavy_sdk::quick;
use wavy_sdk::WFX_CONTROL_DIMMED;
use wavy_sdk::{angle, group, group_end};

const SL_LAMPS: usize = 0;
const SL_RIG: usize = 1;
const SL_INSET: usize = 2;
const SL_SPREAD: usize = 3;
const SL_AIM: usize = 4;
const SL_FAN: usize = 5;
const SL_SWING: usize = 6;
const SL_RATE: usize = 7;
const SL_SWEEP: usize = 8;
const SL_WIDTH: usize = 9;
const SL_SOFTNESS: usize = 10;
const SL_LENGTH: usize = 11;
const SL_COLOUR: usize = 12;
const SL_SECOND: usize = SL_COLOUR + 4;
const SL_COLOURS: usize = SL_SECOND + 4;
const SL_BRIGHTNESS: usize = 21;
const SL_HAZE: usize = 22;
const SL_HAZE_SIZE: usize = 23;
const SL_DRIFT: usize = 24;
const SL_GLARE: usize = 25;
const SL_SEED: usize = 26;
const SL_BACKGROUND: usize = 27;
const SL_AMOUNT: usize = 28;
const MOST_LAMPS: usize = 24;

pub(crate) unsafe extern "C" fn stage_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if clamp(divided(v, SL_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0 {
        return 1;
    }
    i32::from(clamp(whole(v, SL_BACKGROUND, 0), 0, 3) == 0 && value(v, SL_BRIGHTNESS, 100.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn stage_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let sweeping = value(v, SL_RATE, 0.3).abs() > 1e-6;
    let swings = value(v, SL_SWING, 25.0) > 0.0;
    let flowing = clamp(whole(v, SL_COLOURS, 1), 0, 3) >= 2;
    let drifting = value(v, SL_HAZE, 55.0) > 0.0 && value(v, SL_DRIFT, 25.0).abs() > 1e-6;
    i32::from((sweeping && (swings || flowing)) || drifting)
}
pub(crate) unsafe extern "C" fn stage_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let colours = clamp(whole(v, SL_COLOURS, 1), 0, 3);
    let swings = value(v, SL_SWING, 25.0) > 0.0;
    let hazy = value(v, SL_HAZE, 55.0) > 0.0;
    let own_time = swings && clamp(whole(v, SL_SWEEP, 2), 0, 4) == 4;
    // Where each control sits in the panel's list, its groups counted.
    let dimmed = match parameter {
        16 => colours == 0 || colours == 3,
        22 | 23 => !hazy,
        9 => !swings,
        8 => !swings && colours < 2,
        3 => clamp(whole(v, SL_LAMPS, 6), 1, MOST_LAMPS as i32) == 1,
        25 => !hazy && !own_time,
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// Everything a frame of the lights needs, worked out in the shader's order.
/// Places are measured from the middle of the layer's box, in raster pixels,
/// so the lamps and the smoke stay put on the layer however its raster is
/// framed, and Haze Size grows the smoke out of the layer's middle.
#[derive(Default)]
struct Rig {
    lamps: usize,
    background: i32,
    /// The middle of the layer's box, in the raster.
    mid_x: f32,
    mid_y: f32,
    x: [f32; MOST_LAMPS],
    y: [f32; MOST_LAMPS],
    dir_x: [f32; MOST_LAMPS],
    dir_y: [f32; MOST_LAMPS],
    light: [[f32; 3]; MOST_LAMPS],
    half_tan: f32,
    soft: f32,
    reach: f32,
    glare: f32,
    haze: f32,
    haze_size: f32,
    haze_x: f32,
    haze_y: f32,
    seed: u32,
}
fn stage_rig(v: &[f32], context: &Context, width: i32, height: i32) -> Rig {
    let mut k = Rig::default();
    let area = box_of(context, width, height);
    let scale = scale_of(context) as f32;
    let t = context.seconds as f32;
    k.mid_x = area.x + area.w * 0.5;
    k.mid_y = area.y + area.h * 0.5;
    k.lamps = clamp(whole(v, SL_LAMPS, 6), 1, MOST_LAMPS as i32) as usize;
    let rig = clamp(whole(v, SL_RIG, 0), 0, 2);
    let sweep = clamp(whole(v, SL_SWEEP, 2), 0, 4);
    let colours = clamp(whole(v, SL_COLOURS, 1), 0, 3);
    let inset = clamp(value(v, SL_INSET, 2.0), -100.0, 100.0) / 100.0 * area.h;
    let spread = clamp(value(v, SL_SPREAD, 80.0), 0.0, 200.0) / 100.0 * area.w;
    let aim = value(v, SL_AIM, 0.0);
    let fan = clamp(value(v, SL_FAN, 18.0), -90.0, 90.0);
    let swing = clamp(value(v, SL_SWING, 25.0), 0.0, 90.0);
    let rate = clamp(value(v, SL_RATE, 0.3), -5.0, 5.0);
    k.half_tan = (clamp(value(v, SL_WIDTH, 9.0), 0.5, 60.0) * 0.5 * (TAU / 360.0)).tan();
    k.soft = clamp(value(v, SL_SOFTNESS, 60.0), 0.0, 100.0) / 100.0;
    k.reach = max(1.0, clamp(value(v, SL_LENGTH, 130.0), 5.0, 400.0) / 100.0 * area.h);
    let first = colour_at(v, SL_COLOUR, Colour { r: 0.55, g: 0.8, b: 1.0, a: 1.0 });
    let second = colour_at(v, SL_SECOND, Colour { r: 1.0, g: 0.35, b: 0.85, a: 1.0 });
    let brightness = clamp(value(v, SL_BRIGHTNESS, 100.0), 0.0, 400.0) / 100.0;
    k.haze = clamp(value(v, SL_HAZE, 55.0), 0.0, 100.0) / 100.0;
    k.haze_size = clamp(value(v, SL_HAZE_SIZE, 140.0), 4.0, 2000.0) * scale;
    // The smoke drifts sideways and rises a little as it goes, in cells.
    let drift = clamp(value(v, SL_DRIFT, 25.0), -500.0, 500.0) * scale * t;
    k.haze_x = drift / k.haze_size;
    k.haze_y = -0.4 * drift / k.haze_size;
    k.glare = clamp(value(v, SL_GLARE, 22.0), 0.0, 400.0) * scale;
    k.seed = max(0, whole(v, SL_SEED, 1)) as u32;
    k.background = clamp(whole(v, SL_BACKGROUND, 0), 0, 3);
    let cycles = rate * t;
    for i in 0..k.lamps {
        // Its place along the row, 0 to 1, and which side of the middle.
        let spot = (i as f32 + 0.5) / k.lamps as f32;
        let side = spot * 2.0 - 1.0;
        let odd = i % 2 == 1;
        let below = rig == 1 || (rig == 2 && odd);
        k.x[i] = (spot - 0.5) * spread;
        k.y[i] = if below { area.h * 0.5 - inset } else { inset - area.h * 0.5 };
        // Where in its sweep it is: the turn taken round to one first.
        let mut phase = cycles;
        if sweep == 2 {
            phase = cycles - spot;
        } else if sweep == 4 {
            phase = cycles * (0.6 + 0.8 * hashed(i as i32, 1, k.seed, 11)) + hashed(i as i32, 2, k.seed, 12);
        }
        let mut swung = (TAU * (phase - phase.floor())).sin();
        if (sweep == 1 && side < 0.0) || (sweep == 3 && odd) {
            swung = -swung;
        }
        let mut degrees = aim + fan * side + swing * swung;
        degrees = degrees - 360.0 * (degrees / 360.0).floor();
        let turned = degrees * (TAU / 360.0);
        k.dir_x[i] = turned.sin();
        k.dir_y[i] = if below { -turned.cos() } else { turned.cos() };
        let mut c = first;
        if colours == 1 && odd {
            c = second;
        } else if colours == 2 {
            let flow = 0.5 * cycles - spot;
            let m = 0.5 + 0.5 * (TAU * (flow - flow.floor())).sin();
            c = Colour {
                r: first.r + (second.r - first.r) * m,
                g: first.g + (second.g - first.g) * m,
                b: first.b + (second.b - first.b) * m,
                a: first.a + (second.a - first.a) * m,
            };
        } else if colours == 3 {
            let mut hue = spot + 0.25 * cycles;
            hue = hue - hue.floor();
            c = Colour {
                r: 0.25 + 0.75 * clamp((hue * 6.0 - 3.0).abs() - 1.0, 0.0, 1.0),
                g: 0.25 + 0.75 * clamp(2.0 - (hue * 6.0 - 2.0).abs(), 0.0, 1.0),
                b: 0.25 + 0.75 * clamp(2.0 - (hue * 6.0 - 4.0).abs(), 0.0, 1.0),
                a: first.a,
            };
        }
        k.light[i] = [c.r * c.a * brightness, c.g * c.a * brightness, c.b * c.a * brightness];
    }
    k
}
/// Smooth noise over whole cells, 0 to 1: the haze's clouds.
#[inline(always)]
fn stage_noise(x: &Run, y: f32, seed: u32, which: u32) -> Run {
    let fy = y.floor();
    let iy = whole_of(fy).wrapping_add(1048576);
    let w = y - fy;
    let sw = w * w * (3.0 - 2.0 * w);
    run(|k| {
        let fx = x[k].floor();
        let ix = whole_of(fx).wrapping_add(1048576);
        let u = x[k] - fx;
        let su = u * u * (3.0 - 2.0 * u);
        let a = hashed(ix, iy, seed, which);
        let b = hashed(ix.wrapping_add(1), iy, seed, which);
        let c = hashed(ix, iy.wrapping_add(1), seed, which);
        let d = hashed(ix.wrapping_add(1), iy.wrapping_add(1), seed, which);
        a + (b - a) * su + (c - a) * sw + (a - b - c + d) * su * sw
    })
}
/// How thick the haze is at places of a row (qx, qy) from the box's middle: 0.2 to
/// 1.8 times the light, 1 with none.
#[inline(always)]
fn stage_air(k: &Rig, qx: &Run, qy: f32) -> Run {
    if !(k.haze > 0.0) {
        return [1.0; RUN];
    }
    let hx = run(|i| qx[i] / k.haze_size - k.haze_x);
    let hy = qy / k.haze_size - k.haze_y;
    let (coarse, fine) = (stage_noise(&hx, hy, k.seed, 21), stage_noise(&run(|i| hx[i] * 2.3 + 17.0), hy * 2.3 + 5.0, k.seed, 22));
    run(|i| 1.0 - k.haze + k.haze * ((0.65 * coarse[i] + 0.35 * fine[i]) * 1.6 + 0.2))
}
/// The light reaching a run of pixels of a row of the raster from every lamp.
#[inline(always)]
fn stage_shine(k: &Rig, px: &Run, py: f32) -> [Run; 3] {
    let (qx, qy) = (run(|i| px[i] - k.mid_x), py - k.mid_y);
    let air = stage_air(k, &qx, qy);
    let mut sum = [[0.0f32; RUN]; 3];
    let (half_tan, soft, reach) = (k.half_tan, k.soft, k.reach);
    for i in 0..k.lamps {
        let (left, wy, dir_x, dir_y) = (k.x[i], qy - k.y[i], k.dir_x[i], k.dir_y[i]);
        let mut shine = run(|j| {
            let wx = qx[j] - left;
            let along = wx * dir_x + wy * dir_y;
            let across = (wx * dir_y - wy * dir_x).abs();
            let span_half = along * half_tan;
            let edge = max(1.0, soft * span_half);
            let q = across / max(span_half, 1e-6);
            let beam = smooth01((span_half - across) / edge) * (0.4 + 0.6 * max(0.0, 1.0 - q * q).sqrt()) * (1.0 - smooth01(along / reach));
            (if along > 0.0 { beam } else { 0.0 }) * air[j]
        });
        // (Past forty times its size there is nothing left of the glare: 4e-18.)
        let size = 0.4 * k.glare;
        if k.glare > 0.0 && any(|j| (qx[j] - left) * (qx[j] - left) + wy * wy < 1600.0 * size * size) {
            for j in 0..RUN {
                let wx = qx[j] - left;
                shine[j] += quick::exp_f32(-(wx * wx + wy * wy).sqrt() / size);
            }
        }
        for (sum, &light) in sum.iter_mut().zip(&k.light[i]) {
            for j in 0..RUN {
                sum[j] += light * shine[j];
            }
        }
    }
    sum
}
pub(crate) unsafe extern "C" fn stage_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, SL_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let k = stage_rig(v, &context, width, height);
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    each_row(
        rows,
        width,
        height,
        &context,
        #[inline(always)]
        |y, p| {
            let py = (place.y + y) as f32 + 0.5;
            for (block, p) in p.chunks_mut(RUN * 4).enumerate() {
                let left = place.x + (block * RUN) as i32;
                let sum = stage_shine(&k, &run(|i| (left + i as i32) as f32 + 0.5), py);
                for (i, q) in p.chunks_exact_mut(4).enumerate() {
                    let l = [min(1.0, sum[0][i]), min(1.0, sum[1][i]), min(1.0, sum[2][i])];
                    let most = max(l[0], max(l[1], l[2]));
                    // Screened over the layer, on black, alone, or alone only where
                    // the layer is; premultiplied.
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
        },
    );
    0
}

pub(crate) static STAGE_PARAMETERS: Shared<[Parameter; 29]> = Shared([
    number(c"lamps", c"Lamps", 1.0, 24.0, 6.0, 1.0, None, None),
    choice(c"rig", c"Lamps At", c"Top\nBottom\nTop and Bottom", 3, 0),
    number(c"inset", c"Rig Inset", -100.0, 100.0, 2.0, 0.5, Some(c" %"), None),
    number(c"spread", c"Rig Width", 0.0, 200.0, 80.0, 1.0, Some(c" %"), None),
    group(c"Movement", false),
    angle(c"aim", c"Aim", 0.0, None),
    number(c"fan", c"Fan", -90.0, 90.0, 18.0, 0.5, Some(c"°"), None),
    number(c"swing", c"Swing", 0.0, 90.0, 25.0, 0.5, Some(c"°"), None),
    number(c"rate", c"Sweep Rate", -5.0, 5.0, 0.3, 0.01, Some(c" /s"), None),
    choice(c"sweep", c"Sweep", c"Together\nMirrored\nWave\nCrossing\nEach Its Own", 5, 2),
    group_end(),
    group(c"Beams", false),
    number(c"width", c"Beam Width", 0.5, 60.0, 9.0, 0.1, Some(c"°"), None),
    number(c"softness", c"Edge Softness", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"length", c"Reach", 5.0, 400.0, 130.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 0.55, 0.8, 1.0, 1.0),
    color(c"second", c"Second Colour", 1.0, 0.35, 0.85, 1.0),
    choice(c"colours", c"Colours", c"One\nTwo in Turn\nFlowing\nRainbow", 4, 1),
    number(c"brightness", c"Brightness", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Air", false),
    number(c"haze", c"Haze", 0.0, 100.0, 55.0, 1.0, Some(c" %"), None),
    number(c"hazeSize", c"Haze Size", 4.0, 2000.0, 140.0, 1.0, Some(c" px"), None),
    number(c"drift", c"Haze Drift", -500.0, 500.0, 25.0, 1.0, Some(c" px/s"), None),
    number(c"glare", c"Lamp Glare", 0.0, 400.0, 22.0, 0.5, Some(c" px"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group_end(),
    choice(c"background", c"Background", c"Over the Layer\nOn Black\nLights Only\nInside the Layer", 4, 0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static STAGE_HELP: Shared<[*const c_char; 29]> = Shared([
    c"How many lamps hang in the row".as_ptr(),
    c"Where the lamps are: along the top pointing down, along the bottom pointing up, or top and bottom in turn".as_ptr(),
    c"How far inside the layer's box the row hangs, as a share of its height: below 0 the lamps are outside it".as_ptr(),
    c"How wide the row of lamps is, as a share of the box's width".as_ptr(),
    std::ptr::null(),
    c"Where the beams point: 0 straight down from the top, or up from the bottom; more turns them toward the right".as_ptr(),
    c"How far the outer lamps lean outward (below 0, inward), in degrees".as_ptr(),
    c"How far each beam sweeps either way, in degrees; 0 holds them still".as_ptr(),
    c"How many sweeps to and fro a second; it also carries Flowing and Rainbow colours along the row".as_ptr(),
    c"How the lamps sweep: all together, mirrored about the middle, in a wave along the row, crossing each other, or each in its own time"
        .as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How wide each beam opens, in degrees".as_ptr(),
    c"How much of a beam's width fades softly into the dark at its edge".as_ptr(),
    c"How far the beams reach before they die away, as a share of the box's height".as_ptr(),
    c"The lamps' colour".as_ptr(),
    c"The second colour, for Two in Turn and Flowing".as_ptr(),
    c"One colour; two in turn along the row; the two flowing along it as time goes; or a rainbow".as_ptr(),
    c"How bright the lights are: past 100 they turn white where they cross".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How unevenly the smoke catches the beams: 0 lights them evenly".as_ptr(),
    c"How big the clouds of smoke are, in layer pixels".as_ptr(),
    c"How fast the smoke drifts sideways, rising a little as it goes, in layer pixels a second".as_ptr(),
    c"How far the glare round each lamp's face reaches, in layer pixels; 0 for none".as_ptr(),
    c"Another pattern of smoke, and of sweeps for Each Its Own".as_ptr(),
    std::ptr::null(),
    c"What the light is laid on: the layer, screened over it; black; nothing; or nothing, but only inside the layer".as_ptr(),
    c"How much of the lights' picture replaces the layer's".as_ptr(),
]);
pub(crate) const STAGE_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    "float slNoise(float x,float y,uint seed,uint which){float fx=floor(x),fy=floor(y);",
    "int ix=int(fx)+1048576,iy=int(fy)+1048576;float u=x-fx,w=y-fy;float su=u*u*(3.-2.*u),sw=w*w*(3.-2.*w);",
    "float a=popHashed(ix,iy,seed,which),b=popHashed(ix+1,iy,seed,which);",
    "float c=popHashed(ix,iy+1,seed,which),d=popHashed(ix+1,iy+1,seed,which);",
    "return a+(b-a)*su+(c-a)*sw+(a-b-c+d)*su*sw;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[28]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=popBox(s);float sc=wavyScale>0.?wavyScale:1.,t=wavySeconds;vec2 fromMid=p-(box.xy+box.zw*.5);",
    "int lamps=clamp(popWhole(values[0]),1,24),rig=clamp(popWhole(values[1]),0,2),sweep=clamp(popWhole(values[8]),0,4);",
    "int colours=clamp(popWhole(values[20]),0,3);",
    "float inset=clamp(values[2],-100.,100.)/100.*box.w,spread=clamp(values[3],0.,200.)/100.*box.z;",
    "float aim=values[4],fan=clamp(values[5],-90.,90.),swing=clamp(values[6],0.,90.),rate=clamp(values[7],-5.,5.);",
    "float halfTan=tan(clamp(values[9],.5,60.)*.5*(6.28318531/360.));",
    "float soft=clamp(values[10],0.,100.)/100.,reach=max(1.,clamp(values[11],5.,400.)/100.*box.w);",
    "vec4 first=popColour(12),second=popColour(16);float brightness=clamp(values[21],0.,400.)/100.;",
    "float haze=clamp(values[22],0.,100.)/100.,hazeSize=clamp(values[23],4.,2000.)*sc;",
    "float drift=clamp(values[24],-500.,500.)*sc*t,hazeX=drift/hazeSize,hazeY=-.4*drift/hazeSize;",
    "float glare=clamp(values[25],0.,400.)*sc;uint seed=uint(max(0,popWhole(values[26])));",
    "int background=clamp(popWhole(values[27]),0,3);float cycles=rate*t;",
    "float air=1.;if(haze>0.){float hx=fromMid.x/hazeSize-hazeX,hy=fromMid.y/hazeSize-hazeY;",
    "float cloud=.65*slNoise(hx,hy,seed,21u)+.35*slNoise(hx*2.3+17.,hy*2.3+5.,seed,22u);",
    "air=1.-haze+haze*(cloud*1.6+.2);}",
    "vec3 sum=vec3(0.);",
    "for(int i=0;i<lamps;++i){float spot=(float(i)+.5)/float(lamps),side=spot*2.-1.;",
    "bool odd=i-i/2*2==1;bool below=rig==1||(rig==2&&odd);",
    "float lx=(spot-.5)*spread,ly=below?box.w*.5-inset:inset-box.w*.5;",
    "float phase=cycles;if(sweep==2)phase=cycles-spot;",
    "else if(sweep==4)phase=cycles*(.6+.8*popHashed(i,1,seed,11u))+popHashed(i,2,seed,12u);",
    "float swung=sin(popTurn(phase));if((sweep==1&&side<0.)||(sweep==3&&odd))swung=-swung;",
    "float deg=aim+fan*side+swing*swung;deg=deg-360.*floor(deg/360.);float turned=deg*(6.28318531/360.);",
    "float dx=sin(turned),dy=below?-cos(turned):cos(turned);",
    "vec4 c=first;if(colours==1&&odd)c=second;",
    "else if(colours==2){float flow=.5*cycles-spot;c=first+(second-first)*(.5+.5*sin(popTurn(flow)));}",
    "else if(colours==3){float hue=spot+.25*cycles;hue=hue-floor(hue);",
    "c=vec4(.25+.75*clamp(abs(hue*6.-3.)-1.,0.,1.),.25+.75*clamp(2.-abs(hue*6.-2.),0.,1.),",
    ".25+.75*clamp(2.-abs(hue*6.-4.),0.,1.),first.a);}",
    "vec3 light=c.rgb*c.a*brightness;",
    "float wx=fromMid.x-lx,wy=fromMid.y-ly,along=wx*dx+wy*dy,beam=0.;",
    "if(along>0.){float across=abs(wx*dy-wy*dx),spanHalf=along*halfTan;",
    "float edge=max(1.,soft*spanHalf),q=across/max(spanHalf,1e-6);",
    "beam=popSmooth((spanHalf-across)/edge)*(.4+.6*sqrt(max(0.,1.-q*q)))*(1.-popSmooth(along/reach));}",
    "float shine=beam*air;if(glare>0.)shine+=exp(-sqrt(wx*wx+wy*wy)/(.4*glare));sum+=light*shine;}",
    "vec4 pre=vec4(v.rgb*v.a,v.a);vec3 l=min(vec3(1.),sum);float most=max(l.r,max(l.g,l.b));vec4 lit;",
    "if(background==0){lit.rgb=pre.rgb+l*(1.-pre.rgb);lit.a=min(1.,max(max(pre.a,lit.r),max(lit.g,lit.b)));}",
    "else if(background==1)lit=vec4(l,1.);",
    "else{float inside=background==3?pre.a:1.;lit=vec4(l*inside,most*inside);}",
    "return popStraight(pre*(1.-amount)+lit*amount);}",
    "\0"
);

#[cfg(test)]
mod tests {
    use super::*;

    /// The haze grows out of the layer's middle as Haze Size grows: what lies
    /// d from the middle at one size lies 2d from it at twice the size.
    #[test]
    fn haze_grows_from_the_layers_middle() {
        let values = |haze_size: f32| -> Vec<f32> {
            vec![
                6.0, 0.0, 2.0, 80.0, 0.0, 18.0, 25.0, 0.3, 2.0, 9.0, 60.0, 130.0, 0.55, 0.8, 1.0, 1.0, 1.0, 0.35, 0.85, 1.0, 1.0, 100.0,
                80.0, haze_size, 25.0, 22.0, 1.0, 1.0, 100.0,
            ]
        };
        let mut c: Context = unsafe { std::mem::zeroed() };
        c.struct_size = std::mem::size_of::<Context>() as u32;
        c.depth = 32;
        c.scale = 1.0;
        (c.box_x, c.box_y, c.box_width, c.box_height) = (13.0, 7.0, 40.0, 30.0);
        let small = stage_rig(&values(10.0), &c, 66, 44);
        let large = stage_rig(&values(20.0), &c, 66, 44);
        let mut seen = Vec::new();
        for (dx, dy) in [(1.0f32, 0.0f32), (0.0, 1.0), (-3.0, 2.0), (4.5, -5.0), (-7.0, -4.25), (8.0, 6.0), (13.0, -2.0)] {
            let a = stage_air(&small, &[dx; RUN], dy)[0];
            assert_eq!(a.to_bits(), stage_air(&large, &[2.0 * dx; RUN], 2.0 * dy)[0].to_bits(), "({dx}, {dy})");
            seen.push(a);
        }
        assert!(seen.iter().any(|&a| a != seen[0]), "a haze to compare");
    }
}
