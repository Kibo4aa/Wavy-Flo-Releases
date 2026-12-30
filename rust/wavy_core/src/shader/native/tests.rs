//! What is made of a shader here draws what the machine does, bit for bit: shaders
//! written for what may go wrong, and many more thrown together.

use super::super::{compile, interpret, machine, Inputs, Pictures, Program};
use crate::tracker::{Parallel, RowsFn};
use wavy_lanes::squares::{Squares, SQUARE};

unsafe extern "C" fn here(_: *mut std::ffi::c_void, count: i32, rows: RowsFn, job: *mut std::ffi::c_void) {
    rows(job, 0, count)
}

const HEAD: &str = "uniform sampler2D src;uniform float values[256];uniform vec2 sourceSize;uniform float wavySeconds;\n\
    uniform float wavyScale;uniform vec4 wavyBox;uniform int wavyPass;uniform sampler2D wavyOriginalTexture;\nout vec4 result;\n";

fn compiled(source: &str) -> Result<Program, String> {
    compile(format!("{HEAD}{source}").as_bytes(), b"main").map_err(|m| format!("{}\n{source}", String::from_utf8_lossy(&m)))
}

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// 0 to `n` less one.
    fn of(&mut self, n: u64) -> u64 {
        (self.next() >> 16) % n
    }
    fn one<'a>(&mut self, among: &[&'a str]) -> &'a str {
        among[self.of(among.len() as u64) as usize]
    }
}

/// One size drawn: the picture, where it lies in the raster, and that raster.
type Lie = (i32, i32, (i32, i32), (i32, i32));

/// How a program is run that is held to the machine.
type Run = unsafe fn(&Program, &machine::RunJob, Parallel) -> bool;

/// The program run both ways at each of the lies, with numbers of its own.
fn held_to_the_machine(run: Run, what: &str, shader: &str, p: &Program, lies: &[Lie], sets: &[Vec<f32>]) {
    for &(width, height, origin, raster) in lies {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15 ^ width as u64);
        let mut picture = |w: i32, h: i32| -> Vec<f32> { (0..w * h * 4).map(|_| dice.of(1025) as f32 / 1024.0).collect() };
        let (input, original) = (picture(width, height), picture(raster.0, raster.1));
        for (n, values) in sets.iter().enumerate() {
            let inputs = Inputs { values: values.as_ptr(), value_count: values.len() as i32, seconds: 1.37, frame: 41.0, scale: 0.5, box_: [3.0, 2.0, 30.0, 20.0], depth: 32, pass: n as i32, passes: 3, raster_width: raster.0, raster_height: raster.1 };
            let (stride, beside) = (i64::from(width) * 4 + 8, i64::from(raster.0) * 4);
            // (Rows apart, what lies between them untouched.)
            let source: Vec<f32> = input.chunks_exact(width as usize * 4).flat_map(|row| row.iter().copied().chain([7.0; 8])).collect();
            // Some of its squares, as many as not.
            let across = (width as usize).div_ceil(SQUARE);
            let on: Vec<u8> = (0..across * (height as usize).div_ceil(SQUARE)).map(|k| (k * 7 / 3 % 2) as u8).collect();
            let some = Squares::new(&on, across);
            let drawn = |native: bool, asked: Option<Squares>| {
                let mut out = vec![-3.0f32; stride as usize * height as usize];
                let pics = Pictures {
                    source: source.as_ptr(),
                    source_stride: stride,
                    width,
                    height,
                    original: original.as_ptr(),
                    original_stride: beside,
                    original_width: raster.0,
                    original_height: raster.1,
                    target: out.as_mut_ptr(),
                    target_stride: stride,
                };
                let parallel = Parallel { run: here, host: std::ptr::null_mut() };
                // SAFETY: the pictures are as large as they say, the target its own.
                unsafe {
                    if native {
                        let mut job = machine::job_of(p, &pics, &inputs, origin, raster);
                        job.asked = asked;
                        assert!(run(p, &job, parallel), "{what}: not made\n{shader}");
                    } else {
                        assert!(interpret(p, &pics, &inputs, origin, raster, parallel));
                    }
                }
                out
            };
            let plain = drawn(false, None);
            // (And with some rows drawn together, whatever they read.)
            for (together, strip) in [("", 0), (", in strips", 3 << 16 | 1), (", in strips", 7 << 16 | 2)] {
                super::stretch::FORCED.store(strip, std::sync::atomic::Ordering::Relaxed);
                let made = drawn(true, None);
                let in_part = drawn(true, Some(some));
                super::stretch::FORCED.store(0, std::sync::atomic::Ordering::Relaxed);
                let same = |a: &f32, b: &f32| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan();
                for (y, (row, whole)) in in_part.chunks_exact(stride as usize).zip(plain.chunks_exact(stride as usize)).enumerate() {
                    for (from, to) in some.runs(y, width as usize) {
                        let wrong = (from * 4..to * 4).find(|&k| !same(&row[k], &whole[k]));
                        assert_eq!(wrong, None, "{what}{together}, in part: {width} x {height} at {origin:?}, numbers {n}, row {y}\n{shader}");
                    }
                }
                if let Some(at) = made.iter().zip(&plain).position(|(a, b)| !same(a, b)) {
                    let (y, x) = (at / stride as usize, at % stride as usize);
                    panic!("{what}{together}: {width} x {height} at {origin:?}, numbers {n}, pixel ({}, {y}) channel {}: {:?}, and the machine's {:?}\n{shader}", x / 4, x % 4, made[at], plain[at]);
                }
            }
        }
    }
}

const LIES: [Lie; 4] = [(1, 3, (0, 0), (1, 3)), (37, 4, (0, 0), (37, 4)), (64, 3, (0, 5), (64, 11)), (131, 5, (-9, 2), (140, 17))];

fn numbers(dice: &mut Dice) -> Vec<Vec<f32>> {
    let plain = vec![1.0, 2.0, 3.0, 8.0, 0.0, -1.0, 0.25, 40.0];
    let thrown = (0..8).map(|_| (dice.of(2001) as f32 - 1000.0) / 64.0).collect();
    vec![plain, thrown]
}

#[test]
fn shaders_written_for_what_may_go_wrong() {
    written_for_what_may_go_wrong(super::run);
}
fn written_for_what_may_go_wrong(run: Run) {
    let all: &[(&str, &str)] = &[
        ("a list picked from within an if, and after it", "void main(){ int x=int(gl_FragCoord.x); int n[3]; n[0]=x; n[1]=4; n[2]=-x; float c=1.0; if(gl_FragCoord.y>6.0) c+=float(n[x%3]); result=vec4(float(n[(x+1)%3]),c,float(n[(x*x)%3]),1.0); }"),
        ("a list picked from after some pixels returned", "float f(int x){ float n[3]; n[0]=2.5; n[1]=4.0; n[2]=-1.0; if(x<20) return n[1]; float a=n[x%3]; for(int i=0;i<3;++i){ if(x<30*i) break; a+=n[(x+i)%3]; } return a+n[(x*x)%3]; } void main(){ int x=int(gl_FragCoord.x); result=vec4(f(x),f(x+7),f(x*3),1.0); }"),
        ("breaks and continues some pixels take", "void main(){ float x=gl_FragCoord.x, s=0.0; for(int i=0;i<12;++i){ if(float(i)>mod(x,9.0)) break; if(mod(x+float(i),3.0)<1.0) continue; s+=x*float(i); } for(int i=0;i<3;++i){ for(int j=0;j<4;++j){ if(mod(x,float(j+2))<1.0) continue; if(s>900.0) break; s+=float(i*j)+0.5; } if(mod(x,7.0)<2.0) break; } result=vec4(s,x,s*x,1.0); }"),
        ("a while some pixels leave late", "void main(){ float v=gl_FragCoord.x*0.37; int n=0; while(v>1.0){ v*=0.7; n++; if(n>20) break; } do { v+=0.25; n+=2; } while(v<0.9); result=vec4(v,float(n),0.0,1.0); }"),
        ("returns from a call, early and late", "float f(float x,float y){ if(x<10.0) return y; for(int i=0;i<5;++i){ if(x<float(i*20)) return x+float(i); y+=x; } return y*2.0; } void main(){ float a=f(gl_FragCoord.x,gl_FragCoord.y); result=vec4(a,f(a,1.0),f(f(a,2.0),a),1.0); }"),
        ("out and inout parameters", "void s(float x,out float a,inout float b){ a=b; if(x>30.5){ b+=1.0; return; } a=x*2.0; b=x+a; } void main(){ float a=4.0,b=gl_FragCoord.y; s(gl_FragCoord.x,a,b); float c; s(a,c,b); s(b,a,c); result=vec4(a,b,c,1.0); }"),
        ("a global some calls write", "float total=1.0; vec2 seen=vec2(0.0); void add(float x){ if(x>40.0) return; total+=x; seen.y=total; } void main(){ add(gl_FragCoord.x); add(gl_FragCoord.y*20.0); seen.x+=total; result=vec4(total,seen,1.0); }"),
        ("arrays at places a pixel says", "void main(){ float a[5]; for(int i=0;i<5;++i) a[i]=float(i)*gl_FragCoord.x; int k=int(gl_FragCoord.x)%5; a[k]=-1.0; a[(k+2)%5]+=3.0; int n[3]; n[0]=k; n[1]=k*k; n[2]=-k; vec4 v=vec4(1.0,2.0,3.0,4.0); v[k&3]=9.0; result=vec4(a[(k*3)%5],a[4-k],float(n[k%3]),v[(k+1)&3]); }"),
        ("pixels thrown away", "void main(){ float x=gl_FragCoord.x; result=vec4(x); if(mod(x,5.0)<2.0) discard; result+=1.0; for(int i=0;i<3;++i){ if(x>50.0+float(i)) discard; result.r+=x; } }"),
        ("every pixel thrown away, and what follows", "void main(){ result=vec4(1.0); if(gl_FragCoord.x>0.0) discard; result=vec4(gl_FragCoord.x); }"),
        ("the pictures read", "void main(){ ivec2 p=ivec2(gl_FragCoord.xy); vec4 a=texelFetch(src,p,0); vec4 b=texelFetch(wavyOriginalTexture,min(p*2,textureSize(wavyOriginalTexture,0)-1),0); vec4 c=texture(src,gl_FragCoord.yx/sourceSize*0.7); vec4 d=texture(wavyOriginalTexture,(gl_FragCoord.xy+vec2(sin(gl_FragCoord.y),c.r)*4.0)/sourceSize); result=a*0.25+b*c-d; }"),
        ("read at places beyond every edge", "void main(){ vec2 at=(gl_FragCoord.xy*3.0-40.0)/sourceSize; result=texture(src,at)+texture(src,-at)*0.5+texelFetch(src,clamp(ivec2(at*50.0),ivec2(0),textureSize(src,0)-1),0); }"),
        ("whole numbers divided", "void main(){ int x=int(gl_FragCoord.x)-20; int y=int(gl_FragCoord.y)-2; uint u=uint(x*x)+7u; result=vec4(float(x/7)+float(x%7),float(1000/(x+20))+float(x%(x+21)),float(u/3u)+float(u%5u),float(x/(y*y+1))); }"),
        ("bits shifted and joined", "void main(){ uint u=uint(gl_FragCoord.x)*1664525u+uint(gl_FragCoord.y)*1013904223u; u^=u>>16; u*=0x7feb352du; u^=u<<(u&7u); int i=int(u&0xffffu)-30000; i=(i>>3)^(i<<2)|~i&255; result=vec4(float(u>>8)/16777216.0,float(i),float(u%256u),float(i>>(i&15))); }"),
        ("numbers read as bits", "void main(){ float x=(gl_FragCoord.x-30.0)*0.77; uint u=floatBitsToUint(x); int i=floatBitsToInt(x*0.1); result=vec4(uintBitsToFloat(u^1u),intBitsToFloat(i+3),float(u>>23),x); }"),
        ("every function of one number", "void main(){ float x=(gl_FragCoord.x-32.0)*0.11, y=x*x+0.01; result=vec4(sin(x)+cos(x)+tan(x)+atan(x)+exp(x)+exp2(x)+sinh(x)+cosh(x)+tanh(x)+asinh(x),log(y)+log2(y)+sqrt(y)+inversesqrt(y)+acosh(1.0+y)+atanh(fract(y)*0.9)+asin(clamp(x,-1.0,1.0))+acos(clamp(x,-1.0,1.0)),floor(x)+ceil(x)*2.0+fract(x)*4.0+trunc(x)*8.0+round(x)*16.0+roundEven(x)*32.0+sign(x)*64.0+abs(x)*128.0,radians(x)+degrees(x)); }"),
        ("half ways rounded", "void main(){ float x=(gl_FragCoord.x-30.5)*0.5; result=vec4(round(x),roundEven(x),floor(x+0.5),trunc(x*1.5)); }"),
        ("every function of more", "void main(){ vec3 a=vec3(gl_FragCoord.x-20.0,gl_FragCoord.y,3.0)*0.21,b=vec3(1.5,-gl_FragCoord.x*0.1,values[0]); result=vec4(dot(a,b)+length(a)+distance(a,b),cross(a,b).y+reflect(a,normalize(b)).x,mod(a.x,b.x)+min(a.x,b.y)*max(a.y,b.z)+clamp(a.x,-1.0,b.x)+step(a.x,b.y)+smoothstep(-2.0,3.0,a.x),mix(a.x,b.y,0.3)+pow(abs(a.x),b.x)+atan(a.x,b.y)); }"),
        ("matrices", "mat2 turned(float a){ return mat2(cos(a),-sin(a),sin(a),cos(a)); } void main(){ mat3 m=mat3(1.0,2.0,3.0,4.0,5.0,6.0,7.0,8.0,gl_FragCoord.x); m[1]=m[2]*0.5; vec3 v=m*vec3(gl_FragCoord.xy,1.0); vec2 r=turned(v.x*0.01)*v.xy; result=vec4(r,v.z,(transpose(m)*v).y); }"),
        ("not a number, and beyond all numbers", "void main(){ float x=gl_FragCoord.x-20.5; float n=sqrt(x), i=1.0/(floor(x*0.1)); bool b=n>1.0; result=vec4(b?1.0:0.0,n==n?n:-1.0,min(n,2.0),max(i,1.0)); if(!(n<3.0)) result.w+=4.0; result.z+=float(int(clamp(i,-1e9,1e9))); }"),
        ("choices of choices", "void main(){ float x=gl_FragCoord.x; vec3 c=x<10.0?vec3(1.0,2.0,3.0):x<30.0?vec3(x):vec3(x*0.5,0.0,-x); bool a=x>5.0,b=mod(x,2.0)<1.0; if(a&&b||!a&&x>2.0) c.r+=9.0; else if(a^^b) c.g-=4.0; else c.b*=2.0; result=vec4(c,a==b?1.0:0.5); }"),
        ("a noise of cells", "float h(vec2 p){ return fract(sin(dot(p,vec2(127.1,311.7)))*43758.5453); } float noise(vec2 p){ vec2 i=floor(p),f=fract(p); f=f*f*(3.0-2.0*f); return mix(mix(h(i),h(i+vec2(1.0,0.0)),f.x),mix(h(i+vec2(0.0,1.0)),h(i+1.0),f.x),f.y); } void main(){ vec2 p=gl_FragCoord.xy*0.13; float s=0.0,w=0.5; for(int k=0;k<int(values[2]);++k){ s+=noise(p)*w; p=p*2.03+values[1]; w*=0.5; } vec2 q=gl_FragCoord.xy+vec2(s,noise(p.yx*0.3))*values[7]; result=texture(src,q/sourceSize)+vec4(s); }"),
        ("passes that do different things", "void main(){ vec4 c=texelFetch(src,ivec2(gl_FragCoord.xy),0); if(wavyPass==0){ result=c*values[6]; return; } vec2 d=wavyPass==1?vec2(1.0,0.0):vec2(0.0,1.0); float r=values[3],t=0.0; result=vec4(0.0); for(float k=-r;k<=r;k+=1.0){ float w=exp(-k*k/18.0); result+=texture(src,(gl_FragCoord.xy+d*k)/sourceSize)*w; t+=w; } result/=t; }"),
    ];
    let mut dice = Dice(20_261_224);
    for (what, source) in all {
        let p = compiled(source).unwrap_or_else(|why| panic!("{what}: {why}"));
        held_to_the_machine(run, what, source, &p, &LIES, &numbers(&mut dice));
    }
}

/// Powers and logarithms of every kind of number there is, a pixel its own: noughts of
/// either sign, the least and the most, what is no number.
const ODD: &str = "float odd(vec2 p){ int k=int(p.x)%13; float a=(p.x+p.y*131.0)*0.013; \
    uint b=k==0?0u:k==1?0x80000000u:k==2?7u:k==3?0x80000007u:k==4?0x7f800000u:k==5?0xff800000u:k==6?0x7fc00000u:k==7?0x7f7fffffu:0x00800000u; \
    return k<9?uintBitsToFloat(b):k==9?-a:k==10?a*1e-30:k==11?a*1e30:a; }\n";

/// By a power that is always the same, or that a constant makes; by one that is the same
/// in a run, where the same program is asked again with another; and by a pixel's own.
#[test]
fn powers_of_every_kind() {
    powers(super::run);
}
fn powers(run: Run) {
    let always = [
        ["1.0", "2.0", "0.5", "0.98"],
        ["0.981", "2.2", "-1.0", "0.0"],
        ["1.0/2.2", "2.0-1.0", "-0.0", "1e-30"],
        ["100.0", "-0.25", "1.0/0.0", "0.0/0.0"],
        ["3.0", "1.0/2.4", "-1.0/0.0", "0.99999994"],
        ["log(0.5)/log(0.5)", "exp(0.0)", "1.0000001", "sqrt(4.0)"],
        ["gl_FragCoord.y", "gl_FragCoord.x*0.05", "odd(gl_FragCoord.yx)", "2.0-gl_FragCoord.y"],
    ];
    for [a, b, c, d] in always {
        let source = format!("{ODD}void main(){{ float x=odd(gl_FragCoord.xy); result=vec4(pow(x,{a}),pow(x,{b}),pow(x,{c}),pow(x,{d})); }}");
        let p = compiled(&source).unwrap_or_else(|why| panic!("{why}"));
        held_to_the_machine(run, "a power that is always the same", &source, &p, &LIES, &[vec![0.0]]);
    }
    let source = format!("{ODD}void main(){{ float x=odd(gl_FragCoord.xy); result=vec4(pow(x,values[0]),pow(x,values[1]),pow(x,1.0/values[0]),log(x)+pow(x,values[0]*values[1])); }}");
    let p = compiled(&source).unwrap_or_else(|why| panic!("{why}"));
    let (none, most) = (f32::NAN, f32::INFINITY);
    let sets = [[2.2, 1.0], [1.0, 2.2], [1.0, 1.0], [2.0, 0.5], [0.5, 2.0], [0.0, -1.0], [none, most], [1.0, none], [-1.0, 1.0], [2.2, 1.0], [1.0, 1.0]];
    held_to_the_machine(run, "a power that is the same in a run", &source, &p, &LIES, &sets.map(|s| s.to_vec()));
}

/// A shader thrown together: numbers of every kind, ifs, loops some pixels leave, calls
/// that return early.
struct Thrown {
    dice: Dice,
    loops: usize,
    deep: usize,
}

impl Thrown {
    fn float(&mut self, more: usize) -> String {
        if more == 0 || self.dice.of(6) == 0 {
            let leaves = ["a", "b", "c", "x", "y", "g", "0.0", "1.0", "-0.5", "3.7", "0.001", "250.0", "values[0]", "values[1]", "values[6]", "wavySeconds", "ar[1]", "v.x", "v.y", "v.z"];
            return self.dice.one(&leaves).into();
        }
        let more = more - 1;
        match self.dice.of(26) {
            0..=6 => {
                let op = self.dice.one(&["+", "-", "*", "/", "+", "*"]);
                format!("({} {op} {})", self.float(more), self.float(more))
            }
            7 | 8 => format!("{}({})", self.dice.one(&["floor", "fract", "ceil", "abs", "sign", "trunc", "round", "roundEven"]), self.float(more)),
            9 => format!("{}({})", self.dice.one(&["sin", "cos", "atan", "tanh", "sqrt", "inversesqrt", "exp2", "log2"]), self.float(more)),
            10 | 11 => format!("{}({}, {})", self.dice.one(&["min", "max", "mod", "step", "atan"]), self.float(more), self.float(more)),
            12 => format!("pow(abs({}), {})", self.float(more), self.float(more)),
            13 | 14 => format!("{}({}, {}, {})", self.dice.one(&["mix", "clamp", "smoothstep"]), self.float(more), self.float(more), self.float(more)),
            15 | 16 => format!("({} ? {} : {})", self.truth(more), self.float(more), self.float(more)),
            17 | 18 => format!("float({})", self.whole(more)),
            19 => format!("float({})", self.natural(more)),
            20 => format!("ar[({}) & 3]", self.whole(more)),
            21 => format!("texelFetch(src, clamp(ivec2({}, {}), ivec2(0), textureSize(src, 0) - 1), 0).{}", self.whole(more), self.whole(more), self.dice.one(&["r", "g", "b", "a"])),
            22 => format!("texture({}, vec2({}, {}) * 0.013).{}", self.dice.one(&["src", "wavyOriginalTexture"]), self.float(more), self.float(more), self.dice.one(&["r", "g", "b", "a"])),
            23 => format!("dot(vec3({}, {}, 1.0), v)", self.float(more), self.float(more)),
            24 => format!("early({}, {})", self.float(more), self.whole(more)),
            _ => format!("-({})", self.float(more)),
        }
    }

    fn whole(&mut self, more: usize) -> String {
        if more == 0 || self.dice.of(6) == 0 {
            return self.dice.one(&["n", "m", "int(x)", "int(y)", "0", "1", "3", "-7", "65535", "wavyPass", "in2[1]"]).into();
        }
        let more = more - 1;
        match self.dice.of(14) {
            0..=4 => {
                let op = self.dice.one(&["+", "-", "*", "&", "|", "^", "/", "%"]);
                format!("({} {op} {})", self.whole(more), self.whole(more))
            }
            5 => format!("({} {} ({} & 15))", self.whole(more), self.dice.one(&["<<", ">>"]), self.whole(more)),
            6 | 7 => format!("int({})", self.float(more)),
            8 => format!("int({})", self.natural(more)),
            9 => format!("{}({}, {})", self.dice.one(&["min", "max"]), self.whole(more), self.whole(more)),
            10 => format!("{}({})", self.dice.one(&["abs", "sign", "~", "-"]), self.whole(more)),
            11 => format!("({} ? {} : {})", self.truth(more), self.whole(more), self.whole(more)),
            12 => format!("in2[abs({}) % 3]", self.whole(more)),
            _ => format!("clamp({}, -9, {})", self.whole(more), self.whole(more)),
        }
    }

    fn natural(&mut self, more: usize) -> String {
        if more == 0 || self.dice.of(6) == 0 {
            return self.dice.one(&["u", "uint(x)", "3u", "4294967295u", "1013904223u"]).into();
        }
        let more = more - 1;
        match self.dice.of(6) {
            0..=2 => {
                let op = self.dice.one(&["+", "-", "*", "&", "|", "^", "/", "%"]);
                format!("({} {op} {})", self.natural(more), self.natural(more))
            }
            3 => format!("({} {} ({} & 31u))", self.natural(more), self.dice.one(&["<<", ">>"]), self.natural(more)),
            4 => format!("uint({})", self.whole(more)),
            _ => format!("{}({}, {})", self.dice.one(&["min", "max"]), self.natural(more), self.natural(more)),
        }
    }

    fn truth(&mut self, more: usize) -> String {
        if more == 0 {
            return self.dice.one(&["x < 40.5", "mod(x, 3.0) < 1.0", "y > 2.0", "n > 0", "t", "values[0] > 0.0"]).into();
        }
        let more = more - 1;
        let op = self.dice.one(&["<", ">", "<=", ">=", "==", "!="]);
        match self.dice.of(8) {
            0..=2 => format!("({} {op} {})", self.float(more), self.float(more)),
            3 => format!("({} {op} {})", self.whole(more), self.whole(more)),
            4 => format!("({} {op} {})", self.natural(more), self.natural(more)),
            5 | 6 => format!("({} {} {})", self.truth(more), self.dice.one(&["&&", "||", "^^", "=="]), self.truth(more)),
            _ => format!("!({})", self.truth(more)),
        }
    }

    fn does(&mut self, into: &mut String) {
        let line = match self.dice.of(if self.deep < 3 { 17 } else { 9 }) {
            0..=2 => format!("{} {} {};", self.dice.one(&["a", "b", "c", "g", "v.x", "v.y"]), self.dice.one(&["=", "=", "+=", "*=", "-="]), self.float(3)),
            3 | 4 => format!("{} = {};", self.dice.one(&["n", "m"]), self.whole(3)),
            5 => format!("u = {};", self.natural(3)),
            6 => format!("ar[({}) & 3] {} {};", self.whole(1), self.dice.one(&["=", "+="]), self.float(2)),
            7 => format!("in2[abs({}) % 3] = {};", self.whole(1), self.whole(2)),
            8 => format!("split({}, {}, {});", self.float(2), self.dice.one(&["a", "b"]), self.dice.one(&["c", "g"])),
            9..=12 => {
                let mut inside = format!("if ({}) {{\n", self.truth(2));
                self.several(&mut inside, 3);
                if self.dice.of(2) == 0 {
                    inside.push_str("} else {\n");
                    self.several(&mut inside, 3);
                }
                inside + "}"
            }
            13..=15 => {
                self.loops += 1;
                let k = format!("k{}", self.loops);
                let mut inside = format!("for (int {k} = 0; {k} < {}; ++{k}) {{\n", 1 + self.dice.of(6));
                self.several(&mut inside, 2);
                if self.dice.of(3) > 0 {
                    inside.push_str(&format!("if ({}) {};\n", self.truth(2), self.dice.one(&["break", "continue"])));
                    self.several(&mut inside, 2);
                }
                inside.push_str(&format!("a += float({k});\n"));
                inside + "}"
            }
            _ => format!("if ({}) {};", self.truth(1), self.dice.one(&["discard", "{ result = vec4(a, b, c, 1.0); return; }"])),
        };
        into.push_str(&line);
        into.push('\n');
    }

    fn several(&mut self, into: &mut String, most: u64) {
        self.deep += 1;
        for _ in 0..1 + self.dice.of(most) {
            self.does(into);
        }
        self.deep -= 1;
    }

    fn shader(&mut self) -> String {
        let mut s = String::from("float g = 2.0;\n");
        s += &format!("float early(float x, int n) {{ if (x < {}) return x * 0.5; for (int i = 0; i < 4; ++i) {{ if (i > n) return g + float(i); x += {}; }} return x; }}\n", self.dice.one(&["1.0", "values[1]", "30.0"]), self.dice.one(&["g", "1.5", "x"]));
        s += "void split(float x, out float p, inout float q) { p = q; if (x > 9.5) { q = x; return; } p = x * 2.0; q += p; }\n";
        s += "void main() {\nfloat x = gl_FragCoord.x, y = gl_FragCoord.y, a = x * 0.25, b = y, c = 1.0;\nint n = int(x) % 5, m = 2; uint u = uint(x) * 1664525u; bool t = mod(y, 2.0) < 1.0;\n\
              vec3 v = vec3(x, y, 0.5); float ar[4]; ar[0] = x; ar[1] = 0.5; ar[2] = -y; ar[3] = 4.0; int in2[3]; in2[0] = n; in2[1] = 4; in2[2] = -n;\nresult = vec4(0.25);\n";
        let lines = 3 + self.dice.of(6);
        for _ in 0..lines {
            self.does(&mut s);
        }
        s + "result = vec4(a + ar[n & 3], b + float(n) + float(in2[m & 1]), c + g + dot(v, vec3(1.0)), float(u >> 9));\n}\n"
    }
}

/// (`WAVY_SHADERS=20000`: so many, by hand, after a change to what makes them.)
#[test]
fn shaders_thrown_together() {
    thrown_together(super::run);
}
fn thrown_together(run: Run) {
    let many = std::env::var("WAVY_SHADERS").ok().and_then(|n| n.parse().ok()).unwrap_or(400);
    let mut thrown = Thrown { dice: Dice(0x2026_1224_0000_0001), loops: 0, deep: 0 };
    let mut held = 0;
    for n in 0..many {
        let source = thrown.shader();
        // (One in some hundreds is refused: a place outside its array that is a constant.)
        let Ok(p) = compiled(&source) else { continue };
        held_to_the_machine(run, &format!("shader {n}"), &source, &p, &[LIES[n % LIES.len()]], &numbers(&mut thrown.dice));
        held += 1;
    }
    assert!(held * 20 > many * 19, "{held} of {many} were shaders at all");
}

/// Those that read their neighbours: the middles of their rows are drawn apart.
const BY_NEIGHBOURS: &[(&str, &str)] = &[
    ("what glows, blurred across, then down", "vec4 bright(vec4 c){ float k=smoothstep(0.1,0.4,dot(c.rgb,vec3(0.2126,0.7152,0.0722))); return vec4(c.rgb*c.a*k,c.a*k); } void main(){ ivec2 here=ivec2(gl_FragCoord.xy), along=wavyPass==0?ivec2(1,0):ivec2(0,1); vec4 sum=vec4(0.0); float total=0.0; for(int i=-7;i<=7;++i){ float w=exp(-float(i*i)/18.0); vec4 c=px(here+along*i); sum+=(wavyPass==0?bright(c):c)*w; total+=w; } vec4 glow=sum/total; if(wavyPass==0){ result=glow; return; } glow.rgb*=vec3(1.0,0.5,values[6]); vec4 base=px(here); result=vec4(base.rgb*base.a+glow.rgb-base.rgb*glow.rgb,base.a+glow.a-base.a*glow.a); }"),
    ("each tap between two pixels", "vec4 between(vec2 p,vec2 along){ vec2 q=p-0.5, whole=floor(q); float f=dot(q-whole,along); ivec2 at=ivec2(whole); vec4 a=px(at); if(f<=0.0) return a; return mix(a,px(at+ivec2(along)),f); } void main(){ vec2 along=wavyPass==0?vec2(1.0,0.0):vec2(0.0,1.0); vec4 sum=vec4(0.0); float gap=wavyPass==2?1.0:1.0+values[6]*1.37, total=0.0; for(int i=-6;i<=6;++i){ float d=float(i)*gap, w=exp(-d*d/40.0); sum+=between(gl_FragCoord.xy+along*d,along)*w; total+=w; } result=sum/total; }"),
    ("a square of them, premultiplied", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 s=vec4(0.0); for(int j=-2;j<=2;++j) for(int i=-2;i<=2;++i){ vec4 c=px(here+ivec2(i,j)); s+=vec4(c.rgb*c.a,c.a)*float(3-abs(i)); } result=s.a>0.0?vec4(s.rgb/s.a,s.a/45.0):vec4(0.0); }"),
    ("held to the edge", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy), last=textureSize(src,0)-1; vec4 s=vec4(0.0); for(int i=-5;i<=5;++i) s+=texelFetch(src,clamp(here+ivec2(i,i*2),ivec2(0),last),0); result=s/11.0; }"),
    ("two pictures, one of them elsewhere", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 s=vec4(0.0); for(int i=0;i<6;++i) s+=px(here-ivec2(i,0))*0.2+texelFetch(wavyOriginalTexture,here+ivec2(i,3),0)*0.1; result=s; }"),
    ("the column and the row in it", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 s=vec4(0.0); for(int i=-4;i<=4;++i) s+=px(here+ivec2(i,0))*(0.1+0.01*gl_FragCoord.x)+px(here+ivec2(0,i))*gl_FragCoord.y; result=s*vec4(gl_FragCoord.x,1.0,gl_FragCoord.x*gl_FragCoord.y,0.5); }"),
    ("one channel of what several read, by one of them", "vec4 g(vec4 c){ return vec4(c.r,c.r*c.g,abs(c.b-0.5),1.0); } void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 s=vec4(0.0); for(int i=1;i<=2;++i) s+=px(here+ivec2(0,i))*float(i); for(int i=-1;i<=1;++i) s+=g(px(here+ivec2(-i,2))); result=s; }"),
    ("far outside, all but a few", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 s=vec4(0.0); for(int i=-3;i<=3;++i) s+=px(here+ivec2(0,i*11))+px(here+ivec2(i*150,1))*0.5; result=s; }"),
    ("one channel of each", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); result=vec4(px(here-ivec2(3,0)).r,px(here).g,px(here+ivec2(3,0)).b,max(px(here+ivec2(0,2)).a,px(here-ivec2(0,2)).a)); }"),
    ("the most and the least of all around", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 most=vec4(0.0),least=vec4(9.0); for(int j=-1;j<=1;++j) for(int i=-3;i<=3;++i){ vec4 c=px(here+ivec2(i,j)); most=max(most,c); least=min(least,c); } result=wavyPass==1?most-least:most*values[0]; }"),
    ("some a pixel chooses", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 s=px(here); for(int i=1;i<=4;++i){ vec4 c=px(here+ivec2(i,0)); if(c.a<s.a) s=c; else if(c.r>0.5) s.rgb+=c.rgb*0.25; } result=s; }"),
    ("some columns choose", "void main(){ ivec2 here=ivec2(gl_FragCoord.xy); vec4 s=vec4(0.0); for(int i=-3;i<=3;++i){ if(here.x%40<20) s+=px(here+ivec2(i,0)); else s+=px(here+ivec2(0,i))*2.0; if(here.y>7) s*=0.9; } result=s; }"),
];
const PX: &str = "vec4 px(ivec2 p){ if(p.x<0||p.y<0||p.x>=int(sourceSize.x)||p.y>=int(sourceSize.y)) return vec4(0.0); return texelFetch(src,p,0); }\n";
const WIDER: [Lie; 4] = [(200, 19, (0, 0), (200, 19)), (97, 25, (13, 4), (140, 40)), (83, 12, (-9, -3), (90, 30)), (333, 3, (0, 0), (333, 3))];

#[test]
fn neighbours_read() {
    by_neighbours(super::run);
}
fn by_neighbours(run: Run) {
    use std::sync::atomic::Ordering::Relaxed;
    let mut dice = Dice(20_261_225);
    for (what, source) in BY_NEIGHBOURS {
        let source = format!("{PX}{source}");
        let p = compiled(&source).unwrap_or_else(|why| panic!("{what}: {why}"));
        let before = [&super::stretch::DRAWN, &super::stretch::TOGETHER].map(|n| n.load(Relaxed));
        held_to_the_machine(run, what, &source, &p, &WIDER, &numbers(&mut dice));
        let drawn = super::stretch::DRAWN.load(Relaxed) - before[0];
        let together = super::stretch::TOGETHER.load(Relaxed) - before[1];
        println!("{what}: {drawn} of {}, {together} in strips", 6 * WIDER.iter().map(|l| (l.0 * l.1) as usize).sum::<usize>());
    }
}

/// What a picture 1920 wide costs a pixel on one thread, by the ordinary
/// programs and with the middles of the rows drawn apart.
#[test]
#[ignore = "run by hand"]
fn what_the_middles_gain() {
    use std::sync::atomic::Ordering::Relaxed;
    let (width, height) = (1920, 64);
    let picture: Vec<f32> = (0..width * height * 4).map(|k| (k * 7919 % 1025) as f32 / 1024.0).collect();
    let mut out = vec![0f32; picture.len()];
    let values = [1.0f32, 2.0, 3.0, 8.0, 0.0, -1.0, 0.25, 40.0];
    for (what, source) in BY_NEIGHBOURS {
        let p = compiled(&format!("{PX}{source}")).unwrap();
        let mut line = String::new();
        for pass in 0..2 {
            let pics = Pictures { source: picture.as_ptr(), source_stride: i64::from(width) * 4, width, height, original: picture.as_ptr(), original_stride: i64::from(width) * 4, original_width: width, original_height: height, target: out.as_mut_ptr(), target_stride: i64::from(width) * 4 };
            let inputs = Inputs { values: values.as_ptr(), value_count: 8, seconds: 1.37, frame: 41.0, scale: 0.5, box_: [3.0, 2.0, 30.0, 20.0], depth: 32, pass, passes: 2, raster_width: width, raster_height: height };
            let mut best = [f64::MAX; 2];
            for turn in 0..60 {
                super::stretch::LEFT_OUT.store(turn % 2 == 0, Relaxed);
                let began = std::time::Instant::now();
                assert!(unsafe { super::run(&p, &machine::job_of(&p, &pics, &inputs, (0, 0), (width, height)), Parallel { run: here, host: std::ptr::null_mut() }) });
                best[turn % 2] = best[turn % 2].min(began.elapsed().as_secs_f64());
            }
            line += &format!("  {:7.2} -> {:6.2}", best[0] * 1e9 / f64::from(width * height), best[1] * 1e9 / f64::from(width * height));
        }
        println!("{what:42}{line}  ns");
    }
}

/// The shaders of a file, one under another with `---` between, held to the machine.
#[test]
#[ignore = "run by hand: WAVY_SHADER=a file"]
fn shaders_of_a_file() {
    let Some(path) = std::env::var_os("WAVY_SHADER") else { return };
    let mut dice = Dice(20_261_225);
    let sets = numbers(&mut dice);
    for (n, source) in std::fs::read_to_string(path).unwrap().split("---\n").enumerate() {
        let source = format!("{PX}{source}");
        let p = compiled(&source).unwrap_or_else(|why| panic!("{n}: {why}"));
        let so = std::panic::catch_unwind(|| held_to_the_machine(super::run, &format!("shader {n}"), "", &p, &WIDER, &sets));
        println!("shader {n}: {}", if so.is_ok() { "the same" } else { "DIFFERS" });
    }
}

/// A shader of a file, whole, with numbers of its own: what its passes cost,
/// and how much of the picture the middles draw.
#[test]
#[ignore = "run by hand: WAVY_SHADER=a file, WAVY_NUMBERS=1,2,3, WAVY_PASSES=2, WAVY_STRIP=32x8"]
fn what_a_file_costs() {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(path) = std::env::var_os("WAVY_SHADER") else { return };
    let of = |name: &str| std::env::var(name).unwrap_or_default();
    let values: Vec<f32> = of("WAVY_NUMBERS").split(',').filter_map(|n| n.trim().parse().ok()).chain([0.0; 8]).collect();
    let passes = of("WAVY_PASSES").parse().unwrap_or(1);
    let size = of("WAVY_SIZE");
    if let Some((high, lots)) = of("WAVY_STRIP").split_once('x') {
        super::stretch::FORCED.store(high.parse::<usize>().unwrap() << 16 | lots.parse::<usize>().unwrap(), Relaxed);
    }
    let (width, height) = size.split_once('x').map_or((840, 473), |(w, h)| (w.parse().unwrap(), h.parse().unwrap()));
    let picture: Vec<f32> = (0..width * height * 4).map(|k| (k * 7919 % 1025) as f32 / 1024.0).collect();
    let mut out = vec![0f32; picture.len()];
    let p = compiled(&std::fs::read_to_string(path).unwrap()).unwrap();
    for pass in 0..passes {
        let pics = Pictures { source: picture.as_ptr(), source_stride: i64::from(width) * 4, width, height, original: picture.as_ptr(), original_stride: i64::from(width) * 4, original_width: width, original_height: height, target: out.as_mut_ptr(), target_stride: i64::from(width) * 4 };
        let inputs = Inputs { values: values.as_ptr(), value_count: values.len() as i32, seconds: 1.37, frame: 41.0, scale: 0.4375, box_: [0.0, 0.0, width as f32, height as f32], depth: 32, pass, passes, raster_width: width, raster_height: height };
        let mut best = [f64::MAX; 2];
        let (mut drawn, mut first) = (0, [0.0; 2]);
        for turn in 0..12 {
            super::stretch::LEFT_OUT.store(turn % 2 == 0, Relaxed);
            let before = super::stretch::DRAWN.load(Relaxed);
            let began = std::time::Instant::now();
            assert!(unsafe { super::run(&p, &machine::job_of(&p, &pics, &inputs, (0, 0), (width, height)), Parallel { run: here, host: std::ptr::null_mut() }) });
            let took = began.elapsed().as_secs_f64();
            best[turn % 2] = best[turn % 2].min(took);
            if turn < 2 {
                first[turn] = took;
            }
            drawn = super::stretch::DRAWN.load(Relaxed) - before;
        }
        let pixels = f64::from(width * height);
        println!("pass {pass}: {:7.2} -> {:6.2} ns a pixel, {:.1} % drawn by middles; the first time {:.2} and {:.2} ms, then {:.3} and {:.3}", best[0] * 1e9 / pixels, best[1] * 1e9 / pixels, drawn as f64 * 100.0 / pixels, first[0] * 1e3, first[1] * 1e3, best[0] * 1e3, best[1] * 1e3);
    }
}

/// Shaders thrown together that read around the pixel they draw.
fn around(dice: &mut Dice) -> String {
    let mut s = String::from(PX);
    s += "vec4 between(vec2 p,vec2 along){ vec2 q=p-0.5, whole=floor(q); float f=dot(q-whole,along); ivec2 at=ivec2(whole); vec4 a=px(at); if(f<=0.0) return a; return mix(a,px(at+ivec2(along)),f); }\n";
    let of = dice.one(&[
        "return c;",
        "return vec4(c.rgb*c.a,c.a);",
        "float k=smoothstep(0.1,0.1+abs(values[6]),dot(c.rgb,vec3(0.3,0.6,0.1))); return vec4(c.rgb*k,c.a);",
        "return c.bgra*0.5;",
        "return max(c-values[0]*0.1,vec4(0.0));",
        "return c*c;",
        "return vec4(c.r,c.r*c.g,abs(c.b-0.5),1.0);",
        "if(c.a>0.5) return c; return vec4(0.0,0.0,c.b,0.0);",
        "return -c+1.0;",
    ]);
    s += &format!("vec4 g(vec4 c){{ {of} }}\nvoid main(){{ ivec2 here=ivec2(gl_FragCoord.xy), last=textureSize(src,0)-1; vec4 s=vec4(0.0); float t=0.0, x=gl_FragCoord.x, y=gl_FragCoord.y;\n");
    for _ in 0..1 + dice.of(2) {
        let n = 1 + dice.of(8);
        let step = dice.one(&["ivec2(i,0)", "ivec2(0,i)", "ivec2(i,i)", "ivec2(i*2,-i)", "ivec2(i,3)", "ivec2(-i,int(values[1]))", "ivec2(i*i,0)", "(wavyPass==0?ivec2(i,0):ivec2(0,i))"]);
        let read = match dice.of(8) {
            0..=3 => format!("px(here+{step})"),
            4 => format!("texelFetch(src,clamp(here+{step},ivec2(0),last),0)"),
            5 => format!("between(gl_FragCoord.xy+vec2(float(i)*{},0.0),vec2(1.0,0.0))", dice.one(&["1.0", "0.75", "1.3", "values[6]", "values[7]*0.1"])),
            6 => format!("between(gl_FragCoord.xy+vec2(0.0,float(i)*{}),vec2(0.0,1.0))", dice.one(&["1.0", "1.5", "0.7", "values[6]"])),
            _ => format!("texelFetch(wavyOriginalTexture,here+{step},0)"),
        };
        let weight = dice.one(&["1.0", "exp(-float(i*i)/9.0)", "float(i)", "values[6]", "0.01*x", "0.1*y", "c.a", "(x<50.5?1.0:0.5)"]);
        let c = dice.one(&["g(c)", "g(c)", "g(c)", "c", "g(c)-g(s)"]);
        let how = match dice.of(8) {
            0..=5 => format!("s+={c}*w; t+=w;"),
            6 => format!("s=max(s,{c}*w); t+=1.0;"),
            _ => format!("if({}) {{ s+={c}*w; t+=w; }}", dice.one(&["c.a>0.25", "i>0", "here.x%64>9", "y>6.0"])),
        };
        s += &format!("for(int i=-{n};i<={n};++i){{ vec4 c={read}; float w={weight}; {how} }}\n");
    }
    let end = dice.one(&["s/t", "s", "vec4(s.rgb*vec3(1.0,0.5,values[6]),s.a)", "mix(px(here),s/max(t,0.01),0.3)", "s*vec4(x,1.0,y,x*y)", "clamp(s,0.0,1.0)", "s.a>0.0?vec4(s.rgb/s.a,s.a):vec4(0.0)", "s.abgr", "vec4(s.r)", "g(s)+px(here-1)"]);
    s + &format!("result={end};\n}}\n")
}
#[test]
fn neighbours_thrown_together() {
    neighbours_together(super::run);
}
fn neighbours_together(run: Run) {
    let many = std::env::var("WAVY_SHADERS").ok().and_then(|n| n.parse().ok()).unwrap_or(300);
    let mut dice = Dice(0x2026_1225_0000_0001);
    for n in 0..many {
        let source = around(&mut dice);
        let p = compiled(&source).unwrap_or_else(|why| panic!("{why}"));
        held_to_the_machine(run, &format!("around {n}"), &source, &p, &[WIDER[n % WIDER.len()]], &numbers(&mut dice));
    }
}

/// The same by steps, as where a program may make no instructions.
mod steps {
    use super::super::run::{made_for, pool_for, reaches, NativeJob};
    use super::super::steps::{Steps, AGAIN};
    use super::*;

    /// As `super::run`, of steps.
    unsafe fn run(p: &Program, job: &machine::RunJob, parallel: Parallel) -> bool {
        assert!(reaches(job));
        let Some(made) = made_for::<Steps>(p, job) else { return false };
        let pool = pool_for(&made, job).unwrap();
        NativeJob::new(&made, job, &pool).go(parallel);
        true
    }

    #[test]
    fn written_for_what_may_go_wrong_by_steps() {
        written_for_what_may_go_wrong(run);
    }
    #[test]
    fn powers_by_steps() {
        powers(run);
    }
    #[test]
    fn neighbours_by_steps() {
        by_neighbours(run);
    }
    #[test]
    fn neighbours_together_by_steps() {
        neighbours_together(run);
    }
    #[test]
    fn thrown_together_by_steps() {
        thrown_together(run);
    }

    const HASH: &str = "uint h(uint x){ x^=x>>16; x*=0x7feb352du; x^=x>>15; x*=0x846ca68bu; return x^(x>>16); }\n\
        float at(ivec2 c){ return float(h(uint(c.x)^h(uint(c.y)))>>8)/16777216.0; }\n\
        float noise(vec2 p){ vec2 i=floor(p),f=p-i; ivec2 c=ivec2(i); f=f*f*(3.0-2.0*f); return mix(mix(at(c),at(c+ivec2(1,0)),f.x),mix(at(c+ivec2(0,1)),at(c+ivec2(1,1)),f.x),f.y); }\n\
        float slope(vec2 p){ vec2 i=floor(p),f=p-i; ivec2 c=ivec2(i); uint k=h(uint(c.x)^h(uint(c.y))); vec2 g=(k&1u)==0u?f:-f; return (k&2u)==0u?g.x+g.y*2.0:g.y-g.x*2.0; }\n";

    /// Cells of many rows, and rows that do not go the way the one before did.
    #[test]
    fn what_a_row_has_in_common_with_the_next() {
        use std::sync::atomic::Ordering::Relaxed;
        let all: &[(&str, &str)] = &[
            ("cells", "void main(){ result=vec4(noise(gl_FragCoord.xy/19.0),noise(gl_FragCoord.xy/7.0+40.0),slope(gl_FragCoord.xy/31.0),1.0); }"),
            ("cells aslant", "void main(){ vec2 p=gl_FragCoord.xy*0.03; p=vec2(p.x*0.8-p.y*0.6,p.x*0.6+p.y*0.8); result=vec4(noise(p),slope(p*3.0),noise(p+slope(p)),1.0); }"),
            ("so many, over and over", "void main(){ vec2 p=gl_FragCoord.xy*0.02; float s=0.0,a=1.0; for(int i=0;i<int(values[2])+2;++i){ s+=a*noise(p); p*=2.0; a*=0.5; } result=vec4(s,slope(p),s*s,1.0); }"),
            ("other ones in every third row", "void main(){ vec2 p=gl_FragCoord.xy*0.04; float s=0.0; if(mod(gl_FragCoord.y,3.0)<1.0) s+=noise(p*2.0)*4.0; s+=noise(p); if(gl_FragCoord.x>gl_FragCoord.y*4.0) s-=slope(p*0.5); result=vec4(s,noise(p+9.0),slope(p),1.0); }"),
            ("some pixels thrown away", "void main(){ vec2 p=gl_FragCoord.xy*0.05; if(noise(p)<0.4) discard; result=vec4(noise(p*0.5),slope(p),gl_FragCoord.x,1.0); if(slope(p*0.3)>0.5) discard; result.x+=noise(p*1.5); }"),
            ("the row's own number beside the cell's", "void main(){ vec2 p=gl_FragCoord.xy*0.03; ivec2 c=ivec2(floor(p)); float k=at(c); float y=gl_FragCoord.y; float t=k>0.5?y*k:-y; result=vec4(t+at(c+7),k*t,at(ivec2(c.x,int(y)))+k,1.0); }"),
        ];
        let mut dice = Dice(20_261_227);
        let lies: [Lie; 3] = [(200, 40, (0, 0), (200, 40)), (97, 33, (13, 4), (140, 40)), (390, 12, (-9, -3), (400, 30))];
        for (what, source) in all {
            let source = format!("{HASH}{source}");
            let p = compiled(&source).unwrap_or_else(|why| panic!("{what}: {why}"));
            let before = AGAIN.load(Relaxed);
            held_to_the_machine(run, what, &source, &p, &lies, &numbers(&mut dice));
            let again = AGAIN.load(Relaxed) - before;
            println!("{what}: {again} groups as in the row before");
            // (The last one's cells are hashed out of a number no two rows share.)
            assert!(again > 1000 || what.starts_with("the row's own"), "{what}: {again}");
        }
    }

    /// Sums of more than go into one step, and sums that others read on the way.
    #[test]
    fn sums_of_many() {
        let all: &[(&str, &str)] = &[
            ("a hundred and thirty", "void main(){ vec4 s=vec4(0.0); for(int k=-65;k<65;++k) s+=to(k,0)*(0.01+float(k*k)*0.0001); result=s; }"),
            ("of one channel", "void main(){ float s=values[1]; for(int k=-30;k<31;++k) s+=to(k,0).a*0.03; result=vec4(s,to(0,0).rgb*s); }"),
            ("read on the way", "void main(){ vec4 s=to(0,0)*0.5,t; for(int k=1;k<20;++k){ s+=to(k,0)*0.1; if(k==7) t=s; } result=s+t; }"),
            ("of what is worked out", "void main(){ vec4 s=vec4(0.0); float w=0.0; for(int k=-9;k<10;++k){ vec4 c=to(k,1); s+=c*c*0.25+c; w+=sqrt(c.a)+0.125; } result=s/w; }"),
            ("the same twice", "void main(){ float x=gl_FragCoord.x*0.3; float a=x+x; float b=a+a*0.5; result=vec4(a+b+x+x*2.0,b+b,a+(b+(x+(a*3.0+1.0))),1.0); }"),
            ("between two pixels, by the same for all", "void main(){ vec4 s=vec4(0.0); for(int k=-9;k<10;++k){ float f=values[1]*0.125*float(k*k); s+=mix(to(k,0),to(k+1,0),f)*0.1; } result=s; }"),
            ("between two, or the first alone", "void main(){ vec4 s=vec4(0.0); for(int k=-9;k<10;++k){ float f=fract(values[1]*0.25*float(k)); vec4 a=to(k,0); s+=(f<=0.0?a:mix(a,to(k,1),f))*(0.2-values[2]*0.001); } result=s; }"),
            ("between two, or another", "void main(){ vec4 s=vec4(0.0); for(int k=-4;k<5;++k){ float f=fract(values[1]*0.25*float(k)); vec4 a=to(k,0); s+=(f<=0.0?to(0,k):mix(a,to(k,1),f))*0.2; s+=(f>0.0?a:mix(a,to(k,2),f)); } result=s; }"),
            ("between two, by each pixel's own", "void main(){ vec4 s=vec4(0.0); for(int k=-4;k<5;++k){ float f=fract(gl_FragCoord.x*0.31*float(k)); vec4 a=to(k,0); s+=(f<=0.5?a:mix(a,to(k,1),f))*0.2; s+=mix(a,vec4(0.5),0.25)*0.3; } result=s; }"),
            ("less some", "void main(){ vec4 s=to(0,0); for(int k=1;k<9;++k) s=s-to(k,0)*0.11+to(-k,0)*0.13; result=s; }"),
        ];
        let mut dice = Dice(20_261_228);
        for (what, source) in all {
            let source = format!("{PX}vec4 to(int a,int b){{ return px(ivec2(gl_FragCoord.xy)+ivec2(a,b)); }}\n{source}");
            let p = compiled(&source).unwrap_or_else(|why| panic!("{what}: {why}"));
            held_to_the_machine(run, what, &source, &p, &WIDER, &numbers(&mut dice));
        }
    }
}

/// An x86's instructions drawn with on a Mac of ARM: `tools/uji-x86/uji.sh`
/// makes the program that runs them (by Rosetta) and names it in `WAVY_X86`.
#[cfg(not(target_arch = "x86_64"))]
pub mod x86 {
    use super::super::maker::{answer, Given};
    use super::super::memory::Instructions;
    use super::super::run::{made_for, pool_for, reaches, NativeJob};
    use super::super::x86::X86;
    use super::*;
    use std::ffi::c_void;
    use std::io::{Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    // As in jalankan.c.
    const AT: usize = 0x700_0000_0000;
    const SIZE: usize = 256 << 20;
    const CODE: usize = 0;
    const SAVED: usize = 8 << 20;
    const MASK: usize = 9 << 20;
    const BESIDE: usize = 10 << 20;
    const POOL: usize = 11 << 20;
    const HOMES: usize = 16 << 20;
    const SLOTS: usize = 48 << 20;
    const PICTURES: usize = 80 << 20;
    const ROWS: usize = 160 << 20;
    /// As many programs as the other holds at once.
    const HELD: usize = 16;

    extern "C" {
        fn mmap(at: *mut c_void, length: usize, may: i32, how: i32, file: i32, offset: i64) -> *mut c_void;
    }

    struct Other {
        child: Child,
        /// The programs it holds, by their numbers, and which goes next.
        held: [usize; HELD],
        next: usize,
        /// Where the pictures and values[] lie for it.
        beside: [usize; 3],
    }
    static OTHER: Mutex<Option<Other>> = Mutex::new(None);

    pub fn there() -> bool {
        std::env::var_os("WAVY_X86").is_some()
    }
    fn begun() -> Other {
        use std::os::fd::AsRawFd;
        let path = std::env::temp_dir().join(format!("wavy-x86-{}", std::process::id()));
        let file = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        file.set_len(SIZE as u64).unwrap();
        // Read and written, shared, at that place and no other.
        let at = unsafe { mmap(AT as *mut c_void, SIZE, 3, 0x11, file.as_raw_fd(), 0) };
        assert_eq!(at as usize, AT, "the memory shared with the other program");
        let mut child = Command::new(std::env::var_os("WAVY_X86").unwrap()).arg(&path).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut say = [0];
        child.stdout.as_mut().unwrap().read_exact(&mut say).expect("the other program begins");
        let _ = std::fs::remove_file(&path);
        Other { child, held: [0; HELD], next: 0, beside: [0; 3] }
    }
    impl Other {
        fn ask(&mut self, what: u32, which: usize, at: usize, count: usize) {
            let mut c = Vec::new();
            c.extend(what.to_le_bytes());
            c.extend((which as u32).to_le_bytes());
            c.extend((at as u64).to_le_bytes());
            c.extend((count as u64).to_le_bytes());
            self.child.stdin.as_mut().unwrap().write_all(&c).unwrap();
            loop {
                let mut say = [0];
                if self.child.stdout.as_mut().unwrap().read_exact(&mut say).is_err() {
                    panic!("the other program ended: {:?}", self.child.wait());
                }
                if say[0] == b'D' {
                    return;
                }
                let mut asked = [0; 4];
                self.child.stdout.as_mut().unwrap().read_exact(&mut asked).unwrap();
                unsafe { answer((AT + SAVED) as *mut [f32; 8], u32::from_le_bytes(asked)) };
                self.child.stdin.as_mut().unwrap().write_all(&say).unwrap();
            }
        }
    }

    /// A piece: what it is given is put where both see it, and had back.
    pub unsafe fn go(code: &Instructions, at: usize, g: Given) {
        let mut other = OTHER.lock().unwrap();
        let o = other.as_mut().unwrap();
        let which = o.held.iter().position(|&n| n == code.number).unwrap_or_else(|| {
            let (from, length) = code.all();
            std::ptr::copy_nonoverlapping(from.cast::<u8>(), (AT + CODE) as *mut u8, length);
            let which = o.next;
            o.next = (which + 1) % HELD;
            o.ask(1, which, 0, length);
            o.held[which] = code.number;
            which
        });
        let [pool_size, homes_size, slots_size] = g.sizes;
        let shared = |at: usize| (AT + at) as *mut u32;
        let copy = |from: *const u32, to: *mut u32, n: usize| {
            if n > 0 {
                std::ptr::copy_nonoverlapping(from, to, n);
            }
        };
        copy(g.pool, shared(POOL), pool_size);
        copy(g.homes, shared(HOMES), homes_size * g.count);
        copy(g.slots, shared(SLOTS), slots_size);
        // (Of one that goes along rows the mask says how far on it begins.)
        let on = if (*g.beside).near.is_null() { 0 } else { g.mask as usize };
        if on == 0 && !g.mask.is_null() {
            copy(g.mask, shared(MASK), super::super::super::B);
        }
        // The rows it goes along, each put where it can be reached; how far a
        // piece is it counts from where the mask lies.
        let [pixels, planes] = (*g.beside).rows;
        let table = (AT + BESIDE + 64) as *mut usize;
        let mut free = AT + ROWS;
        let mut rows = Vec::new();
        for k in 0..pixels + planes {
            let times = if k < pixels { 4 } else { 1 };
            let from = (*(*g.beside).near.add(k)).wrapping_add(on * times);
            let n = g.count * g.wide * 8 * times;
            copy(from.cast(), free as *mut u32, n);
            *table.add(k) = free.wrapping_sub((AT + MASK) * times);
            rows.push((from.cast::<u32>(), free as *const u32, n));
            free += n * 4 + 64;
        }
        *((AT + BESIDE) as *mut [usize; 5]) = [o.beside[0], o.beside[1], o.beside[2], 0, table as usize];
        o.ask(2, which, at, g.count);
        copy(shared(HOMES), g.homes, homes_size * g.count);
        copy(shared(SLOTS), g.slots, slots_size);
        for (from, there, n) in rows {
            for k in 0..n {
                if *from.add(k) != *there.add(k) {
                    *from.add(k) = *there.add(k);
                }
            }
        }
    }

    /// As `super::run`, of an x86.
    unsafe fn run(p: &Program, job: &machine::RunJob, parallel: Parallel) -> bool {
        assert!(reaches(job));
        {
            let mut other = OTHER.lock().unwrap();
            let o = other.get_or_insert_with(begun);
            let mut free = AT + PICTURES;
            let mut put = |from: *const f32, n: usize| {
                let to = free;
                std::ptr::copy_nonoverlapping(from, to as *mut f32, n);
                free += (n * 4).next_multiple_of(4096) + 4096;
                to
            };
            let mut picture = |k: usize| {
                let p = job.picture(k);
                put(p.pixels, p.stride as usize * p.height as usize)
            };
            let (source, original) = (picture(0), picture(1));
            o.beside = [source, original, put(job.inputs.values, job.inputs.value_count as usize)];
        }
        let Some(native) = made_for::<X86>(p, job) else { return false };
        let pool = pool_for(&native, job).unwrap();
        NativeJob::new(&native, job, &pool).go(parallel);
        true
    }

    #[test]
    #[ignore = "asks Rosetta: tools/uji-x86/uji.sh"]
    fn an_x86_draws_what_the_machine_does() {
        written_for_what_may_go_wrong(run);
        powers(run);
        by_neighbours(run);
        neighbours_together(run);
        thrown_together(run);
    }
}
