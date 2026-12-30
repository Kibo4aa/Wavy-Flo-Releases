//! Shaders on the processor: src/shader_cpu.cpp moved here, term for term.
//!
//! A pack effect's shader is written once, in GLSL, for the graphics card.
//! This compiles that same text -- the whole fragment shader, the host's
//! wrapper around the effect's body included -- into a program the processor
//! runs, B pixels at a time on every core. The language is GLSL 3.30 as a
//! fragment shader uses it (see shader_cpu.h for what is in and out).
//!
//! How it works, front to back:
//!  1. A preprocessor (comments, #define, #if...) turns the text into tokens.
//!  2. A parser turns those into a tree: functions, statements, expressions.
//!  3. The compiler walks the tree from the entry function, inlining every
//!     call, and writes instructions that each work on one number of a value
//!     for B pixels at once. What depends only on the inputs is worked out
//!     once per run instead of once per pixel.
//!  4. Ifs and loops become nodes, each running with a mask of the lanes
//!     taking it, as the card runs a group of pixels.
//!  5. run() hands rows of the picture to the host's workers, each with its
//!     own registers.
//!
//! What the C++ did not have, and what makes it several times as fast with
//! the same picture to the bit:
//!  6. A program is walked with a run's inputs and made anew for what they
//!     decide (`special`): no branch, loop or call is left that every pixel
//!     takes alike.
//!  7. What is left becomes the processor's own instructions (`native`), four
//!     or eight pixels going through a whole straight piece with their numbers
//!     in the processor's registers; and in it, what a pixel shares with its
//!     neighbours -- the cell of a noise, a row's own numbers -- is worked out
//!     when it changes, not for each. Where a program may make no
//!     instructions, or none are made for the processor, it becomes a list of
//!     steps, each for 64 pixels, that spare the same. What neither can take
//!     the machine runs as it is.

mod compiler;
mod lex;
mod machine;
mod native;
mod ops;
mod special;
mod syntax;
pub mod teller;

pub use machine::{evaluate, interpret, lanes, run, run_where, Inputs, Pictures};
pub use native::without_instructions;
pub use ops::{Ins, Op, K};

/// Lanes: pixels worked on together.
pub const B: usize = 64;

/// Why a shader cannot be compiled: the line, and what is wrong there.
#[derive(Debug)]
pub struct Fail {
    pub line: i32,
    pub what: Vec<u8>,
}
pub type R<T> = Result<T, Fail>;
pub(crate) fn fail<T>(line: i32, what: impl Into<Vec<u8>>) -> R<T> {
    Err(Fail { line, what: what.into() })
}

/// Which program it is: never the same number twice.
fn next_serial() -> u64 {
    static SERIALS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    SERIALS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum NT {
    #[default]
    Code,
    If,
    Loop,
    Call,
    Break,
    Continue,
    Return,
    Discard,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub t: NT,
    pub code: Vec<Ins>,
    /// If: a register holding 0 or 1.
    pub cond: i32,
    /// If: then, else. Loop: cond, body, step. Call: body. Blocks of the program.
    pub a: u32,
    pub b: u32,
    pub c: u32,
    /// Loop.
    pub cond_reg: i32,
    /// Loop: for and while; do tests last.
    pub cond_first: bool,
    /// Loop: its number; Break/Continue: the loop they leave.
    pub loop_: i32,
}

impl Node {
    pub const NONE: u32 = u32::MAX;
    pub fn new(t: NT) -> Node {
        Node { t, code: Vec::new(), cond: -1, a: Node::NONE, b: Node::NONE, c: Node::NONE, cond_reg: -1, cond_first: true, loop_: -1 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub nodes: Vec<Node>,
}

/// A compiled shader: never changes; shared between threads.
#[derive(Debug)]
pub struct Program {
    /// Never reused, unlike an address: what a thread's machines are kept by.
    pub serial: u64,
    pub regs: i32,
    /// Filled when a worker takes the program.
    pub constants: Vec<(i32, u32)>,
    /// Once per run: what only the inputs decide.
    pub prologue: Vec<Ins>,
    /// blocks[0] is the body, run for every B pixels.
    pub blocks: Vec<Block>,
    /// Register lists for GATHER, SCATTER, TEXEL and TEXTURE.
    pub lists: Vec<i32>,
    pub loops: i32,
    pub is_main: bool,
    pub result: [i32; 4],
    pub value: i32,
    pub value_kind: K,
    pub instructions: i32,
    /// It as the processor's own instructions, made at its first run.
    #[cfg_attr(not(all(target_arch = "aarch64", any(target_os = "macos", target_os = "android"))), allow(dead_code))]
    pub(crate) native: native::Held,
}

impl Default for Program {
    fn default() -> Self {
        Program {
            serial: 0,
            regs: 0,
            constants: Vec::new(),
            prologue: Vec::new(),
            blocks: Vec::new(),
            lists: Vec::new(),
            loops: 0,
            is_main: false,
            result: [-1; 4],
            value: -1,
            value_kind: K::Float,
            instructions: 0,
            native: native::Held::default(),
        }
    }
}

/// How deep the compiler may go: the parser and preprocessor hold the tree
/// to 256 levels, calls nest 64 deep, and each level is a few frames. On its
/// own thread with room to spare.
const COMPILER_STACK: usize = 256 << 20;

/// Compiles a complete fragment shader. `entry` is "main" for a shader whose
/// main() writes `out vec4 result`, or the name of a function taking nothing
/// and returning a bool, int, uint or float. The words of the C++ when the
/// text cannot be compiled: "line N: what".
pub fn compile(source: &[u8], entry: &[u8]) -> Result<Program, Vec<u8>> {
    let work = || -> R<Program> {
        let tokens = lex::Preprocessor::default().run(source)?;
        let unit = syntax::Parser::new(tokens).unit()?;
        let p = compiler::Compiler::new(&unit).compile(entry)?;
        if !sound(&p) {
            return fail(0, "cannot compile: the program came out wrong");
        }
        Ok(p)
    };
    let result = std::thread::scope(|scope| {
        let builder = std::thread::Builder::new().name("shader compiler".into()).stack_size(COMPILER_STACK);
        builder.spawn_scoped(scope, &work).ok().and_then(|handle| handle.join().ok())
    });
    let result = match result {
        Some(r) => r,
        None => work(),
    };
    result.map_err(|f| {
        let mut message = format!("line {}: ", f.line).into_bytes();
        message.extend_from_slice(&f.what);
        message
    })
}

/// Whether every register, list and block a program names is one it has:
/// the machine reads them without looking again. (A compiler's mistake would
/// otherwise write past its registers.)
fn sound(p: &Program) -> bool {
    let regs = p.regs;
    let reg = |r: i32| r >= 0 && r < regs;
    let listed = |at: i32, count: i32| {
        at >= 0 && count >= 1 && (at as usize).checked_add(count as usize).is_some_and(|end| end <= p.lists.len())
    };
    let instruction = |i: &Ins| -> bool {
        match i.op {
            Op::GATHER => reg(i.d) && reg(i.a) && listed(i.e, i.c),
            Op::SCATTER => reg(i.a) && reg(i.b) && listed(i.e, i.c),
            Op::UVALUE => reg(i.d) && i.a >= 0,
            Op::UGATHER => reg(i.d) && reg(i.a),
            Op::HOST => reg(i.d) && i.a >= 0 && (i.a as usize) < ops::H_COUNT,
            Op::TEXEL | Op::TEXTURE => reg(i.a) && reg(i.b) && (i.c == 0 || i.c == 1) && listed(i.e, 4),
            _ => reg(i.d) && reg(i.a) && reg(i.b) && reg(i.c),
        }
    };
    if regs < 4 || !p.lists.iter().all(|&r| reg(r)) || !p.constants.iter().all(|&(r, _)| reg(r)) {
        return false;
    }
    if !p.prologue.iter().all(instruction) {
        return false;
    }
    let block = |b: u32| (b as usize) < p.blocks.len();
    for node in p.blocks.iter().flat_map(|b| &b.nodes) {
        if !node.code.iter().all(instruction) {
            return false;
        }
        let ok = match node.t {
            NT::Code | NT::Return | NT::Discard => true,
            NT::If => reg(node.cond) && block(node.a) && block(node.b),
            NT::Loop => {
                (node.cond_reg < 0 || reg(node.cond_reg)) && block(node.a) && block(node.b) && block(node.c) && node.loop_ >= 0 && node.loop_ < p.loops.max(1)
            }
            NT::Call => block(node.a),
            NT::Break | NT::Continue => node.loop_ >= 0 && node.loop_ < p.loops.max(1),
        };
        if !ok {
            return false;
        }
    }
    if p.blocks.is_empty() {
        return false;
    }
    if p.is_main {
        p.result.iter().all(|&r| reg(r))
    } else {
        p.value < 0 || reg(p.value)
    }
}

/// The program as numbers, in shader_cpu.cpp's order, for the checks that
/// hold it to the C++'s: its sizes, constants, prologue and lists, then the
/// body's nodes depth first.
pub fn dump(p: &Program) -> Vec<i32> {
    let mut out = vec![p.regs, p.loops, i32::from(p.is_main), p.result[0], p.result[1], p.result[2], p.result[3], p.value, p.value_kind as i32, p.instructions];
    out.push(p.constants.len() as i32);
    for &(r, bits) in &p.constants {
        out.push(r);
        out.push(bits as i32);
    }
    let instructions = |out: &mut Vec<i32>, list: &[Ins]| {
        out.push(list.len() as i32);
        for i in list {
            out.extend([i.op as i32, i.d, i.a, i.b, i.c, i.e]);
        }
    };
    instructions(&mut out, &p.prologue);
    out.push(p.lists.len() as i32);
    out.extend(&p.lists);
    fn block(p: &Program, b: u32, out: &mut Vec<i32>) {
        let nodes = &p.blocks[b as usize].nodes;
        out.push(nodes.len() as i32);
        for n in nodes {
            out.extend([n.t as i32, n.cond, n.cond_reg, i32::from(n.cond_first), n.loop_]);
            out.push(n.code.len() as i32);
            for i in &n.code {
                out.extend([i.op as i32, i.d, i.a, i.b, i.c, i.e]);
            }
            for child in [n.a, n.b, n.c] {
                if child == Node::NONE {
                    out.push(0);
                } else {
                    out.push(1);
                    block(p, child, out);
                }
            }
        }
    }
    if !p.blocks.is_empty() {
        block(p, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(source: &str) -> f64 {
        let uniforms = "uniform float values[256];\n";
        let p = match compile(format!("{uniforms}{source}").as_bytes(), b"f") {
            Ok(p) => p,
            Err(m) => panic!("{}", String::from_utf8_lossy(&m)),
        };
        let sliders = [1.0f32, 2.0, 3.0, 8.0, 0.0, 0.0, 0.25, -1.0];
        let inputs = Inputs {
            values: sliders.as_ptr(),
            value_count: 8,
            seconds: 0.0,
            frame: 0.0,
            scale: 1.0,
            box_: [0.0; 4],
            depth: 32,
            pass: 0,
            passes: 1,
            raster_width: 0,
            raster_height: 0,
        };
        unsafe { evaluate(&p, &inputs) }
    }

    #[test]
    fn values_worked_out() {
        assert_eq!(value("float f(){ return values[0] + values[1] * values[2] - values[3] / 4.0; }"), 5.0);
        assert_eq!(value("float f(){ float s = 0.0; for (int i = 0; i < 10; ++i) { if (i == int(values[1])) continue; if (i > 6) break; s += float(i); } return s; }"), 19.0);
        assert_eq!(value("float f(){ float s = 0.0; while (values[0] > 0.0) { s += 1.0; } return s; }"), 262_144.0);
        assert_eq!(value("#define SQUARE(x) ((x) * (x))\nfloat f(){ return SQUARE(values[1] + 1.0); }"), 9.0);
    }

    #[test]
    fn refusals_say_where() {
        let refused = |s: &str| String::from_utf8_lossy(&compile(s.as_bytes(), b"f").err().unwrap_or_default()).into_owned();
        assert_eq!(refused("float f(){ return f(); }"), "line 1: f calls itself: GLSL has no recursion");
        assert_eq!(refused("float f(){ return 1.0 }"), "line 1: ';' expected, found '}'");
        assert_eq!(refused("#line 1\nfloat f(){\n  return nothing;\n}\n"), "line 2: unknown name nothing");
        let deep = format!("float f(){{ return {}1.0{}; }}", "(".repeat(5000), ")".repeat(5000));
        assert!(refused(&deep).contains("nested more than 256 deep"));
        let doubling = (0..40).fold("#define A0(x) x x\n".to_string(), |s, k| s + &format!("#define A{}(x) A{}(x) A{}(x)\n", k + 1, k, k));
        assert!(refused(&(doubling + "float f(){ return A40(1.0); }")).contains("million tokens"));
    }

    unsafe extern "C" fn here(_host: *mut std::ffi::c_void, count: i32, rows: crate::tracker::RowsFn, job: *mut std::ffi::c_void) {
        rows(job, 0, count)
    }

    /// `main` over a picture one row high, `width` pixels across.
    fn across(source: &str, width: i32) -> Vec<[f32; 4]> {
        let p = compile(format!("out vec4 result;\n{source}").as_bytes(), b"main").unwrap_or_else(|m| panic!("{}", String::from_utf8_lossy(&m)));
        let input = vec![0.0f32; width as usize * 4];
        let mut out = vec![0.0f32; width as usize * 4];
        let inputs = Inputs { values: std::ptr::null(), value_count: 0, seconds: 0.0, frame: 0.0, scale: 1.0, box_: [0.0; 4], depth: 32, pass: 0, passes: 1, raster_width: width, raster_height: 1 };
        let stride = i64::from(width) * 4;
        let pics = Pictures {
            source: input.as_ptr(),
            source_stride: stride,
            width,
            height: 1,
            original: input.as_ptr(),
            original_stride: stride,
            original_width: width,
            original_height: 1,
            target: out.as_mut_ptr(),
            target_stride: stride,
        };
        assert!(unsafe { run(&p, &pics, &inputs, (0, 0), (width, 1), crate::tracker::Parallel { run: here, host: std::ptr::null_mut() }) });
        out.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
    }

    // Lanes that return early come back after the call: what goes out of it
    // must still hold what they left there, in a loop or not (cpu_shader::check).
    #[test]
    fn out_parameters_after_a_return_some_pixels_take() {
        let got = across(
            "void split(float x, out float a, out float b) { if (x > 30.5) { a = 1.0; b = 2.0; return; } a = x * 2.0; b = x + 1.0; }\n\
             void main() { float x = gl_FragCoord.x - 0.5; float a, b; split(x, a, b); float once = a + b * 3.0; float twice = 0.0;\n\
             for (int j = 0; j < 2; ++j) { float c, d; split(x + float(j * 20), c, d); twice += c + d * 3.0; }\n\
             result = vec4(once, twice, 0.0, 1.0); }",
            64,
        );
        let split = |v: f32| if v > 30.5 { 7.0 } else { v * 2.0 + (v + 1.0) * 3.0 };
        for (x, out) in got.iter().enumerate() {
            let x = x as f32;
            assert_eq!(*out, [split(x), split(x) + split(x + 20.0), 0.0, 1.0], "pixel {x}");
        }
    }

    #[test]
    fn a_global_written_after_a_return_some_pixels_take() {
        let got = across(
            "float total = 0.0;\nvoid add(float x) { if (x > 30.5) return; total = x * 2.0; }\n\
             void main() { total = 5.0; add(gl_FragCoord.x - 0.5);\n result = vec4(total, 0.0, 0.0, 1.0); }",
            64,
        );
        for (x, out) in got.iter().enumerate() {
            assert_eq!(out[0], if x > 30 { 5.0 } else { x as f32 * 2.0 }, "pixel {x}");
        }
    }

    /// What is answered without the library, held to it: the power 1, and 0 to any power
    /// and its logarithm.
    #[test]
    fn what_the_library_need_not_be_asked() {
        let same = |a: f32, b: f32| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan();
        let mut bits = 0x9e37_79b9u32;
        for _ in 0..1_000_000 {
            bits = bits.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let x = f32::from_bits(bits);
            // SAFETY: the library's function of two numbers.
            let raised = unsafe { ops::crt::powf(x, 1.0) };
            assert!(same(raised, x), "{x:?} to the power of 1: {raised:?}");
        }
        for y in [1e-40, 0.3, 1.0, 2.0, 2.2, 1e30, f32::INFINITY, 0.0, -0.0, -1.0, f32::NEG_INFINITY, f32::NAN] {
            let out = lanes(6, [0.0, -0.0, 0.0, -0.0], [y; 4]);
            for (k, x) in [0.0, -0.0, 0.0, -0.0].into_iter().enumerate() {
                // SAFETY: as above.
                let real = unsafe { ops::crt::powf(x, y) };
                assert!(same(out[k], real), "{x:?} to the power of {y:?}: {:?}, and the library's {real:?}", out[k]);
            }
        }
        assert_eq!(lanes(1, [0.0, -0.0, 1.0, 0.0], [0.0; 4]), [f32::NEG_INFINITY, f32::NEG_INFINITY, 0.0, f32::NEG_INFINITY]);
    }

    #[test]
    fn lanes_as_the_library_near_enough() {
        let out = lanes(2, [0.5, -1.0, 3.0, 100.0], [0.0; 4]);
        for (k, x) in [0.5f32, -1.0, 3.0, 100.0].iter().enumerate() {
            assert!((out[k] - x.sin()).abs() < 1e-6, "sin {x}: {}", out[k]);
        }
    }
}
