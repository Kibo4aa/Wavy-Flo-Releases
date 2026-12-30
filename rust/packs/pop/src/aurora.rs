// ---- Aurora ------------------------------------------------------------------------------
// Northern lights over the layer: curtains of light with sharp folding lower
// edges and rays streaking up from them. All but how high a pixel stands goes
// by its column, so the columns are worked out once.
use super::*;
use wavy_sdk::{group, group_end};
use wavy_sdk::{Slots, WFX_CONTROL_DIMMED};

const AU_CURTAINS: usize = 1;
const AU_HEIGHT: usize = 2;
const AU_SPREAD: usize = 3;
const AU_REACH: usize = 4;
const AU_FOLDS: usize = 5;
const AU_FOLD_SIZE: usize = 6;
const AU_DRIFT: usize = 7;
const AU_BREAKS: usize = 8;
const AU_RAYS: usize = 9;
const AU_RAY_CONTRAST: usize = 10;
const AU_SHIMMER: usize = 11;
const AU_EDGE: usize = 12;
const AU_COLOUR: usize = 13;
const AU_TOP: usize = AU_COLOUR + 4;
const AU_COLOUR_HEIGHT: usize = AU_TOP + 4;
const AU_BRIGHTNESS: usize = 22;
const AU_PULSE: usize = 23;
const AU_BACKGROUND: usize = 24;
const AU_AMOUNT: usize = 25;
const MOST_CURTAINS: usize = 4;

pub(crate) unsafe extern "C" fn aurora_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if clamp(divided(v, AU_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0 {
        return 1;
    }
    i32::from(clamp(whole(v, AU_BACKGROUND, 0), 0, 3) == 0 && value(v, AU_BRIGHTNESS, 100.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn aurora_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        value(v, AU_BRIGHTNESS, 100.0) > 0.0
            && (value(v, AU_DRIFT, 0.05) != 0.0 || value(v, AU_SHIMMER, 0.6) != 0.0 || value(v, AU_PULSE, 25.0) > 0.0),
    )
}
pub(crate) unsafe extern "C" fn aurora_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    // Spread, by its place in the panel's list.
    if parameter == 4 && clamp(whole(v, AU_CURTAINS, 3), 1, MOST_CURTAINS as i32) == 1 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// Smooth noise along a line, and how fast it changes there, a step at a time.
fn aurora_noise(x: f32, line: i32, seed: u32, which: u32) -> (f32, f32) {
    let cell = x.floor();
    let f = x - cell;
    let i = trunc_i32(cell).wrapping_add(1048576);
    let a = hashed(i, line, seed, which);
    let b = hashed(i.wrapping_add(1), line, seed, which);
    let slope = (b - a) * 6.0 * f * (1.0 - f);
    (a + (b - a) * (f * f * (3.0 - 2.0 * f)), slope)
}
struct Sky {
    curtains: usize,
    background: i32,
    seed: u32,
    fold_size: f32,
    break_size: f32,
    ray_size: f32,
    contrast: f32,
    breaks: f32,
    soft: f32,
    octave_at: f32,
    shimmer_at: f32,
    colour_height: f32,
    brightness: f32,
    low: Colour,
    top: Colour,
    base: [f32; MOST_CURTAINS],
    fold: [f32; MOST_CURTAINS],
    rise: [f32; MOST_CURTAINS],
    strength: [f32; MOST_CURTAINS],
    drift_at: [f32; MOST_CURTAINS],
    break_drift: [f32; MOST_CURTAINS],
    fold_at: [f32; MOST_CURTAINS],
    ray_at: [f32; MOST_CURTAINS],
    break_at: [f32; MOST_CURTAINS],
}
fn aurora_sky(v: &[f32], context: &Context, area: &Rect) -> Sky {
    let sc = scale_of(context) as f32;
    let t = context.seconds as f32;
    let seed = max(0, whole(v, 0, 1)) as u32;
    let curtains = clamp(whole(v, AU_CURTAINS, 3), 1, MOST_CURTAINS as i32) as usize;
    let hangs = clamp(value(v, AU_HEIGHT, 62.0), -50.0, 150.0) / 100.0;
    let spread = clamp(value(v, AU_SPREAD, 9.0), 0.0, 100.0) / 100.0;
    let reach = clamp(value(v, AU_REACH, 30.0), 1.0, 200.0) / 100.0 * area.h;
    let folds = clamp(value(v, AU_FOLDS, 8.0), 0.0, 100.0) / 100.0 * area.h;
    let fold_size = max(clamp(value(v, AU_FOLD_SIZE, 45.0), 1.0, 400.0) / 100.0 * area.w, 1.0);
    let drift = clamp(value(v, AU_DRIFT, 0.05), -5.0, 5.0);
    let shimmer = clamp(value(v, AU_SHIMMER, 0.6), -20.0, 20.0);
    let pulse = clamp(value(v, AU_PULSE, 25.0), 0.0, 100.0) / 100.0;
    let mut k = Sky {
        curtains,
        background: clamp(whole(v, AU_BACKGROUND, 0), 0, 3),
        seed,
        fold_size,
        break_size: 1.7 * fold_size,
        ray_size: max(area.w / clamp(value(v, AU_RAYS, 60.0), 1.0, 400.0), 1e-3),
        contrast: clamp(value(v, AU_RAY_CONTRAST, 55.0), 0.0, 100.0) / 100.0,
        breaks: clamp(value(v, AU_BREAKS, 40.0), 0.0, 100.0) / 100.0,
        soft: max(clamp(value(v, AU_EDGE, 4.0), 0.0, 100.0) * sc, 0.5),
        octave_at: 0.5 * drift * t,
        shimmer_at: shimmer * t,
        colour_height: clamp(value(v, AU_COLOUR_HEIGHT, 70.0), 1.0, 300.0) / 100.0,
        brightness: clamp(value(v, AU_BRIGHTNESS, 100.0), 0.0, 400.0) / 100.0,
        low: colour_at(v, AU_COLOUR, Colour { r: 0.2, g: 1.0, b: 0.55, a: 1.0 }),
        top: colour_at(v, AU_TOP, Colour { r: 0.65, g: 0.3, b: 1.0, a: 1.0 }),
        base: [0.0; MOST_CURTAINS],
        fold: [0.0; MOST_CURTAINS],
        rise: [0.0; MOST_CURTAINS],
        strength: [0.0; MOST_CURTAINS],
        drift_at: [0.0; MOST_CURTAINS],
        break_drift: [0.0; MOST_CURTAINS],
        fold_at: [0.0; MOST_CURTAINS],
        ray_at: [0.0; MOST_CURTAINS],
        break_at: [0.0; MOST_CURTAINS],
    };
    for b in 0..k.curtains {
        // Each next curtain higher, smaller and fainter; neighbours drift opposite ways.
        let fb = b as f32;
        let shrink = 1.0 - 0.15 * fb;
        let dir: f32 = if b % 2 == 1 { -1.0 } else { 1.0 };
        let line = b as i32;
        // Down from the box's middle, as everything here is.
        k.base[b] = area.h * (hangs - spread * fb - 0.5);
        k.fold[b] = folds * shrink;
        k.rise[b] = reach * shrink;
        let breath = aurora_noise(t * 0.3 + 29.0 * hashed(line, 4, k.seed, 66), line, k.seed, 64).0;
        let pul = 1.0 + pulse * (2.0 * breath - 1.0);
        k.strength[b] = pul / (1.0 + 0.45 * fb);
        k.drift_at[b] = dir * drift * (1.0 + 0.35 * fb) * t;
        k.break_drift[b] = 0.5 * dir * drift * t;
        k.fold_at[b] = 37.0 * hashed(line, 1, k.seed, 66);
        k.ray_at[b] = 53.0 * hashed(line, 2, k.seed, 66);
        k.break_at[b] = 71.0 * hashed(line, 3, k.seed, 66);
    }
    k
}
/// One curtain over one column.
#[derive(Clone, Copy, Default)]
struct Column {
    edge: f32,
    rise: f32,
    light: f32,
}
#[inline(always)]
fn aurora_column(k: &Sky, b: usize, u: f32) -> Column {
    let line = b as i32;
    // The lower edge folds over two octaves of noise; where it turns steeply
    // the curtain is brighter.
    let x = u / k.fold_size + k.drift_at[b] + k.fold_at[b];
    let (n1, s1) = aurora_noise(x, line, k.seed, 60);
    let (n2, s2) = aurora_noise(2.0 * x + 13.7 + k.octave_at, line, k.seed, 61);
    let edge = k.base[b] + k.fold[b] * ((n1 + 0.5 * n2 - 0.75) / 0.75);
    let slope = k.fold[b] * (s1 + s2) / (0.75 * k.fold_size);
    let bright = 1.0 + 0.5 * min(slope.abs(), 2.0);
    // Rays: brighter ones reaching higher.
    let nr = aurora_noise(u / k.ray_size + k.shimmer_at + k.ray_at[b], line, k.seed, 62).0;
    let ray_light = 1.0 - k.contrast + k.contrast * 1.8 * nr * nr;
    let rise = max(k.rise[b] * (1.0 - 0.5 * k.contrast + k.contrast * nr), 1e-3);
    // Gaps along it.
    let nb = aurora_noise(u / k.break_size - k.break_drift[b] + k.break_at[b], line, k.seed, 63).0;
    let along = 1.0 - k.breaks * smooth01(1.5 - 2.5 * nb);
    Column { edge, rise, light: k.strength[b] * bright * ray_light * along }
}
/// One curtain's light at a pixel `a` pixels above its lower edge.
#[inline(always)]
fn aurora_add(k: &Sky, b: usize, c: &Column, a: f32, sum: &mut [f32; 3]) {
    let mut pr = 0.0f32;
    if a >= 0.0 {
        pr = (-a / c.rise).exp();
    } else if a > -6.0 * k.soft {
        let q = a / k.soft;
        pr = (-q * q).exp();
    }
    if pr <= 0.0 {
        return;
    }
    let m = if a > 0.0 { smooth01(a / (k.rise[b] * k.colour_height)) } else { 0.0 };
    let w = (k.low.a + (k.top.a - k.low.a) * m) * c.light * pr;
    sum[0] += (k.low.r + (k.top.r - k.low.r) * m) * w;
    sum[1] += (k.low.g + (k.top.g - k.low.g) * m) * w;
    sum[2] += (k.low.b + (k.top.b - k.low.b) * m) * w;
}
pub(crate) unsafe extern "C" fn aurora_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, AU_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    let k = aurora_sky(v, &context, &area);
    let place = raster_place(&context, width, height);
    // Measured from the middle of the layer's box: the curtains stay put on
    // the layer however its raster is framed, and Fold Size and Rays stretch
    // them out of its middle.
    let (mid_x, mid_y) = (area.x + area.w * 0.5, area.y + area.h * 0.5);
    // Every curtain over every column first.
    let across = width as usize;
    let mut columns = vec![Column::default(); across * k.curtains];
    {
        let slots = Slots::new(&mut columns);
        for_rows(&context, width, #[inline(always)] |begin_at, end| {
            for x in begin_at..end {
                let u = (place.x + x) as f32 + 0.5 - mid_x;
                for b in 0..k.curtains {
                    // SAFETY: column x's entries, this worker's alone.
                    unsafe { *slots.at(b * across + x as usize) = aurora_column(&k, b, u) };
                }
            }
        });
    }
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let py = (place.y + y) as f32 + 0.5 - mid_y;
        for (x, q) in p.chunks_exact_mut(4).enumerate() {
            let mut sum = [0.0f32; 3];
            for b in 0..k.curtains {
                let c = &columns[b * across + x];
                aurora_add(&k, b, c, c.edge - py, &mut sum);
            }
            let l = [min(1.0, k.brightness * sum[0]), min(1.0, k.brightness * sum[1]), min(1.0, k.brightness * sum[2])];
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
    });
    0
}

pub(crate) static AURORA_PARAMETERS: Shared<[Parameter; 26]> = Shared([
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group(c"Curtains", false),
    number(c"curtains", c"Curtains", 1.0, 4.0, 3.0, 1.0, None, None),
    number(c"height", c"Height", -50.0, 150.0, 62.0, 0.5, Some(c" %"), None),
    number(c"spread", c"Spread", 0.0, 100.0, 9.0, 0.5, Some(c" %"), None),
    number(c"reach", c"Ray Height", 1.0, 200.0, 30.0, 0.5, Some(c" %"), None),
    number(c"folds", c"Folds", 0.0, 100.0, 8.0, 0.5, Some(c" %"), None),
    number(c"foldSize", c"Fold Size", 1.0, 400.0, 45.0, 1.0, Some(c" %"), None),
    number(c"drift", c"Drift", -5.0, 5.0, 0.05, 0.01, Some(c" /s"), None),
    number(c"breaks", c"Breaks", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Rays", false),
    number(c"rays", c"Rays", 1.0, 400.0, 60.0, 1.0, None, None),
    number(c"rayContrast", c"Ray Contrast", 0.0, 100.0, 55.0, 1.0, Some(c" %"), None),
    number(c"shimmer", c"Shimmer", -20.0, 20.0, 0.6, 0.05, Some(c" /s"), None),
    number(c"edge", c"Lower Edge", 0.0, 100.0, 4.0, 0.5, Some(c" px"), None),
    group_end(),
    group(c"Light", false),
    color(c"color", c"Colour", 0.2, 1.0, 0.55, 1.0),
    color(c"top", c"Top Colour", 0.65, 0.3, 1.0, 1.0),
    number(c"colourHeight", c"Colour Height", 1.0, 300.0, 70.0, 1.0, Some(c" %"), None),
    number(c"brightness", c"Brightness", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"pulse", c"Pulse", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    group_end(),
    choice(c"background", c"Background", c"Over the Layer\nOn Black\nAurora Only\nInside the Layer", 4, 0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static AURORA_HELP: Shared<[*const c_char; 26]> = Shared([
    c"Another sky: where the curtains fold, where their rays and gaps fall, how each breathes".as_ptr(),
    std::ptr::null(),
    c"How many curtains hang one above another, each higher, smaller and fainter".as_ptr(),
    c"How far down the box the lowest curtain's lower edge hangs, as a share of its height".as_ptr(),
    c"How much higher each next curtain hangs, as a share of the box's height".as_ptr(),
    c"How high the light rises above a curtain's lower edge before it thins to a third, as a share of the box's height".as_ptr(),
    c"How far each curtain's lower edge swings up and down as it folds, as a share of the box's height".as_ptr(),
    c"How wide a fold is, as a share of the box's width".as_ptr(),
    c"How many fold widths the curtains slide sideways a second; neighbouring curtains go opposite ways".as_ptr(),
    c"How dark the gaps along each curtain go".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many rays there are across the box's width".as_ptr(),
    c"How much the rays stand out from the even glow, and how much higher the bright ones reach".as_ptr(),
    c"How many rays' widths the rays slide along the curtains a second".as_ptr(),
    c"How soft the light's lower edge is, in layer pixels".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The colour along the curtains' lower edges".as_ptr(),
    c"The colour the light turns as it rises".as_ptr(),
    c"How high the light has turned all Top Colour, as a share of Ray Height".as_ptr(),
    c"How bright the aurora is".as_ptr(),
    c"How much each curtain slowly brightens and dims".as_ptr(),
    std::ptr::null(),
    c"What the aurora is laid on: the layer, screened over it; black; nothing; or nothing, but only inside the layer".as_ptr(),
    c"How much of the aurora's picture replaces the layer's".as_ptr(),
]);
pub(crate) const AURORA_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    "vec2 auNoise(float x,int line,uint seed,uint which){float c=floor(x),f=x-c;int i=int(c)+1048576;",
    "float a=popHashed(i,line,seed,which),b=popHashed(i+1,line,seed,which);",
    "return vec2(a+(b-a)*(f*f*(3.-2.*f)),(b-a)*6.*f*(1.-f));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[25]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=popBox(s);float sc=wavyScale>0.?wavyScale:1.,t=wavySeconds;",
    "uint seed=uint(max(0,popWhole(values[0])));int curtains=clamp(popWhole(values[1]),1,4);",
    "float hangs=clamp(values[2],-50.,150.)/100.,spread=clamp(values[3],0.,100.)/100.;",
    "float reach=clamp(values[4],1.,200.)/100.*box.w,folds=clamp(values[5],0.,100.)/100.*box.w;",
    "float foldSize=max(clamp(values[6],1.,400.)/100.*box.z,1.),breakSize=1.7*foldSize;",
    "float drift=clamp(values[7],-5.,5.),breaks=clamp(values[8],0.,100.)/100.;",
    "float raySize=max(box.z/clamp(values[9],1.,400.),1e-3),contrast=clamp(values[10],0.,100.)/100.;",
    "float shimmer=clamp(values[11],-20.,20.),soft=max(clamp(values[12],0.,100.)*sc,.5);",
    "vec4 low=popColour(13),top=popColour(17);",
    "float colourHeight=clamp(values[21],1.,300.)/100.,brightness=clamp(values[22],0.,400.)/100.;",
    "float pulse=clamp(values[23],0.,100.)/100.;int background=clamp(popWhole(values[24]),0,3);",
    "float octaveAt=.5*drift*t,shimmerAt=shimmer*t,u=p.x-(box.x+box.z*.5),down=p.y-(box.y+box.w*.5);vec3 sum=vec3(0.);",
    "for(int b=0;b<curtains;++b){float fb=float(b),shrink=1.-.15*fb,dir=b-b/2*2==1?-1.:1.;",
    "float base=box.w*(hangs-spread*fb-.5),fold=folds*shrink,rise=reach*shrink;",
    "float pul=1.+pulse*(2.*auNoise(t*.3+29.*popHashed(b,4,seed,66u),b,seed,64u).x-1.);",
    "float strength=pul/(1.+.45*fb),driftAt=dir*drift*(1.+.35*fb)*t,breakDrift=.5*dir*drift*t;",
    "float x=u/foldSize+driftAt+37.*popHashed(b,1,seed,66u);",
    "vec2 n1=auNoise(x,b,seed,60u),n2=auNoise(2.*x+13.7+octaveAt,b,seed,61u);",
    "float edge=base+fold*((n1.x+.5*n2.x-.75)/.75);",
    "float slope=fold*(n1.y+n2.y)/(.75*foldSize),bright=1.+.5*min(abs(slope),2.);",
    "float nr=auNoise(u/raySize+shimmerAt+53.*popHashed(b,2,seed,66u),b,seed,62u).x;",
    "float rayLight=1.-contrast+contrast*1.8*nr*nr,rx=max(rise*(1.-.5*contrast+contrast*nr),1e-3);",
    "float nb=auNoise(u/breakSize-breakDrift+71.*popHashed(b,3,seed,66u),b,seed,63u).x;",
    "float along=1.-breaks*popSmooth(1.5-2.5*nb),light=strength*bright*rayLight*along;",
    "float a=edge-down,pr=0.;if(a>=0.)pr=exp(-a/rx);else if(a>-6.*soft){float q=a/soft;pr=exp(-q*q);}",
    "float m=a>0.?popSmooth(a/(rise*colourHeight)):0.;vec4 cl=low+(top-low)*m;",
    "sum+=cl.rgb*(cl.a*light*pr);}",
    "vec4 pre=vec4(v.rgb*v.a,v.a);vec3 l=min(vec3(1.),brightness*sum);float most=max(l.r,max(l.g,l.b));vec4 lit;",
    "if(background==0){lit.rgb=pre.rgb+l*(1.-pre.rgb);lit.a=min(1.,max(max(pre.a,lit.r),max(lit.g,lit.b)));}",
    "else if(background==1)lit=vec4(l,1.);",
    "else{float inside=background==3?pre.a:1.;lit=vec4(l*inside,most*inside);}",
    "return popStraight(pre*(1.-amount)+lit*amount);}",
    "\0"
);
