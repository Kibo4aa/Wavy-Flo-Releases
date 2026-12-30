// ---- Sky ---------------------------------------------------------------------------------
// A painted daytime sky in place of the layer: the sky fading to the horizon,
// the sun and its glow, and clouds shaded away from the sun, sailing on the
// Wind. The clouds are Nebula's noise.
use super::*;
use wavy_sdk::noise::{any, run, Corners, Run, RUN};
use wavy_sdk::quick;
use wavy_sdk::WFX_CONTROL_DIMMED;
use wavy_sdk::{group, group_end, point};

const SK_TOP: usize = 1;
const SK_LOW: usize = SK_TOP + 4;
const SK_HORIZON: usize = SK_LOW + 4;
const SK_HAZE: usize = 10;
const SK_SUN: usize = 11;
const SK_SUN_SIZE: usize = SK_SUN + 2;
const SK_SUN_GLOW: usize = 14;
const SK_SUN_COLOUR: usize = 15;
const SK_COVER: usize = SK_SUN_COLOUR + 4;
const SK_SIZE: usize = 20;
const SK_DETAIL: usize = 21;
const SK_SOFTNESS: usize = 22;
const SK_WIND: usize = 23;
const SK_EVOLVE: usize = 24;
const SK_PERSPECTIVE: usize = 25;
const SK_LIGHT: usize = 26;
const SK_SHADE: usize = SK_LIGHT + 4;
const SK_SHADING: usize = SK_SHADE + 4;
const SK_RIM: usize = 35;
const SK_DRAW: usize = 36;
const SK_AMOUNT: usize = 37;

pub(crate) unsafe extern "C" fn sky_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if clamp(divided(v, SK_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0 {
        return 1;
    }
    i32::from(clamp(whole(v, SK_DRAW, 0), 0, 3) == 2 && value(v, SK_COVER, 45.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn sky_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, SK_COVER, 45.0) > 0.0 && (value(v, SK_WIND, 15.0) != 0.0 || value(v, SK_EVOLVE, 0.03) != 0.0))
}
pub(crate) unsafe extern "C" fn sky_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let draw = clamp(whole(v, SK_DRAW, 0), 0, 3);
    let no_sky = draw == 1 || draw == 2;
    let clouds = value(v, SK_COVER, 45.0) > 0.0;
    let shaded = clouds && value(v, SK_SHADING, 55.0) > 0.0;
    let rimmed = clouds && value(v, SK_RIM, 60.0) > 0.0;
    let sun_drawn = !no_sky && (value(v, SK_SUN_SIZE, 3.0) > 0.0 || value(v, SK_SUN_GLOW, 70.0) > 0.0);
    // By each control's place in the panel's list, its groups counted.
    let dimmed = match parameter {
        2 | 3 | 5 | 9 | 10 => no_sky,
        4 => no_sky && !(clouds && value(v, SK_PERSPECTIVE, 60.0) > 0.0),
        8 => !sun_drawn && !shaded && !rimmed,
        11 => !sun_drawn && !rimmed,
        22 => !shaded,
        15..=24 => !clouds,
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// The sky's places -- the horizon, the sun, the clouds -- are measured from
/// the middle of the layer's box, in raster pixels: they stay put on the
/// layer however its raster is framed, and Cloud Size grows the clouds out of
/// its middle.
struct Weather {
    mid_x: f32,
    mid_y: f32,
    detail: i32,
    draw: i32,
    horizon: f32,
    reach: f32,
    haze: f32,
    haze_norm: f32,
    sun_x: f32,
    sun_y: f32,
    sun_radius: f32,
    sun_glow: f32,
    glow_size: f32,
    cover: f32,
    lo: f32,
    fade_in: f32,
    cell: f32,
    soft: f32,
    wind_at: f32,
    evolve_at: f32,
    perspective: f32,
    depth_height: f32,
    shading: f32,
    rim: f32,
    rim_size: f32,
    top: Colour,
    low: Colour,
    sun: Colour,
    light: Colour,
    shade: Colour,
    table: Option<Corners>,
}
fn sky_weather(v: &[f32], context: &Context, area: Rect) -> Weather {
    let sc = scale_of(context) as f32;
    let t = context.seconds as f32;
    let top = colour_at(v, SK_TOP, Colour { r: 0.22, g: 0.5, b: 0.95, a: 1.0 });
    let low = colour_at(v, SK_LOW, Colour { r: 0.72, g: 0.87, b: 1.0, a: 1.0 });
    let sun = colour_at(v, SK_SUN_COLOUR, Colour { r: 1.0, g: 0.97, b: 0.88, a: 1.0 });
    let light = colour_at(v, SK_LIGHT, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let shade = colour_at(v, SK_SHADE, Colour { r: 0.6, g: 0.68, b: 0.85, a: 1.0 });
    // How far down the box the horizon lies, as a share of its height.
    let down = clamp(value(v, SK_HORIZON, 100.0), -50.0, 200.0) / 100.0;
    let horizon = area.h * (down - 0.5);
    let haze = clamp(value(v, SK_HAZE, 35.0), 1.0, 100.0) / 100.0;
    let sun_radius = clamp(value(v, SK_SUN_SIZE, 3.0), 0.0, 50.0) / 100.0 * area.w;
    let cover = clamp(value(v, SK_COVER, 45.0), 0.0, 100.0) / 100.0;
    let mut k = Weather {
        mid_x: area.x + area.w * 0.5,
        mid_y: area.y + area.h * 0.5,
        detail: clamp(whole(v, SK_DETAIL, 5), 1, 6),
        draw: clamp(whole(v, SK_DRAW, 0), 0, 3),
        horizon,
        reach: max(area.h * down, 1.0),
        haze,
        haze_norm: 1.0 - (-1.0 / haze).exp(),
        sun_x: area.w * (clamp(value(v, SK_SUN, 78.0) / 100.0, -2.0, 3.0) - 0.5),
        sun_y: area.h * (clamp(value(v, SK_SUN + 1, 20.0) / 100.0, -2.0, 3.0) - 0.5),
        sun_radius,
        sun_glow: clamp(value(v, SK_SUN_GLOW, 70.0), 0.0, 400.0) / 100.0,
        glow_size: 0.08 * area.w + 2.0 * sun_radius + 0.5,
        cover,
        lo: 0.76 - 0.52 * cover,
        fade_in: min(1.0, cover * 20.0),
        cell: max(clamp(value(v, SK_SIZE, 30.0), 5.0, 400.0) / 100.0 * area.w, 1.0),
        soft: max(clamp(value(v, SK_SOFTNESS, 20.0), 1.0, 100.0) / 100.0 * 0.3, 0.005),
        wind_at: clamp(value(v, SK_WIND, 15.0), -2000.0, 2000.0) * sc * t,
        evolve_at: clamp(value(v, SK_EVOLVE, 0.03), -2.0, 2.0) * t,
        perspective: clamp(value(v, SK_PERSPECTIVE, 60.0), 0.0, 100.0) / 100.0,
        depth_height: max(max(area.h * down, 0.25 * area.h), 1.0),
        shading: clamp(value(v, SK_SHADING, 55.0), 0.0, 100.0) / 100.0,
        rim: clamp(value(v, SK_RIM, 60.0), 0.0, 200.0) / 100.0,
        rim_size: 0.3 * area.w + 1.0,
        top,
        low,
        sun,
        light,
        shade,
        table: None,
    };
    if k.cover > 0.0 {
        k.table = Some(noise_table(max(0, whole(v, 0, 1)) as u32));
    }
    k
}
/// The sky behind, the sun in it, and the clouds in front at a run of pixels of a
/// row of the raster, each premultiplied.
#[inline(always)]
fn sky_at(k: &Weather, px: &Run, py: f32) -> ([Run; 4], [Run; 4]) {
    let (px, py) = (run(|i| px[i] - k.mid_x), py - k.mid_y);
    let above = k.horizon - py;
    let g = clamp(above / k.reach, 0.0, 1.0);
    let rise = (1.0 - (-g / k.haze).exp()) / k.haze_norm;
    let c = Colour {
        r: k.low.r + (k.top.r - k.low.r) * rise,
        g: k.low.g + (k.top.g - k.low.g) * rise,
        b: k.low.b + (k.top.b - k.low.b) * rise,
        a: k.low.a + (k.top.a - k.low.a) * rise,
    };
    // The sun's glow, and its disc with an edge a pixel soft.
    let sdy = py - k.sun_y;
    let ds = run(|i| ((px[i] - k.sun_x) * (px[i] - k.sun_x) + sdy * sdy).sqrt());
    let mut shine = run(|i| k.sun_glow * quick::exp_f32(-ds[i] / k.glow_size));
    if k.sun_radius > 0.0 {
        for i in 0..RUN {
            shine[i] += 1.0 - smooth01(ds[i] - k.sun_radius + 0.5);
        }
    }
    let lit_by_sun = |c: f32, sun: f32, a: f32| run(|i| less(1.0, c + sun * (k.sun.a * shine[i])) * a);
    let sky = [lit_by_sun(c.r, k.sun.r, c.a), lit_by_sun(c.g, k.sun.g, c.a), lit_by_sun(c.b, k.sun.b, c.a), [c.a; RUN]];
    let none = [[0.0f32; RUN]; 4];
    let Some(table) = &k.table else { return (sky, none) };
    // Flat over the box, or on a plane running off to the horizon.
    let (mut fade, mut blur) = (1.0f32, 1.0f32);
    let mut u = run(|i| px[i] - k.wind_at);
    let mut w = py;
    if k.perspective > 0.0 {
        let z = k.depth_height / max(above, 0.02 * k.depth_height);
        let pw = k.depth_height * z;
        for i in 0..RUN {
            u[i] += ((px[i] * z - k.wind_at) - u[i]) * k.perspective;
        }
        w += (pw - w) * k.perspective;
        blur = 1.0 + 0.5 * k.perspective * (z - 1.0);
        fade = 1.0 - k.perspective + k.perspective * smooth01(above / (0.06 * k.depth_height));
    }
    if fade <= 0.0 {
        return (sky, none);
    }
    // Pushed about by a slower noise sliding with Evolve.
    let (qx, qy) = (run(|i| u[i] / k.cell), w / k.cell);
    let ex = table.layered(&run(|i| 0.5 * qx[i] + (3.1 + k.evolve_at)), &[0.5 * qy + 7.7; RUN], 2);
    let ey = table.layered(&run(|i| 0.5 * qx[i] + 5.9), &[0.5 * qy + (1.3 - k.evolve_at); RUN], 2);
    let wx = run(|i| qx[i] + 0.35 * (2.0 * ex[i] - 1.0));
    let wy = run(|i| qy + 0.35 * (2.0 * ey[i] - 1.0));
    let dense = table.layered(&wx, &wy, k.detail);
    let a = run(|i| smooth01((dense[i] - k.lo) / (k.soft * blur)) * k.fade_in * fade);
    if !any(|i| a[i] > 0.0) {
        return (sky, none);
    }
    let mut s = [0.0f32; RUN];
    if k.shading > 0.0 {
        // Denser toward the sun: its light has come through cloud, so shaded.
        let dir_y = k.sun_y - py;
        let len = run(|i| ((k.sun_x - px[i]) * (k.sun_x - px[i]) + dir_y * dir_y).sqrt());
        let along = |d: f32, len: f32| if len > 1e-3 { d / len } else { 0.0 };
        let toward =
            table.layered(&run(|i| wx[i] + 0.25 * along(k.sun_x - px[i], len[i])), &run(|i| wy[i] + 0.25 * along(dir_y, len[i])), k.detail);
        s = run(|i| k.shading * clamp(0.5 + 5.0 * (toward[i] - dense[i]), 0.0, 1.0));
    }
    // Thin edges glow near the sun.
    let glow_near = run(|i| k.rim * 4.0 * a[i] * (1.0 - a[i]) * quick::exp_f32(-ds[i] / k.rim_size));
    let ca = run(|i| (k.light.a + (k.shade.a - k.light.a) * s[i]) * a[i]);
    let cloud =
        |light: f32, shade: f32, sun: f32| run(|i| less(1.0, (light + (shade - light) * s[i]) + sun * (k.sun.a * glow_near[i])) * ca[i]);
    (sky, [cloud(k.light.r, k.shade.r, k.sun.r), cloud(k.light.g, k.shade.g, k.sun.g), cloud(k.light.b, k.shade.b, k.sun.b), ca])
}
/// The smaller of two numbers, as one instruction.
#[inline(always)]
fn less(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}
pub(crate) unsafe extern "C" fn sky_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, SK_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let k = sky_weather(v, &context, box_of(&context, width, height));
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
                let (sky, cloud) = sky_at(&k, &run(|i| (left + i as i32) as f32 + 0.5), py);
                for (i, q) in p.chunks_exact_mut(4).enumerate() {
                    let (sky, cloud) = (sky.each_ref().map(|c| c[i]), cloud.each_ref().map(|c| c[i]));
                    // The whole sky, the clouds alone, the clouds over the layer, or
                    // the whole sky only where the layer is; premultiplied.
                    let mut laid = [0.0f32; 4];
                    for c in 0..4 {
                        laid[c] = match k.draw {
                            1 => cloud[c],
                            2 => cloud[c] + q[c] * (1.0 - cloud[3]),
                            _ => cloud[c] + sky[c] * (1.0 - cloud[3]),
                        };
                    }
                    if k.draw == 3 {
                        for c in 0..4 {
                            laid[c] *= q[3];
                        }
                    }
                    for c in 0..4 {
                        q[c] = q[c] * (1.0 - amount) + laid[c] * amount;
                    }
                }
            }
        },
    );
    0
}

pub(crate) static SKY_PARAMETERS: Shared<[Parameter; 28]> = Shared([
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group(c"Sky", false),
    color(c"top", c"Top Colour", 0.22, 0.5, 0.95, 1.0),
    color(c"low", c"Horizon Colour", 0.72, 0.87, 1.0, 1.0),
    number(c"horizon", c"Horizon", -50.0, 200.0, 100.0, 0.5, Some(c" %"), None),
    number(c"haze", c"Haze", 1.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Sun", false),
    point(c"sun", c"Sun", 78.0, 20.0, None),
    number(c"sunSize", c"Sun Size", 0.0, 50.0, 3.0, 0.1, Some(c" %"), None),
    number(c"sunGlow", c"Sun Glow", 0.0, 400.0, 70.0, 1.0, Some(c" %"), None),
    color(c"sunColour", c"Sun Colour", 1.0, 0.97, 0.88, 1.0),
    group_end(),
    group(c"Clouds", false),
    number(c"cover", c"Cover", 0.0, 100.0, 45.0, 1.0, Some(c" %"), None),
    number(c"size", c"Cloud Size", 5.0, 400.0, 30.0, 1.0, Some(c" %"), None),
    number(c"detail", c"Detail", 1.0, 6.0, 5.0, 1.0, None, None),
    number(c"softness", c"Softness", 1.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"wind", c"Wind", -2000.0, 2000.0, 15.0, 1.0, Some(c" px/s"), None),
    number(c"evolve", c"Evolve", -2.0, 2.0, 0.03, 0.01, Some(c" /s"), None),
    number(c"perspective", c"Perspective", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    color(c"light", c"Cloud Colour", 1.0, 1.0, 1.0, 1.0),
    color(c"shade", c"Shade Colour", 0.6, 0.68, 0.85, 1.0),
    number(c"shading", c"Shading", 0.0, 100.0, 55.0, 1.0, Some(c" %"), None),
    number(c"rim", c"Rim Light", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    group_end(),
    choice(c"draw", c"Draw", c"Sky and Clouds\nClouds Only\nClouds Over the Layer\nInside the Layer", 4, 0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static SKY_HELP: Shared<[*const c_char; 28]> = Shared([
    c"Other clouds: where they gather and how they are shaped".as_ptr(),
    std::ptr::null(),
    c"The colour high in the sky".as_ptr(),
    c"The colour the sky fades to at the horizon".as_ptr(),
    c"Where the horizon is, as a share of the box's height from its top; below it the sky is Horizon Colour".as_ptr(),
    c"How far up from the horizon its colour reaches".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"Where the sun is, across and down the box; the clouds are shaded and lit from it".as_ptr(),
    c"How big the sun's disc is, as a share of the box's width; 0 leaves only its glow".as_ptr(),
    c"How bright the glow round the sun is".as_ptr(),
    c"The sun's colour, and the glow it gives the clouds' edges".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How much of the sky the clouds cover".as_ptr(),
    c"How big the clouds are, as a share of the box's width".as_ptr(),
    c"How many finer and finer layers of detail the clouds have".as_ptr(),
    c"How soft the clouds' edges are".as_ptr(),
    c"How fast the clouds sail across, in layer pixels a second; below 0 to the left".as_ptr(),
    c"How fast the clouds change shape".as_ptr(),
    c"How far the clouds lie on a plane running off to the horizon, the far ones smaller and slower".as_ptr(),
    c"The clouds' colour in the sun".as_ptr(),
    c"The clouds' colour away from the sun".as_ptr(),
    c"How much the clouds are shaded on the side away from the sun".as_ptr(),
    c"How much the clouds' thin edges glow near the sun".as_ptr(),
    std::ptr::null(),
    c"What is drawn: the whole sky; the clouds alone; the clouds over the layer; or the whole sky, but only inside the layer".as_ptr(),
    c"How much of the sky's picture replaces the layer's".as_ptr(),
]);
pub(crate) const SKY_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    pop_noise_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float amount=clamp(values[37]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=popBox(s);float sc=wavyScale>0.?wavyScale:1.,t=wavySeconds;uint seed=uint(max(0,popWhole(values[0])));",
    "vec4 top=popColour(1),low=popColour(5),sun=popColour(15),light=popColour(26),shade=popColour(30);",
    "vec2 fromMid=p-(box.xy+box.zw*.5);float down=clamp(values[9],-50.,200.)/100.;",
    "float horizon=box.w*(down-.5),reach=max(box.w*down,1.);",
    "float haze=clamp(values[10],1.,100.)/100.,hazeNorm=1.-exp(-1./haze);",
    "float sunX=box.z*(clamp(values[11]/100.,-2.,3.)-.5),sunY=box.w*(clamp(values[12]/100.,-2.,3.)-.5);",
    "float sunRadius=clamp(values[13],0.,50.)/100.*box.z,sunGlow=clamp(values[14],0.,400.)/100.;",
    "float glowSize=.08*box.z+2.*sunRadius+.5,cover=clamp(values[19],0.,100.)/100.,lo=.76-.52*cover;",
    "float fadeIn=min(1.,cover*20.),cell=max(clamp(values[20],5.,400.)/100.*box.z,1.);",
    "int detail=clamp(popWhole(values[21]),1,6);float soft=max(clamp(values[22],1.,100.)/100.*.3,.005);",
    "float windAt=clamp(values[23],-2000.,2000.)*sc*t,evolveAt=clamp(values[24],-2.,2.)*t;",
    "float perspective=clamp(values[25],0.,100.)/100.,depthHeight=max(max(box.w*down,.25*box.w),1.);",
    "float shading=clamp(values[34],0.,100.)/100.,rim=clamp(values[35],0.,200.)/100.;",
    "float rimSize=.3*box.z+1.;int draw=clamp(popWhole(values[36]),0,3);",
    "float above=horizon-fromMid.y,g=clamp(above/reach,0.,1.),rise=(1.-exp(-g/haze))/hazeNorm;vec4 c=low+(top-low)*rise;",
    "float sdx=fromMid.x-sunX,sdy=fromMid.y-sunY,ds=sqrt(sdx*sdx+sdy*sdy),shine=sunGlow*exp(-ds/glowSize);",
    "if(sunRadius>0.)shine+=1.-popSmooth(ds-sunRadius+.5);",
    "vec4 sky=vec4(min(vec3(1.),c.rgb+sun.rgb*(sun.a*shine))*c.a,c.a),cloud=vec4(0.);",
    "if(cover>0.){float fade=1.,blur=1.,u=fromMid.x-windAt,w=fromMid.y;",
    "if(perspective>0.){float z=depthHeight/max(above,.02*depthHeight),pu=fromMid.x*z-windAt,pw=depthHeight*z;",
    "u+=(pu-u)*perspective;w+=(pw-w)*perspective;blur=1.+.5*perspective*(z-1.);",
    "fade=1.-perspective+perspective*popSmooth(above/(.06*depthHeight));}",
    "vec2 q=vec2(u,w)/cell;float ex=popLayered(.5*q+vec2(3.1+evolveAt,7.7),2,seed);",
    "float ey=popLayered(.5*q+vec2(5.9,1.3-evolveAt),2,seed);vec2 wq=q+.35*vec2(2.*ex-1.,2.*ey-1.);",
    "float dense=popLayered(wq,detail,seed),a=popSmooth((dense-lo)/(soft*blur))*fadeIn*fade;",
    "if(a>0.){vec4 lit=light;if(shading>0.){vec2 dir=vec2(sunX-fromMid.x,sunY-fromMid.y);float len=sqrt(dir.x*dir.x+dir.y*dir.y);",
    "dir=len>1e-3?dir/len:vec2(0.);float toward=popLayered(wq+.25*dir,detail,seed);",
    "lit+=(shade-lit)*(shading*clamp(.5+5.*(toward-dense),0.,1.));}",
    "float glowNear=rim*4.*a*(1.-a)*exp(-ds/rimSize),ca=lit.a*a;",
    "cloud=vec4(min(vec3(1.),lit.rgb+sun.rgb*(sun.a*glowNear))*ca,ca);}}",
    "vec4 pre=vec4(v.rgb*v.a,v.a),o;",
    "if(draw==1)o=cloud;else if(draw==2)o=cloud+pre*(1.-cloud.a);else{o=cloud+sky*(1.-cloud.a);if(draw==3)o*=pre.a;}",
    "return popStraight(pre*(1.-amount)+o*amount);}",
    "\0"
);
