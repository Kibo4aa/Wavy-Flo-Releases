//! A card's shader told again for a card that does not know the language it is written in:
//! in Metal's words, which is all that iPads and iPhones have for their graphics chip and a
//! Mac's own way, or in those of OpenGL ES, which is what Android has. What is written for
//! OpenGL -- an effect's body in the host's wrapper, a plug-in's too, and the program's own
//! passes -- stays written once, in GLSL; this reads it as the processor's compiler does (the
//! same tokens, the same tree) and tells it again with every type said.
//!
//! Metal's language is C++, so most of GLSL stands in it as it is. What does
//! not is what this is for:
//!  * a number of one kind where another is wanted is turned into it by GLSL
//!    without a word; here each turn is written out, so that no function of
//!    Metal's is ever to guess which it is asked for.
//!  * GLSL's global variables, uniforms and textures are there for every
//!    function; Metal has none. All of a shader becomes a struct, its functions
//!    the struct's, and what was global its members. Constants stay outside,
//!    where the card keeps them once for all pixels.
//!  * what a function hands out (`out`, `inout`) goes by a variable made for the
//!    call, as GLSL has it: so a part of a vector (`p.xz`) can be handed out to.
//!  * every name gets an ending of its own: none is one of Metal's.
//!
//! OpenGL ES's language (3.00) is GLSL, and yet does not take what is written for a
//! computer's:
//!  * it turns no number into another kind by itself either: so it is told every type too.
//!  * it has no tables (`samplerBuffer`): they are pictures there, `ACROSS` rows of a table
//!    in each of the picture's.
//!  * a phone may have room for no more than 224 fours of numbers, and gives each number of
//!    an array four numbers' room: an array of floats is told as fours of them.
//!  * it has no second colour to blend by: what is drawn as one goes nowhere.
//!
//! Only what `main` comes to is told, so that nothing is made ready that is
//! never run, and it is known what a shader asks of its host (`Told::plain`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

use super::lex::Preprocessor;
use super::ops::{self, K};
use super::syntax::{Declarator, Expr, Function, Parser, Qualifier, Storage, Stmt, TypeSpec, Unit, EK, SK};
use super::{fail, R};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Vertex,
    Fragment,
}

/// In whose words a shader is told.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tongue {
    Metal,
    Es,
}

/// What a row of a table (GLSL's samplerBuffer) is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    One,
    Four,
    TwoWhole,
    FourWhole,
}

/// A number, or an array of them, the host tells the shader: where it lies in
/// the buffer of all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plain {
    pub name: String,
    pub at: usize,
    /// How many four-byte cells one of it takes, and how many bytes from one to
    /// the next in an array of `many`.
    pub cells: usize,
    pub stride: usize,
    pub many: usize,
    /// Whole numbers, or bools as such.
    pub whole: bool,
}

/// What a shader came to.
#[derive(Clone, Debug, Default)]
pub struct Told {
    pub text: String,
    /// The buffer at `NUMBERS`: what is in it, and its size in bytes. Only what the
    /// shader reads. (OpenGL ES is told them by name, `es_name`, and there is no such buffer.)
    pub plain: Vec<Plain>,
    pub size: usize,
    /// Its textures, tables and blocks of uniforms by name: a texture's place among
    /// the textures is its place here, a table's or a block's among the buffers is
    /// `TABLES` or `BLOCKS` and its place here.
    pub pictures: Vec<String>,
    pub tables: Vec<(String, Row)>,
    pub blocks: Vec<String>,
}

/// What the function every shader comes to is called, and where its buffers are.
pub const ENTRY: &str = "wavy_entry";
pub const NUMBERS: usize = 0;
pub const TABLES: usize = 1;
pub const BLOCKS: usize = 16;

/// How many rows of a table lie side by side in the picture it is to OpenGL ES.
pub const ACROSS: usize = 1 << ACROSS_BITS;
const ACROSS_BITS: usize = 11;

/// What something a shader is told by name, or hands on, is called in OpenGL ES's words:
/// none of the language's own, and none it keeps for itself -- those with two underscores
/// in a row somewhere, and those that begin with `gl_`.
pub fn es_name(name: &str) -> String {
    apart(format!("{name}_"))
}

fn apart(mut name: String) -> String {
    while name.contains("__") {
        name = name.replace("__", "_0_");
    }
    if name.starts_with("gl_") { format!("own_{name}") } else { name }
}

/// How deep the walk may go: as deep as the parser lets a tree be, a few frames
/// a level.
const STACK: usize = 64 << 20;

/// The shader told again. `rows` says what a table of that name holds, for the
/// program's own; `own` is for those: what they read of an array is within it.
/// For any other an index picked at run time is held to the array, for none to
/// read what is not its own.
pub fn told(tongue: Tongue, source: &str, stage: Stage, rows: &(dyn Fn(&str) -> Option<Row> + Sync), own: bool) -> Result<Told, String> {
    let work = || -> R<Told> {
        let tokens = Preprocessor::default().run(source.as_bytes())?;
        let unit = Parser::for_a_card(tokens).unit()?;
        Teller::new(&unit, tongue, stage, rows, own)?.tell()
    };
    let told = std::thread::scope(|scope| {
        let builder = std::thread::Builder::new().name("shader teller".into()).stack_size(STACK);
        builder.spawn_scoped(scope, &work).ok().and_then(|handle| handle.join().ok())
    });
    told.unwrap_or_else(&work).map_err(|f| format!("line {}: {}", f.line, String::from_utf8_lossy(&f.what)))
}

/// What a type is of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Of {
    Void,
    Cells,
    Picture,
    Table(Row),
    Struct(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct T {
    of: Of,
    k: K,
    rows: i32,
    cols: i32,
    /// 0: not an array; -1: as long as what it starts with.
    array: i32,
}

const VOID: T = T { of: Of::Void, k: K::Void, rows: 1, cols: 1, array: 0 };
const BOOL: T = cells(K::Bool, 1);
const INT: T = cells(K::Int, 1);
const FLOAT: T = cells(K::Float, 1);

const fn cells(k: K, rows: i32) -> T {
    T { of: Of::Cells, k, rows, cols: 1, array: 0 }
}

impl T {
    fn plain(&self) -> bool {
        self.of == Of::Cells && self.array == 0
    }
    fn scalar(&self) -> bool {
        self.plain() && self.rows == 1 && self.cols == 1
    }
    fn vector(&self) -> bool {
        self.plain() && self.rows > 1 && self.cols == 1
    }
    fn matrix(&self) -> bool {
        self.plain() && self.cols > 1
    }
    fn numeric(&self) -> bool {
        self.plain() && matches!(self.k, K::Int | K::UInt | K::Float)
    }
    fn whole(&self) -> bool {
        self.plain() && matches!(self.k, K::Int | K::UInt)
    }
    fn count(&self) -> i32 {
        self.rows * self.cols
    }
    fn with(&self, k: K) -> T {
        T { k, ..*self }
    }
    fn element(&self) -> T {
        T { array: 0, ..*self }
    }
}

/// A number known as the shader is told.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Known {
    Int(i32),
    UInt(u32),
    Float(f32),
    Bool(bool),
}

/// An expression told.
#[derive(Clone, Debug)]
struct Said {
    t: T,
    text: String,
    /// It can stand where a constant is started, outside of all functions.
    fixed: bool,
    known: Option<Known>,
    /// It can be written to.
    place: bool,
    /// A part of a vector: the vector, and which of it.
    picked: Option<(String, Vec<i32>)>,
    /// An array of floats told as fours of them: what it is called.
    fours: Option<String>,
}

impl Said {
    fn new(t: T, text: impl Into<String>) -> Said {
        Said { t, text: text.into(), fixed: false, known: None, place: false, picked: None, fours: None }
    }
    fn sum(t: T, text: String, fixed: bool) -> Said {
        Said { fixed, ..Said::new(t, format!("({text})")) }
    }
}

/// What a name stands for.
#[derive(Clone, Debug)]
struct Symbol {
    said: Said,
    /// What is to be written down of it when it is first read.
    asked: Asked,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Asked {
    Nothing,
    Plain(usize),
    Picture(usize),
    Table(usize),
    Block(usize),
    /// A global variable or constant, not told yet: which declaration, which of
    /// its names.
    Global(usize, usize),
    /// Handed over from the vertices to the pixels.
    Passed(usize),
}

/// What is handed from the vertices to the pixels.
struct Passed {
    name: String,
    t: T,
    flat: bool,
    used: bool,
}

struct Teller<'u> {
    u: &'u Unit,
    tongue: Tongue,
    stage: Stage,
    own: bool,
    scopes: Vec<HashMap<String, Symbol>>,
    functions: BTreeMap<&'u str, Vec<usize>>,
    /// The functions told, and those being told.
    done: BTreeSet<usize>,
    under_way: Vec<usize>,
    /// Outside the struct: constants. In it: what was global, and the functions;
    /// and what starts it.
    constants: String,
    members: String,
    bodies: String,
    start: String,
    helpers: BTreeSet<&'static str>,
    plain: Vec<(Plain, String, bool)>,
    pictures: Vec<(String, K, bool)>,
    tables: Vec<(String, Row, bool)>,
    blocks: Vec<(String, String, bool)>,
    passed: Vec<Passed>,
    outputs: Vec<(String, T, bool)>,
    structs: Vec<Vec<(String, T)>>,
    /// Variables made for the calls of the function being told, and what it gives.
    made: String,
    gives: T,
    numbers: usize,
    /// How many loops, and switches, are round what is being told.
    loops: usize,
    switches: usize,
}

fn joined(parts: &[String]) -> String {
    parts.join(", ")
}

/// The kind two numbers meet at: float if either is, uint over int.
fn meet(a: K, b: K) -> K {
    match (a, b) {
        (K::Float, _) | (_, K::Float) => K::Float,
        (K::UInt, _) | (_, K::UInt) => K::UInt,
        _ => a,
    }
}

fn implicitly(from: &T, to: &T) -> bool {
    let same = T { k: to.k, ..*from } == *to && from.of == Of::Cells;
    from == to || same && match to.k {
        K::Float => matches!(from.k, K::Int | K::UInt),
        K::UInt => from.k == K::Int,
        _ => false,
    }
}

const LETTERS: [char; 4] = ['x', 'y', 'z', 'w'];

fn letters(picked: &[i32]) -> String {
    picked.iter().map(|&k| LETTERS[k as usize & 3]).collect()
}

fn need(e: &Option<Box<Expr>>, line: i32) -> R<&Expr> {
    match e.as_deref() {
        Some(e) => Ok(e),
        None => fail(line, "an expression expected"),
    }
}

impl<'u> Teller<'u> {
    fn new(u: &'u Unit, tongue: Tongue, stage: Stage, rows: &dyn Fn(&str) -> Option<Row>, own: bool) -> R<Teller<'u>> {
        let mut functions: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (k, f) in u.functions.iter().enumerate() {
            functions.entry(&f.name).or_default().push(k);
        }
        let mut t = Teller {
            u,
            tongue,
            stage,
            own,
            scopes: vec![HashMap::new()],
            functions,
            done: BTreeSet::new(),
            under_way: Vec::new(),
            constants: String::new(),
            members: String::new(),
            bodies: String::new(),
            start: String::new(),
            helpers: BTreeSet::new(),
            plain: Vec::new(),
            pictures: Vec::new(),
            tables: Vec::new(),
            blocks: Vec::new(),
            passed: Vec::new(),
            outputs: Vec::new(),
            structs: Vec::new(),
            made: String::new(),
            gives: VOID,
            numbers: 0,
            loops: 0,
            switches: 0,
        };
        t.declare(rows)?;
        Ok(t)
    }

    fn es(&self) -> bool {
        self.tongue == Tongue::Es
    }

    /// What a name of the shader's is called: by itself, and one of several of that name.
    fn called(&self, name: &str) -> String {
        if self.es() { es_name(name) } else { format!("{name}_") }
    }

    fn one_called(&self, name: &str, which: impl std::fmt::Display) -> String {
        let name = format!("{name}_{which}");
        if self.es() { apart(name) } else { name }
    }

    fn number(&self, known: Known) -> Said {
        let (t, text) = match known {
            Known::Int(v) if v < 0 => (INT, format!("int({}u)", v as u32)),
            Known::Int(v) => (INT, v.to_string()),
            Known::UInt(v) => (cells(K::UInt, 1), format!("{v}u")),
            Known::Float(v) => (FLOAT, self.float(v)),
            Known::Bool(v) => (BOOL, v.to_string()),
        };
        Said { fixed: true, known: Some(known), ..Said::new(t, text) }
    }

    fn float(&self, v: f32) -> String {
        let f = if self.es() { "" } else { "f" };
        if v.is_nan() {
            if self.es() { "uintBitsToFloat(0x7fc00000u)" } else { "NAN" }.into()
        } else if v.is_infinite() {
            match (self.es(), v > 0.0) {
                (true, more) => format!("uintBitsToFloat({}u)", if more { 0x7f80_0000u32 } else { 0xff80_0000 }),
                (false, more) => (if more { "INFINITY" } else { "(-INFINITY)" }).into(),
            }
        } else if v.is_sign_negative() {
            format!("({v:?}{f})")
        } else {
            format!("{v:?}{f}")
        }
    }

    fn symbol(&mut self, name: &str, said: Said, asked: Asked) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), Symbol { said, asked });
        }
    }

    // ---- types ----------------------------------------------------------------

    fn type_of(&mut self, spec: &'u TypeSpec, line: i32) -> R<T> {
        let mut t = self.type_named(&spec.name, line)?;
        t.array = self.array_of(spec.array_size, spec.size_expr.as_deref(), line)?;
        Ok(t)
    }

    fn type_named(&self, name: &str, line: i32) -> R<T> {
        let picture = |k: K| T { of: Of::Picture, ..cells(k, 1) };
        let digit = |at: usize| i32::from(name.as_bytes().get(at).copied().unwrap_or(b'1')) - i32::from(b'0');
        Ok(match name {
            "usampler2D" => picture(K::UInt),
            "isampler2D" => picture(K::Int),
            "sampler2D" => picture(K::Float),
            "samplerBuffer" => T { of: Of::Table(Row::Four), ..cells(K::Float, 1) },
            "usamplerBuffer" => T { of: Of::Table(Row::FourWhole), ..cells(K::UInt, 1) },
            _ if name.starts_with("mat") => T { rows: if name.len() > 4 { digit(5) } else { digit(3) }, cols: digit(3), ..FLOAT },
            _ => {
                if let Some(at) = self.u.structs.iter().position(|g| g.name == name) {
                    return Ok(T { of: Of::Struct(at), k: K::Void, ..FLOAT });
                }
                let t = ops::type_from_name(name, line)?;
                T { of: if t.k == K::Void { Of::Void } else { Of::Cells }, k: t.k, rows: t.rows, cols: t.cols, array: 0 }
            }
        })
    }

    fn array_of(&mut self, how: i32, size: Option<&'u Expr>, line: i32) -> R<i32> {
        match (how, size) {
            (0, _) => Ok(0),
            (1.., Some(e)) => match self.expression(e)?.known {
                Some(Known::Int(n @ 1..=65536)) => Ok(n),
                Some(Known::UInt(n @ 1..=65536)) => Ok(n as i32),
                _ => fail(line, "an array size must be a constant whole number between 1 and 65536"),
            },
            _ => Ok(-1),
        }
    }

    /// The type in the words it is told in.
    fn word(&self, t: &T) -> String {
        if self.es() {
            return self.es_word(t);
        }
        let one = match t.of {
            Of::Void => "void".to_string(),
            Of::Picture => format!("texture2d<{}>", kind(t.k)),
            Of::Table(row) => format!("const device {}*", row_word(row)),
            Of::Struct(at) => self.called(&self.u.structs[at].name),
            Of::Cells if t.cols > 1 => format!("float{}x{}", t.cols, t.rows),
            Of::Cells if t.rows > 1 => format!("{}{}", kind(t.k), t.rows),
            Of::Cells => kind(t.k).to_string(),
        };
        if t.array > 0 {
            format!("array<{one}, {}>", t.array)
        } else {
            one
        }
    }

    fn es_word(&self, t: &T) -> String {
        let of = |k: K| match k {
            K::Bool => ("bool", "b"),
            K::Int => ("int", "i"),
            K::UInt => ("uint", "u"),
            _ => ("float", ""),
        };
        let one = match t.of {
            Of::Void => "void".to_string(),
            Of::Picture => format!("{}sampler2D", of(t.k).1),
            Of::Table(row) => es_table(row).to_string(),
            Of::Struct(at) => self.called(&self.u.structs[at].name),
            Of::Cells if t.cols > 1 => format!("mat{}x{}", t.cols, t.rows),
            Of::Cells if t.rows > 1 => format!("{}vec{}", of(t.k).1, t.rows),
            Of::Cells => of(t.k).0.to_string(),
        };
        if t.array > 0 {
            format!("{one}[{}]", t.array)
        } else {
            one
        }
    }

    /// Nothing, of a type.
    fn nothing(&self, t: &T) -> String {
        let word = self.word(t);
        if !self.es() {
            return zero(&word);
        }
        if t.array > 0 {
            return format!("{word}({})", joined(&vec![self.nothing(&t.element()); t.array as usize]));
        }
        if let Of::Struct(at) = t.of {
            return format!("{word}({})", joined(&self.structs[at].iter().map(|(_, t)| self.nothing(t)).collect::<Vec<_>>()));
        }
        let none = match t.k {
            K::Bool => "false",
            K::Int => "0",
            K::UInt => "0u",
            _ => "0.0",
        };
        if t.count() == 1 { none.to_string() } else { format!("{word}({none})") }
    }

    /// The type in GLSL's words, for what is wrong with it.
    fn name_of(&self, t: &T) -> String {
        let one = match t.of {
            Of::Void => "void".to_string(),
            Of::Picture => "sampler2D".to_string(),
            Of::Table(_) => "samplerBuffer".to_string(),
            Of::Struct(at) => self.u.structs[at].name.clone(),
            Of::Cells if t.cols > 1 && t.cols != t.rows => format!("mat{}x{}", t.cols, t.rows),
            Of::Cells => ops::Type { k: t.k, rows: t.rows, cols: t.cols, array: 0 }.name(),
        };
        if t.array != 0 {
            format!("{one}[{}]", t.array)
        } else {
            one
        }
    }

    // ---- what is global -------------------------------------------------------

    fn declare(&mut self, rows: &dyn Fn(&str) -> Option<Row>) -> R<()> {
        let u = self.u;
        for g in &u.structs {
            let mut members = Vec::new();
            for m in &g.members {
                for d in &m.decls {
                    members.push((d.name.clone(), self.declared(&m.ty, d)?));
                }
            }
            self.structs.push(members);
        }
        let builtin: &[(&str, T, bool)] = match self.stage {
            Stage::Vertex => &[("gl_VertexID", INT, false), ("gl_InstanceID", INT, false), ("gl_Position", cells(K::Float, 4), true)],
            Stage::Fragment => &[("gl_FragCoord", cells(K::Float, 4), false), ("gl_FrontFacing", BOOL, false)],
        };
        for &(name, t, place) in builtin {
            let called = if self.es() { name.to_string() } else { self.called(name) };
            self.symbol(name, Said { place, ..Said::new(t, called) }, Asked::Nothing);
        }
        for b in &u.blocks {
            let at = self.blocks.len();
            let mut members = String::new();
            for m in &b.members {
                for d in &m.decls {
                    let t = self.declared(&m.ty, d)?;
                    // (std140 lays fours alone as Metal lays them.)
                    if t.element() != cells(K::Float, 4) {
                        return fail(d.line, "a block of uniforms holds vec4 only");
                    }
                    let called = self.called(&d.name);
                    let _ = write!(members, " {} {called}{};", self.word(&t.element()), if t.array > 0 { format!("[{}]", t.array) } else { String::new() });
                    self.symbol(&d.name, Said::new(t, if self.es() { called } else { format!("block{at}.{called}") }), Asked::Block(at));
                }
            }
            self.blocks.push((b.name.clone(), members, false));
        }
        for (k, g) in u.globals.iter().enumerate() {
            for (n, d) in g.decl.decls.iter().enumerate() {
                match g.storage {
                    Storage::Plain | Storage::Const => {
                        self.symbol(&d.name, Said::new(VOID, String::new()), Asked::Global(k, n));
                        continue;
                    }
                    Storage::Uniform => self.uniform(&g.decl, d, rows)?,
                    Storage::Out if self.stage == Stage::Fragment => {
                        let t = self.declared(&g.decl.ty, d)?;
                        if !t.plain() || t.cols > 1 {
                            return fail(d.line, format!("an output cannot be a {}", self.name_of(&t)));
                        }
                        self.symbol(&d.name, Said { place: true, ..Said::new(t, self.called(&d.name)) }, Asked::Nothing);
                        self.outputs.push((d.name.clone(), t, g.second));
                    }
                    Storage::In if self.stage == Stage::Vertex => return fail(d.line, format!("an input a vertex has not: {}", d.name)),
                    Storage::In | Storage::Out => {
                        let t = self.declared(&g.decl.ty, d)?;
                        if !t.plain() || t.cols > 1 || t.k == K::Bool {
                            return fail(d.line, format!("a {} cannot be handed from the vertices to the pixels", self.name_of(&t)));
                        }
                        let place = g.storage == Storage::Out;
                        self.symbol(&d.name, Said { place, ..Said::new(t, self.called(&d.name)) }, Asked::Passed(self.passed.len()));
                        self.passed.push(Passed { name: d.name.clone(), t, flat: g.flat, used: place });
                    }
                }
            }
        }
        Ok(())
    }

    /// The type of one of the names of a declaration.
    fn declared(&mut self, ty: &'u TypeSpec, d: &'u Declarator) -> R<T> {
        let mut t = self.type_of(ty, d.line)?;
        if d.array_size != 0 {
            t.array = self.array_of(d.array_size, d.size_expr.as_deref(), d.line)?;
        }
        Ok(t)
    }

    fn uniform(&mut self, s: &'u Stmt, d: &'u Declarator, rows: &dyn Fn(&str) -> Option<Row>) -> R<()> {
        let t = self.declared(&s.ty, d)?;
        let name = self.called(&d.name);
        match t.of {
            Of::Picture => {
                self.symbol(&d.name, Said::new(t, name), Asked::Picture(self.pictures.len()));
                self.pictures.push((d.name.clone(), t.k, false));
            }
            Of::Table(row) => {
                let row = rows(&d.name).unwrap_or(row);
                let t = T { of: Of::Table(row), ..t };
                self.symbol(&d.name, Said::new(t, name), Asked::Table(self.tables.len()));
                self.tables.push((d.name.clone(), row, false));
            }
            Of::Cells => {
                // Where it lies is known once it is known which are read.
                let kept = if t.k == K::Bool { t.with(K::Int) } else { t };
                let cells = t.count() as usize;
                let row = if t.rows == 3 { 4 } else { t.rows as usize };
                let stride = row * t.cols as usize * 4;
                let mut text = if self.es() { name.clone() } else { format!("told.{name}") };
                if t.k == K::Bool {
                    if t.array > 0 {
                        return fail(d.line, "an array of bools cannot be a uniform");
                    }
                    text = format!("({text} != 0)");
                }
                let plain = Plain { name: d.name.clone(), at: 0, cells, stride, many: t.array.max(1) as usize, whole: t.k != K::Float };
                let one = self.word(&kept.element());
                let mut words = if t.array > 0 { format!("{one} {name}[{}];", t.array) } else { format!("{one} {name};") };
                let mut said = Said::new(t, text);
                if self.es() && t.array > 0 && t.element() == FLOAT {
                    // Told as fours; each of it read out of them, and all of it only where
                    // it is wanted as one.
                    words = format!("vec4 {name}[{}];", (t.array + 3) / 4);
                    (said.text, said.fours) = (format!("{}()", self.one_called(&d.name, "all")), Some(name));
                }
                self.symbol(&d.name, said, Asked::Plain(self.plain.len()));
                self.plain.push((plain, words, false));
            }
            _ => return fail(d.line, format!("a {} cannot be a uniform", self.name_of(&t))),
        }
        Ok(())
    }

    /// A global variable or constant told where it is first read: outside of all
    /// where it never changes and can be said there, else as a member.
    fn global(&mut self, k: usize, n: usize) -> R<Symbol> {
        let u = self.u;
        let (g, d) = (&u.globals[k], &u.globals[k].decl.decls[n]);
        // Told as though nothing else were round it.
        let scopes = self.scopes.split_off(1);
        let made = std::mem::take(&mut self.made);
        let told = (|| -> R<Symbol> {
            let mut t = self.declared(&g.decl.ty, d)?;
            let start = match d.init.as_deref() {
                Some(e) => {
                    let v = self.expression(e)?;
                    if t.array < 0 {
                        t.array = v.t.array;
                    }
                    Some(self.coerced(v, &t, d.line, &format!("to start {}", d.name))?)
                }
                None => None,
            };
            if t.array < 0 || !matches!(t.of, Of::Cells | Of::Struct(_)) {
                return fail(d.line, format!("{} cannot be a {}", d.name, self.name_of(&t)));
            }
            let (word, name) = (self.word(&t), self.called(&d.name));
            let mut said = Said::new(t, name.clone());
            match start {
                Some(v) if g.storage == Storage::Const && v.fixed => {
                    if let Some(known) = v.known {
                        said = self.number(known);
                    } else {
                        let _ = writeln!(self.constants, "{} {word} {name} = {};", self.lasting(), bare(&v.text));
                        said.fixed = true;
                    }
                }
                None if self.es() && t.array > 16 => {
                    said.place = true;
                    let _ = writeln!(self.members, "  {word} {name};");
                    let _ = writeln!(self.start, "    for (int k = 0; k < {}; ++k) {name}[k] = {};", t.array, self.nothing(&t.element()));
                }
                start => {
                    said.place = g.storage != Storage::Const;
                    let _ = writeln!(self.members, "  {word} {name};");
                    let start = start.map_or_else(|| self.nothing(&t), |v| v.text);
                    let _ = writeln!(self.start, "    {name} = {start};");
                }
            }
            Ok(Symbol { said, asked: Asked::Nothing })
        })();
        let before = std::mem::replace(&mut self.made, made);
        self.start.insert_str(0, &before);
        self.scopes.extend(scopes);
        let told = told?;
        self.scopes[0].insert(d.name.clone(), told.clone());
        Ok(told)
    }

    /// How what never changes is told to be so.
    fn lasting(&self) -> &'static str {
        if self.es() { "const" } else { "constant" }
    }

    fn name(&mut self, name: &str, line: i32) -> R<Said> {
        let Some(symbol) = self.scopes.iter().rev().find_map(|s| s.get(name)).cloned() else {
            return fail(line, format!("unknown name {name}"));
        };
        match symbol.asked {
            Asked::Nothing => {}
            Asked::Plain(at) => self.plain[at].2 = true,
            Asked::Picture(at) => self.pictures[at].2 = true,
            Asked::Table(at) => self.tables[at].2 = true,
            Asked::Block(at) => self.blocks[at].2 = true,
            Asked::Passed(at) => self.passed[at].used = true,
            Asked::Global(k, n) => return Ok(self.global(k, n)?.said),
        }
        Ok(symbol.said)
    }

    // ---- all of it --------------------------------------------------------------

    fn tell(mut self) -> R<Told> {
        let Some(&main) = self.functions.get("main").and_then(|m| m.iter().find(|&&f| self.u.functions[f].body.is_some() && self.u.functions[f].params.is_empty())) else {
            return fail(1, "there is no main()");
        };
        self.function(main)?;
        if self.es() {
            return Ok(self.tell_in_es(main));
        }
        let mut out = Told::default();
        let mut text = String::from("#include <metal_stdlib>\nusing namespace metal;\n");
        self.helpers.iter().for_each(|h| text.push_str(h));
        for (g, members) in self.u.structs.iter().zip(&self.structs) {
            let members: String = members.iter().map(|(name, t)| format!(" {} {name}_;", self.word(t))).collect();
            let _ = writeln!(text, "struct {}_ {{{members} }};", g.name);
        }
        text.push_str(&self.constants);
        // The numbers: the largest first, so that none has a gap before it.
        let mut plain: Vec<(Plain, String)> = self.plain.iter().filter(|p| p.2).map(|p| (p.0.clone(), p.1.clone())).collect();
        let step = |p: &Plain| (if p.stride.is_multiple_of(16) { 16 } else { p.stride }).max(4);
        plain.sort_by_key(|(p, _)| std::cmp::Reverse(step(p)));
        let (mut given, mut fields) = (Vec::new(), String::new());
        if !plain.is_empty() {
            text.push_str("struct Told {");
            for (p, words) in &mut plain {
                p.at = out.size;
                out.size += p.stride * p.many;
                let _ = write!(text, " {words}");
            }
            text.push_str(" };\n");
            // (A struct is as large as a multiple of what its largest member goes by.)
            out.size = out.size.next_multiple_of(plain.iter().map(|(p, _)| step(p)).max().unwrap_or(4));
            fields.push_str("  constant Told& told;\n");
            given.push((format!("constant Told& told [[buffer({NUMBERS})]]"), "told".to_string()));
        }
        out.plain = plain.into_iter().map(|(p, _)| p).collect();
        for (name, k, _) in self.pictures.iter().filter(|p| p.2) {
            let _ = writeln!(fields, "  texture2d<{}> {name}_;", kind(*k));
            given.push((format!("texture2d<{}> {name}_ [[texture({})]]", kind(*k), out.pictures.len()), format!("{name}_")));
            out.pictures.push(name.clone());
        }
        for (name, row, _) in self.tables.iter().filter(|t| t.2) {
            let _ = writeln!(fields, "  const device {}* {name}_;", row_word(*row));
            given.push((format!("const device {}* {name}_ [[buffer({})]]", row_word(*row), TABLES + out.tables.len()), format!("{name}_")));
            out.tables.push((name.clone(), *row));
        }
        for (at, (name, members, _)) in self.blocks.iter().enumerate().filter(|b| b.1 .2) {
            let _ = writeln!(text, "struct Block{at} {{{members} }};");
            let _ = writeln!(fields, "  constant Block{at}& block{at};");
            given.push((format!("constant Block{at}& block{at} [[buffer({})]]", BLOCKS + out.blocks.len()), format!("block{at}")));
            out.blocks.push(name.clone());
        }
        // What goes from the vertices to the pixels.
        text.push_str("struct Passed {\n  float4 position [[position]];\n");
        for p in self.passed.iter().filter(|p| p.used) {
            let flat = if p.flat || p.t.k != K::Float { " [[flat]]" } else { "" };
            let _ = writeln!(text, "  {} {}_ [[user({}_)]]{flat};", self.word(&p.t), p.name, p.name);
        }
        text.push_str("};\n");
        let mut own = String::new();
        match self.stage {
            Stage::Vertex => own.push_str("  int gl_VertexID_;\n  int gl_InstanceID_;\n  float4 gl_Position_;\n"),
            Stage::Fragment => own.push_str("  float4 gl_FragCoord_;\n  bool gl_FrontFacing_;\n"),
        }
        for p in self.passed.iter().filter(|p| p.used) {
            let _ = writeln!(own, "  {} {}_;", self.word(&p.t), p.name);
        }
        for (name, t, _) in &self.outputs {
            let _ = writeln!(own, "  {} {name}_;", self.word(t));
        }
        let _ = writeln!(text, "struct Shader {{\n{fields}{own}{}  void start() {{\n{}  }}\n{}}};", self.members, self.start, self.bodies);
        let (mut parameters, members): (Vec<String>, Vec<String>) = given.into_iter().unzip();
        let shader = format!("  Shader s{{{}}};\n", joined(&members));
        match self.stage {
            Stage::Vertex => {
                parameters.extend(["uint vertex_id [[vertex_id]]".into(), "uint instance_id [[instance_id]]".into()]);
                let _ = write!(text, "vertex Passed {ENTRY}({}) {{\n{shader}  s.gl_VertexID_ = int(vertex_id);\n  s.gl_InstanceID_ = int(instance_id);\n  s.start();\n  s.main_{main}();\n  Passed p;\n", joined(&parameters));
                // Metal counts rows from the top of what it draws into, OpenGL from the
                // bottom, and either has row nought first in memory: turned over here,
                // every pixel is where it was.
                text.push_str("  p.position = float4(s.gl_Position_.x, -s.gl_Position_.y, s.gl_Position_.zw);\n");
                for p in self.passed.iter().filter(|p| p.used) {
                    let _ = writeln!(text, "  p.{0}_ = s.{0}_;", p.name);
                }
                text.push_str("  return p;\n}\n");
            }
            Stage::Fragment => {
                parameters.insert(0, "Passed p [[stage_in]]".into());
                parameters.push("bool front [[front_facing]]".into());
                let outs: String = self.outputs.iter().map(|(name, t, second)| format!(" {} {name}_ [[color(0), index({})]];", self.word(t), i32::from(*second))).collect();
                let _ = writeln!(text, "struct Drawn {{{outs} }};");
                let _ = write!(text, "fragment Drawn {ENTRY}({}) {{\n{shader}  s.gl_FragCoord_ = p.position;\n  s.gl_FrontFacing_ = front;\n", joined(&parameters));
                for p in self.passed.iter().filter(|p| p.used) {
                    let _ = writeln!(text, "  s.{0}_ = p.{0}_;", p.name);
                }
                for (name, t, _) in &self.outputs {
                    let _ = writeln!(text, "  s.{name}_ = {};", zero(&self.word(t)));
                }
                let _ = write!(text, "  s.start();\n  s.main_{main}();\n  Drawn d;\n");
                for (name, ..) in &self.outputs {
                    let _ = writeln!(text, "  d.{name}_ = s.{name}_;");
                }
                text.push_str("  return d;\n}\n");
            }
        }
        out.text = text;
        Ok(out)
    }

    /// All of it as OpenGL ES has it: what is read and handed on first, then the functions, each
    /// after those it calls, for they were told in that order.
    fn tell_in_es(self, main: usize) -> Told {
        let mut out = Told::default();
        let mut text = String::from("#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;\nprecision highp isampler2D;\nprecision highp usampler2D;\n");
        self.helpers.iter().for_each(|h| text.push_str(h));
        for (g, members) in self.u.structs.iter().zip(&self.structs) {
            let members: String = members.iter().map(|(name, t)| format!(" {} {};", self.word(t), self.called(name))).collect();
            let _ = writeln!(text, "struct {} {{{members} }};", self.called(&g.name));
        }
        text.push_str(&self.constants);
        for (p, words, _) in self.plain.iter().filter(|p| p.2) {
            let _ = writeln!(text, "uniform {words}");
            let (one, all) = (self.one_called(&p.name, "one"), self.one_called(&p.name, "all"));
            let read = |name: &str| [&self.bodies, &self.start].iter().any(|t| t.contains(&format!("{name}(")));
            let name = self.called(&p.name);
            if read(&one) {
                let _ = writeln!(text, "float {one}(uint k) {{ return {name}[k >> 2u][k & 3u]; }}");
            }
            if read(&all) {
                let _ = writeln!(text, "float[{0}] {all}() {{ float[{0}] a; for (int k = 0; k < {0}; ++k) a[k] = {name}[k >> 2][k & 3]; return a; }}", p.many);
            }
            out.plain.push(p.clone());
        }
        for (name, k, _) in self.pictures.iter().filter(|p| p.2) {
            let _ = writeln!(text, "uniform {} {};", self.word(&T { of: Of::Picture, ..cells(*k, 1) }), self.called(name));
            out.pictures.push(name.clone());
        }
        for (name, row, _) in self.tables.iter().filter(|t| t.2) {
            let _ = writeln!(text, "uniform {} {};", es_table(*row), self.called(name));
            out.tables.push((name.clone(), *row));
        }
        for (name, members, _) in self.blocks.iter().filter(|b| b.2) {
            let _ = writeln!(text, "layout(std140) uniform {} {{{members} }};", self.called(name));
            out.blocks.push(name.clone());
        }
        let way = if self.stage == Stage::Vertex { "out" } else { "in" };
        for p in self.passed.iter().filter(|p| p.used) {
            let flat = if p.flat || p.t.k != K::Float { "flat " } else { "" };
            let _ = writeln!(text, "{flat}{way} {} {};", self.word(&p.t), self.called(&p.name));
        }
        // What is drawn is put together where it can be read as well, and handed over once.
        // (A second colour to blend by there is none.)
        let (mut begun, mut drawn) = (String::new(), String::new());
        for (at, (name, t, second)) in self.outputs.iter().enumerate() {
            let (word, name) = (self.word(t), self.called(name));
            let _ = writeln!(text, "{word} {name};");
            let _ = writeln!(begun, "    {name} = {};", self.nothing(t));
            if !second {
                let place = self.outputs[..at].iter().filter(|o| !o.2).count();
                let _ = writeln!(text, "layout(location = {place}) out {word} wavyDrawn{place};");
                let _ = writeln!(drawn, "    wavyDrawn{place} = {name};");
            }
        }
        let _ = write!(text, "{}{}void main() {{\n{begun}{}    {}();\n{drawn}}}\n", self.members, self.bodies, self.start, self.one_called("main", main));
        out.text = text;
        out
    }

    /// A function told, once; one that comes back to itself GLSL does not have.
    fn function(&mut self, at: usize) -> R<()> {
        let u = self.u;
        let f: &'u Function = &u.functions[at];
        if self.under_way.contains(&at) {
            return fail(f.line, format!("{} calls itself: GLSL has no recursion", f.name));
        }
        if !self.done.insert(at) {
            return Ok(());
        }
        self.under_way.push(at);
        let outer = (self.scopes.split_off(1), std::mem::take(&mut self.made), self.gives, std::mem::take(&mut self.loops), std::mem::take(&mut self.switches));
        let told = (|| -> R<String> {
            self.scopes.push(HashMap::new());
            self.gives = self.type_of(&f.result, f.line)?;
            let mut parameters = Vec::new();
            for p in &f.params {
                let t = self.type_of(&p.ty, f.line)?;
                let name = self.one_called(&p.name, p.id);
                let word = self.word(&t);
                let out = p.qualifier != Qualifier::In;
                if out && matches!(t.of, Of::Picture | Of::Table(_)) {
                    return fail(f.line, "a texture cannot be handed out");
                }
                parameters.push(match (p.qualifier, self.es()) {
                    (Qualifier::In, _) => format!("{word} {name}"),
                    (_, false) => format!("thread {word}& {name}"),
                    (Qualifier::InOut, true) => format!("inout {word} {name}"),
                    (_, true) => format!("out {word} {name}"),
                });
                if !p.name.is_empty() {
                    self.symbol(&p.name, Said { place: t.of != Of::Picture, ..Said::new(t, name) }, Asked::Nothing);
                }
            }
            let mut body = String::new();
            let Some(b) = f.body.as_deref() else { return fail(f.line, format!("{} is declared but never defined", f.name)) };
            for s in &b.children {
                self.statement(s, &mut body, 2, false)?;
            }
            let left = b.children.last().is_some_and(|s| s.kind == SK::Return);
            let end = if left || self.gives == VOID { String::new() } else { format!("    return {};\n", self.nothing(&self.gives)) };
            Ok(format!("  {} {}({}) {{\n{}{body}{end}  }}\n", self.word(&self.gives), self.one_called(&f.name, at), joined(&parameters), self.made))
        })();
        (self.made, self.gives, self.loops, self.switches) = (outer.1, outer.2, outer.3, outer.4);
        self.scopes.truncate(1);
        self.scopes.extend(outer.0);
        self.under_way.pop();
        self.bodies.push_str(&told?);
        Ok(())
    }

    // ---- statements ---------------------------------------------------------------

    fn block(&mut self, s: Option<&'u Stmt>, out: &mut String, deep: usize) -> R<()> {
        out.push_str("{\n");
        self.scopes.push(HashMap::new());
        match s {
            Some(s) if s.kind == SK::Block => {
                for c in &s.children {
                    self.statement(c, out, deep + 1, false)?;
                }
            }
            Some(s) => self.statement(s, out, deep + 1, false)?,
            None => {}
        }
        self.scopes.pop();
        let _ = write!(out, "{:1$}}}", "", deep * 2);
        Ok(())
    }

    fn condition(&mut self, e: &'u Expr) -> R<String> {
        let c = self.expression(e)?;
        if c.t != BOOL {
            return fail(e.line, format!("a condition must be a bool, not a {}", self.name_of(&c.t)));
        }
        Ok(bare(&c.text).to_string())
    }

    /// (`among`: right within a switch, where C++ lets nothing be started that a
    /// case could jump past.)
    fn statement(&mut self, s: &'u Stmt, out: &mut String, deep: usize, among: bool) -> R<()> {
        let pad = " ".repeat(deep * 2);
        match s.kind {
            SK::Empty => {}
            SK::Block => {
                out.push_str(&pad);
                self.block(Some(s), out, deep)?;
                out.push('\n');
            }
            SK::Decl => {
                for d in &s.decls {
                    self.declaration(s, d, out, &pad, among)?;
                }
            }
            SK::ExprS => {
                let e = need(&s.expr, s.line)?;
                let said = self.dropped(e)?;
                let _ = writeln!(out, "{pad}{};", bare(&said.text));
            }
            SK::If => {
                let c = self.condition(need(&s.expr, s.line)?)?;
                let _ = write!(out, "{pad}if ({c}) ");
                self.block(s.then_s.as_deref(), out, deep)?;
                if let Some(other) = s.else_s.as_deref() {
                    out.push_str(" else ");
                    self.block(Some(other), out, deep)?;
                }
                out.push('\n');
            }
            SK::For => {
                let _ = writeln!(out, "{pad}{{");
                self.scopes.push(HashMap::new());
                if let Some(init) = s.init.as_deref() {
                    self.statement(init, out, deep + 1, false)?;
                }
                let c = match s.cond.as_deref() {
                    Some(c) => self.condition(c)?,
                    None => String::new(),
                };
                let step = match s.step.as_deref() {
                    Some(e) => self.dropped(e)?.text,
                    None => String::new(),
                };
                let _ = write!(out, "{pad}  for (; {c}; {}) ", bare(&step));
                self.loops += 1;
                self.block(s.body.as_deref(), out, deep + 1)?;
                self.loops -= 1;
                self.scopes.pop();
                let _ = write!(out, "\n{pad}}}\n");
            }
            SK::While => {
                let c = self.condition(need(&s.expr, s.line)?)?;
                let _ = write!(out, "{pad}while ({c}) ");
                self.loops += 1;
                self.block(s.body.as_deref(), out, deep)?;
                self.loops -= 1;
                out.push('\n');
            }
            SK::Do => {
                let _ = write!(out, "{pad}do ");
                self.loops += 1;
                self.block(s.body.as_deref(), out, deep)?;
                self.loops -= 1;
                let c = self.condition(need(&s.expr, s.line)?)?;
                let _ = writeln!(out, " while ({c});");
            }
            SK::Break | SK::Continue => {
                let word = if s.kind == SK::Break { "break" } else { "continue" };
                if self.loops == 0 && !(s.kind == SK::Break && self.switches > 0) {
                    return fail(s.line, format!("{word} outside a loop"));
                }
                let _ = writeln!(out, "{pad}{word};");
            }
            SK::Return => {
                let gives = self.gives;
                match s.expr.as_deref() {
                    Some(_) if gives == VOID => return fail(s.line, "a void function returning a value"),
                    None if gives != VOID => return fail(s.line, format!("return without a value in a function returning {}", self.name_of(&gives))),
                    None => {
                        let _ = writeln!(out, "{pad}return;");
                    }
                    Some(e) => {
                        let v = self.expression(e)?;
                        let v = self.coerced(v, &gives, s.line, "as the value returned")?;
                        let _ = writeln!(out, "{pad}return {};", bare(&v.text));
                    }
                }
            }
            SK::Discard => {
                if self.stage != Stage::Fragment {
                    return fail(s.line, "only a pixel can be discarded");
                }
                if self.es() {
                    let _ = writeln!(out, "{pad}discard;");
                    return Ok(());
                }
                // (The function it is in is left; what others do of the pixel after it
                // comes to nothing.)
                let end = if self.gives == VOID { String::new() } else { format!(" {}", self.nothing(&self.gives)) };
                let _ = writeln!(out, "{pad}{{ discard_fragment(); return{end}; }}");
            }
            SK::Switch => {
                let v = self.expression(need(&s.expr, s.line)?)?;
                if !v.t.scalar() || !v.t.whole() {
                    return fail(s.line, "switch takes a whole number");
                }
                let _ = writeln!(out, "{pad}switch ({}) {{", bare(&v.text));
                self.scopes.push(HashMap::new());
                self.switches += 1;
                for c in &s.children {
                    if c.kind != SK::Case {
                        self.statement(c, out, deep + 1, true)?;
                    } else if let Some(e) = c.expr.as_deref() {
                        let k = self.expression(e)?;
                        let k = self.coerced(k, &v.t, c.line, "in a case")?;
                        if k.known.is_none() {
                            return fail(c.line, "a case must be a constant");
                        }
                        let _ = writeln!(out, "{pad}case {}:", k.text);
                    } else {
                        let _ = writeln!(out, "{pad}default:");
                    }
                }
                self.switches -= 1;
                self.scopes.pop();
                let _ = writeln!(out, "{pad}  ;\n{pad}}}");
            }
            SK::Case => return fail(s.line, "a case outside a switch"),
        }
        Ok(())
    }

    fn declaration(&mut self, s: &'u Stmt, d: &'u Declarator, out: &mut String, pad: &str, among: bool) -> R<()> {
        let mut t = self.declared(&s.ty, d)?;
        let start = match d.init.as_deref() {
            Some(e) => {
                let v = self.expression(e)?;
                if t.array < 0 {
                    t.array = v.t.array;
                }
                Some(self.coerced(v, &t, d.line, &format!("to start {}", d.name))?)
            }
            None if s.is_const => return fail(d.line, format!("a const without a value: {}", d.name)),
            None => None,
        };
        if t.array < 0 || !matches!(t.of, Of::Cells | Of::Struct(_)) {
            return fail(d.line, format!("{} cannot be a {}", d.name, self.name_of(&t)));
        }
        let (word, name) = (self.word(&t), self.one_called(&d.name, d.id));
        let mut said = Said { place: !s.is_const, ..Said::new(t, name.clone()) };
        match start {
            Some(v) if s.is_const && v.known.is_some() => said = v,
            // An array of constants is kept once for all pixels.
            Some(v) if s.is_const && v.fixed && t.array > 0 => {
                let _ = writeln!(self.constants, "{} {word} {name} = {};", self.lasting(), bare(&v.text));
                said.fixed = true;
            }
            Some(v) if among => {
                let _ = writeln!(out, "{pad}{word} {name};\n{pad}{name} = {};", bare(&v.text));
            }
            Some(v) => {
                let _ = writeln!(out, "{pad}{word} {name} = {};", bare(&v.text));
            }
            None => {
                // What nobody has written yet is nothing; a large array is not
                // cleared for the sake of it.
                let start = if among || t.array > 16 { String::new() } else { format!(" = {}", self.nothing(&t)) };
                let _ = writeln!(out, "{pad}{word} {name}{start};");
            }
        }
        self.symbol(&d.name, said, Asked::Nothing);
        Ok(())
    }

    // ---- turning one kind into another --------------------------------------------

    fn turned(&self, v: Said, k: K) -> Said {
        if v.t.k == k {
            return v;
        }
        if let Some(known) = v.known {
            return self.number(match (known, k) {
                (Known::Int(v), K::Float) => Known::Float(v as f32),
                (Known::UInt(v), K::Float) => Known::Float(v as f32),
                (Known::Bool(v), K::Float) => Known::Float(f32::from(u8::from(v))),
                (Known::Float(v), K::Int) => Known::Int(ops::float_to_int(v)),
                (Known::UInt(v), K::Int) => Known::Int(v as i32),
                (Known::Bool(v), K::Int) => Known::Int(i32::from(v)),
                (Known::Float(v), K::UInt) => Known::UInt(ops::float_to_uint(v)),
                (Known::Int(v), K::UInt) => Known::UInt(v as u32),
                (Known::Bool(v), K::UInt) => Known::UInt(u32::from(v)),
                (Known::Float(v), _) => Known::Bool(v != 0.0),
                (Known::Int(v), _) => Known::Bool(v != 0),
                (Known::UInt(v), _) => Known::Bool(v != 0),
                (known, _) => known,
            });
        }
        let t = v.t.with(k);
        let word = self.word(&t);
        let text = if self.es() {
            format!("{word}({})", bare(&v.text))
        } else if k == K::Bool {
            format!("({} != {})", v.text, zero(&self.word(&v.t)))
        } else if v.t.k == K::Bool && t.rows > 1 {
            format!("select({}, {word}({}), {})", zero(&word), if k == K::Float { "1.0f" } else { "1" }, v.text)
        } else {
            format!("{word}({})", bare(&v.text))
        };
        Said { fixed: v.fixed && t.rows == 1, ..Said::new(t, text) }
    }

    fn coerced(&self, v: Said, to: &T, line: i32, what: &str) -> R<Said> {
        if v.t == *to {
            return Ok(v);
        }
        if !implicitly(&v.t, to) || to.array != 0 {
            return fail(line, format!("a {} given where a {} is needed {what}", self.name_of(&v.t), self.name_of(to)));
        }
        Ok(self.turned(v, to.k))
    }

    /// A number as a vector of so many of it, where `t` is one.
    fn spread(&self, v: Said, t: &T) -> Said {
        if !v.t.scalar() || t.scalar() {
            return v;
        }
        Said { fixed: v.fixed, ..Said::new(t.with(v.t.k), format!("{}({})", self.word(&t.with(v.t.k)), bare(&v.text))) }
    }

    // ---- expressions --------------------------------------------------------------

    /// One whose value nobody reads.
    fn dropped(&mut self, e: &'u Expr) -> R<Said> {
        match e.kind {
            EK::PostInc | EK::PostDec => self.stepped(&e.args[0], e.kind == EK::PostInc, false),
            EK::Comma => {
                let (a, b) = (self.dropped(&e.args[0])?, self.dropped(&e.args[1])?);
                Ok(Said::sum(b.t, format!("{}, {}", a.text, b.text), false))
            }
            _ => self.expression(e),
        }
    }

    fn expression(&mut self, e: &'u Expr) -> R<Said> {
        match e.kind {
            EK::Int => Ok(self.number(Known::Int(e.i as u32 as i32))),
            EK::UInt => Ok(self.number(Known::UInt(e.i as u32))),
            EK::Float => Ok(self.number(Known::Float(e.f as f32))),
            EK::Bool => Ok(self.number(Known::Bool(e.i != 0))),
            EK::Name => self.name(&e.op, e.line),
            EK::Binary => {
                let a = self.expression(&e.args[0])?;
                let b = self.expression(&e.args[1])?;
                self.binary(&e.op, a, b, e.line)
            }
            EK::Unary => self.unary(e),
            EK::Assign => self.assigned(e),
            EK::Ternary => {
                let c = self.expression(&e.args[0])?;
                if c.t != BOOL {
                    return fail(e.line, format!("a condition must be a bool, not a {}", self.name_of(&c.t)));
                }
                let (mut a, mut b) = (self.expression(&e.args[1])?, self.expression(&e.args[2])?);
                if a.t != b.t {
                    if implicitly(&a.t, &b.t) {
                        a = self.turned(a, b.t.k);
                    } else if implicitly(&b.t, &a.t) {
                        b = self.turned(b, a.t.k);
                    } else {
                        return fail(e.line, format!("the two sides of ?: are a {} and a {}", self.name_of(&a.t), self.name_of(&b.t)));
                    }
                }
                if let Some(Known::Bool(c)) = c.known {
                    return Ok(if c { a } else { b });
                }
                if a.t == VOID {
                    return fail(e.line, "?: between two nothings");
                }
                if self.es() && !a.t.plain() {
                    return fail(e.line, format!("?: between two of {}: not every phone has it", self.name_of(&a.t)));
                }
                Ok(Said::sum(a.t, format!("{} ? {} : {}", c.text, a.text, b.text), a.fixed && b.fixed && c.fixed))
            }
            EK::Call => self.call(e),
            EK::Construct => self.construct(e),
            EK::Index => self.indexed(e),
            EK::Field => self.field(e),
            EK::PostInc | EK::PostDec => self.stepped(&e.args[0], e.kind == EK::PostInc, true),
            EK::Comma => {
                let (a, b) = (self.dropped(&e.args[0])?, self.expression(&e.args[1])?);
                Ok(Said::sum(b.t, format!("{}, {}", a.text, b.text), false))
            }
            EK::Length => {
                let v = self.expression(&e.args[0])?;
                let n = if v.t.array > 0 { v.t.array } else if v.t.matrix() { v.t.cols } else { v.t.rows };
                if v.t.scalar() || v.t.of != Of::Cells && v.t.array == 0 {
                    return fail(e.line, ".length() of something that is not an array");
                }
                Ok(self.number(Known::Int(n)))
            }
        }
    }

    fn indexed(&mut self, e: &'u Expr) -> R<Said> {
        let base = self.expression(&e.args[0])?;
        let i = self.expression(&e.args[1])?;
        if !i.t.scalar() || !i.t.whole() {
            return fail(e.line, "an index must be an int or a uint");
        }
        let (t, count) = if base.t.array != 0 {
            (base.t.element(), base.t.array)
        } else if base.t.matrix() {
            (T { cols: 1, ..base.t }, base.t.cols)
        } else if base.t.vector() {
            (T { rows: 1, ..base.t }, base.t.rows)
        } else {
            return fail(e.line, "only arrays, vectors and matrices can be indexed");
        };
        let known = match i.known {
            Some(Known::Int(k)) => Some(i64::from(k)),
            Some(Known::UInt(k)) => Some(i64::from(k)),
            _ => None,
        };
        let text = if let Some(k) = known {
            if !(0..i64::from(count)).contains(&k) {
                return fail(e.line, format!("index {k} is outside 0..{}", count - 1));
            }
            if base.t.vector() {
                return Ok(self.part(base, &[k as i32]));
            }
            if let Some(name) = &base.fours {
                return Ok(Said::new(t, format!("{name}[{}].{}", k / 4, LETTERS[k as usize & 3])));
            }
            k.to_string()
        } else if self.own {
            bare(&i.text).to_string()
        } else {
            format!("min(uint({}), {}u)", bare(&i.text), count - 1)
        };
        if base.fours.is_some() {
            let one = base.text.strip_suffix("all()").map(|name| format!("{name}one")).unwrap_or_default();
            return Ok(Said::new(t, format!("{one}({})", if self.own { format!("uint({text})") } else { text })));
        }
        // (A part of a vector is no vector to be picked from as it stands.)
        let from = if base.picked.is_some() { format!("{}({})", self.word(&base.t), base.text) } else { base.text };
        let place = base.place && base.picked.is_none();
        Ok(Said { place, fixed: base.fixed && known.is_some(), ..Said::new(t, format!("{from}[{text}]")) })
    }

    /// Some of a vector.
    fn part(&self, base: Said, which: &[i32]) -> Said {
        let (from, which) = match base.picked {
            Some((from, picked)) => (from, which.iter().map(|&k| picked[k as usize]).collect()),
            None => (base.text, which.to_vec()),
        };
        let twice = which.iter().enumerate().any(|(n, k)| which[..n].contains(k));
        let text = format!("{from}.{}", letters(&which));
        Said { place: base.place && !twice, fixed: base.fixed, picked: Some((from, which.clone())), ..Said::new(cells(base.t.k, which.len() as i32), text) }
    }

    fn field(&mut self, e: &'u Expr) -> R<Said> {
        let base = self.expression(&e.args[0])?;
        if let (Of::Struct(at), 0) = (base.t.of, base.t.array) {
            let Some((name, t)) = self.structs[at].iter().find(|m| m.0 == e.op).cloned() else {
                return fail(e.line, format!("a {} has no {}", self.name_of(&base.t), e.op));
            };
            return Ok(Said { place: base.place, fixed: base.fixed, ..Said::new(t, format!("{}.{}", base.text, self.called(&name))) });
        }
        let bad = || format!("a bad swizzle .{}", e.op);
        if !base.t.plain() || base.t.cols > 1 || e.op.len() > 4 {
            return fail(e.line, format!(".{} on a {}", e.op, self.name_of(&base.t)));
        }
        let set = ["xyzw", "rgba", "stpq"].into_iter().find(|set| e.op.chars().all(|c| set.contains(c)));
        let Some(set) = set else { return fail(e.line, bad()) };
        let which: Vec<i32> = e.op.chars().filter_map(|c| set.find(c)).map(|k| k as i32).collect();
        if which.iter().any(|&k| k >= base.t.rows) {
            return fail(e.line, format!(".{} reaches past a {}", e.op, self.name_of(&base.t)));
        }
        if base.t.scalar() {
            return Ok(if which.len() == 1 { base } else { self.spread(base, &cells(K::Float, which.len() as i32)) });
        }
        Ok(self.part(base, &which))
    }

    fn unary(&mut self, e: &'u Expr) -> R<Said> {
        if e.op == "++" || e.op == "--" {
            return self.stepped(&e.args[0], e.op == "++", false);
        }
        let a = self.expression(&e.args[0])?;
        let takes = match e.op.as_str() {
            "+" | "-" => a.t.numeric(),
            "!" => a.t == BOOL,
            _ => a.t.whole(),
        };
        if !takes {
            return fail(e.line, format!("'{}' on a {}", e.op, self.name_of(&a.t)));
        }
        let known = match (e.op.as_str(), a.known) {
            ("+", _) => return Ok(a),
            ("-", Some(Known::Int(v))) => Some(Known::Int(v.wrapping_neg())),
            ("-", Some(Known::UInt(v))) => Some(Known::UInt(v.wrapping_neg())),
            ("-", Some(Known::Float(v))) => Some(Known::Float(-v)),
            ("!", Some(Known::Bool(v))) => Some(Known::Bool(!v)),
            ("~", Some(Known::Int(v))) => Some(Known::Int(!v)),
            ("~", Some(Known::UInt(v))) => Some(Known::UInt(!v)),
            _ => None,
        };
        Ok(known.map_or_else(|| Said::sum(a.t, format!("{}{}", e.op, a.text), a.fixed), |known| self.number(known)))
    }

    fn binary(&mut self, op: &str, a: Said, b: Said, line: i32) -> R<Said> {
        let refused = |s: &Self| format!("'{op}' between a {} and a {}", s.name_of(&a.t), s.name_of(&b.t));
        match op {
            "&&" | "||" | "^^" => {
                if a.t != BOOL || b.t != BOOL {
                    return fail(line, format!("'{op}' takes bools"));
                }
                match (op, a.known) {
                    ("&&", Some(Known::Bool(false))) | ("||", Some(Known::Bool(true))) => return Ok(a),
                    ("&&" | "||", Some(_)) => return Ok(b),
                    _ => {}
                }
                let fixed = a.fixed && b.fixed;
                Ok(Said::sum(BOOL, format!("{} {} {}", a.text, if op == "^^" { "!=" } else { op }, b.text), fixed))
            }
            "==" | "!=" => {
                let same = a.t == b.t || a.t.numeric() && b.t.numeric() && a.t.with(b.t.k) == b.t;
                if !same || !a.t.plain() {
                    return fail(line, refused(self));
                }
                let k = meet(a.t.k, b.t.k);
                let (a, b) = (self.turned(a, k), self.turned(b, k));
                if let (Some(a), Some(b)) = (a.known, b.known) {
                    return Ok(self.number(Known::Bool((a == b) == (op == "=="))));
                }
                let fixed = a.fixed && b.fixed && a.t.scalar();
                if self.es() {
                    return Ok(Said::sum(BOOL, format!("{} {op} {}", a.text, b.text), fixed));
                }
                let text = if a.t.matrix() {
                    self.helpers.insert(SAME_MATRIX);
                    format!("{}wavy_same({}, {})", if op == "==" { "" } else { "!" }, a.text, b.text)
                } else if a.t.vector() {
                    format!("{}({} {op} {})", if op == "==" { "all" } else { "any" }, a.text, b.text)
                } else {
                    return Ok(Said::sum(BOOL, format!("{} {op} {}", a.text, b.text), fixed));
                };
                Ok(Said::sum(BOOL, text, fixed))
            }
            "<" | ">" | "<=" | ">=" => {
                if !a.t.numeric() || !b.t.numeric() || !a.t.scalar() || !b.t.scalar() {
                    return fail(line, format!("'{op}' compares two numbers; for vectors use lessThan() and the like"));
                }
                let k = meet(a.t.k, b.t.k);
                let (a, b) = (self.turned(a, k), self.turned(b, k));
                Ok(Said::sum(BOOL, format!("{} {op} {}", a.text, b.text), a.fixed && b.fixed))
            }
            "&" | "|" | "^" | "%" | "<<" | ">>" => {
                if !a.t.whole() || !b.t.whole() {
                    return fail(line, format!("'{op}' takes ints or uints, not {} and {}", self.name_of(&a.t), self.name_of(&b.t)));
                }
                let shift = op == "<<" || op == ">>";
                let k = meet(a.t.k, b.t.k);
                let (a, b) = if shift { (a, b) } else { (self.turned(a, k), self.turned(b, k)) };
                let t = if a.t.scalar() { b.t.with(a.t.k) } else { a.t };
                if !b.t.scalar() && b.t.rows != t.rows || shift && a.t.scalar() && !b.t.scalar() {
                    return fail(line, format!("'{op}' between a {} and a {}", self.name_of(&a.t), self.name_of(&b.t)));
                }
                if let Some(known) = folded(op, a.known, b.known) {
                    return Ok(self.number(known));
                }
                let b = if shift { self.turned(b, a.t.k) } else { b };
                let (a, b) = (self.spread(a, &t), self.spread(b, &t));
                Ok(Said::sum(t, format!("{} {op} {}", a.text, b.text), a.fixed && b.fixed))
            }
            _ => self.arithmetic(op, a, b, line),
        }
    }

    fn arithmetic(&mut self, op: &str, a: Said, b: Said, line: i32) -> R<Said> {
        let refused = format!("'{op}' between a {} and a {}", self.name_of(&a.t), self.name_of(&b.t));
        if !a.t.numeric() || !b.t.numeric() {
            return fail(line, refused);
        }
        let k = meet(a.t.k, b.t.k);
        let (a, b) = (self.turned(a, k), self.turned(b, k));
        let fixed = a.fixed && b.fixed;
        if let Some(known) = folded(op, a.known, b.known) {
            return Ok(self.number(known));
        }
        if a.t.matrix() || b.t.matrix() {
            let t = match (op, a.t.matrix(), b.t.matrix()) {
                ("*", true, true) if a.t.cols == b.t.rows => T { cols: b.t.cols, ..a.t },
                ("*", true, false) if b.t.vector() && a.t.cols == b.t.rows => T { cols: 1, ..a.t },
                ("*", false, true) if a.t.vector() && a.t.rows == b.t.rows => T { cols: 1, rows: b.t.cols, ..b.t },
                (_, true, false) if b.t.scalar() => a.t,
                (_, false, true) if a.t.scalar() => b.t,
                ("+" | "-" | "/", true, true) if a.t == b.t => a.t,
                _ => return fail(line, refused),
            };
            // What Metal has no sum for goes column by column.
            let has = self.es() || op == "*" || a.t == b.t && op != "/";
            if has {
                return Ok(Said::sum(t, format!("{} {op} {}", a.text, b.text), false));
            }
            self.helpers.insert(MATRIX_SUMS);
            let name = match op {
                "+" => "plus",
                "-" => "less",
                _ => "over",
            };
            return Ok(Said::new(t, format!("wavy_{name}({}, {})", a.text, b.text)));
        }
        let t = if a.t.scalar() { b.t } else { a.t };
        if !b.t.scalar() && b.t != t {
            return fail(line, refused);
        }
        Ok(Said::sum(t, format!("{} {op} {}", a.text, b.text), fixed))
    }

    // ---- what writes ----------------------------------------------------------------

    fn place(&mut self, e: &'u Expr) -> R<Said> {
        let p = self.expression(e)?;
        if !p.place {
            return fail(e.line, "this cannot be written to");
        }
        Ok(p)
    }

    fn assigned(&mut self, e: &'u Expr) -> R<Said> {
        let p = self.place(&e.args[0])?;
        let v = self.expression(&e.args[1])?;
        if e.op == "=" {
            let v = self.coerced(v, &p.t, e.line, "in an assignment")?;
            return Ok(Said::sum(p.t, format!("{} = {}", p.text, bare(&v.text)), false));
        }
        let op = &e.op[..e.op.len() - 1];
        let now = Said { fixed: false, known: None, ..p.clone() };
        let v = self.binary(op, now, v, e.line)?;
        let v = self.coerced(v, &p.t, e.line, "in an assignment")?;
        Ok(Said::sum(p.t, format!("{} = {}", p.text, bare(&v.text)), false))
    }

    /// ++ and --: what it came to, or (`before`) what it was.
    fn stepped(&mut self, e: &'u Expr, up: bool, before: bool) -> R<Said> {
        let p = self.place(e)?;
        if !p.t.numeric() || p.t.matrix() {
            return fail(e.line, "++ and -- take numbers");
        }
        let one = match (p.t.k, self.es()) {
            (K::Float, false) => "1.0f",
            (K::Float, true) => "1.0",
            (K::UInt, true) => "1u",
            _ => "1",
        };
        let (does, back) = if up { ("+", "-") } else { ("-", "+") };
        let text = format!("{0} = {0} {does} {one}", p.text);
        Ok(Said::sum(p.t, if before { format!("({text}) {back} {one}") } else { text }, false))
    }

    // ---- making -------------------------------------------------------------------

    fn construct(&mut self, e: &'u Expr) -> R<Said> {
        let t = self.type_named(&e.ty.name, e.line)?;
        let mut args = Vec::new();
        for a in &e.args {
            args.push(self.expression(a)?);
        }
        let line = e.line;
        if e.ty.array_size != 0 {
            let n = if e.ty.array_size < 0 { args.len() as i32 } else { self.array_of(1, e.ty.size_expr.as_deref(), line)? };
            if n < 1 || args.len() as i32 != n {
                return fail(line, format!("an array of {n} given {} values", args.len()));
            }
            let fixed = args.iter().all(|a| a.fixed);
            let args = args.into_iter().map(|a| self.coerced(a, &t, line, "in an array").map(|a| a.text)).collect::<R<Vec<_>>>()?;
            let t = T { array: n, ..t };
            return Ok(Said { fixed, ..Said::new(t, self.together(&t, &args)) });
        }
        if let Of::Struct(at) = t.of {
            let members = self.structs[at].clone();
            if members.len() != args.len() {
                return fail(line, format!("a {} of {} members given {} values", self.name_of(&t), members.len(), args.len()));
            }
            let fixed = args.iter().all(|a| a.fixed);
            let args = args.into_iter().zip(&members).map(|(a, (_, t))| self.coerced(a, t, line, "in a struct").map(|a| a.text)).collect::<R<Vec<_>>>()?;
            return Ok(Said { fixed, ..Said::new(t, self.together(&t, &args)) });
        }
        if t.of != Of::Cells {
            return fail(line, format!("cannot make a {}", self.name_of(&t)));
        }
        if args.is_empty() || args.iter().any(|a| !a.t.plain()) {
            return fail(line, format!("{}() cannot be made of that", self.name_of(&t)));
        }
        let fixed = args.iter().all(|a| a.fixed);
        if args.len() == 1 {
            let a = args.remove(0);
            return self.made_of_one(t, a, line);
        }
        if args.iter().any(|a| a.t.matrix()) {
            return fail(line, format!("a {} made of a matrix and more", self.name_of(&t)));
        }
        // The last may be more than is left: it is cut down.
        let before: i32 = args[..args.len() - 1].iter().map(|a| a.t.rows).sum();
        let all = before + args[args.len() - 1].t.rows;
        if all < t.count() {
            return fail(line, format!("not enough values to make a {}", self.name_of(&t)));
        }
        if before >= t.count() || t.matrix() && all != t.count() {
            return fail(line, format!("too many values to make a {}", self.name_of(&t)));
        }
        if all > t.count() {
            if let Some(last) = args.pop() {
                let keep: Vec<i32> = (0..t.count() - before).collect();
                args.push(self.part(last, &keep));
            }
        }
        let args: Vec<Said> = args.into_iter().map(|a| self.turned(a, t.k)).collect();
        if t.vector() {
            let args: Vec<String> = args.iter().map(|a| bare(&a.text).to_string()).collect();
            return Ok(Said { fixed, ..Said::new(t, format!("{}({})", self.word(&t), joined(&args))) });
        }
        if self.es() {
            let args: Vec<String> = args.iter().map(|a| bare(&a.text).to_string()).collect();
            return Ok(Said { fixed, ..Said::new(t, format!("{}({})", self.word(&t), joined(&args))) });
        }
        // A matrix: by its columns, a vector that lies across two of them in parts.
        let column = T { cols: 1, ..t };
        let (mut columns, mut now, mut full) = (Vec::new(), Vec::new(), 0);
        for a in args {
            let (rows, mut from) = (a.t.rows, 0);
            while from < rows {
                let take = (t.rows - full).min(rows - from);
                if take == rows {
                    now.push(bare(&a.text).to_string());
                } else if a.text.contains(['(', '=']) {
                    return fail(line, "a matrix made of vectors that lie across its columns: name them first");
                } else {
                    now.push(self.part(a.clone(), &(from..from + take).collect::<Vec<_>>()).text);
                }
                (from, full) = (from + take, full + take);
                if full == t.rows {
                    columns.push(format!("{}({})", self.word(&column), joined(&now)));
                    (now, full) = (Vec::new(), 0);
                }
            }
        }
        Ok(Said { fixed, ..Said::new(t, format!("{}({})", self.word(&t), joined(&columns))) })
    }

    /// An array or a struct of what it is made of.
    fn together(&self, t: &T, parts: &[String]) -> String {
        if self.es() { format!("{}({})", self.word(t), joined(parts)) } else { format!("{}{{{}}}", self.word(t), joined(parts)) }
    }

    fn made_of_one(&mut self, t: T, a: Said, line: i32) -> R<Said> {
        let fixed = a.fixed;
        if a.t.scalar() {
            let a = self.turned(a, t.k);
            if t.scalar() {
                return Ok(a);
            }
            // (A matrix has it along its diagonal, in Metal as well.)
            return Ok(Said { fixed: fixed && !t.matrix(), ..Said::new(t, format!("{}({})", self.word(&t), bare(&a.text))) });
        }
        if a.t.matrix() && t.matrix() {
            if a.t == t {
                return Ok(a);
            }
            if self.es() {
                return Ok(Said::new(t, format!("{}({})", self.word(&t), bare(&a.text))));
            }
            self.helpers.insert(OTHER_MATRIX);
            return Ok(Said::new(t, format!("wavy_matrix<{}, {}, {}>({})", self.word(&t), t.cols.min(a.t.cols), t.rows.min(a.t.rows), a.text)));
        }
        if a.t.matrix() {
            // The first of its cells, column after column.
            let first = |s: &Self, a: Said, n: i32| s.part(Said::new(cells(K::Float, a.t.rows), format!("{}[0]", a.text)), &(0..n).collect::<Vec<_>>());
            if t.count() <= a.t.rows {
                return Ok(self.turned(first(self, a, t.count()), t.k));
            }
            if a.t.rows == 2 && t.rows == 4 {
                self.helpers.insert(if self.es() { ES_FLAT_MATRIX } else { FLAT_MATRIX });
                return Ok(self.turned(Said::new(t.with(K::Float), format!("wavy_flat({})", a.text)), t.k));
            }
            return fail(line, format!("a {} made of a {}", self.name_of(&t), self.name_of(&a.t)));
        }
        if t.matrix() {
            if self.es() && a.t.rows == 4 && t.count() == 4 {
                let a = self.turned(a, K::Float);
                return Ok(Said::new(t, format!("{}({})", self.word(&t), bare(&a.text))));
            }
            if a.t.rows == 4 && t.count() == 4 && !a.text.contains(['(', '=']) {
                let (b, word) = (a.clone(), self.word(&t));
                return Ok(Said::new(t, format!("{word}({}, {})", self.part(a, &[0, 1]).text, self.part(b, &[2, 3]).text)));
            }
            return fail(line, format!("a {} made of a {}", self.name_of(&t), self.name_of(&a.t)));
        }
        if a.t.rows < t.rows {
            return fail(line, format!("not enough values to make a {}", self.name_of(&t)));
        }
        let a = if a.t.rows > t.rows { self.part(a, &(0..t.rows).collect::<Vec<_>>()) } else { a };
        Ok(self.turned(a, t.k))
    }

    // ---- calls --------------------------------------------------------------------

    fn resolve(&mut self, name: &str, args: &[T], line: i32) -> R<usize> {
        let u = self.u;
        let candidates = self.functions.get(name).cloned().unwrap_or_default();
        let (mut exact, mut loose) = (None, None);
        for at in candidates {
            let f = &u.functions[at];
            if f.params.len() != args.len() {
                continue;
            }
            let (mut same, mut possible) = (true, true);
            for (p, given) in f.params.iter().zip(args) {
                let want = self.type_of(&p.ty, line)?;
                same &= want == *given;
                possible &= want == *given || p.qualifier == Qualifier::In && implicitly(given, &want);
            }
            // (A definition before what only says there is one.)
            let better = |was: Option<usize>| was.is_none_or(|w| u.functions[w].body.is_none());
            if same && better(exact) {
                exact = Some(at);
            } else if possible && better(loose) {
                loose = Some(at);
            }
        }
        match exact.or(loose) {
            Some(at) if u.functions[at].body.is_some() => Ok(at),
            Some(_) => fail(line, format!("{name} is declared but never defined")),
            None => {
                let given = args.iter().map(|t| self.name_of(t)).collect::<Vec<_>>();
                fail(line, format!("no {name} takes ({})", joined(&given)))
            }
        }
    }

    /// A variable made for a call.
    fn made(&mut self, t: &T) -> String {
        let name = format!("made{}", self.numbers);
        self.numbers += 1;
        let _ = writeln!(self.made, "    {} {name};", self.word(t));
        name
    }

    fn call(&mut self, e: &'u Expr) -> R<Said> {
        let mut args = Vec::new();
        for a in &e.args {
            args.push(self.expression(a)?);
        }
        if !self.functions.contains_key(e.op.as_str()) {
            return self.builtin(e, args);
        }
        let types: Vec<T> = args.iter().map(|a| a.t).collect();
        let at = self.resolve(&e.op, &types, e.line)?;
        self.function(at)?;
        let u = self.u;
        let f = &u.functions[at];
        let gives = self.type_of(&f.result, f.line)?;
        let (mut given, mut before, mut after) = (Vec::new(), Vec::new(), Vec::new());
        for (k, (p, a)) in f.params.iter().zip(args).enumerate() {
            let want = self.type_of(&p.ty, e.line)?;
            let which = format!("as argument {} of {}", k + 1, f.name);
            if p.qualifier == Qualifier::In {
                let a = self.coerced(a, &want, e.line, &which)?;
                given.push(bare(&a.text).to_string());
                continue;
            }
            if !a.place || a.t != want {
                return fail(e.line, format!("argument {} of {} must be a {} that can be written to", k + 1, f.name, self.name_of(&want)));
            }
            if self.es() {
                given.push(a.text);
                continue;
            }
            let made = self.made(&want);
            if p.qualifier == Qualifier::InOut {
                before.push(format!("{made} = {}", a.text));
            }
            after.push(format!("{} = {made}", a.text));
            given.push(made);
        }
        let call = format!("{}({})", self.one_called(&f.name, at), joined(&given));
        if after.is_empty() {
            return Ok(Said::new(gives, call));
        }
        let mut all = before;
        if gives == VOID {
            all.push(call);
            all.extend(after);
        } else {
            let made = self.made(&gives);
            all.push(format!("{made} = {call}"));
            all.extend(after);
            all.push(made);
        }
        Ok(Said::sum(gives, joined(&all), false))
    }

    /// Numbers as floats, a vector or one number.
    fn floats(&self, v: Said, line: i32, f: &str) -> R<Said> {
        if !v.t.numeric() || v.t.matrix() {
            return fail(line, format!("{f} takes floats, not a {}", self.name_of(&v.t)));
        }
        Ok(self.turned(v, K::Float))
    }

    /// The arguments all of the largest one's type: a number among vectors goes
    /// with every part of them.
    fn alike(&self, args: Vec<Said>, line: i32, f: &str) -> R<(T, Vec<String>)> {
        let mut t = args[0].t;
        for a in &args {
            if !a.t.scalar() {
                if !t.scalar() && t.rows != a.t.rows {
                    return fail(line, format!("{f} with mismatched sizes"));
                }
                t = a.t;
            }
        }
        Ok((t, args.into_iter().map(|a| bare(&self.spread(a, &t).text).to_string()).collect()))
    }

    fn builtin(&mut self, e: &'u Expr, mut a: Vec<Said>) -> R<Said> {
        let (f, line, n) = (e.op.as_str(), e.line, a.len());
        let takes = |counts: &[usize]| {
            if counts.contains(&n) {
                return Ok(());
            }
            fail(line, format!("{f} takes {} argument(s)", counts[0]))
        };
        if let Some(first) = a.first().filter(|a| matches!(a.t.of, Of::Picture | Of::Table(_))).cloned() {
            return self.reading(f, line, first, a);
        }
        if a.is_empty() || a.iter().any(|v| !v.t.plain()) {
            return fail(line, format!("unknown function {f}"));
        }
        // Of floats, all alike.
        let same = match f {
            "sin" | "cos" | "tan" | "asin" | "acos" | "sinh" | "cosh" | "tanh" | "asinh" | "acosh" | "atanh" | "exp" | "log" | "exp2" | "log2" | "sqrt" | "floor" | "ceil" | "fract" | "trunc" | "round" => Some((f, 1)),
            "atan" if n == 1 => Some(("atan", 1)),
            "atan" => Some(("atan2", 2)),
            "inversesqrt" => Some(("rsqrt", 1)),
            "roundEven" => Some(("rint", 1)),
            "pow" => Some(("pow", 2)),
            "step" => Some(("step", 2)),
            "smoothstep" => Some(("smoothstep", 3)),
            "dFdx" | "dFdxFine" | "dFdxCoarse" if self.stage == Stage::Fragment => Some(("dfdx", 1)),
            "dFdy" | "dFdyFine" | "dFdyCoarse" if self.stage == Stage::Fragment => Some(("dfdy", 1)),
            "fwidth" | "fwidthFine" | "fwidthCoarse" if self.stage == Stage::Fragment => Some(("fwidth", 1)),
            _ => None,
        };
        if let Some((mut name, count)) = same {
            takes(&[count])?;
            if self.es() {
                // (Half a number may go up or down there, as it pleases the card.)
                name = if f == "round" { "wavy_round" } else { f.trim_end_matches("Fine").trim_end_matches("Coarse") };
                if f == "round" {
                    self.helpers.insert(ES_ROUND);
                }
            }
            let args = a.into_iter().map(|v| self.floats(v, line, f)).collect::<R<Vec<_>>>()?;
            let (t, args) = self.alike(args, line, f)?;
            return Ok(Said::new(t, format!("{name}({})", joined(&args))));
        }
        match f {
            "radians" | "degrees" => {
                takes(&[1])?;
                let x = self.floats(a.remove(0), line, f)?;
                let by = if f == "radians" { std::f64::consts::PI / 180.0 } else { 180.0 / std::f64::consts::PI };
                let by = self.number(Known::Float(by as f32));
                self.arithmetic("*", x, by, line)
            }
            "mod" => {
                takes(&[2])?;
                if a[0].t.whole() && a[1].t.whole() {
                    return fail(line, "mod takes floats: use % for whole numbers");
                }
                let args = a.into_iter().map(|v| self.floats(v, line, f)).collect::<R<Vec<_>>>()?;
                let (t, args) = self.alike(args, line, f)?;
                self.helpers.insert(if self.es() { ES_MOD } else { MOD });
                Ok(Said::new(t, format!("wavy_mod({})", joined(&args))))
            }
            "modf" => {
                takes(&[2])?;
                let x = self.floats(a[0].clone(), line, f)?;
                if !a[1].place || a[1].t != x.t {
                    return fail(line, format!("modf's second argument must be a {} that can be written to", self.name_of(&x.t)));
                }
                if self.es() {
                    return Ok(Said::new(x.t, format!("modf({}, {})", bare(&x.text), a[1].text)));
                }
                let (from, whole) = (self.made(&x.t), self.made(&x.t));
                Ok(Said::sum(x.t, format!("{from} = {}, {whole} = trunc({from}), {} = {whole}, {from} - {whole}", x.text, a[1].text), false))
            }
            "abs" | "sign" => {
                takes(&[1])?;
                let x = &a[0];
                if !x.t.numeric() || x.t.k == K::UInt || x.t.matrix() {
                    return fail(line, format!("{f} takes floats or ints"));
                }
                if f == "sign" && x.t.k == K::Int && !self.es() {
                    self.helpers.insert(SIGN);
                    return Ok(Said::new(x.t, format!("wavy_sign({})", bare(&x.text))));
                }
                Ok(Said::new(x.t, format!("{f}({})", bare(&x.text))))
            }
            "min" | "max" | "clamp" => {
                takes(if f == "clamp" { &[3] } else { &[2] })?;
                if a.iter().any(|v| !v.t.numeric() || v.t.matrix()) {
                    return fail(line, format!("{f} takes numbers"));
                }
                let k = a.iter().fold(K::Int, |k, v| meet(k, v.t.k));
                let args = a.into_iter().map(|v| self.turned(v, k)).collect();
                let (t, args) = self.alike(args, line, f)?;
                Ok(Said::new(t, format!("{f}({})", joined(&args))))
            }
            "mix" => {
                takes(&[3])?;
                if a[2].t.k == K::Bool {
                    let (y, choice) = (a.remove(1), a.remove(1));
                    let x = a.remove(0);
                    let k = meet(x.t.k, y.t.k);
                    let (x, y) = if x.t.k == K::Bool { (x, y) } else { (self.turned(x, k), self.turned(y, k)) };
                    if x.t != y.t || x.t.matrix() || !choice.t.scalar() && choice.t.rows != x.t.rows {
                        return fail(line, "mix with mismatched sizes");
                    }
                    if self.es() && x.t.scalar() {
                        return Ok(Said::sum(x.t, format!("{} ? {} : {}", choice.text, y.text, x.text), false));
                    }
                    let choice = self.spread(choice, &x.t);
                    if self.es() {
                        self.helpers.insert(ES_PICK);
                        return Ok(Said::new(x.t, format!("wavy_pick({}, {}, {})", bare(&x.text), bare(&y.text), bare(&choice.text))));
                    }
                    return Ok(Said::new(x.t, format!("select({}, {}, {})", x.text, y.text, choice.text)));
                }
                let args = a.into_iter().map(|v| self.floats(v, line, f)).collect::<R<Vec<_>>>()?;
                let (t, args) = self.alike(args, line, f)?;
                Ok(Said::new(t, format!("mix({})", joined(&args))))
            }
            "isnan" | "isinf" => {
                takes(&[1])?;
                let x = self.floats(a.remove(0), line, f)?;
                Ok(Said::new(x.t.with(K::Bool), format!("{f}({})", bare(&x.text))))
            }
            "floatBitsToInt" | "floatBitsToUint" | "intBitsToFloat" | "uintBitsToFloat" => {
                takes(&[1])?;
                let from = f.starts_with("float");
                let x = if from { self.floats(a.remove(0), line, f)? } else { a.remove(0) };
                if !from && !x.t.whole() {
                    return fail(line, format!("{f} takes whole numbers"));
                }
                let t = x.t.with(if !from { K::Float } else if f.ends_with("Int") { K::Int } else { K::UInt });
                if self.es() {
                    return Ok(Said::new(t, format!("{f}({})", bare(&x.text))));
                }
                Ok(Said::new(t, format!("as_type<{}>({})", self.word(&t), bare(&x.text))))
            }
            "length" | "distance" | "dot" | "normalize" => {
                takes(if f == "length" || f == "normalize" { &[1] } else { &[2] })?;
                let args = a.into_iter().map(|v| self.floats(v, line, f)).collect::<R<Vec<_>>>()?;
                let t = args[0].t;
                if args.iter().any(|v| v.t != t) {
                    return fail(line, format!("{f} of a {} and a {}", self.name_of(&t), self.name_of(&args[1].t)));
                }
                let gives = if f == "normalize" { t } else { FLOAT };
                let text: Vec<&str> = args.iter().map(|v| v.text.as_str()).collect();
                // (Metal has them of vectors only.)
                Ok(match (t.scalar(), f) {
                    (true, "length") => Said::new(gives, format!("abs({})", text[0])),
                    (true, "distance") => Said::new(gives, format!("abs({} - {})", text[0], text[1])),
                    (true, "dot") => Said::sum(gives, format!("{} * {}", text[0], text[1]), false),
                    (true, _) => Said::new(gives, format!("sign({})", text[0])),
                    _ => Said::new(gives, format!("{f}({})", text.join(", "))),
                })
            }
            "cross" | "reflect" | "refract" | "faceforward" => {
                takes(if f == "cross" || f == "reflect" { &[2] } else { &[3] })?;
                let args = a.into_iter().map(|v| self.floats(v, line, f)).collect::<R<Vec<_>>>()?;
                let t = args[0].t;
                let wrong = f == "cross" && t.rows != 3 || !t.vector() || args[1].t != t || n == 3 && args[2].t != if f == "refract" { FLOAT } else { t };
                if wrong {
                    return fail(line, format!("{f} takes vectors of the same size"));
                }
                let args: Vec<String> = args.into_iter().map(|v| v.text).collect();
                Ok(Said::new(t, format!("{f}({})", joined(&args))))
            }
            "lessThan" | "lessThanEqual" | "greaterThan" | "greaterThanEqual" | "equal" | "notEqual" => {
                takes(&[2])?;
                let (x, y) = (a.remove(0), a.remove(0));
                let numbers = x.t.numeric() && y.t.numeric();
                if !x.t.vector() || x.t.rows != y.t.rows || !y.t.vector() || !numbers && (x.t != y.t || !f.ends_with("qual") || f.contains("Than")) {
                    return fail(line, format!("{f} takes two vectors of the same size"));
                }
                let k = meet(x.t.k, y.t.k);
                let (x, y) = if numbers { (self.turned(x, k), self.turned(y, k)) } else { (x, y) };
                if self.es() {
                    return Ok(Said::new(x.t.with(K::Bool), format!("{f}({}, {})", bare(&x.text), bare(&y.text))));
                }
                let op = match f {
                    "lessThan" => "<",
                    "lessThanEqual" => "<=",
                    "greaterThan" => ">",
                    "greaterThanEqual" => ">=",
                    "equal" => "==",
                    _ => "!=",
                };
                Ok(Said::sum(x.t.with(K::Bool), format!("{} {op} {}", x.text, y.text), false))
            }
            "any" | "all" | "not" => {
                takes(&[1])?;
                if a[0].t.k != K::Bool || !a[0].t.vector() {
                    return fail(line, format!("{f} takes a bvec"));
                }
                Ok(match f {
                    "not" if !self.es() => Said::sum(a[0].t, format!("!{}", a[0].text), false),
                    "not" => Said::new(a[0].t, format!("not({})", bare(&a[0].text))),
                    _ => Said::new(BOOL, format!("{f}({})", bare(&a[0].text))),
                })
            }
            "matrixCompMult" | "transpose" | "determinant" | "inverse" | "outerProduct" => self.of_matrices(f, line, a),
            _ => fail(line, format!("unknown function {f}")),
        }
    }

    fn of_matrices(&mut self, f: &str, line: i32, a: Vec<Said>) -> R<Said> {
        let two = f == "matrixCompMult" || f == "outerProduct";
        if a.len() != if two { 2 } else { 1 } {
            return fail(line, format!("{f} takes {} argument(s)", if two { 2 } else { 1 }));
        }
        let (t, more) = (a[0].t, a.get(1).map(|v| v.t));
        let square = t.matrix() && t.rows == t.cols;
        let said = |t: T, name: &str| Said::new(t, format!("{name}({})", a.iter().map(|v| v.text.as_str()).collect::<Vec<_>>().join(", ")));
        let own = !self.es();
        match f {
            "transpose" if t.matrix() => Ok(said(T { rows: t.cols, cols: t.rows, ..t }, "transpose")),
            "determinant" if square => Ok(said(FLOAT, "determinant")),
            "inverse" if square && !own => Ok(said(t, f)),
            "matrixCompMult" if t.matrix() && more == Some(t) && !own => Ok(said(t, f)),
            "outerProduct" if t.vector() && t.k == K::Float && more.is_some_and(|m| m.vector() && m.k == K::Float) && !own => Ok(said(T { cols: more.map_or(2, |m| m.rows), ..t }, f)),
            "inverse" if square => {
                self.helpers.insert(INVERSE);
                Ok(said(t, "wavy_inverse"))
            }
            "matrixCompMult" if t.matrix() && more == Some(t) => {
                self.helpers.insert(MATRIX_SUMS);
                Ok(said(t, "wavy_each"))
            }
            "outerProduct" if t.vector() && t.k == K::Float && more.is_some_and(|m| m.vector() && m.k == K::Float) => {
                let t = T { cols: more.map_or(2, |m| m.rows), ..t };
                self.helpers.insert(OUTER);
                Ok(said(t, &format!("wavy_outer<{}>", self.word(&t))))
            }
            _ => fail(line, format!("{f} takes matrices that match")),
        }
    }

    /// What reads a texture or a table.
    fn reading(&mut self, f: &str, line: i32, from: Said, mut a: Vec<Said>) -> R<Said> {
        let n = a.len();
        let four = cells(from.t.k, 4);
        if let Of::Table(row) = from.t.of {
            if f != "texelFetch" || n != 2 || !a[1].t.scalar() || !a[1].t.whole() {
                return fail(line, "a table is read by texelFetch(table, whole number)");
            }
            if self.es() {
                self.helpers.insert(ES_ROW);
                let at = self.turned(a.remove(1), K::Int);
                return Ok(Said::new(four, format!("texelFetch({}, wavy_row({}), 0)", from.text, bare(&at.text))));
            }
            let one = format!("{}[{}]", from.text, bare(&a[1].text));
            return Ok(Said::new(four, match row {
                Row::Four | Row::FourWhole => one,
                Row::One => format!("float4({one}, 0.0f, 0.0f, 1.0f)"),
                Row::TwoWhole => format!("uint4({one}, 0u, 1u)"),
            }));
        }
        let two = |v: &Said, k: K| v.t == cells(k, 2);
        if self.es() {
            return self.reading_in_es(f, line, from, a);
        }
        match f {
            "textureSize" if n == 2 => {
                let level = self.turned(a.remove(1), K::UInt).text;
                Ok(Said::new(cells(K::Int, 2), format!("int2({0}.get_width({level}), {0}.get_height({level}))", from.text)))
            }
            "texelFetch" if n == 3 && a[1].t.whole() && a[1].t.rows == 2 && a[2].t.scalar() => {
                let level = self.turned(a.remove(2), K::UInt);
                let at = self.turned(a.remove(1), K::UInt);
                let level = if level.known == Some(Known::UInt(0)) { String::new() } else { format!(", {}", level.text) };
                Ok(Said::new(four, format!("{}.read({}{level})", from.text, bare(&at.text))))
            }
            "texture" | "textureLod" | "textureGrad" if n >= 2 && two(&a[1], K::Float) => {
                // Every texture there is is read by its nearest pixel, held to its edges.
                self.helpers.insert(SAMPLER);
                let how = match (f, n) {
                    ("texture", 2) if self.stage == Stage::Fragment => String::new(),
                    ("texture", 2) => ", level(0.0f)".to_string(),
                    ("texture", 3) if self.stage == Stage::Fragment => format!(", bias({})", self.floats(a[2].clone(), line, f)?.text),
                    ("textureLod", 3) => format!(", level({})", self.floats(a[2].clone(), line, f)?.text),
                    ("textureGrad", 4) if two(&a[2], K::Float) && two(&a[3], K::Float) => format!(", gradient2d({}, {})", a[2].text, a[3].text),
                    _ => return fail(line, format!("{f} with the wrong arguments")),
                };
                Ok(Said::new(four, format!("{}.sample(wavy_nearest, {}{how})", from.text, bare(&a[1].text))))
            }
            _ => fail(line, format!("{f} with the wrong arguments")),
        }
    }
}

impl Teller<'_> {
    /// The same in OpenGL ES's words, which are GLSL's: with every kind of number as it is
    /// asked for.
    fn reading_in_es(&mut self, f: &str, line: i32, from: Said, a: Vec<Said>) -> R<Said> {
        let floats = |v: &Said, rows: i32| v.t.numeric() && v.t.cols == 1 && v.t.rows == rows;
        let good = match (f, a.len()) {
            ("textureSize", 2) => a[1].t.scalar() && a[1].t.whole(),
            ("texelFetch", 3) => a[1].t.whole() && a[1].t.rows == 2 && a[2].t.scalar() && a[2].t.whole(),
            ("texture", 2) => a[1].t == cells(K::Float, 2),
            ("texture", 3) => a[1].t == cells(K::Float, 2) && floats(&a[2], 1) && self.stage == Stage::Fragment,
            ("textureLod", 3) => a[1].t == cells(K::Float, 2) && floats(&a[2], 1),
            ("textureGrad", 4) => a[1..].iter().all(|v| v.t == cells(K::Float, 2)),
            _ => false,
        };
        if !good {
            return fail(line, format!("{f} with the wrong arguments"));
        }
        let (gives, k) = match f {
            "textureSize" => (cells(K::Int, 2), K::Int),
            "texelFetch" => (cells(from.t.k, 4), K::Int),
            _ => (cells(from.t.k, 4), K::Float),
        };
        let mut given = vec![from.text];
        given.extend(a.into_iter().skip(1).map(|v| bare(&self.turned(v, k).text).to_string()));
        Ok(Said::new(gives, format!("{f}({})", joined(&given))))
    }
}

/// Text without the brackets round all of it.
fn bare(text: &str) -> &str {
    let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) else { return text };
    let mut deep = 0i32;
    for c in inner.bytes() {
        match c {
            b'(' => deep += 1,
            b')' => deep -= 1,
            _ => {}
        }
        if deep < 0 {
            return text;
        }
    }
    // (What a comma parts would be told as several things.)
    if inner.contains(',') && parted(inner) {
        text
    } else {
        inner
    }
}

fn parted(text: &str) -> bool {
    let mut deep = 0i32;
    text.bytes().any(|c| {
        match c {
            b'(' | b'{' | b'[' | b'<' => deep += 1,
            b')' | b'}' | b']' | b'>' => deep -= 1,
            _ => {}
        }
        c == b',' && deep <= 0
    })
}

fn zero(word: &str) -> String {
    if word.starts_with("array<") || word.ends_with('_') {
        format!("{word}{{}}")
    } else {
        format!("{word}(0)")
    }
}

fn kind(k: K) -> &'static str {
    match k {
        K::Bool => "bool",
        K::Int => "int",
        K::UInt => "uint",
        _ => "float",
    }
}

fn row_word(row: Row) -> &'static str {
    match row {
        Row::One => "float",
        Row::Four => "float4",
        Row::TwoWhole => "uint2",
        Row::FourWhole => "uint4",
    }
}

/// What a table is to OpenGL ES.
fn es_table(row: Row) -> &'static str {
    match row {
        Row::One | Row::Four => "sampler2D",
        Row::TwoWhole | Row::FourWhole => "usampler2D",
    }
}

/// Two known numbers of a kind, added and the like.
fn folded(op: &str, a: Option<Known>, b: Option<Known>) -> Option<Known> {
    match (a?, b?) {
        (Known::Float(a), Known::Float(b)) => Some(Known::Float(match op {
            "+" => a + b,
            "-" => a - b,
            "*" => a * b,
            "/" => a / b,
            _ => return None,
        })),
        (Known::Int(a), Known::Int(b)) => Some(Known::Int(match op {
            "+" => a.wrapping_add(b),
            "-" => a.wrapping_sub(b),
            "*" => a.wrapping_mul(b),
            "/" => ops::idiv(a, b),
            "%" => ops::imod(a, b),
            "&" => a & b,
            "|" => a | b,
            "^" => a ^ b,
            "<<" => ops::ishl(a, b),
            ">>" => ops::ishr(a, b),
            _ => return None,
        })),
        (Known::UInt(a), Known::UInt(b)) => Some(Known::UInt(match op {
            "+" => a.wrapping_add(b),
            "-" => a.wrapping_sub(b),
            "*" => a.wrapping_mul(b),
            "/" => ops::udiv(a, b),
            "%" => ops::umod(a, b),
            "&" => a & b,
            "|" => a | b,
            "^" => a ^ b,
            _ => return None,
        })),
        _ => None,
    }
}

// ---- what Metal has not, as GLSL has it -------------------------------------------

const MOD: &str = "template <typename V> V wavy_mod(V x, V y) { return x - y * floor(x / y); }\n";
const SIGN: &str = "template <typename V> V wavy_sign(V x) { return select(select(V(0), V(1), x > V(0)), V(-1), x < V(0)); }\n";
const SAMPLER: &str = "constexpr sampler wavy_nearest(coord::normalized, address::clamp_to_edge, filter::nearest);\n";
const SAME_MATRIX: &str = "template <typename V, int C, int R> bool wavy_same(matrix<V, C, R> a, matrix<V, C, R> b) { bool same = true; for (int c = 0; c < C; ++c) same = same && all(a[c] == b[c]); return same; }\n";
const MATRIX_SUMS: &str = "\
template <typename V, int C, int R> matrix<V, C, R> wavy_plus(matrix<V, C, R> a, V b) { for (int c = 0; c < C; ++c) a[c] = a[c] + b; return a; }
template <typename V, int C, int R> matrix<V, C, R> wavy_plus(V b, matrix<V, C, R> a) { for (int c = 0; c < C; ++c) a[c] = b + a[c]; return a; }
template <typename V, int C, int R> matrix<V, C, R> wavy_less(matrix<V, C, R> a, V b) { for (int c = 0; c < C; ++c) a[c] = a[c] - b; return a; }
template <typename V, int C, int R> matrix<V, C, R> wavy_less(V b, matrix<V, C, R> a) { for (int c = 0; c < C; ++c) a[c] = b - a[c]; return a; }
template <typename V, int C, int R> matrix<V, C, R> wavy_over(matrix<V, C, R> a, V b) { for (int c = 0; c < C; ++c) a[c] = a[c] / b; return a; }
template <typename V, int C, int R> matrix<V, C, R> wavy_over(V b, matrix<V, C, R> a) { for (int c = 0; c < C; ++c) a[c] = b / a[c]; return a; }
template <typename V, int C, int R> matrix<V, C, R> wavy_over(matrix<V, C, R> a, matrix<V, C, R> b) { for (int c = 0; c < C; ++c) a[c] = a[c] / b[c]; return a; }
template <typename V, int C, int R> matrix<V, C, R> wavy_each(matrix<V, C, R> a, matrix<V, C, R> b) { for (int c = 0; c < C; ++c) a[c] = a[c] * b[c]; return a; }
";
const OTHER_MATRIX: &str = "template <typename To, int C, int R, typename From> To wavy_matrix(From m) { To to(1.0f); for (int c = 0; c < C; ++c) for (int r = 0; r < R; ++r) to[c][r] = m[c][r]; return to; }\n";
const FLAT_MATRIX: &str = "template <int C> float4 wavy_flat(matrix<float, C, 2> m) { return float4(m[0], m[1]); }\n";
const OUTER: &str = "template <typename To, typename A, typename B> To wavy_outer(A a, B b) { To to(0.0f); for (int c = 0; c < int(sizeof(B) / sizeof(float)) && c < 4; ++c) to[c] = a * b[c]; return to; }\n";
const INVERSE: &str = "\
inline float2x2 wavy_inverse(float2x2 m) { return float2x2(float2(m[1][1], -m[0][1]), float2(-m[1][0], m[0][0])) * (1.0f / determinant(m)); }
inline float3x3 wavy_inverse(float3x3 m) {
  float3 a = cross(m[1], m[2]), b = cross(m[2], m[0]), c = cross(m[0], m[1]);
  return transpose(float3x3(a, b, c)) * (1.0f / dot(m[0], a));
}
inline float4x4 wavy_inverse(float4x4 m) {
  float4x4 to;
  for (int c = 0; c < 4; ++c)
    for (int r = 0; r < 4; ++r) {
      float3x3 less;
      for (int i = 0, k = 0; i < 4; ++i) {
        if (i == r) continue;
        for (int j = 0, l = 0; j < 4; ++j) {
          if (j == c) continue;
          less[k][l++] = m[i][j];
        }
        ++k;
      }
      to[c][r] = determinant(less) * ((c + r) & 1 ? -1.0f : 1.0f);
    }
  return to * (1.0f / determinant(m));
}
";

// ---- and what OpenGL ES has not, or leaves to each card ----------------------------

const ES_MOD: &str = "\
float wavy_mod(float x, float y) { return x - y * floor(x / y); }
vec2 wavy_mod(vec2 x, vec2 y) { return x - y * floor(x / y); }
vec3 wavy_mod(vec3 x, vec3 y) { return x - y * floor(x / y); }
vec4 wavy_mod(vec4 x, vec4 y) { return x - y * floor(x / y); }
";
const ES_ROUND: &str = "\
float wavy_round(float x) { float t = trunc(x); return t + sign(x) * step(0.5, abs(x - t)); }
vec2 wavy_round(vec2 x) { vec2 t = trunc(x); return t + sign(x) * step(vec2(0.5), abs(x - t)); }
vec3 wavy_round(vec3 x) { vec3 t = trunc(x); return t + sign(x) * step(vec3(0.5), abs(x - t)); }
vec4 wavy_round(vec4 x) { vec4 t = trunc(x); return t + sign(x) * step(vec4(0.5), abs(x - t)); }
";
const ES_PICK: &str = "\
vec2 wavy_pick(vec2 x, vec2 y, bvec2 c) { return mix(x, y, c); }
vec3 wavy_pick(vec3 x, vec3 y, bvec3 c) { return mix(x, y, c); }
vec4 wavy_pick(vec4 x, vec4 y, bvec4 c) { return mix(x, y, c); }
ivec2 wavy_pick(ivec2 x, ivec2 y, bvec2 c) { return ivec2(c.x ? y.x : x.x, c.y ? y.y : x.y); }
ivec3 wavy_pick(ivec3 x, ivec3 y, bvec3 c) { return ivec3(c.x ? y.x : x.x, c.y ? y.y : x.y, c.z ? y.z : x.z); }
ivec4 wavy_pick(ivec4 x, ivec4 y, bvec4 c) { return ivec4(c.x ? y.x : x.x, c.y ? y.y : x.y, c.z ? y.z : x.z, c.w ? y.w : x.w); }
uvec2 wavy_pick(uvec2 x, uvec2 y, bvec2 c) { return uvec2(c.x ? y.x : x.x, c.y ? y.y : x.y); }
uvec3 wavy_pick(uvec3 x, uvec3 y, bvec3 c) { return uvec3(c.x ? y.x : x.x, c.y ? y.y : x.y, c.z ? y.z : x.z); }
uvec4 wavy_pick(uvec4 x, uvec4 y, bvec4 c) { return uvec4(c.x ? y.x : x.x, c.y ? y.y : x.y, c.z ? y.z : x.z, c.w ? y.w : x.w); }
bvec2 wavy_pick(bvec2 x, bvec2 y, bvec2 c) { return bvec2(c.x ? y.x : x.x, c.y ? y.y : x.y); }
bvec3 wavy_pick(bvec3 x, bvec3 y, bvec3 c) { return bvec3(c.x ? y.x : x.x, c.y ? y.y : x.y, c.z ? y.z : x.z); }
bvec4 wavy_pick(bvec4 x, bvec4 y, bvec4 c) { return bvec4(c.x ? y.x : x.x, c.y ? y.y : x.y, c.z ? y.z : x.z, c.w ? y.w : x.w); }
";
const ES_FLAT_MATRIX: &str = "\
vec4 wavy_flat(mat2x2 m) { return vec4(m[0], m[1]); }
vec4 wavy_flat(mat3x2 m) { return vec4(m[0], m[1]); }
vec4 wavy_flat(mat4x2 m) { return vec4(m[0], m[1]); }
";
/// Where a table's row lies in the picture it is.
const ES_ROW: &str = "ivec2 wavy_row(int k) { return ivec2(k & 2047, k >> 11); }\n";

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(source: &str) -> Told {
        told(Tongue::Metal, source, Stage::Fragment, &|_| None, false).unwrap_or_else(|why| panic!("{why}\n{source}"))
    }

    fn in_es(source: &str) -> Told {
        told(Tongue::Es, source, Stage::Fragment, &|_| None, false).unwrap_or_else(|why| panic!("{why}\n{source}"))
    }

    /// What a shader reads of its host is what its program has, no more: of the
    /// functions that are never called nothing is told.
    #[test]
    fn only_what_main_comes_to() {
        let t = pixels("#version 330 core\nuniform sampler2D src, other;\nuniform float values[256];\nuniform vec2 size;\nuniform float seconds;\nout vec4 result;\nfloat unused() { return seconds + texelFetch(other, ivec2(0), 0).r; }\nvoid main() { result = texelFetch(src, ivec2(gl_FragCoord.xy), 0) * values[3] + size.x; }\n");
        assert_eq!(t.pictures, ["src"]);
        assert_eq!(t.plain.iter().map(|p| (p.name.as_str(), p.at, p.cells, p.stride, p.many)).collect::<Vec<_>>(), [("size", 0, 2, 8, 1), ("values", 8, 1, 4, 256)]);
        assert_eq!(t.size, 1032);
        assert!(!t.text.contains("unused") && !t.text.contains("seconds"), "{}", t.text);
    }

    /// Numbers of one kind where another is wanted are turned into it in so many
    /// words, and what is known is worked out.
    #[test]
    fn every_turn_is_written() {
        let t = pixels("out vec4 result;\nconst int N = 2 * 3;\nconst float HALF = 1 / 2.0;\nvoid main() { float a[N]; a[1] = 1; vec2 p = ivec2(3, 4) * HALF; result = vec4(max(p.x, 0), mod(p, 2), N); }\n");
        for part in ["array<float, 6>", "[1] = 1.0f", "float2(int2(3, 4)) * 0.5f", ".x, 0.0f)", ", float2(2.0f))", ", 6.0f)"] {
            assert!(t.text.contains(part), "no {part} in\n{}", t.text);
        }
    }

    /// A part of a vector handed to what writes it goes by a variable of its own.
    #[test]
    fn what_is_handed_out() {
        let t = pixels("out vec4 result;\nvoid turn(inout vec2 p, float a) { p = vec2(p.y, -p.x) * a; }\nfloat both(out float q) { q = 2.0; return 1.0; }\nvoid main() { vec3 p = vec3(1.0); turn(p.xz, 2); result = vec4(p, both(p.y)); }\n");
        assert!(t.text.contains("made0 = p_4.xz, turn_0(made0, 2.0f), p_4.xz = made0"), "{}", t.text);
        assert!(t.text.contains("(made2 = both_1(made1), p_4.y = made1, made2)"), "{}", t.text);
    }

    /// What is wrong is said of the line it is on.
    #[test]
    fn what_is_wrong_is_said() {
        for (source, why) in [
            ("out vec4 result;\nvoid main() {\n  result = vec4(nonsense);\n}\n", "line 3: unknown name nonsense"),
            ("out vec4 result;\nvoid main() { result = vec3(1.0); }\n", "line 2: a vec3 given where a vec4 is needed in an assignment"),
            ("uniform float a;\nout vec4 result;\nvoid main() { a = 1.0; }\n", "line 3: this cannot be written to"),
            ("float f(float x) { return f(x); }\nout vec4 result;\nvoid main() { result = vec4(f(1.0)); }\n", "line 1: f calls itself: GLSL has no recursion"),
            ("out vec4 result;\nvoid helper() {}\n", "line 1: there is no main()"),
        ] {
            for tongue in [Tongue::Metal, Tongue::Es] {
                assert_eq!(told(tongue, source, Stage::Fragment, &|_| None, false).err().as_deref(), Some(why));
            }
        }
    }

    /// What OpenGL ES has otherwise: an array of floats as fours of them, tables as pictures,
    /// what is handed out as GLSL has it, every function before the one that calls it, and
    /// what is drawn handed over at the end.
    #[test]
    fn in_the_words_of_opengl_es() {
        let t = in_es("#version 330 core\nuniform float values[256];\nuniform samplerBuffer things;\nuniform bool on;\nlayout(location = 0, index = 0) out vec4 color;\nlayout(location = 0, index = 1) out vec4 left;\nvoid turn(inout vec2 p, float a) { p = vec2(p.y, -p.x) * a; }\nvoid main() { vec3 p = vec3(1.0); int k = 3; turn(p.xz, 2); left = vec4(1); color = texelFetch(things, k) * values[5] + values[k] + mod(p.x, 2); if (!on) discard; }\n");
        assert!(t.text.starts_with("#version 300 es\nprecision highp float;\n"), "{}", t.text);
        for part in [
            "uniform vec4 values_[64];",
            "float values_one(uint k) { return values_[k >> 2u][k & 3u]; }",
            "uniform sampler2D things_;",
            "uniform int on_;",
            "void turn_0(inout vec2 p_",
            "turn_0(p_7.xz, 2.0)",
            "texelFetch(things_, wavy_row(k_8), 0) * values_[1].y",
            "values_one(min(uint(k_8), 255u))",
            "wavy_mod(p_7.x, 2.0)",
            "(on_ != 0)",
            "discard;",
            "layout(location = 0) out vec4 wavyDrawn0;",
            "    main_1();\n    wavyDrawn0 = color_;\n",
        ] {
            assert!(t.text.contains(part), "no {part} in\n{}", t.text);
        }
        assert!(!t.text.contains("values_all") && !t.text.contains("location = 1") && !t.text.contains("__"), "{}", t.text);
        assert!(t.text.find("void turn_0(") < t.text.find("void main_1("));
        assert_eq!(ES_ROW, format!("ivec2 wavy_row(int k) {{ return ivec2(k & {}, k >> {ACROSS_BITS}); }}\n", ACROSS - 1));
    }

    /// No name is one it keeps for itself.
    #[test]
    fn names_as_opengl_es_takes_them() {
        for (name, called) in [("src", "src_"), ("a_", "a_0_"), ("two__in_a_row", "two_0_in_a_row_"), ("___", "_0_0_0_"), ("gl", "own_gl_"), ("glow", "glow_")] {
            assert_eq!(es_name(name), called);
            assert!(!es_name(name).contains("__") && !es_name(name).starts_with("gl_"));
        }
        assert!(in_es("out vec4 result;\nvoid main() { float gl = 1.0; result = vec4(gl); }\n").text.contains("result_ = vec4(own_gl_"));
    }

    /// Of a type that is several things nothing is so many nothings, and a large array is
    /// cleared one by one.
    #[test]
    fn nothing_in_opengl_es() {
        let t = in_es("struct Two { float a[2]; ivec2 b; bool c; };\nout vec4 result;\nTwo all;\nfloat many[40];\nvoid main() { Two t; many[1] = all.a[0]; result = vec4(t.a[1], many[int(gl_FragCoord.x)], 0.0, 1.0); }\n");
        for part in ["Two_(float[2](0.0, 0.0), ivec2(0), false)", "for (int k = 0; k < 40; ++k) many_[k] = 0.0;", "float[2] a_;", "many_[min(uint(int(gl_FragCoord.x)), 39u)]"] {
            assert!(t.text.contains(part), "no {part} in\n{}", t.text);
        }
    }
}
