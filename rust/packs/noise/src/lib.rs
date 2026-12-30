//! Wavy-Noise.wfx: Noise, Turbulent Noise, Displacement Map, Wave Warp,
//! Ripple, Twirl, Bulge, Polar Coordinates, Chromatic Aberration, Shockwave,
//! Envelope Warp, Cells, Pixel Stretch, HLS Noise and Endless Spiral
//! (plugins/pack_noise.cpp, moved term for term). Held to the C++ pack's own
//! DLL, bit for bit, by `sh parity.sh Noise` (rust/wavy_parity).

use std::ffi::{c_char, c_void};
use std::sync::{Arc, Mutex};

use wavy_sdk::{each_row, each_run};
use wavy_sdk::noise::{any, run, whole as whole_of, Run, RUN};
use wavy_sdk::quick;
use wavy_sdk::{
    angle, choice, clamp, color, divided, export_effects, for_rows, lround, lround_f64, max, max_list, min, number, part_made, point,
    raster_place, reads_all, reads_itself, reads_like, runs, text, toggle, trunc_i32, value, values, Context, Effect, Parameter, Pixels, Scratch, Shared,
    Shared32, WFX_CONTROL_DIMMED, WFX_MOVES_ALONE, WFX_PER_PIXEL, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER,
};

/// A double to an int64 as MSVC converts one: past the range, or NaN, the lowest.
fn trunc_i64(v: f64) -> i64 {
    if v.is_nan() || v < -9223372036854775808.0 || v >= 9223372036854775808.0 {
        i64::MIN
    } else {
        v as i64
    }
}

// ---- Perlin noise ----------------------------------------------------------------
/// Improved Perlin noise in three dimensions: x and y across the picture, z as
/// time, so a field can drift without any two frames being unrelated.
struct Perlin3 {
    perm: [u8; 512],
}
#[derive(Clone, Copy)]
struct Slice {
    z_cell: i32,
    z: f32,
    w: f32,
}
impl Perlin3 {
    fn new(seed: u32) -> Perlin3 {
        let mut table = [0u8; 256];
        for (i, t) in table.iter_mut().enumerate() {
            *t = i as u8;
        }
        let mut state = seed.wrapping_mul(2654435761).wrapping_add(12345);
        for i in (1..256usize).rev() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            table.swap(i, ((state >> 8) % (i as u32 + 1)) as usize);
        }
        let mut perm = [0u8; 512];
        for (i, p) in perm.iter_mut().enumerate() {
            *p = table[i & 255];
        }
        Perlin3 { perm }
    }
    fn fade(t: f32) -> f32 {
        t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
    }
    fn grad(hash: i32, x: f32, y: f32, z: f32) -> f32 {
        let h = hash & 15;
        let u = if h < 8 { x } else { y };
        let v = if h < 4 {
            y
        } else if h == 12 || h == 14 {
            x
        } else {
            z
        };
        (if h & 1 != 0 { -u } else { u }) + (if h & 2 != 0 { -v } else { v })
    }
    #[inline(always)]
    fn slice(&self, z: f32) -> Slice {
        let floor_z = z.floor();
        let fraction = z - floor_z;
        Slice { z_cell: trunc_i32(floor_z) & 255, z: fraction, w: Self::fade(fraction) }
    }
    /// x and y are measured from the field's centre (the layer's middle), so
    /// lie either side of nought: floored, not truncated.
    #[inline(always)]
    fn noise(&self, x: f32, y: f32, s: &Slice) -> f32 {
        let p = &self.perm;
        let (cx, cy) = (trunc_i32(x.floor()), trunc_i32(y.floor()));
        let (x, y) = (x - cx as f32, y - cy as f32);
        let (u, v) = (Self::fade(x), Self::fade(y));
        let (xm, ym) = ((cx & 255) as usize, (cy & 255) as usize);
        let zc = s.z_cell as usize;
        let a = p[xm] as usize + ym;
        let aa = p[a] as usize + zc;
        let ab = p[a + 1] as usize + zc;
        let b = p[xm + 1] as usize + ym;
        let ba = p[b] as usize + zc;
        let bb = p[b + 1] as usize + zc;
        let (z, w) = (s.z, s.w);
        let lerp = |t: f32, a: f32, b: f32| a + t * (b - a);
        let g = |i: usize, x: f32, y: f32, z: f32| Self::grad(i32::from(p[i]), x, y, z);
        lerp(
            w,
            lerp(v, lerp(u, g(aa, x, y, z), g(ba, x - 1.0, y, z)), lerp(u, g(ab, x, y - 1.0, z), g(bb, x - 1.0, y - 1.0, z))),
            lerp(
                v,
                lerp(u, g(aa + 1, x, y, z - 1.0), g(ba + 1, x - 1.0, y, z - 1.0)),
                lerp(u, g(ab + 1, x, y - 1.0, z - 1.0), g(bb + 1, x - 1.0, y - 1.0, z - 1.0)),
            ),
        )
    }
}

/// A field of noise over the whole image, values 0..1.
struct NoiseField {
    value: Vec<f32>,
}
#[allow(clippy::too_many_arguments)]
fn fractal_field(
    context: &Context,
    width: i32,
    height: i32,
    cell: f64,
    octaves: i32,
    turbulent: bool,
    z: f64,
    seed: u32,
    contrast: f64,
    brightness: f64,
    centre: (f64, f64),
) -> NoiseField {
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    let mut field = NoiseField { value: vec![0.0; w * h] };
    if width <= 0 || height <= 0 {
        return field;
    }
    let cell = max(2.0, cell);
    let octaves = clamp(octaves, 1, 8);
    let mut used = 1;
    while used < octaves && cell / f64::from(1 << used) >= 2.0 {
        used += 1;
    }
    let mut norm = 0.0f32;
    {
        let mut amplitude = 1.0f32;
        for _ in 0..used {
            norm += amplitude;
            amplitude *= 0.5;
        }
    }
    let perlin = Perlin3::new(seed);
    let sum = Shared32(field.value.as_mut_ptr());
    let mut grid: Vec<f32> = Vec::new();
    let mut amplitude = 1.0f32;
    for o in 0..used {
        let wavelength = cell / f64::from(1 << o);
        let frequency = (1.0 / wavelength) as f32;
        let weight = amplitude;
        let z_slice = perlin.slice(z as f32 * (1.0 + 0.35 * o as f32));
        let step = clamp(int_of(wavelength / 4.0), 1, 8);
        // Measured from the centre: a larger Scale grows the noise out of the
        // layer's middle, as After Effects' does about its Offset Turbulence
        // (the C++ measured from the raster's corner).
        let (cx, cy) = (centre.0 as f32, centre.1 as f32);
        // At (u, v) from the centre.
        let sample = {
            #[inline(always)]
            |u: f32, v: f32| {
                let n = perlin.noise(u * frequency, v * frequency, &z_slice);
                weight * if turbulent { n.abs() } else { n }
            }
        };
        if step == 1 {
            for_rows(context, height, #[inline(always)] |begin, end| {
                for y in begin..end {
                    // SAFETY: row y of the field, this worker's alone.
                    let out = unsafe { std::slice::from_raw_parts_mut(sum.at(y as usize * w), w) };
                    for (x, value) in out.iter_mut().enumerate() {
                        *value += sample(x as f32 - cx, y as f32 - cy);
                    }
                }
            });
        } else {
            // A sample every `step` pixels, laid out from the centre as the noise
            // is (so it stays on the layer too), drawn between. Grid line g lies
            // g * step pixels from the centre; the first is the one at or before
            // the raster's first pixel, the last the one past its last.
            let inverse = 1.0 / step as f32;
            let first_line = {
                #[inline(always)]
                |c: f32| trunc_i32(((0.0 - c) * inverse).floor())
            };
            let last_line = {
                #[inline(always)]
                |n: i32, c: f32| trunc_i32((((n - 1) as f32 - c) * inverse).floor()) + 1
            };
            let (gx0, gy0) = (first_line(cx), first_line(cy));
            let gw = (last_line(width, cx) - gx0 + 1) as usize;
            let gh = last_line(height, cy) - gy0 + 1;
            grid.resize(gw * gh as usize, 0.0);
            let cells = Shared32(grid.as_mut_ptr());
            for_rows(context, gh, #[inline(always)] |begin, end| {
                for gy in begin..end {
                    // SAFETY: row gy of the grid, this worker's alone.
                    let out = unsafe { std::slice::from_raw_parts_mut(cells.at(gy as usize * gw), gw) };
                    for (gx, value) in out.iter_mut().enumerate() {
                        *value = sample(((gx0 + gx as i32) * step) as f32, ((gy0 + gy) * step) as f32);
                    }
                }
            });
            let grid = &grid;
            for_rows(context, height, #[inline(always)] |begin, end| {
                for y in begin..end {
                    let fy = (y as f32 - cy) * inverse;
                    let yf = fy.floor();
                    let y0 = trunc_i32(yf) - gy0;
                    let ty = fy - yf;
                    let row0 = &grid[y0 as usize * gw..][..gw];
                    let row1 = &grid[min(y0 + 1, gh - 1) as usize * gw..][..gw];
                    // SAFETY: row y of the field, this worker's alone.
                    let out = unsafe { std::slice::from_raw_parts_mut(sum.at(y as usize * w), w) };
                    for (x, value) in out.iter_mut().enumerate() {
                        let fx = (x as f32 - cx) * inverse;
                        let xf = fx.floor();
                        // The grid line at or before the pixel: gx0 or after it, as
                        // gx0 is that of the first pixel.
                        let x0 = (trunc_i32(xf) - gx0) as usize;
                        let tx = fx - xf;
                        // SAFETY: x0 + 1 <= the last pixel's line + 1 - gx0 = gw - 1.
                        let (a0, a1, b0, b1) =
                            unsafe { (*row0.get_unchecked(x0), *row0.get_unchecked(x0 + 1), *row1.get_unchecked(x0), *row1.get_unchecked(x0 + 1)) };
                        *value += (a0 * (1.0 - tx) + a1 * tx) * (1.0 - ty) + (b0 * (1.0 - tx) + b1 * tx) * ty;
                    }
                }
            });
        }
        amplitude *= 0.5;
    }
    let (scale_contrast, offset) = (contrast as f32, brightness as f32);
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the field, this worker's alone.
            let out = unsafe { std::slice::from_raw_parts_mut(sum.at(y as usize * w), w) };
            for value in out.iter_mut() {
                let mut v = *value / norm;
                v = if turbulent { min(1.0f32, v * 1.75) } else { v * 0.85 + 0.5 }; // perlin sits in about -.7..+.7
                *value = clamp((v - 0.5) * scale_contrast + 0.5 + offset, 0.0, 1.0);
            }
        }
    });
    field
}
/// int(double) as MSVC converts one.
fn int_of(v: f64) -> i32 {
    wavy_sdk::trunc_f64_i32(v)
}

/// The same field asked for again is not worked out again: dragging Amount,
/// Blend or a colour leaves the noise itself alone. Kept small.
#[derive(Clone, Copy, PartialEq)]
struct FieldKey {
    width: i32,
    height: i32,
    octaves: i32,
    cell: f64,
    turbulent: bool,
    z: f64,
    seed: u32,
    contrast: f64,
    brightness: f64,
    /// Where the noise grows from, in the raster's pixels: the layer's middle.
    centre: (f64, f64),
}
static FIELDS: Mutex<Vec<(FieldKey, Arc<NoiseField>)>> = Mutex::new(Vec::new());
fn cached_field(context: &Context, key: FieldKey) -> Arc<NoiseField> {
    {
        let mut entries = FIELDS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = entries.iter().position(|(k, _)| *k == key) {
            let entry = entries.remove(i);
            let hit = entry.1.clone();
            entries.push(entry);
            return hit;
        }
    }
    let made = Arc::new(fractal_field(
        context,
        key.width,
        key.height,
        key.cell,
        key.octaves,
        key.turbulent,
        key.z,
        key.seed,
        key.contrast,
        key.brightness,
        key.centre,
    ));
    let mut entries = FIELDS.lock().unwrap_or_else(|e| e.into_inner());
    entries.push((key, made.clone()));
    let mut total: usize = entries.iter().map(|(_, f)| f.value.len() * 4).sum();
    while entries.len() > 1 && (entries.len() > 6 || total > 160 << 20) {
        total -= entries[0].1.value.len() * 4;
        entries.remove(0);
    }
    made
}

/// How a generated colour meets the layer's own: 0 replaces it, then add,
/// multiply, overlay, screen. amount is how much of the result is used.
fn blend_channel(mode: i32, base: f32, over: f32, amount: f32) -> f32 {
    let result = match mode {
        1 => base + over,
        2 => base * over,
        3 => {
            if base < 0.5 {
                2.0 * base * over
            } else {
                1.0 - 2.0 * (1.0 - base) * (1.0 - over)
            }
        }
        4 => 1.0 - (1.0 - base) * (1.0 - over),
        _ => over,
    };
    clamp(base + (result - base) * amount, 0.0, 1.0)
}
fn hash_cell(seed: u32, gx: i32, gy: i32, channel: u32) -> u32 {
    let mut h = seed ^ (gx as u32).wrapping_mul(374761393) ^ (gy as u32).wrapping_mul(668265263) ^ channel.wrapping_mul(2246822519);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^= h >> 16;
    h
}
fn whole(v: &[f32], index: usize, fallback: i32) -> i32 {
    lround(value(v, index, fallback as f32))
}

/// What every process() shares: the context read, the depth checked.
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(v, n), context))
}

// The card's halves of the maths, the same sums in the same order.
macro_rules! distort_glsl {
    () => {
        concat!(
            "int noWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
            "vec4 noTexel(int x,int y,int edge){ivec2 sz=ivec2(sourceSize);",
            "if(edge==2){x-=sz.x*int(floor(float(x)/float(sz.x)));y-=sz.y*int(floor(float(y)/float(sz.y)));}",
            "else if(edge==1){x=clamp(x,0,sz.x-1);y=clamp(y,0,sz.y-1);}",
            "vec4 t=wavyPixel(ivec2(x,y));return vec4(t.rgb*t.a,t.a);}",
            "vec4 noDistort(vec2 at,int edge){vec2 q=at-.5;vec2 f=floor(q);ivec2 i=ivec2(f);vec2 t=q-f;",
            "return (noTexel(i.x,i.y,edge)*(1.-t.x)+noTexel(i.x+1,i.y,edge)*t.x)*(1.-t.y)+",
            "(noTexel(i.x,i.y+1,edge)*(1.-t.x)+noTexel(i.x+1,i.y+1,edge)*t.x)*t.y;}",
            "vec4 noStraight(vec4 d){return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}",
            "vec4 noBox(vec2 s){vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);return b;}",
            "vec2 noMiddle(vec2 s){vec4 b=noBox(s);return b.xy+b.zw*.5;}"
        )
    };
}
macro_rules! perlin_glsl {
    () => {
        concat!(
            "vec4 pnTables(vec2 p,vec2 s,uint seed,int count){int k=int(p.y)*int(s.x)+int(p.x);if(k>=256*count)return vec4(0.);",
            "uint state=(k<256?seed:seed+7919u)*2654435761u+12345u;int t[256];for(int j=0;j<256;++j)t[j]=j;",
            "for(int j=255;j>0;--j){state=state*1664525u+1013904223u;int r=int((state>>8u)%uint(j+1));int keep=t[j];t[j]=t[r];t[r]=keep;}",
            "return vec4(float(t[k&255]),0.,0.,1.);}",
            "int pnPerm(int table,int i){int k=table*256+(i&255),w=int(sourceSize.x);return int(wavyPixel(ivec2(k%w,k/w)).x+.5);}",
            "float pnFade(float t){return t*t*t*(t*(t*6.-15.)+10.);}",
            "float pnGrad(int hash,float x,float y,float z){int h=hash&15;float u=h<8?x:y,v=h<4?y:((h==12||h==14)?x:z);",
            "return ((h&1)!=0?-u:u)+((h&2)!=0?-v:v);}",
            "float pnLerp(float t,float a,float b){return a+t*(b-a);}",
            "float pnNoise(int table,float x,float y,int Z,float z,float w){int X=int(floor(x)),Y=int(floor(y));x-=float(X);y-=float(Y);",
            "float u=pnFade(x),v=pnFade(y);int Xm=X&255,Ym=Y&255;",
            "int A=pnPerm(table,Xm)+Ym,AA=pnPerm(table,A)+Z,AB=pnPerm(table,A+1)+Z,B=pnPerm(table,Xm+1)+Ym,",
            "BA=pnPerm(table,B)+Z,BB=pnPerm(table,B+1)+Z;",
            "return pnLerp(w,pnLerp(v,pnLerp(u,pnGrad(pnPerm(table,AA),x,y,z),pnGrad(pnPerm(table,BA),x-1.,y,z)),",
            "pnLerp(u,pnGrad(pnPerm(table,AB),x,y-1.,z),pnGrad(pnPerm(table,BB),x-1.,y-1.,z))),",
            "pnLerp(v,pnLerp(u,pnGrad(pnPerm(table,AA+1),x,y,z-1.),pnGrad(pnPerm(table,BA+1),x-1.,y,z-1.)),",
            "pnLerp(u,pnGrad(pnPerm(table,AB+1),x,y-1.,z-1.),pnGrad(pnPerm(table,BB+1),x-1.,y-1.,z-1.))));}",
            "float pnSample(int table,float px,float py,float f,int Z,float z,float w,bool turbulent,float weight){",
            "float n=pnNoise(table,px*f,py*f,Z,z,w);return weight*(turbulent?abs(n):n);}",
            "vec2 pnMiddle(vec2 s){vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);return b.xy+b.zw*.5;}",
            "float pnField(int table,vec2 at,vec2 c,float cell,int octaves,bool turbulent,float z,float contrast,float brightness){",
            "cell=max(2.,cell);octaves=clamp(octaves,1,8);int used=1;while(used<octaves&&cell/float(1<<used)>=2.)++used;",
            "float norm=0.,amp=1.;for(int o=0;o<used;++o){norm+=amp;amp*=.5;}float sum=0.;amp=1.;",
            "for(int o=0;o<used;++o){float wavelength=cell/float(1<<o),f=1./wavelength;",
            "float zz=z*(1.+.35*float(o)),fz=floor(zz),zf=zz-fz;int Z=int(fz)&255;float zw=pnFade(zf);",
            "int step=clamp(int(wavelength/4.),1,8);",
            "vec2 q=at-c;if(step==1)sum+=pnSample(table,q.x,q.y,f,Z,zf,zw,turbulent,amp);",
            "else{float inv=1./float(step),fx=q.x*inv,fy=q.y*inv,xf=floor(fx),yf=floor(fy);int x0=int(xf),y0=int(yf);float tx=fx-xf,ty=fy-yf;",
            "float g00=pnSample(table,float(x0*step),float(y0*step),f,Z,zf,zw,turbulent,amp),",
            "g10=pnSample(table,float((x0+1)*step),float(y0*step),f,Z,zf,zw,turbulent,amp),",
            "g01=pnSample(table,float(x0*step),float((y0+1)*step),f,Z,zf,zw,turbulent,amp),",
            "g11=pnSample(table,float((x0+1)*step),float((y0+1)*step),f,Z,zf,zw,turbulent,amp);",
            "sum+=(g00*(1.-tx)+g10*tx)*(1.-ty)+(g01*(1.-tx)+g11*tx)*ty;}",
            "amp*=.5;}",
            "float val=sum/norm;val=turbulent?min(1.,val*1.75):val*.85+.5;return clamp((val-.5)*contrast+.5+brightness,0.,1.);}",
            "float pnBlend(int mode,float base,float over,float amount){float r=over;if(mode==1)r=base+over;else if(mode==2)r=base*over;",
            "else if(mode==3)r=base<.5?2.*base*over:1.-2.*(1.-base)*(1.-over);else if(mode==4)r=1.-(1.-base)*(1.-over);",
            "return clamp(base+(r-base)*amount,0.,1.);}"
        )
    };
}

// ---- Noise -------------------------------------------------------------------
// White noise laid over the layer: one random value per cell, in grey or in
// colour. Static, or (Speed above zero) a fresh pattern that many times a
// second -- the flicker of a dead television.
unsafe extern "C" fn noise_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 0, 50.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn noise_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 4, 0.0) > 0.0)
}
unsafe extern "C" fn noise_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, 0, 50.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let cell = max(1, lround_f64(clamp(f64::from(value(v, 1, 1.0)), 0.5, 200.0) * context.scale));
    let colourful = clamp(divided(v, 2, 0.0, 100.0), 0.0, 1.0);
    let mode = clamp(whole(v, 3, 1), 0, 4);
    let speed = max(0.0, f64::from(value(v, 4, 0.0)));
    let seed = (whole(v, 5, 1) as u32)
        .wrapping_mul(2654435761)
        .wrapping_add((trunc_i64((context.seconds * speed).floor()) as u32).wrapping_mul(40503));
    // Cells counted from the layer's middle: the grain stays on the layer
    // whatever its raster, and a larger Size grows it from there (the C++
    // counted from the raster's corner).
    let (cx, cy) = middle_of(&context, width, height);
    let cell_of = |at: i32, middle: f64| int_of(((f64::from(at) + 0.5 - middle) / f64::from(cell)).floor());
    let columns: Vec<i32> = (0..width).map(|x| cell_of(x, cx)).collect();
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let gy = cell_of(y, cy);
        for (p, &gx) in row.chunks_exact_mut(4).zip(&columns) {
            if p[3] <= 0.0 {
                continue;
            }
            let grey = (hash_cell(seed, gx, gy, 0) & 0xffff) as f32 / 65535.0;
            for c in 0..3 {
                let nn = grey * (1.0 - colourful) + (hash_cell(seed, gx, gy, c as u32 + 1) & 0xffff) as f32 / 65535.0 * colourful;
                p[c] = blend_channel(mode, p[c], nn, amount);
            }
        }
    });
    0
}
static BLENDS: &std::ffi::CStr = c"Replace\nAdd\nMultiply\nOverlay\nScreen";
static NOISE_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"size", c"Size", 0.5, 200.0, 1.0, 0.5, Some(c" px"), None),
    number(c"colour", c"Colour", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"mode", c"Blend", BLENDS, 5, 1),
    number(c"speed", c"Speed (changes per second, 0 = still)", 0.0, 60.0, 0.0, 1.0, None, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
const NOISE_SHADER: &str = concat!(
    distort_glsl!(),
    perlin_glsl!(),
    "uint niHash(uint seed,int gx,int gy,uint c){uint h=seed^(uint(gx)*374761393u)^(uint(gy)*668265263u)^(c*2246822519u);",
    "h=(h^(h>>13u))*1274126177u;h^=h>>16u;return h;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float amount=clamp(values[0]/100.,0.,1.);if(amount<=0.||v.a<=0.)return v;",
    "int cell=max(1,noWhole(clamp(values[1],.5,200.)*wavyScale));float colourful=clamp(values[2]/100.,0.,1.);",
    "int mode=clamp(noWhole(values[3]),0,4);float x=wavySeconds*max(0.,values[4]);",
    "uint seed=uint(noWhole(values[5]))*2654435761u+uint(int(floor(x+max(1e-4,abs(x)*4e-7))))*40503u;",
    "vec2 g=floor((floor(p)+.5-noMiddle(s))/float(cell));int gx=int(g.x),gy=int(g.y);",
    "float grey=float(niHash(seed,gx,gy,0u)&0xffffu)/65535.;vec3 o;",
    "for(int c=0;c<3;++c){float nn=grey*(1.-colourful)+float(niHash(seed,gx,gy,uint(c)+1u)&0xffffu)/65535.*colourful;",
    "o[c]=pnBlend(mode,v[c],nn,amount);}",
    "return vec4(o,v.a);}\0"
);

// ---- Turbulent Noise ---------------------------------------------------------
// Fractal noise with a hand on every dial: clouds, smoke, water, energy.
const T_TYPE: usize = 0;
const T_SCALE: usize = 1;
const T_COMPLEXITY: usize = 2;
const T_CONTRAST: usize = 3;
const T_BRIGHTNESS: usize = 4;
const T_EVOLUTION: usize = 5;
const T_SPEED: usize = 6;
const T_SEED: usize = 7;
const T_DARK: usize = 8;
const T_LIGHT: usize = 12;
const T_MODE: usize = 16;
const T_AMOUNT: usize = 17;
unsafe extern "C" fn turbulent_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), T_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn turbulent_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), T_SPEED, 1.0) > 0.0)
}
unsafe extern "C" fn turbulent_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, T_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let turbulent = whole(v, T_TYPE, 0) == 1;
    let z = f64::from(value(v, T_EVOLUTION, 0.0)) + max(0.0, f64::from(value(v, T_SPEED, 1.0))) * context.seconds;
    let key = FieldKey {
        width,
        height,
        octaves: whole(v, T_COMPLEXITY, 4),
        cell: max(2.0, f64::from(value(v, T_SCALE, 200.0)) * context.scale),
        turbulent,
        z,
        seed: whole(v, T_SEED, 1) as u32,
        contrast: clamp(f64::from(value(v, T_CONTRAST, 100.0)), 0.0, 500.0) / 100.0,
        brightness: clamp(f64::from(value(v, T_BRIGHTNESS, 0.0)), -100.0, 100.0) / 100.0,
        centre: middle_of(&context, width, height),
    };
    let field = cached_field(&context, key);
    let d = [value(v, T_DARK, 0.0), value(v, T_DARK + 1, 0.0), value(v, T_DARK + 2, 0.0)];
    let b = [value(v, T_LIGHT, 1.0), value(v, T_LIGHT + 1, 1.0), value(v, T_LIGHT + 2, 1.0)];
    let mode = clamp(whole(v, T_MODE, 0), 0, 4);
    let w = width.max(0) as usize;
    let field = &field.value;
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let noise = &field[y as usize * w..][..w];
        for (p, &nn) in row.chunks_exact_mut(4).zip(noise) {
            if p[3] <= 0.0 {
                continue;
            }
            for c in 0..3 {
                p[c] = blend_channel(mode, p[c], d[c] + (b[c] - d[c]) * nn, amount);
            }
        }
    });
    0
}
/// The table needs the raster to hold it: a picture under 16 by 16 is left to process().
unsafe extern "C" fn turbulent_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if turbulent_inert(v, n) != 0 {
        return 1;
    }
    if i64::from(context.raster_width) * i64::from(context.raster_height) >= 256 {
        2
    } else {
        0
    }
}
static TURBULENT_PARAMETERS: Shared<[Parameter; 12]> = Shared([
    choice(c"type", c"Type", c"Fractal\nTurbulent", 2, 0),
    number(c"scale", c"Scale", 4.0, 4000.0, 200.0, 1.0, Some(c" px"), None),
    number(c"complexity", c"Complexity", 1.0, 8.0, 4.0, 1.0, None, None),
    number(c"contrast", c"Contrast", 0.0, 500.0, 100.0, 1.0, Some(c" %"), None),
    number(c"brightness", c"Brightness", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"evolution", c"Evolution", -1000.0, 1000.0, 0.0, 0.05, None, None),
    number(c"speed", c"Speed (0 = still)", 0.0, 20.0, 1.0, 0.05, None, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    color(c"dark", c"Dark", 0.0, 0.0, 0.0, 1.0),
    color(c"light", c"Light", 1.0, 1.0, 1.0, 1.0),
    choice(c"mode", c"Blend", BLENDS, 5, 0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
const TURBULENT_SHADER: &str = concat!(
    distort_glsl!(),
    perlin_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float amount=clamp(values[17]/100.,0.,1.);if(amount<=0.)return v;",
    "if(wavyPass==0)return pnTables(p,s,uint(noWhole(values[7])),1);",
    "vec4 o=wavyOriginal(ivec2(p));if(o.a<=0.)return o;",
    "float z=values[5]+max(0.,values[6])*wavySeconds;",
    "float nn=pnField(0,floor(p),pnMiddle(s),max(2.,values[1]*wavyScale),noWhole(values[2]),noWhole(values[0])==1,z,",
    "clamp(values[3],0.,500.)/100.,clamp(values[4],-100.,100.)/100.);",
    "int mode=clamp(noWhole(values[16]),0,4);vec3 d=vec3(values[8],values[9],values[10]),b=vec3(values[12],values[13],values[14]);",
    "vec3 r;for(int c=0;c<3;++c)r[c]=pnBlend(mode,o[c],d[c]+(b[c]-d[c])*nn,amount);return vec4(r,o.a);}\0"
);

// ---- moving pixels -------------------------------------------------------------------
/// The picture as it came, in a buffer kept from the last frame.
fn copy_of(pixels: Pixels, width: i32, height: i32, context: &Context) -> Scratch {
    let line = width as usize * 4;
    let mut kept = Scratch::new(line * height as usize);
    let copy = Shared32(kept.as_mut_ptr());
    let given = context.given();
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            for (from, to) in runs(given, y as usize, width as usize) {
                let (from, floats) = (from * 4, (to - from) * 4);
                // SAFETY: row y of the host's picture and of the copy, this worker's alone.
                unsafe { std::ptr::copy_nonoverlapping(pixels.row_ptr(y).add(from), copy.at(y as usize * line + from), floats) };
            }
        }
    });
    kept
}
/// The picture between pixels at (sx, sy) -- already taken back half a
/// pixel -- by its four neighbours, into `d`.
#[inline(always)]
fn bilinear(source: &[f32], width: i32, height: i32, edge: i32, sx: f32, sy: f32, d: &mut [f32; 4]) {
    let (x0, y0) = (trunc_i32(sx.floor()), trunc_i32(sy.floor()));
    let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
    if x0 >= 0 && y0 >= 0 && x0.wrapping_add(1) < width && y0.wrapping_add(1) < height && source.len() >= width as usize * height as usize * 4
    {
        let w = width as usize;
        let at0 = (y0 as usize * w + x0 as usize) * 4;
        let at1 = ((y0 as usize + 1) * w + x0 as usize) * 4;
        // SAFETY: x0 + 1 and y0 + 1 lie inside the picture, which the
        // source holds whole: two pixels of each row from x0 on are there.
        let (r0, r1) = unsafe { (&*(source.as_ptr().add(at0) as *const [f32; 8]), &*(source.as_ptr().add(at1) as *const [f32; 8])) };
        let (w00, w10, w01, w11) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy);
        for c in 0..4 {
            d[c] = r0[c] * w00 + r0[4 + c] * w10 + r1[c] * w01 + r1[4 + c] * w11;
        }
        return;
    }
    bilinear_at_edge(source, width, height, edge, x0, y0, fx, fy, d);
}
/// bilinear() where a neighbour lies beyond the picture: Edges say what is there.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn bilinear_at_edge(source: &[f32], width: i32, height: i32, edge: i32, x0: i32, y0: i32, fx: f32, fy: f32, d: &mut [f32; 4]) {
    // (As `texel` has it: which column and row is shown, below 0 for none.)
    let shown = |at: i32, size: i32| match edge {
        _ if at >= 0 && at < size => at,
        2 => (at % size + size) % size,
        1 => clamp(at, 0, size - 1),
        _ => -1,
    };
    let across = [shown(x0, width), shown(x0.wrapping_add(1), width)];
    let four = |y: i32| {
        let y = shown(y, height);
        across.map(|x| if x < 0 || y < 0 { &[0.0; 4] } else { source[(y as usize * width as usize + x as usize) * 4..].first_chunk::<4>().unwrap_or(&[0.0; 4]) })
    };
    let ([a, b], [e, f]) = (four(y0), four(y0.wrapping_add(1)));
    for c in 0..4 {
        d[c] = (a[c] * (1.0 - fx) + b[c] * fx) * (1.0 - fy) + (e[c] * (1.0 - fx) + f[c] * fx) * fy;
    }
}
/// bilinear() at each place of a run: several of them worked out at once where
/// all lie inside the picture, one by one where Edges have a say.
#[inline(always)]
fn read_run(source: &[f32], width: i32, height: i32, edge: i32, sx: &Run, sy: &Run, out: &mut [[f32; 4]]) {
    let (right, bottom) = ((width - 1) as f32, (height - 1) as f32);
    let beyond = any(|i| !((sx[i] >= 0.0) & (sx[i] < right) & (sy[i] >= 0.0) & (sy[i] < bottom)));
    if beyond || source.len() < width as usize * height as usize * 4 {
        for ((d, &sx), &sy) in out.iter_mut().zip(sx).zip(sy) {
            bilinear(source, width, height, edge, sx, sy, d);
        }
        return;
    }
    let mut at = [0i32; RUN];
    let mut weights = [[0.0f32; RUN]; 4];
    for i in 0..RUN {
        let (x0, y0) = (sx[i].floor(), sy[i].floor());
        let (fx, fy) = (sx[i] - x0, sy[i] - y0);
        at[i] = whole_of(y0).wrapping_mul(width).wrapping_add(whole_of(x0));
        weights[0][i] = (1.0 - fx) * (1.0 - fy);
        weights[1][i] = fx * (1.0 - fy);
        weights[2][i] = (1.0 - fx) * fy;
        weights[3][i] = fx * fy;
    }
    for (i, d) in out.iter_mut().enumerate() {
        // SAFETY: the pixel, the one beside it and the two below them are inside
        // the picture, which the source holds whole.
        let (r0, r1) = unsafe {
            let at = source.as_ptr().add(at[i] as u32 as usize * 4);
            (&*(at as *const [f32; 8]), &*(at.add(width as usize * 4) as *const [f32; 8]))
        };
        for c in 0..4 {
            d[c] = r0[c] * weights[0][i] + r0[4 + c] * weights[1][i] + r1[c] * weights[2][i] + r1[4 + c] * weights[3][i];
        }
    }
}
/// Every pixel of the result read from somewhere else in the picture, between
/// pixels by its four neighbours: `from(px, py, sx, sy)` says where, for a run of
/// pixels whose middles are `px` across and `py` down. It finds in `sx` and `sy`
/// the pixels' own places, and leaves there those they show.
#[allow(clippy::too_many_arguments)]
fn distort<F: Fn(&Run, f32, &mut Run, &mut Run) + Sync>(
    pixels: Pixels,
    width: i32,
    height: i32,
    edge: i32,
    context: &Context,
    from: F,
) {
    sample_rows(pixels, width, height, edge, context, #[inline(always)] |x, y, sx, sy| {
        let px = run(|i| (x + i as i32) as f32 + 0.5);
        let py = y as f32 + 0.5;
        (*sx, *sy) = (px, [py; RUN]);
        from(&px, py, sx, sy);
        for i in 0..RUN {
            sx[i] -= 0.5;
            sy[i] -= 0.5;
        }
    });
}
/// Each pixel read from the picture as it came at a place already taken back half
/// a pixel, between pixels: `place(x, y, sx, sy)` works them out for a run of
/// pixels from (x, y) on, several at once -- it may be asked for some past the
/// row's end -- and then they are read. Pixels that show themselves stay as they are.
fn sample_rows<F: Fn(i32, i32, &mut Run, &mut Run) + Sync>(pixels: Pixels, width: i32, height: i32, edge: i32, context: &Context, place: F) {
    let kept = copy_of(pixels, width, height, context);
    let source = kept.as_slice();
    each_run(pixels, width, height, context, #[inline(always)] |y, first, row| {
        for (block, out) in row.chunks_mut(RUN * 4).enumerate() {
            let x = first + (block * RUN) as i32;
            let (own_x, own_y) = (run(|i| (x + i as i32) as f32), y as f32);
            let (mut sx, mut sy) = (own_x, [own_y; RUN]);
            place(x, y, &mut sx, &mut sy);
            if any(|i| (sx[i] != own_x[i]) | (sy[i] != own_y)) {
                read_run(source, width, height, edge, &sx, &sy, out.as_chunks_mut::<4>().0);
            }
        }
    });
}
#[derive(Clone, Copy)]
struct Centre {
    x: f32,
    y: f32,
}
fn box_or_raster(context: &Context, width: i32, height: i32) -> (f64, f64, f64, f64) {
    let (bx, by, bw, bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        return (0.0, 0.0, f64::from(width), f64::from(height));
    }
    (bx, by, bw, bh)
}
/// The middle of the layer's box in the raster's pixels (of the raster where
/// there is no box): where a noise field grows from.
fn middle_of(context: &Context, width: i32, height: i32) -> (f64, f64) {
    let (bx, by, bw, bh) = box_or_raster(context, width, height);
    (bx + bw / 2.0, by + bh / 2.0)
}
fn centre_of(context: &Context, width: i32, height: i32, cx_percent: f32, cy_percent: f32) -> Centre {
    let (bx, by, bw, bh) = box_or_raster(context, width, height);
    Centre {
        x: (bx + bw * clamp(f64::from(cx_percent), -100.0, 200.0) / 100.0) as f32,
        y: (by + bh * clamp(f64::from(cy_percent), -100.0, 200.0) / 100.0) as f32,
    }
}
/// A radius of 0: half the box's shorter side.
fn radius_of(context: &Context, width: i32, height: i32, value: f32) -> f32 {
    let radius = (max(0.0, f64::from(value)) * context.scale) as f32;
    if radius > 0.0 {
        return radius;
    }
    let (mut bw, mut bh) = (context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bw = f64::from(width);
        bh = f64::from(height);
    }
    (min(bw, bh) / 2.0) as f32
}

// ---- Displacement Map --------------------------------------------------------
// Pushes the layer's pixels around by a noise map: heat haze, water, a picture
// shaken apart. The two directions read independent fields.
unsafe extern "C" fn displace_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        clamp(f64::from(value(v, 0, 20.0)), -1000.0, 1000.0) == 0.0 && clamp(f64::from(value(v, 1, 20.0)), -1000.0, 1000.0) == 0.0,
    )
}
unsafe extern "C" fn displace_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 5, 1.0) > 0.0)
}
unsafe extern "C" fn displace_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let amount = min(max(f64::from(value(v, 0, 20.0)).abs(), f64::from(value(v, 1, 20.0)).abs()), 1000.0);
    if amount > 0.0 {
        (amount / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// How far a push reads from the pixel it makes: as far as it pushes -- but
/// where its Edges wrap round, which is round the whole picture, anywhere.
fn pushed_from(v: &[f32], edges: usize, fallback: i32, far: f64) -> f64 {
    if clamp(whole(v, edges, fallback), 0, 2) == 2 && far > 0.0 {
        f64::INFINITY
    } else {
        far
    }
}
unsafe extern "C" fn displace_reads(v: *const f32, n: i32, scale: f64, _: *const Context) -> f64 {
    pushed_from(values(v, n), 7, 0, displace_reach(v, n, scale))
}
unsafe extern "C" fn displace_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let horizontal = (clamp(f64::from(value(v, 0, 20.0)), -1000.0, 1000.0) * context.scale) as f32;
    let vertical = (clamp(f64::from(value(v, 1, 20.0)), -1000.0, 1000.0) * context.scale) as f32;
    if (horizontal == 0.0 && vertical == 0.0) || width <= 0 || height <= 0 {
        return 0;
    }
    let z = f64::from(value(v, 4, 0.0)) + max(0.0, f64::from(value(v, 5, 1.0))) * context.seconds;
    let cell = max(2.0, f64::from(value(v, 2, 120.0)) * context.scale);
    let octaves = whole(v, 3, 2);
    let seed = whole(v, 6, 1) as u32;
    let edge = clamp(whole(v, 7, 0), 0, 2);
    let centre = middle_of(&context, width, height);
    let key = |seed: u32| FieldKey { width, height, octaves, cell, turbulent: false, z, seed, contrast: 1.6, brightness: 0.0, centre };
    let fx = cached_field(&context, key(seed));
    let fy = cached_field(&context, key(seed.wrapping_add(7919)));
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    let (fx, fy) = (&fx.value, &fy.value);
    sample_rows(rows, width, height, edge, &context, #[inline(always)] |x, y, sx, sy| {
        let row = y as usize * w;
        let run = row + x as usize..row + min(w, x as usize + RUN);
        for ((sx, sy), (mx, my)) in sx.iter_mut().zip(sy).zip(fx[run.clone()].iter().zip(&fy[run])) {
            *sx += (mx - 0.5) * 2.0 * horizontal;
            *sy += (my - 0.5) * 2.0 * vertical;
        }
    });
    0
}
static DISPLACE_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    number(c"horizontal", c"Horizontal", -1000.0, 1000.0, 20.0, 1.0, Some(c" px"), None),
    number(c"vertical", c"Vertical", -1000.0, 1000.0, 20.0, 1.0, Some(c" px"), None),
    number(c"scale", c"Map Scale", 4.0, 4000.0, 120.0, 1.0, Some(c" px"), None),
    number(c"complexity", c"Map Complexity", 1.0, 8.0, 2.0, 1.0, None, None),
    number(c"evolution", c"Evolution", -1000.0, 1000.0, 0.0, 0.05, None, None),
    number(c"speed", c"Speed (0 = still)", 0.0, 20.0, 1.0, 0.05, None, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    choice(c"edge", c"Edges", c"Transparent\nClamp\nWrap", 3, 0),
]);
unsafe extern "C" fn displace_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if displace_inert(v, n) != 0 {
        return 1;
    }
    if i64::from(context.raster_width) * i64::from(context.raster_height) >= 512 {
        2
    } else {
        0
    }
}
const DISPLACE_SHADER: &str = concat!(
    distort_glsl!(),
    perlin_glsl!(),
    "vec4 dmTexel(int x,int y,int edge){ivec2 sz=textureSize(wavyOriginalTexture,0);",
    "if(edge==2){x-=sz.x*int(floor((float(x)+.5)/float(sz.x)));y-=sz.y*int(floor((float(y)+.5)/float(sz.y)));}",
    "else if(edge==1){x=clamp(x,0,sz.x-1);y=clamp(y,0,sz.y-1);}",
    "vec4 t=wavyOriginal(ivec2(x,y));return vec4(t.rgb*t.a,t.a);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float horizontal=clamp(values[0],-1000.,1000.)*wavyScale,vertical=clamp(values[1],-1000.,1000.)*wavyScale;",
    "if(horizontal==0.&&vertical==0.)return v.a>0.?v:vec4(0.);",
    "if(wavyPass==0)return pnTables(p,s,uint(noWhole(values[6])),2);",
    "float z=values[4]+max(0.,values[5])*wavySeconds,cell=max(2.,values[2]*wavyScale);int octaves=noWhole(values[3]);",
    "vec2 at=floor(p),c=pnMiddle(s);float fx=pnField(0,at,c,cell,octaves,false,z,1.6,0.),fy=pnField(1,at,c,cell,octaves,false,z,1.6,0.);",
    "float sx=at.x+(fx-.5)*2.*horizontal,sy=at.y+(fy-.5)*2.*vertical;int edge=clamp(noWhole(values[7]),0,2);",
    "int x0=int(floor(sx)),y0=int(floor(sy));float tx=sx-float(x0),ty=sy-float(y0);",
    "vec4 d=(dmTexel(x0,y0,edge)*(1.-tx)+dmTexel(x0+1,y0,edge)*tx)*(1.-ty)+(dmTexel(x0,y0+1,edge)*(1.-tx)+dmTexel(x0+1,y0+1,edge)*tx)*ty;",
    "return noStraight(d);}\0"
);

// ---- Wave Warp -----------------------------------------------------------------------
unsafe extern "C" fn wave_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(f64::from(value(values(v, n), 1, 10.0)), -2000.0, 2000.0).abs() < 1e-6)
}
unsafe extern "C" fn wave_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 4, 1.0).abs() > 1e-6)
}
unsafe extern "C" fn wave_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let height = clamp(f64::from(value(values(v, n), 1, 10.0)), -2000.0, 2000.0).abs();
    if height > 0.0 {
        (height / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
unsafe extern "C" fn wave_reads(v: *const f32, n: i32, scale: f64, _: *const Context) -> f64 {
    pushed_from(values(v, n), 6, 0, wave_reach(v, n, scale))
}
#[inline(always)]
fn wave_shape(kind: i32, s: &Run) -> Run {
    match kind {
        1 => s.map(|s| s.sin().asin() * 0.63661977), // triangle
        2 => run(|i| clamp(quick::sin_cos_f32(s[i]).0 * 6.0, -1.0, 1.0)), // square, its steps a little rounded
        3 => run(|i| {
            // sawtooth
            let t = s[i] * 0.15915494;
            2.0 * (t - t.floor()) - 1.0
        }),
        _ => run(|i| quick::sin_cos_f32(s[i]).0), // sine
    }
}
unsafe extern "C" fn wave_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amplitude = (clamp(f64::from(value(v, 1, 10.0)), -2000.0, 2000.0) * context.scale) as f32;
    if amplitude.abs() < 1e-6 || width <= 0 || height <= 0 {
        return 0;
    }
    let kind = clamp(whole(v, 0, 0), 0, 3);
    let length = max(1.0, clamp(f64::from(value(v, 2, 40.0)), 1.0, 20000.0) * context.scale);
    let direction = f64::from(value(v, 3, 90.0)) * std::f64::consts::PI / 180.0;
    let (tx, ty) = (direction.sin() as f32, (-direction.cos()) as f32); // along the wave
    let (nx, ny) = (direction.cos() as f32, direction.sin() as f32); // across it
    let turns = f64::from(value(v, 5, 0.0)) / 360.0 + f64::from(value(v, 4, 1.0)) * context.seconds;
    let phase = ((turns - turns.floor()) * 6.283185307179586) as f32;
    let per_pixel = (6.283185307179586 / length) as f32;
    let edge = clamp(whole(v, 6, 0), 0, 2);
    // Measured from the layer's middle: Wave Width and Direction grow and turn
    // the wave about there, and it stays on the layer whatever its raster's
    // margin (the C++ measured from the raster's corner, so a taller wave,
    // reaching further, shifted it).
    let (cx, cy) = middle_of(&context, width, height);
    let (cx, cy) = (cx as f32, cy as f32);
    let rows = Pixels::new(pixels, stride);
    distort(rows, width, height, edge, &context, #[inline(always)] |px, py, sx, sy| {
        let shape = wave_shape(kind, &run(|i| ((px[i] - cx) * tx + (py - cy) * ty) * per_pixel + phase));
        for i in 0..RUN {
            let shift = amplitude * shape[i];
            sx[i] = px[i] - nx * shift;
            sy[i] = py - ny * shift;
        }
    });
    0
}
static WAVE_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    choice(c"type", c"Wave Type", c"Sine\nTriangle\nSquare\nSawtooth", 4, 0),
    number(c"height", c"Wave Height", -2000.0, 2000.0, 10.0, 0.5, Some(c" px"), None),
    number(c"width", c"Wave Width", 1.0, 20000.0, 40.0, 1.0, Some(c" px"), None),
    number(c"direction", c"Direction", -3600.0, 3600.0, 90.0, 1.0, Some(c"\u{b0}"), None),
    number(c"speed", c"Wave Speed", -60.0, 60.0, 1.0, 0.05, Some(c" /s"), None),
    number(c"phase", c"Phase", -36000.0, 36000.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    choice(c"edge", c"Edges", c"Transparent\nClamp\nWrap", 3, 0),
]);
static WAVE_HELP: Shared<[*const c_char; 7]> = Shared([
    c"The shape of the wave".as_ptr(),
    c"How far the wave moves a pixel, in layer pixels".as_ptr(),
    c"The length of one wave, in layer pixels".as_ptr(),
    c"Which way the wave runs: 0 up, 90 to the right".as_ptr(),
    c"How many waves pass a point each second (0 holds it still)".as_ptr(),
    c"Where along its length the wave starts".as_ptr(),
    c"What shows where the wave pulls in from beyond the layer".as_ptr(),
]);
const WAVE_SHADER: &str = concat!(
    distort_glsl!(),
    "float waShape(int type,float s){",
    "if(type==1)return asin(sin(s))*.63661977;if(type==2)return clamp(sin(s)*6.,-1.,1.);",
    "if(type==3){float t=s*.15915494;return 2.*(t-floor(t))-1.;}return sin(s);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amplitude=clamp(values[1],-2000.,2000.)*wavyScale;if(abs(amplitude)<1e-6)return v;",
    "int type=clamp(noWhole(values[0]),0,3);float len=max(1.,clamp(values[2],1.,20000.)*wavyScale);",
    "float direction=mod(values[3],360.)*3.14159265358979/180.;",
    "float tx=sin(direction),ty=-cos(direction),nx=cos(direction),ny=sin(direction);",
    "float turns=values[5]/360.+values[4]*wavySeconds;float phase=(turns-floor(turns))*6.283185307;",
    "float perPixel=6.283185307/len;int edge=clamp(noWhole(values[6]),0,2);",
    "vec2 c=noMiddle(s);float shift=amplitude*waShape(type,((p.x-c.x)*tx+(p.y-c.y)*ty)*perPixel+phase);",
    "return noStraight(noDistort(vec2(p.x-nx*shift,p.y-ny*shift),edge));}\0"
);

// ---- Ripple ----------------------------------------------------------------------------
unsafe extern "C" fn ripple_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(f64::from(value(values(v, n), 0, 8.0)), -1000.0, 1000.0).abs() < 1e-6)
}
unsafe extern "C" fn ripple_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 2, 1.0).abs() > 1e-6)
}
unsafe extern "C" fn ripple_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let amplitude = clamp(f64::from(value(values(v, n), 0, 8.0)), -1000.0, 1000.0).abs();
    if amplitude > 0.0 {
        (amplitude / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
unsafe extern "C" fn ripple_reads(v: *const f32, n: i32, scale: f64, _: *const Context) -> f64 {
    pushed_from(values(v, n), 7, 1, ripple_reach(v, n, scale))
}
unsafe extern "C" fn ripple_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amplitude = (clamp(f64::from(value(v, 0, 8.0)), -1000.0, 1000.0) * context.scale) as f32;
    if amplitude.abs() < 1e-6 || width <= 0 || height <= 0 {
        return 0;
    }
    let wavelength = max(1.0, clamp(f64::from(value(v, 1, 60.0)), 1.0, 20000.0) * context.scale) as f32;
    let radius = (max(0.0, f64::from(value(v, 5, 0.0))) * context.scale) as f32;
    let turns = f64::from(value(v, 6, 0.0)) / 360.0 - f64::from(value(v, 2, 1.0)) * context.seconds;
    let phase = ((turns - turns.floor()) * 6.283185307179586) as f32;
    let c = centre_of(&context, width, height, value(v, 3, 50.0), value(v, 4, 50.0));
    let edge = clamp(whole(v, 7, 1), 0, 2);
    let tau = 6.28318531f32;
    distort(Pixels::new(pixels, stride), width, height, edge, &context, #[inline(always)] |px, py, sx, sy| {
        let dy = py - c.y;
        for i in 0..RUN {
            let dx = px[i] - c.x;
            let r = (dx * dx + dy * dy).sqrt();
            let mut shift = amplitude * quick::sin_cos_f32(r / wavelength * tau + phase).0;
            let t = clamp(1.0 - r / radius, 0.0, 1.0);
            shift *= if radius > 0.0 { t * t * (3.0 - 2.0 * t) } else { 1.0 };
            // Calm at the very middle, growing over the first ring.
            let t = clamp(r / wavelength, 0.0, 1.0);
            shift *= t * t * (3.0 - 2.0 * t);
            let (x, y) = (px[i] - dx / r * shift, py - dy / r * shift);
            sx[i] = if r > 1e-4 { x } else { px[i] };
            sy[i] = if r > 1e-4 { y } else { py };
        }
    });
    0
}
static RIPPLE_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    number(c"amplitude", c"Amplitude", -1000.0, 1000.0, 8.0, 0.5, Some(c" px"), None),
    number(c"wavelength", c"Wavelength", 1.0, 20000.0, 60.0, 1.0, Some(c" px"), None),
    number(c"speed", c"Speed", -60.0, 60.0, 1.0, 0.05, Some(c" /s"), None),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"radius", c"Radius (0 = all)", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"phase", c"Phase", -36000.0, 36000.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    choice(c"edge", c"Edges", c"Transparent\nClamp\nWrap", 3, 1),
]);
static RIPPLE_HELP: Shared<[*const c_char; 8]> = Shared([
    c"How far a ring moves a pixel, in layer pixels".as_ptr(),
    c"The distance from one ring to the next".as_ptr(),
    c"How many rings leave the middle each second".as_ptr(),
    c"Where the rings start, across the layer".as_ptr(),
    c"Where the rings start, down the layer".as_ptr(),
    c"Where the rings have faded away (0 reaches everywhere)".as_ptr(),
    c"Where along its length the first ring is".as_ptr(),
    c"What shows where a ring pulls in from beyond the layer".as_ptr(),
]);
const RIPPLE_SHADER: &str = concat!(
    distort_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amplitude=clamp(values[0],-1000.,1000.)*wavyScale;if(abs(amplitude)<1e-6)return v;",
    "float wavelength=max(1.,clamp(values[1],1.,20000.)*wavyScale);float radius=max(0.,values[5])*wavyScale;",
    "float turns=values[6]/360.-values[2]*wavySeconds;float phase=(turns-floor(turns))*6.283185307;",
    "vec4 b=noBox(s);vec2 c=vec2(b.x+b.z*clamp(values[3],-100.,200.)/100.,b.y+b.w*clamp(values[4],-100.,200.)/100.);",
    "int edge=clamp(noWhole(values[7]),0,2);float tau=6.28318531;",
    "vec2 d=p-c;float r=sqrt(d.x*d.x+d.y*d.y);float shift=amplitude*sin(r/wavelength*tau+phase);",
    "if(radius>0.){float t=clamp(1.-r/radius,0.,1.);shift*=t*t*(3.-2.*t);}",
    "{float t=clamp(r/wavelength,0.,1.);shift*=t*t*(3.-2.*t);}",
    "vec2 at=r>1e-4?p-d/r*shift:p;return noStraight(noDistort(at,edge));}\0"
);

// ---- Twirl --------------------------------------------------------------------------------
unsafe extern "C" fn twirl_inert(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 0, 90.0).abs() < 1e-6)
}
/// The same however large the picture is, but where it turns so many times about that its
/// arms are finer than a pixel of a small one; what it turns past the picture is cut off
/// there.
unsafe extern "C" fn twirl_any_size(v: *const f32, n: i32) -> i32 {
    if value(values(v, n), 0, 90.0).abs() <= 1080.0 { wavy_sdk::WFX_ALIKE_INSIDE } else { 0 }
}
/// A point as far out as it goes is turned to one this far from it: asked ring
/// by ring, each as far out as its outer edge and turned as much as its inner.
unsafe extern "C" fn twirl_reads(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    const RINGS: i32 = 64;
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let v = values(v, n);
    let angle = (f64::from(value(v, 0, 90.0)) * std::f64::consts::PI / 180.0).abs();
    let radius = f64::from(radius_of(&context, 0, 0, value(v, 1, 0.0)));
    let mut far = 0.0;
    for ring in 0..RINGS {
        let within = 1.0 - f64::from(ring) / f64::from(RINGS);
        let turn = min(angle * within * within, std::f64::consts::PI);
        far = max(far, 2.0 * radius * f64::from(ring + 1) / f64::from(RINGS) * (turn / 2.0).sin());
    }
    far
}
unsafe extern "C" fn twirl_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let angle = (f64::from(value(v, 0, 90.0)) * std::f64::consts::PI / 180.0) as f32;
    if angle.abs() < 1e-9 || width <= 0 || height <= 0 {
        return 0;
    }
    let c = centre_of(&context, width, height, value(v, 2, 50.0), value(v, 3, 50.0));
    let radius = radius_of(&context, width, height, value(v, 1, 0.0));
    distort(Pixels::new(pixels, stride), width, height, 1, &context, #[inline(always)] |px, py, sx, sy| {
        let (dx, dy) = (run(|i| px[i] - c.x), py - c.y);
        let r = run(|i| (dx[i] * dx[i] + dy * dy).sqrt());
        if !any(|i| r[i] < radius) {
            return;
        }
        for i in 0..RUN {
            let t = 1.0 - r[i] / radius;
            let (sn, cs) = quick::sin_cos_f32(-angle * t * t);
            let (x, y) = (c.x + dx[i] * cs - dy * sn, c.y + dx[i] * sn + dy * cs);
            sx[i] = if r[i] < radius { x } else { px[i] };
            sy[i] = if r[i] < radius { y } else { py };
        }
    });
    0
}
/// What lies so far from the middle is turned by one angle, and by less further out: a
/// part comes from where it lies turned by as much as its nearest point is, or as its
/// furthest, or by any angle between.
unsafe extern "C" fn twirl_reads_where(v: *const f32, n: i32, context: *const Context, made: *const f64, from: *mut f64) -> i32 {
    let Some(context) = Context::read(context) else { return 0 };
    let (v, made) = (values(v, n), part_made(made));
    let (width, height) = (context.raster_width, context.raster_height);
    let c = centre_of(&context, width, height, value(v, 2, 50.0), value(v, 3, 50.0));
    let c = (f64::from(c.x), f64::from(c.y));
    let radius = f64::from(radius_of(&context, width, height, value(v, 1, 0.0)));
    let angle = f64::from(value(v, 0, 90.0)) * std::f64::consts::PI / 180.0;
    let (off, round) = (((made[0] + made[2]) / 2.0 - c.0).hypot((made[1] + made[3]) / 2.0 - c.1), (made[2] - made[0]).hypot(made[3] - made[1]) / 2.0);
    // (A pixel wider than it is: the two are worked out in single precision.)
    let turn = |r: f64| {
        let t = (1.0 - r / radius).clamp(0.0, 1.0);
        -angle * t * t
    };
    let (near, far) = (turn(off - round - 1.0), turn(off + round + 1.0));
    let b = if radius > 0.0 { wavy_sdk::turned(made, c, (near.min(far), near.max(far))) } else { made };
    std::ptr::write_unaligned(from as *mut [f64; 4], b);
    1
}
static TWIRL_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"angle", c"Angle", -36000.0, 36000.0, 90.0, 1.0, Some(c"\u{b0}"), None),
    number(c"radius", c"Radius (0 = to the edge)", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
]);
static TWIRL_HELP: Shared<[*const c_char; 4]> = Shared([
    c"How far the middle is turned; less toward Radius".as_ptr(),
    c"How far out the twirl reaches (0: to the layer's nearer edge)".as_ptr(),
    c"Where the twirl turns about, across the layer".as_ptr(),
    c"Where the twirl turns about, down the layer".as_ptr(),
]);
const TWIRL_SHADER: &str = concat!(
    distort_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float angle=values[0]*3.14159265358979/180.;if(abs(angle)<1e-9)return v;",
    "vec4 b=noBox(s);vec2 c=vec2(b.x+b.z*clamp(values[2],-100.,200.)/100.,b.y+b.w*clamp(values[3],-100.,200.)/100.);",
    "float radius=max(0.,values[1])*wavyScale;if(radius<=0.)radius=min(b.z,b.w)/2.;",
    "vec2 d=p-c;float r=sqrt(d.x*d.x+d.y*d.y);vec2 at=p;",
    "if(r<radius){float t=1.-r/radius;float turn=-angle*t*t;turn-=6.28318531*floor(turn/6.28318531);",
    "float cs=cos(turn),sn=sin(turn);at=vec2(c.x+d.x*cs-d.y*sn,c.y+d.x*sn+d.y*cs);}",
    "return noStraight(noDistort(at,1));}\0"
);

// ---- Bulge --------------------------------------------------------------------------------
unsafe extern "C" fn bulge_inert(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 0, 50.0).abs() < 1e-6)
}
/// A point a share t of the way out shows what lies t^p of the way out: asked
/// ring by ring, the ring's one edge against the other's.
unsafe extern "C" fn bulge_reads(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    const RINGS: i32 = 64;
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let v = values(v, n);
    let power = f64::from((bulge_strength(v) * 1.2).exp());
    let radius = f64::from(radius_of(&context, 0, 0, value(v, 1, 0.0)));
    let mut far = 0.0;
    for ring in 0..RINGS {
        let (inner, outer) = (f64::from(ring) / f64::from(RINGS), f64::from(ring + 1) / f64::from(RINGS));
        far = max(far, radius * max(outer - inner.powf(power), outer.powf(power) - inner));
    }
    far
}
fn bulge_strength(v: &[f32]) -> f32 {
    clamp((f64::from(value(v, 0, 50.0)) / 100.0) as f32, -0.95, 0.95)
}
unsafe extern "C" fn bulge_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let strength = bulge_strength(v);
    if strength.abs() < 1e-6 || width <= 0 || height <= 0 {
        return 0;
    }
    let c = centre_of(&context, width, height, value(v, 2, 50.0), value(v, 3, 50.0));
    let radius = radius_of(&context, width, height, value(v, 1, 0.0));
    // A point a share t of the way out shows what lies t^p of the way out.
    let power = (strength * 1.2).exp();
    distort(Pixels::new(pixels, stride), width, height, 1, &context, #[inline(always)] |px, py, sx, sy| {
        let (dx, dy) = (run(|i| px[i] - c.x), py - c.y);
        let r = run(|i| (dx[i] * dx[i] + dy * dy).sqrt());
        if !any(|i| r[i] < radius) {
            return;
        }
        for i in 0..RUN {
            let there = (r[i] < radius) & (r[i] > 1e-4);
            let t = if there { r[i] / radius } else { 1.0 };
            let k = quick::pow_f32(t, power) / t;
            let (x, y) = (c.x + dx[i] * k, c.y + dy * k);
            sx[i] = if there { x } else { px[i] };
            sy[i] = if there { y } else { py };
        }
    });
    0
}
static BULGE_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"strength", c"Strength", -100.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"radius", c"Radius (0 = to the edge)", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
]);
static BULGE_HELP: Shared<[*const c_char; 4]> = Shared([
    c"Above 0 swells the middle out, below 0 pinches it in".as_ptr(),
    c"How far out the bulge reaches (0: to the layer's nearer edge)".as_ptr(),
    c"Where the bulge is, across the layer".as_ptr(),
    c"Where the bulge is, down the layer".as_ptr(),
]);
const BULGE_SHADER: &str = concat!(
    distort_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float strength=clamp(values[0]/100.,-.95,.95);if(abs(strength)<1e-6)return v;",
    "vec4 b=noBox(s);vec2 c=vec2(b.x+b.z*clamp(values[2],-100.,200.)/100.,b.y+b.w*clamp(values[3],-100.,200.)/100.);",
    "float radius=max(0.,values[1])*wavyScale;if(radius<=0.)radius=min(b.z,b.w)/2.;",
    "float power=exp(strength*1.2);vec2 d=p-c;float r=sqrt(d.x*d.x+d.y*d.y);vec2 at=p;",
    "if(r<radius&&r>1e-4){float t=r/radius;float k=pow(t,power)/t;at=c+d*k;}",
    "return noStraight(noDistort(at,1));}\0"
);

// ---- Chromatic Aberration ----------------------------------------------------------------
unsafe extern "C" fn aberration_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(f64::from(value(values(v, n), 0, 8.0)), -500.0, 500.0).abs() < 1e-6)
}
unsafe extern "C" fn aberration_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let amount = clamp(f64::from(value(values(v, n), 0, 8.0)), -500.0, 500.0).abs();
    if amount > 0.0 {
        (amount / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
unsafe extern "C" fn aberration_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let mut amount = (clamp(f64::from(value(v, 0, 8.0)), -500.0, 500.0) * context.scale) as f32;
    if amount.abs() < 1e-6 || width <= 0 || height <= 0 {
        return 0;
    }
    if value(v, 3, 0.0) > 0.5 {
        amount = -amount;
    }
    let c = centre_of(&context, width, height, value(v, 1, 50.0), value(v, 2, 50.0));
    // How far the furthest corner of the box is from the middle: there the
    // two colours stand `amount` apart, half each way.
    let (bx, by, bw, bh) = box_or_raster(&context, width, height);
    let mut far = 1.0f32;
    for corner in [[bx, by], [bx + bw, by], [bx, by + bh], [bx + bw, by + bh]] {
        far = max(far, (corner[0] - f64::from(c.x)).hypot(corner[1] - f64::from(c.y)) as f32);
    }
    let spread = amount / 2.0 / far; // a share of the distance from the middle
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    let w = width as usize;
    // One channel (and its coverage) read between pixels; beyond the picture
    // its edge goes on.
    let sample = |sx: f32, sy: f32, channel: usize| {
        let (sx, sy) = (sx - 0.5, sy - 0.5);
        let (x0, y0) = (trunc_i32(sx.floor()), trunc_i32(sy.floor()));
        let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
        let weights = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
        let xs = [x0, x0.wrapping_add(1), x0, x0.wrapping_add(1)];
        let ys = [y0, y0, y0.wrapping_add(1), y0.wrapping_add(1)];
        let (mut value, mut cover) = (0.0f32, 0.0f32);
        for k in 0..4 {
            let (tx, ty) = (clamp(xs[k], 0, width - 1) as usize, clamp(ys[k], 0, height - 1) as usize);
            // SAFETY: tx and ty are clamped into the picture, which the source holds whole.
            let t = unsafe { &*(source.as_ptr().add((ty * w + tx) * 4) as *const [f32; 4]) };
            value += t[channel] * weights[k];
            cover += t[3] * weights[k];
        }
        (value, cover)
    };
    each_row(rows, width, height, &context, #[inline(always)] |y, row| {
        let py = y as f32 + 0.5;
        let oy = (py - c.y) * spread;
        for (x, d) in (0..width).zip(row.as_chunks_mut::<4>().0.iter_mut()) {
            let px = x as f32 + 0.5;
            let ox = (px - c.x) * spread;
            // Red comes from nearer the middle (so it lands further out), blue from further.
            let (red, red_cover) = sample(px - ox, py - oy, 0);
            let (blue, blue_cover) = sample(px + ox, py + oy, 2);
            let own = &source[(y as usize * w + x as usize) * 4..][..4];
            d[0] = red;
            d[1] = own[1];
            d[2] = blue;
            d[3] = max_list(&[own[3], red_cover, blue_cover]);
        }
    });
    0
}
static ABERRATION_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"amount", c"Amount", -500.0, 500.0, 8.0, 0.5, Some(c" px"), None),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    toggle(c"swap", c"Blue Outside", false, None),
]);
static ABERRATION_HELP: Shared<[*const c_char; 4]> = Shared([
    c"How far apart red and blue are at the layer's corners, in layer pixels".as_ptr(),
    c"Where the lens's middle is, across the layer".as_ptr(),
    c"Where the lens's middle is, down the layer".as_ptr(),
    c"Blue fringes outside and red inside, instead of the other way round".as_ptr(),
]);
const ABERRATION_SHADER: &str = concat!(
    distort_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0],-500.,500.)*wavyScale;if(abs(amount)<1e-6)return v;if(values[3]>.5)amount=-amount;",
    "vec4 b=noBox(s);vec2 c=vec2(b.x+b.z*clamp(values[1],-100.,200.)/100.,b.y+b.w*clamp(values[2],-100.,200.)/100.);",
    "float far=1.;far=max(far,length(b.xy-c));far=max(far,length(vec2(b.x+b.z,b.y)-c));",
    "far=max(far,length(vec2(b.x,b.y+b.w)-c));far=max(far,length(b.xy+b.zw-c));",
    "float spread=amount/2./far;vec2 o=(p-c)*spread;",
    "vec4 red=noDistort(p-o,1),blue=noDistort(p+o,1);vec4 self=vec4(v.rgb*v.a,v.a);",
    "return noStraight(vec4(red.r,self.g,blue.b,max(self.a,max(red.a,blue.a))));}\0"
);

// ---- Polar Coordinates ----------------------------------------------------------------
unsafe extern "C" fn polar_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 0, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn polar_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, 0, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let (bx, by, bw, bh) = box_or_raster(&context, width, height);
    let (left, top, w, h) = (bx as f32, by as f32, bw as f32, bh as f32);
    let (cx, cy) = (left + w / 2.0, top + h / 2.0);
    let outer = min(w, h) / 2.0;
    let to_polar = whole(v, 1, 0) == 0;
    let tau = 6.28318531f32;
    distort(Pixels::new(pixels, stride), width, height, clamp(whole(v, 2, 2), 0, 2), &context, #[inline(always)] |px, py, sx, sy| {
        if to_polar {
            // Where this point is round the middle and how far out, read off the strip.
            let dy = py - cy;
            for i in 0..RUN {
                let dx = px[i] - cx;
                let turn = quick::atan2_f32(dx, -dy) / tau;
                let turn = if turn < 0.0 { turn + 1.0 } else { turn };
                sx[i] = left + turn * w;
                sy[i] = top + (dx * dx + dy * dy).sqrt() / outer * h;
            }
        } else {
            // Across the strip is round the ring, down it is out from the middle.
            let r = (py - top) / h * outer;
            for i in 0..RUN {
                let (sn, cs) = quick::sin_cos_f32((px[i] - left) / w * tau);
                sx[i] = cx + r * sn;
                sy[i] = cy - r * cs;
            }
        }
        for i in 0..RUN {
            sx[i] = px[i] + (sx[i] - px[i]) * amount;
            sy[i] = py + (sy[i] - py) * amount;
        }
    });
    0
}
static POLAR_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"type", c"Type", c"Rect to Polar\nPolar to Rect", 2, 0),
    choice(c"edge", c"Edges", c"Transparent\nClamp\nWrap", 3, 2),
]);
static POLAR_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How far the picture is bent (key it to roll the layer up)".as_ptr(),
    c"Roll the layer into a ring, or a ring out into a strip".as_ptr(),
    c"What shows where the bend reads from beyond the layer".as_ptr(),
]);
const POLAR_SHADER: &str = concat!(
    distort_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0]/100.,0.,1.);if(amount<=0.)return v;vec4 b=noBox(s);",
    "float left=b.x,top=b.y,w=b.z,h=b.w,cx=left+w/2.,cy=top+h/2.,outer=min(w,h)/2.;",
    "bool toPolar=noWhole(values[1])==0;int edge=clamp(noWhole(values[2]),0,2);float tau=6.28318531;float tx,ty;",
    "if(toPolar){float dx=p.x-cx,dy=p.y-cy;",
    "float turn=(dx==0.&&dy==0.)?.5:atan(dx,-dy)/tau;if(turn<0.)turn+=1.;",
    "tx=left+turn*w;ty=top+sqrt(dx*dx+dy*dy)/outer*h;}",
    "else{float turn=(p.x-left)/w*tau,r=(p.y-top)/h*outer;tx=cx+r*sin(turn);ty=cy-r*cos(turn);}",
    "return noStraight(noDistort(vec2(p.x+(tx-p.x)*amount,p.y+(ty-p.y)*amount),edge));}\0"
);

// ---- Shockwave ---------------------------------------------------------------------------
// One ring of force running out from Center: as it passes it bends the picture
// like a lens, splits its colours apart and lights it with a flash. The picture
// is left as it was outside the ring.
const SK_CENTRE: usize = 0;
const SK_RADIUS: usize = 2;
const SK_SPEED: usize = 3;
const SK_WIDTH: usize = 4;
const SK_STRENGTH: usize = 5;
const SK_SPLIT: usize = 6;
const SK_HIGHLIGHT: usize = 7;
const SK_FADE: usize = 8;
const SK_EDGE: usize = 9;
fn shock_is_inert(v: &[f32]) -> bool {
    (clamp(f64::from(value(v, SK_STRENGTH, 30.0)), -500.0, 500.0).abs() < 1e-6 && !(clamp(f64::from(value(v, SK_HIGHLIGHT, 20.0)), 0.0, 100.0) > 0.0))
        || !(clamp(f64::from(value(v, SK_WIDTH, 60.0)), 0.0, 20000.0) > 0.0)
}
unsafe extern "C" fn shock_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shock_is_inert(values(v, n)))
}
unsafe extern "C" fn shock_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), SK_SPEED, 0.0).abs() > 1e-6)
}
unsafe extern "C" fn shock_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let strength = clamp(f64::from(value(v, SK_STRENGTH, 30.0)), -500.0, 500.0).abs();
    let split = clamp(f64::from(value(v, SK_SPLIT, 30.0)), 0.0, 100.0) / 100.0;
    let far = strength * (1.0 + split);
    if far > 0.0 {
        (far / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
unsafe extern "C" fn shock_reads(v: *const f32, n: i32, scale: f64, _: *const Context) -> f64 {
    pushed_from(values(v, n), SK_EDGE, 1, shock_reach(v, n, scale))
}
/// The picture between pixels, as on the card: Edges says what lies beyond it.
#[inline(always)]
fn shock_sample(source: &[f32], width: i32, height: i32, edge: i32, sx: f32, sy: f32) -> [f32; 4] {
    let (qx, qy) = (sx - 0.5, sy - 0.5);
    let (fx, fy) = (qx.floor(), qy.floor());
    let (x0, y0) = (trunc_i32(fx), trunc_i32(fy));
    let (tx, ty) = (qx - fx, qy - fy);
    let w = [(1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty];
    let xs = [x0, x0.wrapping_add(1), x0, x0.wrapping_add(1)];
    let ys = [y0, y0, y0.wrapping_add(1), y0.wrapping_add(1)];
    let mut out = [0.0f32; 4];
    for k in 0..4 {
        let (mut x, mut y) = (xs[k], ys[k]);
        if edge == 2 {
            x = (x % width + width) % width;
            y = (y % height + height) % height;
        } else if edge == 1 {
            x = clamp(x, 0, width - 1);
            y = clamp(y, 0, height - 1);
        } else if x < 0 || y < 0 || x >= width || y >= height {
            continue;
        }
        let at = (y as usize * width as usize + x as usize) * 4;
        for ch in 0..4 {
            out[ch] += source[at + ch] * w[k];
        }
    }
    out
}
unsafe extern "C" fn shock_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || shock_is_inert(v) {
        return 0;
    }
    let strength = (clamp(f64::from(value(v, SK_STRENGTH, 30.0)), -500.0, 500.0) * context.scale) as f32;
    let split = (clamp(f64::from(value(v, SK_SPLIT, 30.0)), 0.0, 100.0) / 100.0) as f32;
    let highlight = (clamp(f64::from(value(v, SK_HIGHLIGHT, 20.0)), 0.0, 100.0) / 100.0) as f32;
    let half = max(0.5f32, (clamp(f64::from(value(v, SK_WIDTH, 60.0)), 0.0, 20000.0) * context.scale / 2.0) as f32);
    // How far the ring has gone, in layer pixels, and how much of it is left.
    let grown = max(0.0, f64::from(value(v, SK_RADIUS, 150.0)) + f64::from(value(v, SK_SPEED, 0.0)) * context.seconds);
    let radius = (grown * context.scale) as f32;
    let fade_at = max(0.0, f64::from(value(v, SK_FADE, 0.0)));
    let mut fade = 1.0f32;
    if fade_at > 0.0 {
        let t = clamp(1.0 - grown / fade_at, 0.0, 1.0) as f32;
        fade = t * t * (3.0 - 2.0 * t);
    }
    if !(fade > 0.0) {
        return 0;
    }
    let c = centre_of(&context, width, height, value(v, SK_CENTRE, 50.0), value(v, SK_CENTRE + 1, 50.0));
    let edge = clamp(whole(v, SK_EDGE, 1), 0, 2);
    let pixels = Pixels::new(pixels, stride);
    let kept = copy_of(pixels, width, height, &context);
    let source = kept.as_slice();
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the host's picture, this worker's alone.
            let d = unsafe { pixels.floats(y, w * 4) };
            let py = y as f32 + 0.5;
            for x in 0..width {
                let px = x as f32 + 0.5;
                let (dx, dy) = (px - c.x, py - c.y);
                let r = (dx * dx + dy * dy).sqrt();
                // Across the ring, -1 on its inside to 1 on its outside.
                let t = (r - radius) / half;
                if !(t.abs() < 1.0) {
                    continue;
                }
                let bump = (1.0 - t * t) * (1.0 - t * t);
                // Calm at the very middle, where there is no "outward" to push along.
                let mut calm = clamp(r / half, 0.0, 1.0);
                calm = calm * calm * (3.0 - 2.0 * calm);
                // Pushed out through the ring's outer half, pulled in through its inner.
                let shift = strength * 3.4938 * t * bump * fade * calm;
                let light = highlight * bump * fade * calm;
                let ux = if r > 1e-4 { dx / r } else { 0.0 };
                let uy = if r > 1e-4 { dy / r } else { 0.0 };
                let red = shock_sample(source, width, height, edge, px - ux * shift * (1.0 + split), py - uy * shift * (1.0 + split));
                let green = shock_sample(source, width, height, edge, px - ux * shift, py - uy * shift);
                let blue = shock_sample(source, width, height, edge, px - ux * shift * (1.0 - split), py - uy * shift * (1.0 - split));
                let a = max(red[3], max(green[3], blue[3]));
                let o = &mut d[x as usize * 4..x as usize * 4 + 4];
                o[0] = red[0] + (a - red[0]) * light;
                o[1] = green[1] + (a - green[1]) * light;
                o[2] = blue[2] + (a - blue[2]) * light;
                o[3] = a;
            }
        }
    });
    0
}
const SHOCK_SHADER: &str = concat!(
    distort_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float strength=clamp(values[5],-500.,500.)*wavyScale;float highlight=clamp(values[7],0.,100.)/100.;",
    "float wide=clamp(values[4],0.,20000.);if((abs(strength)<1e-6&&!(highlight>0.))||!(wide>0.))return v;",
    "float split=clamp(values[6],0.,100.)/100.;float halfwide=max(.5,wide*wavyScale/2.);",
    "float grown=max(0.,values[2]+values[3]*wavySeconds);float radius=grown*wavyScale;",
    "float fadeAt=max(0.,values[8]);float fade=1.;if(fadeAt>0.){float f=clamp(1.-grown/fadeAt,0.,1.);fade=f*f*(3.-2.*f);}",
    "if(!(fade>0.))return v;",
    "vec4 b=noBox(s);vec2 c=vec2(b.x+b.z*clamp(values[0],-100.,200.)/100.,b.y+b.w*clamp(values[1],-100.,200.)/100.);",
    "int edge=clamp(noWhole(values[9]),0,2);",
    "vec2 d=p-c;float r=sqrt(d.x*d.x+d.y*d.y);float t=(r-radius)/halfwide;if(!(abs(t)<1.))return v;",
    "float bump=(1.-t*t)*(1.-t*t);float calm=clamp(r/halfwide,0.,1.);calm=calm*calm*(3.-2.*calm);",
    "float shift=strength*3.4938*t*bump*fade*calm;float light=highlight*bump*fade*calm;",
    "vec2 u=r>1e-4?d/r:vec2(0.);",
    "vec4 red=noDistort(p-u*shift*(1.+split),edge),green=noDistort(p-u*shift,edge),blue=noDistort(p-u*shift*(1.-split),edge);",
    "float a=max(red.a,max(green.a,blue.a));",
    "return noStraight(vec4(red.r+(a-red.r)*light,green.g+(a-green.g)*light,blue.b+(a-blue.b)*light,a));}\0"
);
static SHOCK_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    point(c"center", c"Center", 50.0, 50.0, None),
    number(c"radius", c"Radius", 0.0, 20000.0, 150.0, 1.0, Some(c" px"), None),
    number(c"speed", c"Speed", -20000.0, 20000.0, 0.0, 1.0, Some(c" px/s"), None),
    number(c"width", c"Width", 0.0, 20000.0, 60.0, 1.0, Some(c" px"), None),
    number(c"strength", c"Strength", -500.0, 500.0, 30.0, 0.5, Some(c" px"), None),
    number(c"split", c"Chromatic Split", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"highlight", c"Highlight", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"fade", c"Fade Distance", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    choice(c"edge", c"Edges", c"Transparent\nClamp\nWrap", 3, 1),
]);
static SHOCK_HELP: Shared<[*const c_char; 9]> = Shared([
    c"Where the ring runs out from".as_ptr(),
    c"How far the ring has gone from Center: key it from 0 to send it out".as_ptr(),
    c"How fast the ring runs out by itself, in layer pixels a second (0 holds it at Radius)".as_ptr(),
    c"How thick the ring is".as_ptr(),
    c"How far the ring bends the picture: pushed out, or pulled in below 0".as_ptr(),
    c"How far apart the ring pulls red and blue".as_ptr(),
    c"How bright a flash the ring gives as it passes".as_ptr(),
    c"How far the ring gets before it has died away (0 never)".as_ptr(),
    c"What shows where the ring pulls in from beyond the layer".as_ptr(),
]);

// ---- Envelope Warp --------------------------------------------------------------------------
// The layer bent as a whole into a shape, the way titles are bent: an arc, a
// bridge, a swelling, a banner in the wind. Each pixel looks up where in the
// layer it shows: the shapes are written from the picture back to the layer.
const EW_STYLE: usize = 0;
const EW_AXIS: usize = 1;
const EW_BEND: usize = 2;
const EW_TAPER_ACROSS: usize = 3;
const EW_TAPER_DOWN: usize = 4;
fn envelope_is_inert(v: &[f32]) -> bool {
    value(v, EW_BEND, 50.0).abs() < 1e-6 && value(v, EW_TAPER_ACROSS, 0.0).abs() < 1e-6 && value(v, EW_TAPER_DOWN, 0.0).abs() < 1e-6
}
unsafe extern "C" fn envelope_inert(v: *const f32, n: i32) -> i32 {
    i32::from(envelope_is_inert(values(v, n)))
}
/// Where a pixel `dx, dy` off the box's middle shows the layer from, in the
/// shape's own frame: `w` and `h` half the box across and down, `b` the bend.
#[inline(always)]
fn envelope_from(style: i32, b: f32, w: f32, h: f32, dx: f32, dy: f32) -> (f32, f32) {
    let (u, v) = (dx / w, dy / h);
    let (uc, vc) = (clamp(u, -1.0, 1.0), clamp(v, -1.0, 1.0));
    let (mut sx, mut sy) = (dx, dy);
    match style {
        0 => {
            // Arc: the middle line laid along a circle as long as it, the rest on circles round it.
            if b.abs() >= 1e-4 {
                let s = if b > 0.0 { 1.0f32 } else { -1.0f32 };
                let bend = b.abs() * 1.5707963;
                let big_r = w / bend;
                // Kept to sums of small things, so that a gentle bend -- a huge circle -- stays exact.
                let ay = big_r - s * dy;
                let r = (dx * dx + ay * ay).sqrt();
                sx = quick::atan2_f32(dx, ay) * big_r;
                sy = -s * (dx * dx + dy * dy - 2.0 * s * big_r * dy) / (r + big_r);
            }
        }
        1 => sy = dy + b * h * (1.0 - uc * uc),
        2 => {
            let l = b * (1.0 - uc * uc);
            sy = h * ((v + 1.0 + l) * 2.0 / (2.0 + l) - 1.0);
        }
        3 => {
            let l = b * (1.0 - uc * uc);
            sy = h * ((v + 1.0) * 2.0 / (2.0 + l) - 1.0);
        }
        4 => sy = dy / max(0.05, 1.0 + b * (1.0 - uc * uc)),
        5 => sx = dx / max(0.05, 1.0 - 0.5 * b * (1.0 - vc * vc)),
        6 => sy = dy - 0.5 * b * h * quick::sin_cos_f32(3.14159265f32 * uc).0,
        7 => {
            let (sn, cs) = quick::sin_cos_f32(3.14159265f32 * uc);
            let k = max(0.05, 1.0 + 0.35 * b * cs);
            sy = (dy - 0.5 * b * h * sn) / k;
        }
        8 => sy = dy / max(0.05, 1.0 + b * (0.6 - uc * uc)),
        9 => sy = dy + 0.5 * b * h * quick::sin_cos_f32(1.5707963f32 * uc).0,
        10 => {
            sx = dx / max(0.05, 1.0 + 0.5 * b * (1.0 - vc * vc));
            sy = dy / max(0.05, 1.0 + 0.5 * b * (1.0 - uc * uc));
        }
        11 => {
            let r = (u * u + v * v).sqrt();
            let t = 1.0 - r;
            let (sn, cs) = quick::sin_cos_f32(b * 3.14159265f32 * t * t);
            sx = if r < 1.0 { (u * cs - v * sn) * w } else { dx };
            sy = if r < 1.0 { (u * sn + v * cs) * h } else { dy };
        }
        _ => {}
    }
    (sx, sy)
}
/// Room round the box for the shape: as far as each one carries the layer out
/// of it, and the tapers' growth, in layer pixels.
unsafe extern "C" fn envelope_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    if envelope_is_inert(v) {
        return 0.0;
    }
    let (mut box_w, mut box_h) = (0.0f64, 0.0f64);
    if let Some(c) = Context::read(context) {
        if c.box_width > 0.0 && c.box_height > 0.0 {
            box_w = c.box_width * scale / 2.0;
            box_h = c.box_height * scale / 2.0;
        }
    }
    let upright = whole(v, EW_AXIS, 0) == 1;
    let (w, h) = if upright { (box_h, box_w) } else { (box_w, box_h) };
    let style = clamp(whole(v, EW_STYLE, 0), 0, 11);
    let b = (clamp(f64::from(value(v, EW_BEND, 50.0)), -100.0, 100.0) / 100.0).abs();
    let mut out = 0.0f64;
    match style {
        0 => {
            // The outer edge's ends reach out (R + H) sin(bend) from the middle;
            // the ends hang down to where the inner edge, R - H round, meets them.
            if b >= 1e-4 {
                let bend = b * 1.5707963267948966;
                let big_r = w / bend;
                out = max((big_r + h) * bend.sin() - w, if big_r > h { (big_r - h) * (1.0 - bend.cos()) } else { 0.0 });
            }
        }
        1..=4 => out = b * h,
        5 => out = 0.5 * b * w,
        6 | 9 => out = 0.5 * b * h,
        7 => out = 0.85 * b * h,
        8 => out = 0.6 * b * h,
        10 => out = 0.5 * b * max(w, h),
        _ => {}
    }
    out += (clamp(f64::from(value(v, EW_TAPER_ACROSS, 0.0)), -95.0, 95.0) / 100.0).abs() * box_h
        + (clamp(f64::from(value(v, EW_TAPER_DOWN, 0.0)), -95.0, 95.0) / 100.0).abs() * box_w;
    ((out + 2.0) / 8.0).ceil() * 8.0
}
unsafe extern "C" fn envelope_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || envelope_is_inert(v) {
        return 0;
    }
    let (bx, by, bw, bh) = box_or_raster(&context, width, height);
    let (cx, cy) = ((bx + bw / 2.0) as f32, (by + bh / 2.0) as f32);
    let shape = Envelope::new(v, bw, bh);
    macro_rules! bent {
        ($($style:literal)*) => {
            match shape.style {
                $($style => distort(Pixels::new(pixels, stride), width, height, 0, &context, #[inline(always)] |px, py, sx, sy| {
                    if shape.upright {
                        for i in 0..RUN {
                            let (fx, fy) = shape.bent($style, true, px[i] - cx, py - cy);
                            (sx[i], sy[i]) = (cx + fx, cy + fy);
                        }
                    } else {
                        for i in 0..RUN {
                            let (fx, fy) = shape.bent($style, false, px[i] - cx, py - cy);
                            (sx[i], sy[i]) = (cx + fx, cy + fy);
                        }
                    }
                }),)*
                _ => {}
            }
        };
    }
    bent!(0 1 2 3 4 5 6 7 8 9 10 11);
    0
}
/// The shape a box so large is bent into.
struct Envelope {
    style: i32,
    upright: bool,
    bend: f32,
    across: f32,
    down: f32,
    /// Half the box across and down.
    w: f32,
    h: f32,
}
impl Envelope {
    fn new(v: &[f32], box_width: f64, box_height: f64) -> Envelope {
        Envelope {
            style: clamp(whole(v, EW_STYLE, 0), 0, 11),
            upright: whole(v, EW_AXIS, 0) == 1,
            bend: (clamp(f64::from(value(v, EW_BEND, 50.0)), -100.0, 100.0) / 100.0) as f32,
            across: (clamp(f64::from(value(v, EW_TAPER_ACROSS, 0.0)), -95.0, 95.0) / 100.0) as f32,
            down: (clamp(f64::from(value(v, EW_TAPER_DOWN, 0.0)), -95.0, 95.0) / 100.0) as f32,
            w: max(0.5f32, (box_width / 2.0) as f32),
            h: max(0.5f32, (box_height / 2.0) as f32),
        }
    }
    /// Where a pixel `dx, dy` off the box's middle shows the layer from.
    #[inline(always)]
    fn from(&self, dx: f32, dy: f32) -> (f32, f32) {
        self.bent(self.style, self.upright, dx, dy)
    }
    /// The same, of its style told apart: a loop of one alone is worked out several
    /// pixels at once.
    #[inline(always)]
    fn bent(&self, style: i32, upright: bool, mut dx: f32, mut dy: f32) -> (f32, f32) {
        // The tapers first: Taper Across makes the right side taller, Taper Down the bottom wider.
        let u = clamp(dx / self.w, -1.0, 1.0);
        let wv = clamp(dy / self.h, -1.0, 1.0);
        dy /= max(0.05, 1.0 + self.across * u);
        dx /= max(0.05, 1.0 + self.down * wv);
        if upright {
            let (fy, fx) = envelope_from(style, self.bend, self.h, self.w, dy, dx);
            (fx, fy)
        } else {
            envelope_from(style, self.bend, self.w, self.h, dx, dy)
        }
    }
}
/// The furthest off a pixel of the picture shows the layer from: asked at the
/// corners of a grid over the box and the room round it. In a square of it that
/// shows any of the layer, as far as the corner that reads the furthest, a
/// little for the bend between two corners, and half of how far they read apart.
unsafe extern "C" fn envelope_reads(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    const ACROSS: usize = 32;
    let v = values(v, n);
    if envelope_is_inert(v) {
        return 0.0;
    }
    let Some((bw, bh)) = Context::read(context).map(|c| (c.box_width, c.box_height)).filter(|b| b.0 > 0.0 && b.1 > 0.0) else {
        return f64::INFINITY;
    };
    let room = envelope_reach_with_data(v.as_ptr(), n, scale, context);
    let shape = Envelope::new(v, bw, bh);
    let (w, h) = ((bw / 2.0 + room) as f32, (bh / 2.0 + room) as f32);
    // How far off each corner reads, and whether that is of the layer.
    let mut from = [[(0.0f32, 0.0f32, false); ACROSS + 1]; ACROSS + 1];
    for (j, row) in from.iter_mut().enumerate() {
        let dy = h * (2.0 * j as f32 / ACROSS as f32 - 1.0);
        for (i, to) in row.iter_mut().enumerate() {
            let dx = w * (2.0 * i as f32 / ACROSS as f32 - 1.0);
            let (fx, fy) = shape.from(dx, dy);
            *to = (fx - dx, fy - dy, fx.abs() <= w && fy.abs() <= h);
        }
    }
    let mut far = 0.0f32;
    for pair in from.windows(2) {
        for i in 0..ACROSS {
            let square = [pair[0][i], pair[0][i + 1], pair[1][i], pair[1][i + 1]];
            if !square.iter().any(|c| c.2) {
                continue;
            }
            let furthest = square.iter().fold(0.0, |far, c| max(far, c.0.hypot(c.1)));
            let apart = square.iter().flat_map(|a| square.iter().map(move |b| (a.0 - b.0).hypot(a.1 - b.1))).fold(0.0, max);
            far = max(far, furthest * 1.01 + apart * 0.5);
        }
    }
    // (No further than from one end of the picture to the other.)
    f64::from(min(far, 2.0 * w.hypot(h)))
}
const ENVELOPE_SHADER: &str = concat!(
    distort_glsl!(),
    "vec2 ewFrom(int style,float b,float W,float H,float dx,float dy){",
    "float u=dx/W,v=dy/H,uc=clamp(u,-1.,1.),vc=clamp(v,-1.,1.);float sx=dx,sy=dy;",
    "if(style==0){if(abs(b)>=1e-4){float s=b>0.?1.:-1.;float bend=abs(b)*1.5707963;float R=W/bend;",
    "float ay=R-s*dy;float r=sqrt(dx*dx+ay*ay);sx=atan(dx,ay)*R;sy=-s*(dx*dx+dy*dy-2.*s*R*dy)/(r+R);}}",
    "else if(style==1)sy=dy+b*H*(1.-uc*uc);",
    "else if(style==2){float l=b*(1.-uc*uc);sy=H*((v+1.+l)*2./(2.+l)-1.);}",
    "else if(style==3){float l=b*(1.-uc*uc);sy=H*((v+1.)*2./(2.+l)-1.);}",
    "else if(style==4)sy=dy/max(.05,1.+b*(1.-uc*uc));",
    "else if(style==5)sx=dx/max(.05,1.-.5*b*(1.-vc*vc));",
    "else if(style==6)sy=dy-.5*b*H*sin(3.14159265*uc);",
    "else if(style==7){float k=max(.05,1.+.35*b*cos(3.14159265*uc));sy=(dy-.5*b*H*sin(3.14159265*uc))/k;}",
    "else if(style==8)sy=dy/max(.05,1.+b*(.6-uc*uc));",
    "else if(style==9)sy=dy+.5*b*H*sin(1.5707963*uc);",
    "else if(style==10){sx=dx/max(.05,1.+.5*b*(1.-vc*vc));sy=dy/max(.05,1.+.5*b*(1.-uc*uc));}",
    "else if(style==11){float r=sqrt(u*u+v*v);if(r<1.){float t=1.-r;float turn=b*3.14159265*t*t;",
    "float cs=cos(turn),sn=sin(turn);sx=(u*cs-v*sn)*W;sy=(u*sn+v*cs)*H;}}",
    "return vec2(sx,sy);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "if(abs(values[2])<1e-6&&abs(values[3])<1e-6&&abs(values[4])<1e-6)return v;",
    "int style=clamp(noWhole(values[0]),0,11);bool upright=noWhole(values[1])==1;",
    "float bend=clamp(values[2],-100.,100.)/100.,across=clamp(values[3],-95.,95.)/100.,down=clamp(values[4],-95.,95.)/100.;",
    "vec4 b=noBox(s);float cx=b.x+b.z/2.,cy=b.y+b.w/2.,W=max(.5,b.z/2.),H=max(.5,b.w/2.);",
    "float dx=p.x-cx,dy=p.y-cy;float u=clamp(dx/W,-1.,1.),w=clamp(dy/H,-1.,1.);",
    "dy/=max(.05,1.+across*u);dx/=max(.05,1.+down*w);vec2 f;",
    "if(upright){vec2 g=ewFrom(style,bend,H,W,dy,dx);f=vec2(g.y,g.x);}else f=ewFrom(style,bend,W,H,dx,dy);",
    "return noStraight(noDistort(vec2(cx+f.x,cy+f.y),0));}\0"
);
static ENVELOPE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    choice(c"style", c"Style", c"Arc\nBridge\nTop Arc\nBottom Arc\nSwell\nPinch\nBanner\nWavy\nLens\nSlope\nPuff\nSwirl", 12, 0),
    choice(c"axis", c"Axis", c"Across\nUp and Down", 2, 0),
    number(c"bend", c"Bend", -100.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"taperAcross", c"Taper Across", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"taperDown", c"Taper Down", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
static ENVELOPE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The shape the layer is bent into".as_ptr(),
    c"Bend it along the layer, or turned on its side, up and down it".as_ptr(),
    c"How far it is bent: below 0 the other way".as_ptr(),
    c"Make one side taller than the other, as if seen at an angle: above 0 the right".as_ptr(),
    c"Make the top or the bottom wider than the other: above 0 the bottom".as_ptr(),
]);

// ---- Cells ----------------------------------------------------------------------------------
// A pattern of cells over the layer: bubbles, crystals, pillows, plates, stones
// in mortar, or only the veins. Every cell has a point of its own, strayed from
// the cell's middle by Randomness, and a place belongs to the cell whose point
// is nearest. Evolution turns each point round its middle, so a whole turn loops.
const CE_PATTERN: usize = 0;
const CE_SIZE: usize = 1;
const CE_RANDOM: usize = 2;
const CE_BORDER: usize = 3;
const CE_EVOLUTION: usize = 4;
const CE_SPEED: usize = 5;
const CE_CONTRAST: usize = 6;
const CE_BRIGHTNESS: usize = 7;
const CE_INVERT: usize = 8;
const CE_SEED: usize = 9;
const CE_DARK: usize = 10;
const CE_LIGHT: usize = CE_DARK + 4;
const CE_MODE: usize = CE_LIGHT + 4;
const CE_AMOUNT: usize = CE_MODE + 1;
unsafe extern "C" fn cells_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), CE_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn cells_varies(v: *const f32, n: i32) -> i32 {
    i32::from(cells_inert(v, n) == 0 && value(values(v, n), CE_SPEED, 0.0).abs() > 1e-6)
}
fn cells_hash(i: i32, j: i32, seed: u32, which: u32) -> u32 {
    let mut h = ((i.wrapping_add(32768)) as u32)
        .wrapping_mul(374761393)
        .wrapping_add(((j.wrapping_add(32768)) as u32).wrapping_mul(668265263))
        .wrapping_add(seed.wrapping_mul(2246822519))
        .wrapping_add(which.wrapping_mul(3266489917));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}
fn cells_unit(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16777216.0)
}
/// A cell's point, in cells, and the cell's own shade 0..1. The point keeps
/// within .45 of a cell of the middle, so the cell's own 3 x 3 neighbours hold
/// the nearest point to any place in it.
#[derive(Clone, Copy, Default)]
struct CellPoint {
    x: f32,
    y: f32,
    value: f32,
}
fn cells_point(i: i32, j: i32, seed: u32, random: f32, turn: f32) -> CellPoint {
    let k = cells_hash(i, j, seed, 2) & 3;
    let m = if k < 2 { k as f32 - 2.0 } else { k as f32 - 1.0 };
    let a = cells_unit(cells_hash(i, j, seed, 0)) * 6.2831853 + turn * m;
    let r = 0.45 * random * cells_unit(cells_hash(i, j, seed, 1)).sqrt();
    CellPoint { x: i as f32 + 0.5 + r * a.cos(), y: j as f32 + 0.5 + r * a.sin(), value: cells_unit(cells_hash(i, j, seed, 3)) }
}
/// How near an edge, in cells, a pattern still changes: an edge further off
/// than this draws the same, so it need not be looked for.
fn cells_cap(pattern: i32, cell: f32, border: f32) -> f32 {
    match pattern {
        1 => 0.4,
        2 => 1.0 / 2.2,
        3 => 0.5 / cell,
        4 => max((border * 0.5 + 0.5) / cell, 0.25),
        _ => (border * 0.5 + 0.5) / cell,
    }
}
/// What a place `cx, cy` (in cells) shows, 0..1: `block` the points of the
/// 7 x 7 cells round the place's own, row by row.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn cells_shade(pattern: i32, cx: f32, cy: f32, cell: f32, border: f32, stray: f32, cap: f32, block: &[CellPoint; 49]) -> f32 {
    let mut best = 1e30f32;
    let (mut bi, mut bj) = (0i32, 0i32);
    for j in -1i32..=1 {
        for i in -1i32..=1 {
            let q = &block[((3 + j) * 7 + 3 + i) as usize];
            let (dx, dy) = (q.x - cx, q.y - cy);
            let d = dx * dx + dy * dy;
            if d < best {
                best = d;
                bi = i;
                bj = j;
            }
        }
    }
    let nearest = block[((3 + bj) * 7 + 3 + bi) as usize];
    let f1 = best.sqrt();
    if pattern == 0 {
        // Bubbles: a dome on every point
        let q = f1 / 0.75;
        return if q < 1.0 { (1.0 - q * q).sqrt() } else { 0.0 };
    }
    // How far the cell's nearest edge is: the line halfway between its point and
    // a neighbour's, the nearest of those, the near ring first.
    let mut edge = cap;
    let mut across = nearest.value;
    for ring in 1i32..=2 {
        if ring == 2 && edge <= 1.0 - stray - f1 {
            break;
        }
        for j in -ring..=ring {
            for i in -ring..=ring {
                if max(i.abs(), j.abs()) != ring {
                    continue;
                }
                let q = &block[((3 + bj + j) * 7 + 3 + bi + i) as usize];
                let (dx, dy) = (q.x - cx, q.y - cy);
                let d = dx * dx + dy * dy;
                let reach = f1 + 2.0 * edge;
                if d >= reach * reach {
                    continue;
                }
                let (gx, gy) = (q.x - nearest.x, q.y - nearest.y);
                let gap = (gx * gx + gy * gy).sqrt();
                if gap < 1e-6 {
                    continue;
                }
                let e = (d - best) / (2.0 * gap);
                if e < edge {
                    edge = e;
                    across = q.value;
                }
            }
        }
    }
    edge = max(edge, 0.0);
    let px = edge * cell;
    match pattern {
        1 => min(1.0, edge * 2.5),
        2 => {
            let s = min(1.0, edge * 2.2);
            (s * (2.0 - s)).sqrt()
        }
        3 => across + (nearest.value - across) * clamp(0.5 + px, 0.0, 1.0),
        4 => {
            let mortar = clamp(px - border * 0.5 + 0.5, 0.0, 1.0);
            mortar * (0.3 + 0.7 * nearest.value) * (0.55 + 0.45 * min(1.0, edge * 4.0))
        }
        _ => clamp(min(border, border * 0.5 - px + 0.5), 0.0, 1.0),
    }
}
/// A row of the table of points, each row a worker's alone.
#[derive(Clone, Copy)]
struct SharedPoints(*mut CellPoint);
// SAFETY: every worker writes only the rows it is given.
unsafe impl Sync for SharedPoints {}
unsafe impl Send for SharedPoints {}
impl SharedPoints {
    /// The point `index` places in. A method, so a closure takes the whole of
    /// it (which is Sync) and not the bare pointer inside.
    ///
    /// # Safety
    /// `index` lies inside the table.
    unsafe fn at(&self, index: usize) -> *mut CellPoint {
        self.0.add(index)
    }
}
unsafe extern "C" fn cells_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, CE_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let pattern = clamp(whole(v, CE_PATTERN, 0), 0, 5);
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let cell = max(1.0, clamp(f64::from(value(v, CE_SIZE, 60.0)), 4.0, 4000.0) * scale) as f32;
    let random = clamp(divided(v, CE_RANDOM, 100.0, 100.0), 0.0, 1.0);
    let border = (clamp(f64::from(value(v, CE_BORDER, 3.0)), 0.0, 500.0) * scale) as f32;
    let stray = 0.45 * random;
    let cap = cells_cap(pattern, cell, border);
    let degrees = f64::from(value(v, CE_EVOLUTION, 0.0)) + f64::from(value(v, CE_SPEED, 0.0)) * context.seconds;
    let turn = ((degrees - 360.0 * (degrees / 360.0).floor()) * 3.14159265358979323846 / 180.0) as f32;
    let contrast = (clamp(f64::from(value(v, CE_CONTRAST, 100.0)), 0.0, 500.0) / 100.0) as f32;
    let brightness = (clamp(f64::from(value(v, CE_BRIGHTNESS, 0.0)), -100.0, 100.0) / 100.0) as f32;
    let invert = value(v, CE_INVERT, 0.0) > 0.5;
    let seed = whole(v, CE_SEED, 1) as u32;
    let dark = [value(v, CE_DARK, 0.0), value(v, CE_DARK + 1, 0.0), value(v, CE_DARK + 2, 0.0)];
    let light = [value(v, CE_LIGHT, 1.0), value(v, CE_LIGHT + 1, 1.0), value(v, CE_LIGHT + 2, 1.0)];
    let mode = clamp(whole(v, CE_MODE, 0), 0, 4);
    // Measured from the box's middle, so the cells stay put on the layer however
    // much room the raster has round it.
    let place = raster_place(&context, width, height);
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let (mx, my) = ((bx + bw / 2.0) as f32, (by + bh / 2.0) as f32);
    // Every cell the pixels look at worked out once: a pixel looks round its own
    // cell, then round the nearest point's, up to 3 cells off (the 7 x 7 below).
    let ci0 = trunc_i32(((place.x as f32 + 0.5 - mx) / cell).floor()).wrapping_sub(4);
    let ci1 = trunc_i32(((place.x.wrapping_add(width)) as f32 - 0.5 - mx) / cell).wrapping_add(4);
    let cj0 = trunc_i32(((place.y as f32 + 0.5 - my) / cell).floor()).wrapping_sub(4);
    let cj1 = trunc_i32(((place.y.wrapping_add(height)) as f32 - 0.5 - my) / cell).wrapping_add(4);
    let across = i64::from(ci1) - i64::from(ci0) + 1;
    let down = i64::from(cj1) - i64::from(cj0) + 1;
    let tabled = across > 0 && down > 0 && across * down <= (1i64 << 21);
    let mut table: Vec<CellPoint> = Vec::new();
    if tabled {
        table.resize((across * down) as usize, CellPoint::default());
        let shared = SharedPoints(table.as_mut_ptr());
        for_rows(&context, down as i32, #[inline(always)] |begin, end| {
            for r in begin..end {
                for c in 0..across {
                    // SAFETY: row r of the table, this worker's alone.
                    unsafe { *shared.at((i64::from(r) * across + c) as usize) = cells_point(ci0.wrapping_add(c as i32), cj0.wrapping_add(r), seed, random, turn) };
                }
            }
        });
    }
    let point_at = |i: i32, j: i32| -> CellPoint {
        if tabled && i >= ci0 && i <= ci1 && j >= cj0 && j <= cj1 {
            return table[((i64::from(j) - i64::from(cj0)) * across + (i64::from(i) - i64::from(ci0))) as usize];
        }
        cells_point(i, j, seed, random, turn)
    };
    // A row's pixels in the same cell look at the same 7 x 7 cells round it: fetched once for them all.
    let pixels = Pixels::new(pixels, stride);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut block = [CellPoint::default(); 49];
        for y in begin..end {
            // SAFETY: row y of the host's picture, this worker's alone.
            let p = unsafe { pixels.floats(y, w * 4) };
            let cy = ((place.y.wrapping_add(y)) as f32 + 0.5 - my) / cell;
            let iy = trunc_i32(cy.floor());
            let mut fetched = false;
            let mut column = 0i32;
            for x in 0..width {
                let at = x as usize * 4;
                if p[at + 3] <= 0.0 {
                    continue;
                }
                let cx = ((place.x.wrapping_add(x)) as f32 + 0.5 - mx) / cell;
                let ix = trunc_i32(cx.floor());
                if !fetched || ix != column {
                    for j in 0..7i32 {
                        for i in 0..7i32 {
                            block[(j * 7 + i) as usize] = point_at(ix.wrapping_sub(3).wrapping_add(i), iy.wrapping_sub(3).wrapping_add(j));
                        }
                    }
                    fetched = true;
                    column = ix;
                }
                let mut s = cells_shade(pattern, cx, cy, cell, border, stray, cap, &block);
                if invert {
                    s = 1.0 - s;
                }
                s = clamp((s - 0.5) * contrast + 0.5 + brightness, 0.0, 1.0);
                for c in 0..3 {
                    p[at + c] = blend_channel(mode, p[at + c], dark[c] + (light[c] - dark[c]) * s, amount);
                }
            }
        }
    });
    0
}
const CELLS_SHADER: &str = concat!(
    distort_glsl!(),
    "uint ceHash(int i,int j,uint seed,uint which){",
    "uint h=uint(i+32768)*374761393u+uint(j+32768)*668265263u+seed*2246822519u+which*3266489917u;",
    "h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
    "float ceUnit(uint h){return float(h>>8u)/16777216.;}",
    "vec3 cePoint(int i,int j,uint seed,float random,float turn){uint k=ceHash(i,j,seed,2u)&3u;",
    "float m=k<2u?float(k)-2.:float(k)-1.;float a=ceUnit(ceHash(i,j,seed,0u))*6.2831853+turn*m;",
    "float r=.45*random*sqrt(ceUnit(ceHash(i,j,seed,1u)));",
    "return vec3(float(i)+.5+r*cos(a),float(j)+.5+r*sin(a),ceUnit(ceHash(i,j,seed,3u)));}",
    "float ceCap(int pattern,float cell,float border){if(pattern==1)return .4;if(pattern==2)return 1./2.2;",
    "if(pattern==3)return .5/cell;if(pattern==4)return max((border*.5+.5)/cell,.25);return (border*.5+.5)/cell;}",
    "float ceShade(int pattern,vec2 c,float cell,float border,uint seed,float random,float turn){",
    "int ix=int(floor(c.x)),iy=int(floor(c.y));float best=1e30;int bi=ix,bj=iy;vec3 nq=vec3(0.);",
    "for(int j=-1;j<=1;++j)for(int i=-1;i<=1;++i){vec3 q=cePoint(ix+i,iy+j,seed,random,turn);",
    "float dx=q.x-c.x,dy=q.y-c.y,d=dx*dx+dy*dy;if(d<best){best=d;bi=ix+i;bj=iy+j;nq=q;}}",
    "float f1=sqrt(best);if(pattern==0){float q=f1/.75;return q<1.?sqrt(1.-q*q):0.;}",
    "float stray=.45*random,edge=ceCap(pattern,cell,border),across=nq.z;",
    "for(int ring=1;ring<=2;++ring){if(ring==2&&edge<=1.-stray-f1)break;",
    "for(int j=-ring;j<=ring;++j)for(int i=-ring;i<=ring;++i){",
    "if(max(abs(i),abs(j))!=ring)continue;vec3 q=cePoint(bi+i,bj+j,seed,random,turn);",
    "float dx=q.x-c.x,dy=q.y-c.y,d=dx*dx+dy*dy,reach=f1+2.*edge;if(d>=reach*reach)continue;",
    "float gx=q.x-nq.x,gy=q.y-nq.y,gap=sqrt(gx*gx+gy*gy);if(gap<1e-6)continue;",
    "float e=(d-best)/(2.*gap);if(e<edge){edge=e;across=q.z;}}}",
    "edge=max(edge,0.);float px=edge*cell;",
    "if(pattern==1)return min(1.,edge*2.5);",
    "if(pattern==2){float s=min(1.,edge*2.2);return sqrt(s*(2.-s));}",
    "if(pattern==3)return across+(nq.z-across)*clamp(.5+px,0.,1.);",
    "if(pattern==4){float mortar=clamp(px-border*.5+.5,0.,1.);return mortar*(.3+.7*nq.z)*(.55+.45*min(1.,edge*4.));}",
    "return clamp(min(border,border*.5-px+.5),0.,1.);}",
    "float ceBlend(int mode,float base,float over,float amount){float r=over;if(mode==1)r=base+over;",
    "else if(mode==2)r=base*over;else if(mode==3)r=base<.5?2.*base*over:1.-2.*(1.-base)*(1.-over);",
    "else if(mode==4)r=1.-(1.-base)*(1.-over);return clamp(base+(r-base)*amount,0.,1.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float amount=clamp(values[19]/100.,0.,1.);if(amount<=0.||v.a<=0.)return v;",
    "int pattern=clamp(noWhole(values[0]),0,5);float scale=wavyScale>0.?wavyScale:1.;",
    "float cell=max(1.,clamp(values[1],4.,4000.)*scale);float random=clamp(values[2]/100.,0.,1.);",
    "float border=clamp(values[3],0.,500.)*scale;",
    "float deg=values[4]+values[5]*wavySeconds;float turn=(deg-360.*floor(deg/360.))*3.14159265358979/180.;",
    "float contrast=clamp(values[6],0.,500.)/100.,brightness=clamp(values[7],-100.,100.)/100.;",
    "uint seed=uint(noWhole(values[9]));vec4 b=noBox(s);vec2 c=(p-(b.xy+b.zw/2.))/cell;",
    "float t=ceShade(pattern,c,cell,border,seed,random,turn);if(values[8]>.5)t=1.-t;",
    "t=clamp((t-.5)*contrast+.5+brightness,0.,1.);int mode=clamp(noWhole(values[18]),0,4);",
    "vec3 d=vec3(values[10],values[11],values[12]),l=vec3(values[14],values[15],values[16]);",
    "vec3 r;for(int k=0;k<3;++k)r[k]=ceBlend(mode,v[k],d[k]+(l[k]-d[k])*t,amount);return vec4(r,v.a);}\0"
);
static CELLS_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    choice(c"pattern", c"Pattern", c"Bubbles\nCrystals\nPillows\nPlates\nStones\nVeins", 6, 0),
    number(c"size", c"Cell Size", 4.0, 4000.0, 60.0, 1.0, Some(c" px"), None),
    number(c"randomness", c"Randomness", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"border", c"Border", 0.0, 500.0, 3.0, 0.1, Some(c" px"), None),
    angle(c"evolution", c"Evolution", 0.0, None),
    number(c"speed", c"Evolution Speed", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}/s"), None),
    number(c"contrast", c"Contrast", 0.0, 500.0, 100.0, 1.0, Some(c" %"), None),
    number(c"brightness", c"Brightness", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"invert", c"Invert", false, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    color(c"dark", c"Dark", 0.0, 0.0, 0.0, 1.0),
    color(c"light", c"Light", 1.0, 1.0, 1.0, 1.0),
    choice(c"mode", c"Blend", BLENDS, 5, 0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static CELLS_HELP: Shared<[*const c_char; 14]> = Shared([
    c"The look of the cells: round bubbles, faceted crystals, puffy pillows, flat plates each its own shade, stones set in mortar, or only the veins between them".as_ptr(),
    c"How big a cell is, in layer pixels".as_ptr(),
    c"How far each cell's point strays from the cell's middle: at 0 the cells line up in a grid".as_ptr(),
    c"How wide the veins are, and the mortar between the stones".as_ptr(),
    c"Turns every cell's point round its middle; a whole turn comes back to the start, so it loops".as_ptr(),
    c"Keeps Evolution turning by itself, in degrees a second".as_ptr(),
    c"Spreads the shades apart from the middle grey, or draws them together".as_ptr(),
    c"Lightens or darkens the whole pattern".as_ptr(),
    c"Swaps light and dark".as_ptr(),
    c"Another Seed, other cells".as_ptr(),
    c"The colour of the darkest places".as_ptr(),
    c"The colour of the lightest places".as_ptr(),
    c"How the pattern meets the layer: in place of it, or added, multiplied, overlaid or screened over it".as_ptr(),
    c"How much of the pattern is laid on".as_ptr(),
]);

// ---- Pixel Stretch --------------------------------------------------------------------------
// The pixels on a line pulled out into streaks, the way music videos smear a
// frame: past Line, in Direction, every pixel shows the pixel of the line it
// lies straight out from. The layer's box is the picture: nothing outside it
// changes, and Edges says what the streaks take from beyond it.
const PS_LINE: usize = 0;
const PS_DIRECTION: usize = 2;
const PS_SIDES: usize = 3;
const PS_MODE: usize = 4;
const PS_LENGTH: usize = 5;
const PS_FADE: usize = 6;
const PS_VARIATION: usize = 7;
const PS_STREAK: usize = 8;
const PS_CHANGE: usize = 9;
const PS_SEED: usize = 10;
const PS_EDGE: usize = 11;
unsafe extern "C" fn stretch_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(clamp(value(v, PS_VARIATION, 0.0), 0.0, 100.0) > 0.0 && clamp(value(v, PS_CHANGE, 0.0), 0.0, 60.0) > 0.0)
}
/// Streak Size, Change Rate and Seed only matter with Variation.
unsafe extern "C" fn stretch_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let varied = clamp(value(values(v, n), PS_VARIATION, 0.0), 0.0, 100.0) > 0.0;
    if (parameter == 7 || parameter == 8 || parameter == 9) && !varied {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
fn stretch_scramble(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}
/// Everything a pixel needs, in raster pixels, in floats as the card has them.
struct StretchLook {
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
    cx: f32,
    cy: f32,
    dx: f32,
    dy: f32,
    nx: f32,
    ny: f32,
    length: f32,
    fade: f32,
    variation: f32,
    size: f32,
    both: bool,
    push: bool,
    epoch: i32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    clamp_edges: bool,
    seed: u32,
}
fn stretch_look(v: &[f32], context: &Context, width: i32, height: i32) -> StretchLook {
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        let place = raster_place(context, width, height);
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let (kbx, kby, kbw, kbh) = (bx as f32, by as f32, bw as f32, bh as f32);
    let scale = if context.scale > 0.0 { context.scale as f32 } else { 1.0 };
    let cx = kbx + kbw * clamp(value(v, PS_LINE, 50.0), -100.0, 200.0) / 100.0;
    let cy = kby + kbh * clamp(value(v, PS_LINE + 1, 50.0), -100.0, 200.0) / 100.0;
    let turns = f64::from(value(v, PS_DIRECTION, 90.0)) / 360.0;
    let angle = (turns - turns.floor()) * 6.283185307179586;
    let dx = angle.sin() as f32;
    let dy = (-angle.cos()) as f32;
    let change = clamp(value(v, PS_CHANGE, 0.0), 0.0, 60.0);
    // The box's own pixels, those whose middles lie in it.
    let x0 = (kbx - 0.5).ceil();
    let y0 = (kby - 0.5).ceil();
    let x1 = (kbx + kbw - 0.5).ceil() - 1.0;
    let y1 = (kby + kbh - 0.5).ceil() - 1.0;
    StretchLook {
        bx: kbx,
        by: kby,
        bw: kbw,
        bh: kbh,
        cx,
        cy,
        dx,
        dy,
        nx: -dy,
        ny: dx,
        both: clamp(whole(v, PS_SIDES, 0), 0, 1) != 0,
        push: clamp(whole(v, PS_MODE, 0), 0, 1) != 0,
        length: clamp(value(v, PS_LENGTH, 0.0), 0.0, 20000.0) * scale,
        fade: clamp(value(v, PS_FADE, 0.0), 0.0, 100.0) / 100.0,
        variation: clamp(value(v, PS_VARIATION, 0.0), 0.0, 100.0) / 100.0,
        size: clamp(value(v, PS_STREAK, 8.0), 1.0, 1000.0) * scale,
        epoch: if change > 0.0 { trunc_i32((context.seconds as f32 * change).floor()) } else { 0 },
        seed: stretch_scramble((max(0, whole(v, PS_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(41)),
        clamp_edges: clamp(whole(v, PS_EDGE, 1), 0, 1) == 1,
        x0: trunc_i32(clamp(x0, 0.0, width as f32)),
        y0: trunc_i32(clamp(y0, 0.0, height as f32)),
        x1: trunc_i32(clamp(x1, -1.0, (width - 1) as f32)),
        y1: trunc_i32(clamp(y1, -1.0, (height - 1) as f32)),
    }
}
/// How far a streak from (qx, qy) running along (ux, uy) goes before it leaves the box.
#[inline]
fn stretch_far(k: &StretchLook, qx: f32, qy: f32, ux: f32, uy: f32) -> f32 {
    let mut exit_at = 3.0e38f32;
    if ux > 1e-6 {
        exit_at = min(exit_at, (k.bx + k.bw - qx) / ux);
    } else if ux < -1e-6 {
        exit_at = min(exit_at, (k.bx - qx) / ux);
    }
    if uy > 1e-6 {
        exit_at = min(exit_at, (k.by + k.bh - qy) / uy);
    } else if uy < -1e-6 {
        exit_at = min(exit_at, (k.by - qy) / uy);
    }
    max(exit_at, 0.0)
}
unsafe extern "C" fn stretch_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let k = stretch_look(v, &context, width, height);
    if k.x1 < k.x0 || k.y1 < k.y0 {
        return 0;
    }
    let pixels = Pixels::new(pixels, stride);
    // The box as it came, for the streaks to take from.
    let across = k.x1 - k.x0 + 1;
    let down = k.y1 - k.y0 + 1;
    let line = across as usize * 4;
    let mut kept = Scratch::new(line * down as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, down, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row k.y0 + y of the host's picture, and row y of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(pixels.row_ptr(k.y0 + y).add(k.x0 as usize * 4), copy.at(y as usize * line), line) };
        }
    });
    let source = kept.as_slice();
    // The picture between pixels, as on the card: Edges says what lies beyond the box.
    let sample = {
        #[inline(always)]
        |sx: f32, sy: f32| -> [f32; 4] {
            let (qx, qy) = (sx - 0.5, sy - 0.5);
            let (fx, fy) = (qx.floor(), qy.floor());
            let x0 = trunc_i32(clamp(fx, -2.0, (width + 1) as f32));
            let y0 = trunc_i32(clamp(fy, -2.0, (height + 1) as f32));
            let (tx, ty) = (qx - fx, qy - fy);
            let w = [(1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty];
            let xs = [x0, x0 + 1, x0, x0 + 1];
            let ys = [y0, y0, y0 + 1, y0 + 1];
            let mut out = [0.0f32; 4];
            for c in 0..4 {
                let (mut x, mut y) = (xs[c] - k.x0, ys[c] - k.y0);
                if k.clamp_edges {
                    x = clamp(x, 0, across - 1);
                    y = clamp(y, 0, down - 1);
                } else if x < 0 || y < 0 || x >= across || y >= down {
                    continue;
                }
                let at = (y as usize * across as usize + x as usize) * 4;
                for ch in 0..4 {
                    out[ch] += source[at + ch] * w[c];
                }
            }
            out
        }
    };
    let w_px = width as usize;
    for_rows(&context, down, #[inline(always)] |begin, end| {
        for y in k.y0 + begin..k.y0 + end {
            // SAFETY: row y of the host's picture, this worker's alone.
            let row = unsafe { pixels.floats(y, w_px * 4) };
            let py = y as f32 + 0.5;
            for x in k.x0..=k.x1 {
                let px = x as f32 + 0.5;
                let (ox, oy) = (px - k.cx, py - k.cy);
                let mut t = ox * k.dx + oy * k.dy;
                let s = ox * k.nx + oy * k.ny;
                let (mut ux, mut uy) = (k.dx, k.dy);
                let mut side = 0u32;
                if k.both && t < 0.0 {
                    t = -t;
                    ux = -k.dx;
                    uy = -k.dy;
                    side = 1;
                }
                if !(t > 0.0) {
                    continue;
                }
                // The pixel of the line this one lies straight out from.
                let (qx, qy) = (px - t * ux, py - t * uy);
                let mut reach = if k.length > 0.0 { k.length } else { stretch_far(&k, qx, qy, ux, uy) };
                if k.variation > 0.0 {
                    let piece = trunc_i32(clamp((s / k.size).floor(), -1.0e9, 1.0e9));
                    let h = stretch_scramble(
                        k.seed ^ (piece as u32).wrapping_mul(0x8DA6B343) ^ (k.epoch as u32).wrapping_mul(0xD8163841) ^ side.wrapping_mul(0xCB1AB31F),
                    );
                    reach *= 1.0 - k.variation * ((h >> 8) as f32 / 16777216.0);
                }
                // Whole inside the streak, gone past its end, a pixel's blend between.
                let w = clamp(reach - t + 0.5, 0.0, 1.0);
                let thin = if k.fade > 0.0 && reach > 0.0 { clamp(1.0 - k.fade * t / reach, 0.0, 1.0) } else { 1.0 };
                let cover = w * thin;
                let o = &mut row[x as usize * 4..x as usize * 4 + 4];
                if !k.push && !(cover > 0.0) {
                    continue;
                }
                let mut streak = [0.0f32; 4];
                let mut under = [0.0f32; 4];
                if cover > 0.0 {
                    streak = sample(qx, qy);
                }
                if k.push {
                    if w < 1.0 {
                        under = sample(px - reach * ux, py - reach * uy);
                    }
                    for c in 0..4 {
                        o[c] = streak[c] * cover + under[c] * (1.0 - w);
                    }
                } else {
                    for c in 0..4 {
                        o[c] = o[c] * (1.0 - cover) + streak[c] * cover;
                    }
                }
            }
        }
    });
    0
}
static STRETCH_PARAMETERS: Shared<[Parameter; 11]> = Shared([
    point(c"line", c"Line", 50.0, 50.0, None),
    angle(c"direction", c"Direction", 90.0, None),
    choice(c"sides", c"Sides", c"One Side\nBoth Sides", 2, 0),
    choice(c"mode", c"Mode", c"Stretch Over\nPush Apart", 2, 0),
    number(c"length", c"Length", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"fade", c"Fade", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"variation", c"Variation", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"streak", c"Streak Size", 1.0, 1000.0, 8.0, 0.5, Some(c" px"), None),
    number(c"change", c"Change Rate", 0.0, 60.0, 0.0, 0.5, Some(c" /s"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    choice(c"edges", c"Edges", c"Transparent\nClamp", 2, 1),
]);
static STRETCH_HELP: Shared<[*const c_char; 11]> = Shared([
    c"The line the streaks start from: the pixels on it are pulled out".as_ptr(),
    c"Which way the streaks run from Line: 0 up, 90 to the right".as_ptr(),
    c"Streak one way from Line, or both ways".as_ptr(),
    c"Cover the picture with the streaks, or push the picture past them out of the way".as_ptr(),
    c"How far the streaks run, in layer pixels (0: to the layer's edge)".as_ptr(),
    c"How much each streak thins out toward its end".as_ptr(),
    c"How much the streaks' lengths differ from one another".as_ptr(),
    c"How wide a piece of Line each length covers, in layer pixels".as_ptr(),
    c"How many times a second the lengths change (0 holds them)".as_ptr(),
    c"Other lengths".as_ptr(),
    c"What the streaks take from beyond the layer's edge: nothing, or the edge".as_ptr(),
]);
// The same on the card, a pixel at a time.
const STRETCH_SHADER: &str = concat!(
    r#"
uint psScramble(uint h) { h ^= h >> 16u; h *= 0x7feb352du; h ^= h >> 15u; h *= 0x846ca68bu; h ^= h >> 16u; return h; }
int psWhole(float v) { return int(v < 0. ? -floor(-v + .5) : floor(v + .5)); }
vec4 psTexel(int x, int y, bool clampEdges, ivec4 pool) {
  if (clampEdges) { x = clamp(x, pool.x, pool.z); y = clamp(y, pool.y, pool.w); }
  else if (x < pool.x || y < pool.y || x > pool.z || y > pool.w) return vec4(0.);
  vec4 t = wavyPixel(ivec2(x, y));
  return vec4(t.rgb * t.a, t.a);
}
vec4 psSample(vec2 at, bool clampEdges, ivec4 pool, vec2 s) {
  vec2 q = at - .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(clamp(f, vec2(-2.), s + 1.));
  vec2 t = q - f;
  return (psTexel(i.x, i.y, clampEdges, pool) * (1. - t.x) + psTexel(i.x + 1, i.y, clampEdges, pool) * t.x) * (1. - t.y) +
         (psTexel(i.x, i.y + 1, clampEdges, pool) * (1. - t.x) + psTexel(i.x + 1, i.y + 1, clampEdges, pool) * t.x) * t.y;
}
float psFar(vec4 b, vec2 q, vec2 u) {
  float exitAt = 3.0e38;
  if (u.x > 1e-6) exitAt = min(exitAt, (b.x + b.z - q.x) / u.x);
  else if (u.x < -1e-6) exitAt = min(exitAt, (b.x - q.x) / u.x);
  if (u.y > 1e-6) exitAt = min(exitAt, (b.y + b.w - q.y) / u.y);
  else if (u.y < -1e-6) exitAt = min(exitAt, (b.y - q.y) / u.y);
  return max(exitAt, 0.);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 b = wavyBox;
  if (!(b.z > 0. && b.w > 0.)) b = vec4(0., 0., s);
  vec2 first = ceil(b.xy - .5), last = ceil(b.xy + b.zw - .5) - 1.;
  ivec4 pool = ivec4(int(clamp(first.x, 0., s.x)), int(clamp(first.y, 0., s.y)),
                     int(clamp(last.x, -1., s.x - 1.)), int(clamp(last.y, -1., s.y - 1.)));
  ivec2 at = ivec2(floor(p));
  if (at.x < pool.x || at.y < pool.y || at.x > pool.z || at.y > pool.w) return v;
  float scale = wavyScale > 0. ? wavyScale : 1.;
  vec2 c = vec2(b.x + b.z * clamp(param_line.x, -100., 200.) / 100., b.y + b.w * clamp(param_line.y, -100., 200.) / 100.);
  float turns = param_direction / 360.;
  turns -= floor(turns);
  vec2 dir = vec2(sin(turns * 6.28318531), -cos(turns * 6.28318531));
  vec2 nrm = vec2(-dir.y, dir.x);
  bool both = clamp(param_sides, 0, 1) == 1, push = clamp(param_mode, 0, 1) == 1;
  float runs = clamp(param_length, 0., 20000.) * scale;
  float fade = clamp(param_fade, 0., 100.) / 100.;
  float variation = clamp(param_variation, 0., 100.) / 100.;
  float size = clamp(param_streak, 1., 1000.) * scale;
  float change = clamp(param_change, 0., 60.);
  int epoch = change > 0. ? int(floor(wavySeconds * change)) : 0;
  uint seed = psScramble(uint(max(0, psWhole(param_seed))) * 7919u + 41u);
  bool clampEdges = clamp(param_edges, 0, 1) == 1;
  vec2 o = p - c;
  float t = o.x * dir.x + o.y * dir.y;
  float along = o.x * nrm.x + o.y * nrm.y;
  vec2 u = dir;
  uint side = 0u;
  if (both && t < 0.) { t = -t; u = -dir; side = 1u; }
  if (!(t > 0.)) return v;
  vec2 q = p - t * u;
  float reach = runs > 0. ? runs : psFar(b, q, u);
  if (variation > 0.) {
    int piece = int(clamp(floor(along / size), -1.0e9, 1.0e9));
    uint h = psScramble(seed ^ (uint(piece) * 0x8DA6B343u) ^ (uint(epoch) * 0xD8163841u) ^ (side * 0xCB1AB31Fu));
    reach *= 1. - variation * (float(h >> 8u) / 16777216.);
  }
  float w = clamp(reach - t + .5, 0., 1.);
  float thin = fade > 0. && reach > 0. ? clamp(1. - fade * t / reach, 0., 1.) : 1.;
  float cover = w * thin;
  if (!push && !(cover > 0.)) return v;
  vec4 streak = cover > 0. ? psSample(q, clampEdges, pool, s) : vec4(0.);
  vec4 o4;
  if (push) {
    vec4 under = w < 1. ? psSample(p - reach * u, clampEdges, pool, s) : vec4(0.);
    o4 = streak * cover + under * (1. - w);
  } else {
    o4 = vec4(v.rgb * v.a, v.a) * (1. - cover) + streak * cover;
  }
  return o4.a > 0. ? vec4(o4.rgb / o4.a, o4.a) : vec4(0.);
}"#,
    "\0"
);
const fn stretch() -> Effect {
    let mut e = Effect::new(
        c"Pixel Stretch",
        c"Pixel Stretch",
        c"Noise & Distort",
        4,
        WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE,
        &STRETCH_PARAMETERS.0,
    ).at_any_size_inside();
    e.process = Some(stretch_process);
    e.varies = Some(stretch_varies);
    e.shader = text(STRETCH_SHADER);
    e.help = STRETCH_HELP.0.as_ptr();
    e.control_state = Some(stretch_controls);
    e
}

// ---- HLS Noise ------------------------------------------------------------------------------
// Noise in a pixel's hue, lightness and saturation, each with its own amount and
// its own field. Evolution walks from one pattern to the next, each whole step a
// new one and the steps between blended without the noise growing fainter half
// way. Cells are counted from the layer's middle in the whole raster's pixels, so
// a strip at a time draws the same noise as the whole raster, and the noise stays
// on the layer.
const HN_TYPE: usize = 0;
const HN_HUE: usize = 1;
const HN_EVOLUTION: usize = 5;
const HN_SIZE: usize = 4;
const HN_SPEED: usize = 6;
const HN_SEED: usize = 7;
fn hls_amount(v: &[f32], c: usize) -> f32 {
    clamp(divided(v, HN_HUE + c, if c == 1 { 20.0 } else { 0.0 }, 100.0), 0.0, 1.0)
}
fn hls_is_inert(v: &[f32]) -> bool {
    !(0..3).any(|c| hls_amount(v, c) > 0.0)
}
unsafe extern "C" fn hls_noise_inert(v: *const f32, n: i32) -> i32 {
    i32::from(hls_is_inert(values(v, n)))
}
unsafe extern "C" fn hls_noise_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!hls_is_inert(v) && value(v, HN_SPEED, 0.0) > 0.0)
}
struct HlsNoise {
    kind: i32,
    cell: i32,
    amount: [f32; 3], // hue, lightness, saturation
    from: u32,        // the patterns either side of Evolution
    to: u32,
    between: f32, // how far toward the second
    norm: f32,    // what keeps the blend as strong
}
fn hls_noise_from(v: &[f32], context: &Context) -> HlsNoise {
    let kind = clamp(whole(v, HN_TYPE, 0), 0, 2);
    let amount = [hls_amount(v, 0), hls_amount(v, 1), hls_amount(v, 2)];
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let cell = max(1, lround_f64(clamp(f64::from(value(v, HN_SIZE, 1.0)), 0.5, 200.0) * scale));
    let at = f64::from(value(v, HN_EVOLUTION, 0.0)) + context.seconds * max(0.0, f64::from(value(v, HN_SPEED, 0.0)));
    let base = at.floor();
    let seed = (whole(v, HN_SEED, 1) as u32).wrapping_mul(2654435761);
    let from = seed.wrapping_add((trunc_i64(base) as u32).wrapping_mul(40503));
    let to = seed.wrapping_add((trunc_i64(base).wrapping_add(1) as u32).wrapping_mul(40503));
    let t = (at - base) as f32;
    let between = t * t * (3.0 - 2.0 * t);
    let norm = 1.0 / ((1.0 - between) * (1.0 - between) + between * between).sqrt();
    HlsNoise { kind, cell, amount, from, to, between, norm }
}
fn hls_cell(seed: u32, gx: i32, gy: i32, channel: u32, kind: i32) -> f32 {
    let r = (hash_cell(seed, gx, gy, channel) & 0xffff) as f32 / 65535.0 * 2.0 - 1.0;
    if kind == 1 {
        r * r.abs()
    } else {
        r
    }
}
unsafe extern "C" fn hls_noise_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || hls_is_inert(v) {
        return 0;
    }
    let k = hls_noise_from(v, &context);
    let place = raster_place(&context, width, height);
    let grain = k.kind == 2;
    let both = k.between > 0.0;
    let cell = k.cell as f32;
    // Cells counted from the layer's middle, in cells: the grain stays on the
    // layer whatever its raster, and a larger Grain Size grows it from there
    // (the C++ counted from the raster's corner).
    let (mx, my) = {
        let (bx, by, bw, bh) = box_or_raster(&context, place.width, place.height);
        ((bx + bw / 2.0) as f32, (by + bh / 2.0) as f32)
    };
    let along = |at: i32, middle: f32| (at as f32 + 0.5 - middle) / cell;
    // The cells a row's pixels read, along x: Grain reads each pixel's cell and
    // the next one, its blob melting between the two middles.
    let first_x = place.x;
    let last_x = place.x.wrapping_add(width).wrapping_sub(1);
    let g0 = if grain { trunc_i32((along(first_x, mx) - 0.5).floor()) } else { trunc_i32(along(first_x, mx).floor()) };
    let g1 = if grain { trunc_i32((along(last_x, mx) - 0.5).floor()).wrapping_add(1) } else { trunc_i32(along(last_x, mx).floor()) };
    let count = (g1 - g0 + 1).max(0) as usize;
    let pixels = Pixels::new(pixels, stride);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        // Each row's cells hashed once rather than for every pixel in them, laid
        // out [channel][pattern][upper or lower row][cell].
        let mut cells = vec![0.0f32; count * 12];
        let lane = |c: usize, p: usize, r: usize| ((c * 2 + p) * 2 + r) * count;
        for y in begin..end {
            let py = place.y.wrapping_add(y);
            let mut gy = trunc_i32(along(py, my).floor());
            let mut ty = 0.0f32;
            if grain {
                let fy = along(py, my) - 0.5;
                let yf = fy.floor();
                let uy = fy - yf;
                gy = trunc_i32(yf);
                ty = uy * uy * (3.0 - 2.0 * uy);
            }
            for c in 0..3 {
                if !(k.amount[c] > 0.0) {
                    continue;
                }
                for p in 0..if both { 2 } else { 1 } {
                    for r in 0..if grain { 2 } else { 1 } {
                        let at = lane(c, p, r);
                        let out = &mut cells[at..at + count];
                        for g in g0..=g1 {
                            out[(g - g0) as usize] = hls_cell(if p == 1 { k.to } else { k.from }, g, gy.wrapping_add(r as i32), c as u32 + 1, if grain { 0 } else { k.kind });
                        }
                    }
                }
            }
            // SAFETY: row y of the host's picture, this worker's alone.
            let line = unsafe { pixels.floats(y, w * 4) };
            for x in 0..width {
                let q = &mut line[x as usize * 4..x as usize * 4 + 4];
                if !(q[3] > 0.0) {
                    continue;
                }
                let px = place.x.wrapping_add(x);
                let mut at = trunc_i32(along(px, mx).floor()) - g0;
                let mut tx = 0.0f32;
                if grain {
                    let fx = along(px, mx) - 0.5;
                    let xf = fx.floor();
                    let ux = fx - xf;
                    at = trunc_i32(xf) - g0;
                    tx = ux * ux * (3.0 - 2.0 * ux);
                }
                // One channel's noise here, -1..1: each pattern's cell, or its blob,
                // and the two patterns blended at an Evolution between them.
                let noise = {
                    #[inline(always)]
                    |c: usize| -> f32 {
                        let mut made = [0.0f32; 2];
                        for p in 0..if both { 2 } else { 1 } {
                            let upper = &cells[lane(c, p, 0)..lane(c, p, 0) + count];
                            let a = at as usize;
                            if !grain {
                                made[p] = upper[a];
                                continue;
                            }
                            let lower = &cells[lane(c, p, 1)..lane(c, p, 1) + count];
                            let top = upper[a] + (upper[a + 1] - upper[a]) * tx;
                            let bottom = lower[a] + (lower[a + 1] - lower[a]) * tx;
                            made[p] = top + (bottom - top) * ty;
                        }
                        if both {
                            clamp((made[0] + (made[1] - made[0]) * k.between) * k.norm, -1.0, 1.0)
                        } else {
                            made[0]
                        }
                    }
                };
                // Into hue, saturation and lightness...
                let (r, g, b) = (clamp(q[0], 0.0, 1.0), clamp(q[1], 0.0, 1.0), clamp(q[2], 0.0, 1.0));
                let hi = max(max(r, g), b);
                let lo = min(min(r, g), b);
                let d = hi - lo;
                let (mut h, mut s, mut l) = (0.0f32, 0.0f32, (hi + lo) * 0.5);
                if d >= 1e-7 {
                    h = (if hi == r {
                        (g - b) / d
                    } else if hi == g {
                        (b - r) / d + 2.0
                    } else {
                        (r - g) / d + 4.0
                    }) / 6.0;
                    if h < 0.0 {
                        h += 1.0;
                    }
                    s = d / (1.0 - (2.0 * l - 1.0).abs());
                }
                // ...each moved by its own noise...
                if k.amount[0] > 0.0 {
                    h += noise(0) * k.amount[0] * 0.5;
                }
                if k.amount[1] > 0.0 {
                    let moved = noise(1) * k.amount[1];
                    l = if moved >= 0.0 { l + (1.0 - l) * moved } else { l + l * moved };
                }
                if k.amount[2] > 0.0 {
                    s = clamp(s * (1.0 + noise(2) * k.amount[2]), 0.0, 1.0);
                }
                // ...and back.
                h -= h.floor();
                s = clamp(s, 0.0, 1.0);
                l = clamp(l, 0.0, 1.0);
                if s < 1e-7 {
                    q[0] = l;
                    q[1] = l;
                    q[2] = l;
                    continue;
                }
                let top = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
                let bottom = 2.0 * l - top;
                let scaled = h * 6.0;
                let sector = max(0, min(5, trunc_i32(scaled)));
                let f = scaled - sector as f32;
                let rising = bottom + (top - bottom) * f;
                let falling = bottom + (top - bottom) * (1.0 - f);
                let out = [[top, rising, bottom], [falling, top, bottom], [bottom, top, rising], [bottom, falling, top], [rising, bottom, top], [top, bottom, falling]];
                q[..3].copy_from_slice(&out[sector as usize]);
            }
        }
    });
    0
}
// The same on the card, step for step.
const HLS_NOISE_SHADER: &str = concat!(
    distort_glsl!(),
    r#"
uint hnHash(uint seed, int gx, int gy, uint c) {
  uint h = seed ^ (uint(gx) * 374761393u) ^ (uint(gy) * 668265263u) ^ (c * 2246822519u);
  h = (h ^ (h >> 13u)) * 1274126177u;
  h ^= h >> 16u;
  return h;
}
float hnCell(uint seed, int gx, int gy, uint c, int type) {
  float r = float(hnHash(seed, gx, gy, c) & 0xffffu) / 65535. * 2. - 1.;
  return type == 1 ? r * abs(r) : r;
}
// r: the pixel's middle measured from the layer's.
float hnPattern(int type, int cell, uint seed, vec2 r, uint c) {
  if (type != 2) {
    ivec2 g = ivec2(floor(r / float(cell)));
    return hnCell(seed, g.x, g.y, c, type);
  }
  vec2 f = r / float(cell) - .5;
  vec2 f0 = floor(f);
  ivec2 i = ivec2(f0);
  vec2 u = f - f0;
  vec2 t = u * u * (3. - 2. * u);
  float a = hnCell(seed, i.x, i.y, c, 0), b = hnCell(seed, i.x + 1, i.y, c, 0);
  float d = hnCell(seed, i.x, i.y + 1, c, 0), e = hnCell(seed, i.x + 1, i.y + 1, c, 0);
  float top = a + (b - a) * t.x, bottom = d + (e - d) * t.x;
  return top + (bottom - top) * t.y;
}
float hnValue(int type, int cell, uint from, uint to, float between, float norm, vec2 q, uint c) {
  float a = hnPattern(type, cell, from, q, c);
  if (!(between > 0.)) return a;
  float b = hnPattern(type, cell, to, q, c);
  return clamp((a + (b - a) * between) * norm, -1., 1.);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec3 amount = vec3(clamp(values[1] / 100., 0., 1.), clamp(values[2] / 100., 0., 1.), clamp(values[3] / 100., 0., 1.));
  if (!(amount.x > 0. || amount.y > 0. || amount.z > 0.) || !(v.a > 0.)) return v;
  int type = clamp(noWhole(values[0]), 0, 2);
  int cell = max(1, noWhole(clamp(values[4], .5, 200.) * wavyScale));
  float at = values[5] + wavySeconds * max(0., values[6]);
  float base = floor(at);
  uint seed = uint(noWhole(values[7])) * 2654435761u;
  uint from = seed + uint(int(base)) * 40503u, to = seed + uint(int(base) + 1) * 40503u;
  float t = at - base;
  float between = t * t * (3. - 2. * t);
  float norm = 1. / sqrt((1. - between) * (1. - between) + between * between);
  vec2 q = floor(p) + .5 - noMiddle(s);
  vec3 c = clamp(v.rgb, 0., 1.);
  float hi = max(c.r, max(c.g, c.b)), lo = min(c.r, min(c.g, c.b)), d = hi - lo;
  float h = 0., sat = 0., l = (hi + lo) * .5;
  if (d >= 1e-7) {
    h = (hi == c.r ? (c.g - c.b) / d : hi == c.g ? (c.b - c.r) / d + 2. : (c.r - c.g) / d + 4.) / 6.;
    if (h < 0.) h += 1.;
    sat = d / (1. - abs(2. * l - 1.));
  }
  if (amount.x > 0.) h += hnValue(type, cell, from, to, between, norm, q, 1u) * amount.x * .5;
  if (amount.y > 0.) {
    float moved = hnValue(type, cell, from, to, between, norm, q, 2u) * amount.y;
    l = moved >= 0. ? l + (1. - l) * moved : l + l * moved;
  }
  if (amount.z > 0.) sat = clamp(sat * (1. + hnValue(type, cell, from, to, between, norm, q, 3u) * amount.z), 0., 1.);
  h -= floor(h);
  sat = clamp(sat, 0., 1.);
  l = clamp(l, 0., 1.);
  if (sat < 1e-7) return vec4(vec3(l), v.a);
  float top = l < .5 ? l * (1. + sat) : l + sat - l * sat, bottom = 2. * l - top;
  float scaled = h * 6.;
  int sector = min(5, int(scaled));
  float f = scaled - float(sector);
  float rising = bottom + (top - bottom) * f, falling = bottom + (top - bottom) * (1. - f);
  vec3 o = sector == 0 ? vec3(top, rising, bottom) : sector == 1 ? vec3(falling, top, bottom) :
           sector == 2 ? vec3(bottom, top, rising) : sector == 3 ? vec3(bottom, falling, top) :
           sector == 4 ? vec3(rising, bottom, top) : vec3(top, bottom, falling);
  return vec4(o, v.a);
}"#,
    "\0"
);
static HLS_NOISE_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    choice(c"type", c"Noise", c"Even\nSquared\nGrain", 3, 0),
    number(c"hue", c"Hue", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"lightness", c"Lightness", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"saturation", c"Saturation", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"size", c"Grain Size", 0.5, 200.0, 1.0, 0.5, Some(c" px"), None),
    number(c"evolution", c"Evolution", -1000.0, 1000.0, 0.0, 0.05, None, None),
    number(c"speed", c"Speed (0 = still)", 0.0, 60.0, 0.0, 0.1, None, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static HLS_NOISE_HELP: Shared<[*const c_char; 8]> = Shared([
    c"Even: the noise spread evenly. Squared: most pixels stay near where they were and a few stray far. Grain: the cells melted into soft blobs".as_ptr(),
    c"How far the hue may turn either way round the colour circle: 100 is half a turn".as_ptr(),
    c"How far the lightness may move toward white or toward black".as_ptr(),
    c"How much richer or greyer the colours may get; greys stay grey".as_ptr(),
    c"How big a cell of the noise is, in layer pixels".as_ptr(),
    c"Walks from one pattern to the next: each whole step is a new pattern, and the steps between blend smoothly".as_ptr(),
    c"How many steps of Evolution a second the noise takes by itself".as_ptr(),
    c"Another number, another pattern".as_ptr(),
]);

// ---- Endless Spiral -------------------------------------------------------------------------
// The layer's picture set in place of its own middle, smaller, and again in the
// middle of that, without end -- and the copies rolled into a spiral running in
// to the middle, each still meeting the next edge to edge all the way round.
//
// Where a pixel reads from is worked out from how far out it is -- the log of its
// gauge, 1 on the box's edge -- and its angle: one copy further in is the gauge
// less the log of Inner Size, the angle turned on by Turn Each Copy.
const EZ_CENTRE: usize = 0;
const EZ_ARMS: usize = 2;
const EZ_INNER: usize = 3;
const EZ_ZOOM: usize = 4;
const EZ_SPEED: usize = 5;
const EZ_TURN: usize = 6;
const EZ_SHAPE: usize = 7;
unsafe extern "C" fn endless_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), EZ_SPEED, 0.0).abs() > 1e-6)
}
unsafe extern "C" fn endless_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let (bx, by, bw, bh) = box_or_raster(&context, width, height);
    if bw < 4.0 || bh < 4.0 {
        return 0;
    }
    let (left, top, right, bottom) = (bx as f32, by as f32, (bx + bw) as f32, (by + bh) as f32);
    let middle = centre_of(&context, width, height, value(v, EZ_CENTRE, 50.0), value(v, EZ_CENTRE + 1, 50.0));
    let cx = clamp(middle.x, left + 1.0, right - 1.0);
    let cy = clamp(middle.y, top + 1.0, bottom - 1.0);
    let (to_left, to_right, to_top, to_bottom) = (cx - left, right - cx, cy - top, bottom - cy);
    let side = min(min(to_left, to_right), min(to_top, to_bottom));
    let circle = whole(v, EZ_SHAPE, 0) == 1;
    // How far out from Center a point is: 1 on the box's edge, or the circle's.
    let gauge = {
        #[inline(always)]
        |gx: &Run, gy: &Run| -> Run {
            if circle {
                run(|i| (gx[i] * gx[i] + gy[i] * gy[i]).sqrt() / side)
            } else {
                let far = |at: f32, after: f32, before: f32| if at >= 0.0 { at / after } else { -at / before };
                run(|i| max(far(gx[i], to_right, to_left), far(gy[i], to_bottom, to_top)))
            }
        }
    };
    let inner = clamp(value(v, EZ_INNER, 40.0), 5.0, 95.0) / 100.0;
    let period = -inner.ln();
    // How far in, in copies: only the part of a copy counts, a whole one is the same picture.
    let flown = f64::from(value(v, EZ_ZOOM, 0.0)) / 100.0 + f64::from(value(v, EZ_SPEED, 0.0)) * context.seconds;
    let part = (flown - flown.floor()) as f32;
    let tau = 6.28318531f32;
    let mut turn = (f64::from(value(v, EZ_TURN, 0.0)) * 3.14159265358979323846 / 180.0) as f32;
    turn -= tau * (turn / tau + 0.5).floor();
    let arms = clamp(whole(v, EZ_ARMS, 1), -8, 8) as f32;
    let twist = arms * period / tau;
    let along = 1.0 - arms * turn / tau;
    let straight = arms == 0.0 && turn == 0.0;
    distort(Pixels::new(pixels, stride), width, height, 0, &context, #[inline(always)] |px, py, sx, sy| {
        let (dx, dy) = (run(|i| px[i] - cx), py - cy);
        let out = gauge(&dx, &[dy; RUN]);
        let log_out = run(|i| quick::ln(f64::from(max(out[i], 1e-9))) as f32);
        if straight {
            // Only nearer the middle or further out: as many copies as bring the point into the first.
            for i in 0..RUN {
                let read_out = log_out[i] - part * period;
                let level = (-read_out / period).floor();
                let k = quick::exp_f32((level - part) * period);
                sx[i] = cx + dx[i] * k;
                sy[i] = cy + dy * k;
            }
        } else {
            let angle_out = run(|i| quick::atan2_f32(dy, dx[i]));
            let read_out = run(|i| along * log_out[i] + twist * angle_out[i] - part * period);
            let level = run(|i| (-read_out[i] / period).floor());
            let (mut ax, mut ay) = ([0.0f32; RUN], [0.0f32; RUN]);
            for i in 0..RUN {
                let read_angle = along * angle_out[i] - twist * log_out[i] + part * turn;
                (ay[i], ax[i]) = quick::sin_cos_f32(read_angle - level[i] * turn);
            }
            let there = gauge(&ax, &ay);
            for i in 0..RUN {
                let log_in = read_out[i] + level[i] * period;
                let out = quick::exp_f32(log_in) / there[i];
                sx[i] = cx + ax[i] * out;
                sy[i] = cy + ay[i] * out;
            }
        }
        for i in 0..RUN {
            let there = (px[i] >= left) & (py >= top) & (px[i] < right) & (py < bottom);
            sx[i] = if there { clamp(sx[i], left + 0.5, right - 0.5) } else { -1e6 };
            sy[i] = if there { clamp(sy[i], top + 0.5, bottom - 0.5) } else { -1e6 };
        }
    });
    0
}
const ENDLESS_SHADER: &str = concat!(
    distort_glsl!(),
    "float ezGauge(vec2 d,bool circle,float side,vec4 room){",
    "return circle?sqrt(d.x*d.x+d.y*d.y)/side:max(d.x>=0.?d.x/room.y:-d.x/room.x,d.y>=0.?d.y/room.w:-d.y/room.z);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "vec4 b=noBox(s);if(b.z<4.||b.w<4.)return v;",
    "float left=b.x,top=b.y,right=b.x+b.z,bottom=b.y+b.w;",
    "vec2 c=vec2(left+b.z*clamp(values[0],-100.,200.)/100.,top+b.w*clamp(values[1],-100.,200.)/100.);",
    "c=vec2(clamp(c.x,left+1.,right-1.),clamp(c.y,top+1.,bottom-1.));",
    "if(p.x<left||p.y<top||p.x>=right||p.y>=bottom)return vec4(0.);",
    "vec4 room=vec4(c.x-left,right-c.x,c.y-top,bottom-c.y);float side=min(min(room.x,room.y),min(room.z,room.w));",
    "bool circle=noWhole(values[7])==1;",
    "float inner=clamp(values[3],5.,95.)/100.;float period=-log(inner);",
    "float flown=values[4]/100.+values[5]*wavySeconds;float part=flown-floor(flown);float tau=6.28318531;",
    "float turn=values[6]*3.14159265358979/180.;turn-=tau*floor(turn/tau+.5);",
    "float arms=float(clamp(noWhole(values[2]),-8,8));float twist=arms*period/tau,along=1.-arms*turn/tau;",
    "vec2 d=p-c;float logOut=log(max(ezGauge(d,circle,side,room),1e-9));vec2 at;",
    "if(arms==0.&&turn==0.){float readOut=logOut-part*period;float level=floor(-readOut/period);",
    "at=c+d*exp((level-part)*period);}",
    "else{float angleOut=(d.x==0.&&d.y==0.)?0.:atan(d.y,d.x);",
    "float readOut=along*logOut+twist*angleOut-part*period;float readAngle=along*angleOut-twist*logOut+part*turn;",
    "float level=floor(-readOut/period);float logIn=readOut+level*period,angleIn=readAngle-level*turn;",
    "vec2 a=vec2(cos(angleIn),sin(angleIn));at=c+a*(exp(logIn)/ezGauge(a,circle,side,room));}",
    "at=vec2(clamp(at.x,left+.5,right-.5),clamp(at.y,top+.5,bottom-.5));",
    "return noStraight(noDistort(at,0));}\0"
);
static ENDLESS_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    point(c"center", c"Center", 50.0, 50.0, None),
    number(c"arms", c"Spiral Arms", -8.0, 8.0, 1.0, 1.0, None, None),
    number(c"inner", c"Inner Size", 5.0, 95.0, 40.0, 0.5, Some(c" %"), None),
    number(c"zoom", c"Zoom", -100000.0, 100000.0, 0.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Zoom Speed", -20.0, 20.0, 0.0, 0.05, Some(c" /s"), None),
    angle(c"turn", c"Turn Each Copy", 0.0, None),
    choice(c"shape", c"Repeat Shape", c"Box\nRound", 2, 0),
]);
static ENDLESS_HELP: Shared<[*const c_char; 7]> = Shared([
    c"Where the spiral runs in to".as_ptr(),
    c"How many arms the spiral has, below 0 wound the other way (0 lays the copies straight in)".as_ptr(),
    c"How big each copy is against the one round it".as_ptr(),
    c"How far in along the spiral: 100% is one whole copy, so every hundred loops round (key it to fly in)".as_ptr(),
    c"How many copies a second it flies in by itself, out below 0 (0 holds it at Zoom)".as_ptr(),
    c"How far each copy is turned against the one round it".as_ptr(),
    c"The copies as the layer's box, or as the circle in it, its corners then showing the copy round the layer".as_ptr(),
]);
const fn endless() -> Effect {
    let mut e = Effect::new(c"Endless Spiral", c"Endless Spiral", DISTORT, 4, WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &ENDLESS_PARAMETERS.0).halves();
    e.process = Some(endless_process);
    e.varies = Some(endless_varies);
    e.shader = text(ENDLESS_SHADER);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = ENDLESS_HELP.0.as_ptr();
    e.reads = Some(reads_all);
    e
}

// ---- the pack ------------------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
const fn effect(
    id: &'static std::ffi::CStr,
    category: &'static std::ffi::CStr,
    flags: u32,
    parameters: &'static [Parameter],
    process: wavy_sdk::Process,
    inert: wavy_sdk::Inert,
    varies: Option<wavy_sdk::Inert>,
    reach: Option<wavy_sdk::Reach>,
    shader: &'static str,
    help: *const *const c_char,
    shader_passes: Option<wavy_sdk::ShaderPasses>,
) -> Effect {
    let mut e = Effect::new(id, id, category, 4, flags, parameters);
    e.process = Some(process);
    e.inert = Some(inert);
    e.varies = varies;
    e.reach = reach;
    e.shader = text(shader);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = help;
    e.shader_passes = shader_passes;
    e
}
const NO_HELP: *const *const c_char = std::ptr::null();
const DISTORT: &std::ffi::CStr = c"Noise & Distort";

const fn envelope() -> Effect {
    let mut e = effect(
        c"Envelope Warp",
        DISTORT,
        WFX_PREMULTIPLIED,
        &ENVELOPE_PARAMETERS.0,
        envelope_process,
        envelope_inert,
        None,
        None,
        ENVELOPE_SHADER,
        ENVELOPE_HELP.0.as_ptr(),
        None,
    ).at_any_size().halves().clear_beyond();
    e.reach_with_data = Some(envelope_reach_with_data);
    e.reads = Some(envelope_reads);
    e
}

static EFFECTS: Shared<[Effect; 15]> = Shared(wavy_sdk::going_by_the_box([
    effect(c"Noise", DISTORT, WFX_MOVES_ALONE, &NOISE_PARAMETERS.0, noise_process, noise_inert, Some(noise_varies), None, NOISE_SHADER, NO_HELP, None).by_process().reading(reads_itself),
    effect(
        c"Turbulent Noise",
        DISTORT,
        WFX_MOVES_ALONE,
        &TURBULENT_PARAMETERS.0,
        turbulent_process,
        turbulent_inert,
        Some(turbulent_varies),
        None,
        TURBULENT_SHADER,
        NO_HELP,
        Some(turbulent_shader_passes),
    ).halves().reading(reads_itself),
    effect(
        c"Displacement Map",
        DISTORT,
        WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &DISPLACE_PARAMETERS.0,
        displace_process,
        displace_inert,
        Some(displace_varies),
        Some(displace_reach),
        DISPLACE_SHADER,
        NO_HELP,
        Some(displace_shader_passes),
    ).halves().reading(displace_reads).in_parts(),
    effect(
        c"Wave Warp",
        DISTORT,
        WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &WAVE_PARAMETERS.0,
        wave_process,
        wave_inert,
        Some(wave_varies),
        Some(wave_reach),
        WAVE_SHADER,
        WAVE_HELP.0.as_ptr(),
        None,
    ).at_any_size().by_process().reading(wave_reads).in_parts(),
    effect(
        c"Ripple",
        DISTORT,
        WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &RIPPLE_PARAMETERS.0,
        ripple_process,
        ripple_inert,
        Some(ripple_varies),
        Some(ripple_reach),
        RIPPLE_SHADER,
        RIPPLE_HELP.0.as_ptr(),
        None,
    ).at_any_size().halves().reading(ripple_reads).in_parts(),
    effect(c"Twirl", DISTORT, WFX_PREMULTIPLIED, &TWIRL_PARAMETERS.0, twirl_process, twirl_inert, None, None, TWIRL_SHADER, TWIRL_HELP.0.as_ptr(), None).at_any_size_where(twirl_any_size).halves().reading(twirl_reads).reading_where(twirl_reads_where).in_parts(),
    effect(c"Bulge", DISTORT, WFX_PREMULTIPLIED, &BULGE_PARAMETERS.0, bulge_process, bulge_inert, None, None, BULGE_SHADER, BULGE_HELP.0.as_ptr(), None).at_any_size_inside().halves().reading(bulge_reads).in_parts(),
    effect(
        c"Chromatic Aberration",
        c"Stylize",
        WFX_PREMULTIPLIED,
        &ABERRATION_PARAMETERS.0,
        aberration_process,
        aberration_inert,
        None,
        Some(aberration_reach),
        ABERRATION_SHADER,
        ABERRATION_HELP.0.as_ptr(),
        None,
    ).halves().reading(reads_like!(aberration_reach)),
    effect(c"Polar Coordinates", DISTORT, WFX_PREMULTIPLIED, &POLAR_PARAMETERS.0, polar_process, polar_inert, None, None, POLAR_SHADER, POLAR_HELP.0.as_ptr(), None).at_any_size_inside().halves().reading(reads_all),
    effect(
        c"Shockwave",
        DISTORT,
        WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &SHOCK_PARAMETERS.0,
        shock_process,
        shock_inert,
        Some(shock_varies),
        Some(shock_reach),
        SHOCK_SHADER,
        SHOCK_HELP.0.as_ptr(),
        None,
    ).at_any_size().reading(shock_reads),
    envelope(),
    effect(
        c"Cells",
        c"Generate",
        WFX_PER_PIXEL | WFX_MOVES_ALONE,
        &CELLS_PARAMETERS.0,
        cells_process,
        cells_inert,
        Some(cells_varies),
        None,
        CELLS_SHADER,
        CELLS_HELP.0.as_ptr(),
        None,
    ).at_any_size().halves(),
    stretch(),
    effect(
        c"HLS Noise",
        DISTORT,
        WFX_PER_PIXEL | WFX_MOVES_ALONE,
        &HLS_NOISE_PARAMETERS.0,
        hls_noise_process,
        hls_noise_inert,
        Some(hls_noise_varies),
        None,
        HLS_NOISE_SHADER,
        HLS_NOISE_HELP.0.as_ptr(),
        None,
    ).by_process(),
    endless(),
]));

export_effects!(EFFECTS);

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        let mut c: Context = unsafe { std::mem::zeroed() };
        c.struct_size = std::mem::size_of::<Context>() as u32;
        c.depth = 32;
        c.scale = 1.0;
        c
    }

    #[test]
    fn every_effect_runs_on_a_small_picture() {
        for i in 0..wfxEffectCount() {
            let e = unsafe { &*wfxEffectAt(i) };
            let mut picture = vec![0.5f32; 24 * 18 * 4];
            let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), 24, 18, 24 * 16, std::ptr::null(), 0, &context()) };
            assert_eq!(said, 0);
            assert!(picture.iter().all(|v| v.is_finite()), "{i}");
        }
    }

    /// Envelope Warp says how far it reads from a grid over the picture: no pixel
    /// between its corners shows the layer from further off, however it is bent.
    #[test]
    fn an_envelope_reads_no_further_than_it_says() {
        const ACROSS: i32 = 97;
        for (bw, bh) in [(900.0, 700.0), (260.0, 1200.0)] {
            let context = Context { box_width: bw, box_height: bh, ..context() };
            for look in 0..12 * 2 * 4 * 9 {
                let bend = [-100.0, -35.0, 40.0, 100.0][look / 24 % 4];
                let taper = |k: usize| [-100.0, 0.0, 70.0][k % 3];
                let v = [(look % 12) as f32, (look / 12 % 2) as f32, bend, taper(look / 96), taper(look / 288)];
                let says = unsafe { envelope_reads(v.as_ptr(), v.len() as i32, 1.0, &context) };
                let room = unsafe { envelope_reach_with_data(v.as_ptr(), v.len() as i32, 1.0, &context) };
                let shape = Envelope::new(&v, bw, bh);
                let mut far = 0.0f64;
                for at in 0..ACROSS * ACROSS {
                    let place = |k: i32, size: f64| ((size / 2.0 + room) * (2.0 * f64::from(k) / f64::from(ACROSS - 1) - 1.0)) as f32;
                    let (dx, dy) = (place(at % ACROSS, bw), place(at / ACROSS, bh));
                    let (fx, fy) = shape.from(dx, dy);
                    if f64::from(fx.abs()) <= bw / 2.0 && f64::from(fy.abs()) <= bh / 2.0 {
                        far = far.max(f64::from((fx - dx).hypot(fy - dy)));
                    }
                }
                assert!(far <= says + 1.0, "{v:?} on {bw} by {bh}: {far} off, and says {says}");
            }
        }
    }

    #[test]
    fn a_field_is_between_nought_and_one_and_kept() {
        let key = FieldKey { width: 40, height: 30, octaves: 4, cell: 37.0, turbulent: false, z: 0.3, seed: 9, contrast: 1.0, brightness: 0.0, centre: (20.0, 15.0) };
        let a = cached_field(&context(), key);
        let b = cached_field(&context(), key);
        assert!(Arc::ptr_eq(&a, &b));
        assert!(a.value.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    /// A larger Scale grows the noise out of the layer's middle (After
    /// Effects' Offset Turbulence), not out of the raster's corner: what lies
    /// d from the middle at one scale lies 2d from it at twice the scale.
    #[test]
    fn noise_grows_from_the_layers_middle() {
        let (w, h) = (64, 48);
        let centre = (30.0, 21.0);
        let field = |cell: f64| cached_field(&context(), FieldKey { width: w, height: h, octaves: 1, cell, turbulent: false, z: 0.25, seed: 3, contrast: 1.0, brightness: 0.0, centre });
        let (small, large) = (field(3.0), field(6.0));
        let at = |f: &NoiseField, x: i32, y: i32| f.value[(y * w + x) as usize];
        for (dx, dy) in [(1, 0), (0, 1), (-3, 2), (4, -5), (-7, -4), (8, 6)] {
            assert_eq!(at(&small, 30 + dx, 21 + dy).to_bits(), at(&large, 30 + 2 * dx, 21 + 2 * dy).to_bits(), "({dx}, {dy})");
        }
    }

    /// The noise lies on the layer, not on its raster: the same layer in a
    /// raster with more room before it (a wider glow beside it, the frame
    /// clipping it elsewhere) wears the same noise.
    #[test]
    fn noise_stays_on_the_layer_whatever_its_raster() {
        // Type, Scale 3 px, Complexity 1, Contrast, Brightness, Evolution, Speed
        // 0, Seed, Dark, Light, Replace, Amount 100 %.
        let values: [f32; 18] = [0.0, 3.0, 1.0, 100.0, 0.0, 0.25, 0.0, 3.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 100.0];
        let noise_on = |room: i32| {
            let (w, h) = (48 + room, 40 + room);
            let mut c = context();
            (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), 40.0, 30.0);
            let mut picture = vec![1.0f32; (w * h * 4) as usize];
            let said = unsafe { turbulent_process(picture.as_mut_ptr().cast(), w, h, w * 16, values.as_ptr(), 18, &c) };
            assert_eq!(said, 0);
            (w, picture)
        };
        let ((wa, a), (wb, b)) = (noise_on(0), noise_on(7));
        for y in 0..30 {
            for x in 0..40 {
                let pa = a[((y * wa + x) * 4) as usize];
                let pb = b[(((y + 7) * wb + x + 7) * 4) as usize];
                assert_eq!(pa.to_bits(), pb.to_bits(), "({x}, {y})");
            }
        }
    }

    /// Effect `name` with `values` over a layer 120 x 90 lying `room` pixels
    /// into a raster (a further 20 after it), clear around it as a layer's
    /// raster is, the layer itself stripes of colour: the layer's own pixels,
    /// row after row.
    fn stripes(x: i32, y: i32) -> [f32; 4] {
        [0.2 + 0.6 * ((x * 7 + y * 3) % 17) as f32 / 16.0, 0.4, 0.2, 1.0]
    }
    fn layer_through(name: &str, values: &[f32], room: i32) -> Vec<f32> {
        let e = (0..wfxEffectCount())
            .map(|i| unsafe { &*wfxEffectAt(i) })
            .find(|e| unsafe { std::ffi::CStr::from_ptr(e.name) }.to_str() == Ok(name))
            .expect("an effect of that name");
        let (w, h) = (120 + room + 20, 90 + room + 20);
        let mut c = context();
        (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), 120.0, 90.0);
        let mut picture: Vec<f32> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w - room, i / w - room);
                if (0..120).contains(&x) && (0..90).contains(&y) { stripes(x, y) } else { [0.0; 4] }
            })
            .collect();
        let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), w, h, w * 16, values.as_ptr(), values.len() as i32, &c) };
        assert_eq!(said, 0, "{name}");
        (0..90).flat_map(|y| picture[(((y + room) * w + room) * 4) as usize..][..120 * 4].to_vec()).collect()
    }

    /// The patterns these make lie on the layer, measured from its middle: the
    /// same layer in a raster with more room before it (a wider glow beside it,
    /// the frame clipping it elsewhere) comes out the same -- to the last bit
    /// for the noises; within a float's rounding for the warps, which read the
    /// picture at a raster position (13 pixels further on, a float rounds the
    /// fraction a hair differently).
    #[test]
    fn patterns_stay_on_the_layer_whatever_its_raster() {
        let turbulent: [f32; 18] = [1.0, 200.0, 4.0, 100.0, 0.0, 0.25, 0.0, 3.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 100.0];
        let cases: [(&str, &str, Vec<f32>); 7] = [
            ("Turbulent Noise", "a sample every few pixels", turbulent.to_vec()),
            ("Turbulent Noise", "a sample every pixel", { let mut v = turbulent.to_vec(); v[1] = 6.0; v }),
            ("Displacement Map", "", vec![12.0, 9.0, 60.0, 2.0, 0.4, 0.0, 5.0, 0.0]),
            ("Noise", "still, cells of 3", vec![80.0, 3.0, 40.0, 0.0, 0.0, 7.0]),
            ("Wave Warp", "", vec![1.0, 6.0, 25.0, 30.0, 0.0, 15.0, 0.0]),
            ("HLS Noise", "cells", vec![0.0, 40.0, 30.0, 20.0, 4.0, 0.3, 0.0, 2.0]),
            ("HLS Noise", "grain", vec![2.0, 40.0, 30.0, 20.0, 4.0, 0.3, 0.0, 2.0]),
        ];
        for (name, how, values) in &cases {
            let (near, far) = (layer_through(name, values, 0), layer_through(name, values, 13));
            let warp = *name == "Displacement Map" || *name == "Wave Warp";
            let first = near.iter().zip(&far).position(|(a, b)| if warp { (a - b).abs() > 2e-5 } else { a.to_bits() != b.to_bits() });
            assert!(first.is_none(), "{name} ({how}): differs at pixel {:?}", first.map(|i| (i / 4 % 120, i / 4 / 120)));
            let layer: Vec<f32> = (0..90).flat_map(|y| (0..120).flat_map(move |x| stripes(x, y))).collect();
            assert!(near != layer, "{name} ({how}) changed the layer");
        }
    }
}
