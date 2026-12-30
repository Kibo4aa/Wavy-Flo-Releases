// ---- Neon Floor -----------------------------------------------------------------------
// The night of a retro synthwave video: a floor of glowing grid lines running
// off to a horizon and gliding toward the eye, a darkening sky and a striped sun.
use super::*;
use wavy_sdk::{toggle};

const NF_LINE: usize = 1;
const NF_COLUMNS: usize = NF_LINE + 4;
const NF_WIDTH: usize = NF_COLUMNS + 1;
const NF_GLOW: usize = NF_COLUMNS + 2;
const NF_SPEED: usize = NF_COLUMNS + 3;
const NF_FADE: usize = NF_COLUMNS + 4;
const NF_FLOOR: usize = NF_COLUMNS + 5;
const NF_SKY_TOP: usize = NF_FLOOR + 4;
const NF_SKY_LOW: usize = NF_SKY_TOP + 4;
const NF_SUN: usize = NF_SKY_LOW + 4;
const NF_SUN_SIZE: usize = NF_SUN + 1;
const NF_SUN_TOP: usize = NF_SUN + 2;
const NF_SUN_LOW: usize = NF_SUN_TOP + 4;
const NF_STRIPES: usize = NF_SUN_LOW + 4;
const NF_OPACITY: usize = NF_STRIPES + 1;

pub(crate) unsafe extern "C" fn floor_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), NF_OPACITY, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn floor_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), NF_SPEED, 1.0).abs() > 1e-6)
}
struct Look {
    area: Rect,
    horizon: f32,
    cx: f32,
    f: f32,
    depth: f32,
    cam: f32,
    scroll: f32,
    width: f32,
    glow: f32,
    fade: f32,
    sun: bool,
    sun_r: f32,
    sun_y: f32,
    stripes: f32,
    line: Colour,
    ground: Colour,
    sky_top: Colour,
    sky_low: Colour,
    sun_top: Colour,
    sun_low: Colour,
}
/// In floats, worked out in the order the card's shader works them.
fn floor_look(v: &[f32], context: &Context, width: i32, height: i32) -> Look {
    let area = box_of(context, width, height);
    let scale = scale_of(context) as f32;
    let horizon = area.y + area.h * clamp(value(v, 0, 55.0) / 100.0, 0.0, 1.0);
    // How far below the horizon the box's foot is, and how high the eye stands
    // over the floor, in cells: Columns of them across the foot.
    let depth = max(1.0, area.y + area.h - horizon);
    // How far the floor has glided, in rows, taken round to one.
    let travel = f64::from(value(v, NF_SPEED, 1.0)) * context.seconds;
    let sun_r = area.h * clamp(value(v, NF_SUN_SIZE, 22.0) / 100.0, 0.0, 2.0);
    Look {
        horizon,
        cx: area.x + area.w * 0.5,
        f: max(1.0, area.w * 0.5),
        depth,
        cam: depth * clamp(value(v, NF_COLUMNS, 16.0), 1.0, 200.0) / max(1.0, area.w),
        scroll: (travel - travel.floor()) as f32,
        width: clamp(value(v, NF_WIDTH, 2.0), 0.0, 50.0) * scale,
        glow: clamp(value(v, NF_GLOW, 60.0) / 100.0, 0.0, 3.0),
        fade: clamp(value(v, NF_FADE, 50.0) / 100.0, 0.0, 1.0),
        line: colour_at(v, NF_LINE, Colour { r: 1.0, g: 0.3, b: 0.9, a: 1.0 }),
        ground: colour_at(v, NF_FLOOR, Colour { r: 0.03, g: 0.0, b: 0.08, a: 1.0 }),
        sky_top: colour_at(v, NF_SKY_TOP, Colour { r: 0.02, g: 0.0, b: 0.07, a: 1.0 }),
        sky_low: colour_at(v, NF_SKY_LOW, Colour { r: 0.5, g: 0.06, b: 0.45, a: 1.0 }),
        sun: value(v, NF_SUN, 1.0) > 0.5,
        sun_r,
        sun_y: horizon - sun_r * 0.35,
        sun_top: colour_at(v, NF_SUN_TOP, Colour { r: 1.0, g: 0.87, b: 0.3, a: 1.0 }),
        sun_low: colour_at(v, NF_SUN_LOW, Colour { r: 1.0, g: 0.2, b: 0.55, a: 1.0 }),
        stripes: clamp(whole(v, NF_STRIPES, 6), 0, 40) as f32,
        area,
    }
}
/// One part laid over what is there by how much it covers, premultiplied.
fn over(pre: &mut [f32; 3], alpha: &mut f32, c: Colour, amount: f32) {
    let a = c.a * amount;
    pre[0] = c.r * a + pre[0] * (1.0 - a);
    pre[1] = c.g * a + pre[1] * (1.0 - a);
    pre[2] = c.b * a + pre[2] * (1.0 - a);
    *alpha = a + *alpha * (1.0 - a);
}
/// The picture at a point of the raster, straight colour and alpha.
#[inline(always)]
fn floor_at(k: &Look, px: f32, py: f32) -> Colour {
    let mut pre;
    let mut alpha;
    let dy = py - k.horizon;
    if dy <= 0.0 {
        // The sky, from its top to the horizon.
        let t = clamp((py - k.area.y) / max(k.horizon - k.area.y, 1.0), 0.0, 1.0).powf(1.5);
        let (top, low) = (k.sky_top, k.sky_low);
        pre = [
            top.r * top.a + (low.r * low.a - top.r * top.a) * t,
            top.g * top.a + (low.g * low.a - top.g * top.a) * t,
            top.b * top.a + (low.b * low.a - top.b * top.a) * t,
        ];
        alpha = top.a + (low.a - top.a) * t;
        if k.sun && k.sun_r > 0.0 {
            // The sun, sinking behind the horizon; its lower part cut by gaps
            // that widen down to the horizon.
            let (dx, sy) = (px - k.cx, py - k.sun_y);
            let r = (dx * dx + sy * sy).sqrt();
            let mut cover = clamp(k.sun_r - r + 0.5, 0.0, 1.0);
            if cover > 0.0 && k.stripes > 0.0 {
                let start = k.sun_y - 0.3 * k.sun_r;
                let span = max(1.0, k.horizon - start);
                let u = (py - start) / span;
                if u > 0.0 {
                    let period = span / k.stripes;
                    let at = u * k.stripes - (u * k.stripes).floor();
                    let from = 1.0 - min(0.9, 0.12 + 0.5 * u);
                    let inside = if at > from { min(at - from, 1.0 - at) * period } else { -min(from - at, at) * period };
                    cover *= 1.0 - clamp(inside + 0.5, 0.0, 1.0);
                }
            }
            let g = clamp((py - (k.sun_y - k.sun_r)) / (2.0 * k.sun_r), 0.0, 1.0);
            let sun = Colour {
                r: k.sun_top.r * (1.0 - g) + k.sun_low.r * g,
                g: k.sun_top.g * (1.0 - g) + k.sun_low.g * g,
                b: k.sun_top.b * (1.0 - g) + k.sun_low.b * g,
                a: k.sun_top.a * (1.0 - g) + k.sun_low.a * g,
            };
            if k.glow > 0.0 && r > k.sun_r {
                over(&mut pre, &mut alpha, sun, k.glow * 0.3 * (-(r - k.sun_r) / (0.3 * k.sun_r)).exp());
            }
            over(&mut pre, &mut alpha, sun, cover);
        }
    } else {
        // The floor, hazy toward the horizon.
        let haze = (1.0 - clamp(dy / (k.depth * 0.3), 0.0, 1.0)) * 0.6;
        let floor_pre = [k.ground.r * k.ground.a, k.ground.g * k.ground.a, k.ground.b * k.ground.a, k.ground.a];
        let sky_pre = [k.sky_low.r * k.sky_low.a, k.sky_low.g * k.sky_low.a, k.sky_low.b * k.sky_low.a, k.sky_low.a];
        pre = [0.0; 3];
        for c in 0..3 {
            pre[c] = floor_pre[c] + (sky_pre[c] - floor_pre[c]) * haze;
        }
        alpha = floor_pre[3] + (sky_pre[3] - floor_pre[3]) * haze;
        // Where on the floor, in cells: across, and away from the eye.
        let lean = (px - k.cx) / dy;
        let across = (px - k.cx) * k.cam / dy;
        let away = k.f * k.cam / dy + k.scroll;
        let grad_x = k.cam / dy * (1.0 + lean * lean).sqrt();
        let grad_z = k.f * k.cam / (dy * dy);
        let dist_x = (across - (across + 0.5).floor()).abs() / grad_x;
        let dist_z = (away - (away + 0.5).floor()).abs() / grad_z;
        // Lines as wide as Line Width at the box's foot, thinner further off;
        // under a pixel wide they fade, and where they crowd they go.
        let wpx = k.width * dy / k.depth;
        let drawn = max(wpx, 1.0) * 0.5 + 0.5;
        let thin = min(wpx, 1.0);
        let crowd_x = clamp((1.0 / grad_x - 2.0) * 0.25, 0.0, 1.0);
        let crowd_z = clamp((1.0 / grad_z - 2.0) * 0.25, 0.0, 1.0);
        let mut light = max(
            clamp(drawn - dist_x, 0.0, 1.0) * thin * crowd_x,
            clamp(drawn - dist_z, 0.0, 1.0) * thin * crowd_z,
        );
        if k.glow > 0.0 {
            let reach = 1.5 + 3.0 * wpx;
            light += (1.0 - light) * k.glow * 0.45 * max((-dist_x / reach).exp() * crowd_x, (-dist_z / reach).exp() * crowd_z);
        }
        let fog = 1.0 - (-min(dy / k.depth, 1.0) / (0.3 * k.fade + 1e-4)).exp();
        over(&mut pre, &mut alpha, k.line, min(1.0, light * fog));
    }
    // The horizon glowing.
    if k.glow > 0.0 {
        over(&mut pre, &mut alpha, k.line, k.glow * 0.5 * (-dy.abs() / (2.0 + k.area.h * 0.01)).exp());
    }
    if alpha > 0.0 {
        Colour { r: pre[0] / alpha, g: pre[1] / alpha, b: pre[2] / alpha, a: alpha }
    } else {
        Colour { r: 0.0, g: 0.0, b: 0.0, a: alpha }
    }
}
pub(crate) unsafe extern "C" fn floor_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let opacity = clamp(divided(v, NF_OPACITY, 100.0, 100.0), 0.0, 1.0);
    if opacity <= 0.0 {
        return 0;
    }
    let look = floor_look(v, &context, width, height);
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let py = (place.y + y) as f32 + 0.5;
        for (x, p) in p.chunks_exact_mut(4).enumerate() {
            if p[3] <= 0.0 {
                continue;
            }
            let picture = floor_at(&look, (place.x + x as i32) as f32 + 0.5, py);
            fill_with(p, 1.0, &picture, &picture, opacity);
        }
    });
    0
}

pub(crate) static FLOOR_PARAMETERS: Shared<[Parameter; 16]> = Shared([
    number(c"horizon", c"Horizon", 0.0, 100.0, 55.0, 0.5, Some(c" %"), None),
    color(c"lineColor", c"Grid Colour", 1.0, 0.3, 0.9, 1.0),
    number(c"columns", c"Columns", 1.0, 200.0, 16.0, 1.0, None, None),
    number(c"width", c"Line Width", 0.0, 50.0, 2.0, 0.1, Some(c" px"), None),
    number(c"glow", c"Glow", 0.0, 300.0, 60.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Speed", -50.0, 50.0, 1.0, 0.05, None, None),
    number(c"fade", c"Fade", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    color(c"floorColor", c"Floor Colour", 0.03, 0.0, 0.08, 1.0),
    color(c"skyTop", c"Sky Top", 0.02, 0.0, 0.07, 1.0),
    color(c"skyLow", c"Sky at Horizon", 0.5, 0.06, 0.45, 1.0),
    toggle(c"sun", c"Sun", true, None),
    number(c"sunSize", c"Sun Size", 0.0, 200.0, 22.0, 0.5, Some(c" %"), None),
    color(c"sunTop", c"Sun Top", 1.0, 0.87, 0.3, 1.0),
    color(c"sunLow", c"Sun Bottom", 1.0, 0.2, 0.55, 1.0),
    number(c"stripes", c"Sun Stripes", 0.0, 40.0, 6.0, 1.0, None, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static FLOOR_HELP: Shared<[*const c_char; 16]> = Shared([
    c"Where the horizon lies, from the top of the layer's box".as_ptr(),
    c"The colour the grid's lines glow, and the horizon".as_ptr(),
    c"How many cells across the box's foot: more makes the grid finer".as_ptr(),
    c"How wide the lines are at the box's foot, in layer pixels: they thin as they recede".as_ptr(),
    c"How much the lines, the horizon and the sun glow".as_ptr(),
    c"How fast the floor glides toward the eye, in rows a second: below nought it glides away".as_ptr(),
    c"How soon the lines fade into the haze toward the horizon".as_ptr(),
    c"The floor's colour between the lines".as_ptr(),
    c"The sky's colour at its top".as_ptr(),
    c"The sky's colour at the horizon, and the haze over the far floor".as_ptr(),
    c"Show the sun sinking behind the horizon".as_ptr(),
    c"How big the sun is: its radius, in percent of the box's height".as_ptr(),
    c"The sun's colour at its top".as_ptr(),
    c"The sun's colour at its foot".as_ptr(),
    c"How many gaps cut across the sun's lower part: 0 leaves it whole".as_ptr(),
    c"How much of the layer's own colour the scene replaces. A clear sky or floor colour cuts the layer away there, leaving the grid and the sun over what lies beneath".as_ptr(),
]);
pub(crate) const FLOOR_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    "vec4 nfOver(vec4 acc,vec4 c,float amount){float a=c.a*amount;return vec4(c.rgb*a+acc.rgb*(1.-a),a+acc.a*(1.-a));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float opacity=clamp(values[33]/100.,0.,1.);if(opacity<=0.||v.a<=0.)return v;",
    "vec4 box=popBox(s);float sc=wavyScale>0.?wavyScale:1.;",
    "float horizon=box.y+box.w*clamp(values[0]/100.,0.,1.),cx=box.x+box.z*.5,f=max(1.,box.z*.5);",
    "float depth=max(1.,box.y+box.w-horizon),cam=depth*clamp(values[5],1.,200.)/max(1.,box.z);",
    "float travel=values[8]*wavySeconds,scroll=travel-floor(travel);",
    "float width=clamp(values[6],0.,50.)*sc,glow=clamp(values[7]/100.,0.,3.),fade=clamp(values[9]/100.,0.,1.);",
    "vec4 line=popColour(1),ground=popColour(10),skyTop=popColour(14),skyLow=popColour(18);",
    "float dy=p.y-horizon;vec4 acc;",
    "if(dy<=0.){float t=pow(clamp((p.y-box.y)/max(horizon-box.y,1.),0.,1.),1.5);",
    "acc=vec4(skyTop.rgb*skyTop.a+(skyLow.rgb*skyLow.a-skyTop.rgb*skyTop.a)*t,skyTop.a+(skyLow.a-skyTop.a)*t);",
    "float sunR=box.w*clamp(values[23]/100.,0.,2.);",
    "if(values[22]>.5&&sunR>0.){float sunY=horizon-sunR*.35,dx=p.x-cx,sy=p.y-sunY,r=sqrt(dx*dx+sy*sy);",
    "float cover=clamp(sunR-r+.5,0.,1.),stripes=float(clamp(popWhole(values[32]),0,40));",
    "if(cover>0.&&stripes>0.){float start=sunY-.3*sunR,span=max(1.,horizon-start),u=(p.y-start)/span;",
    "if(u>0.){float period=span/stripes,at=u*stripes-floor(u*stripes),from=1.-min(.9,.12+.5*u);",
    "float inside=at>from?min(at-from,1.-at)*period:-min(from-at,at)*period;cover*=1.-clamp(inside+.5,0.,1.);}}",
    "float g=clamp((p.y-(sunY-sunR))/(2.*sunR),0.,1.);vec4 sun=popColour(24)*(1.-g)+popColour(28)*g;",
    "if(glow>0.&&r>sunR)acc=nfOver(acc,sun,glow*.3*exp(-(r-sunR)/(.3*sunR)));",
    "acc=nfOver(acc,sun,cover);}}",
    "else{float haze=(1.-clamp(dy/(depth*.3),0.,1.))*.6;",
    "vec4 floorPre=vec4(ground.rgb*ground.a,ground.a),skyPre=vec4(skyLow.rgb*skyLow.a,skyLow.a);",
    "acc=floorPre+(skyPre-floorPre)*haze;",
    "float lean=(p.x-cx)/dy,X=(p.x-cx)*cam/dy,Z=f*cam/dy+scroll;",
    "float gradX=cam/dy*sqrt(1.+lean*lean),gradZ=f*cam/(dy*dy);",
    "float distX=abs(X-floor(X+.5))/gradX,distZ=abs(Z-floor(Z+.5))/gradZ;",
    "float wpx=width*dy/depth,drawn=max(wpx,1.)*.5+.5,thin=min(wpx,1.);",
    "float crowdX=clamp((1./gradX-2.)*.25,0.,1.),crowdZ=clamp((1./gradZ-2.)*.25,0.,1.);",
    "float light=max(clamp(drawn-distX,0.,1.)*thin*crowdX,clamp(drawn-distZ,0.,1.)*thin*crowdZ);",
    "if(glow>0.){float reach=1.5+3.*wpx;",
    "light+=(1.-light)*glow*.45*max(exp(-distX/reach)*crowdX,exp(-distZ/reach)*crowdZ);}",
    "float fog=1.-exp(-min(dy/depth,1.)/(.3*fade+1e-4));acc=nfOver(acc,line,min(1.,light*fog));}",
    "if(glow>0.)acc=nfOver(acc,line,glow*.5*exp(-abs(dy)/(2.+box.w*.01)));",
    "vec4 pic=acc.a>0.?vec4(acc.rgb/acc.a,acc.a):vec4(0.);",
    "return popFill(v,1.,pic,pic,opacity);}",
    "\0"
);
