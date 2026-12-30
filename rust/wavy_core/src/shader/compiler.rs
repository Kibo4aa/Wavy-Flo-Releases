//! The compiler: shader_cpu.cpp's `Compiler`, term for term -- the same
//! registers handed out in the same order, the same instructions, the same
//! words when it refuses. Where the C++ passed several values worked out in
//! one call, MSVC worked them out right to left; so do these.

use super::ops::*;
use super::syntax::*;
use super::{fail, next_serial, Block, Node, Program, NT, R};
use std::collections::{BTreeMap, BTreeSet};

/// Past these a shader is refused rather than grown without end: calls
/// written out inside calls doubled what the C++ made until memory ran out.
/// Different on purpose.
const MOST_INSTRUCTIONS: usize = 4_000_000;
const MOST_REGISTERS: i32 = 1 << 20;
const MOST_LISTED: usize = 16_000_000;

#[derive(Clone, Default, Debug)]
struct Val {
    ty: Type,
    regs: Vec<i32>,
    is_const: bool,
    konst: Vec<u32>,
    /// The same in every lane for the whole run.
    uniform: bool,
    /// Fresh registers nobody else reads.
    owns: bool,
    /// Registers never written again.
    immutable: bool,
    /// A global variable's own registers.
    global: bool,
}

/// An assignable place: registers, or an array element picked at run time.
#[derive(Clone, Debug)]
struct Place {
    ty: Type,
    regs: Vec<i32>,
    dynamic: bool,
    array_regs: Vec<i32>,
    element_slots: i32,
    index: i32,
    components: Vec<i32>,
    global: bool,
    declaration: i32,
    symbol: Option<usize>,
    positions: Vec<i32>,
}

impl Place {
    fn new() -> Place {
        Place {
            ty: Type::default(),
            regs: Vec::new(),
            dynamic: false,
            array_regs: Vec::new(),
            element_slots: 0,
            index: -1,
            components: Vec::new(),
            global: false,
            declaration: -1,
            symbol: None,
            positions: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum SymKind {
    #[default]
    Variable,
    Values,
    HostValue,
    Sampler,
    Output,
    Input,
}

#[derive(Clone, Debug)]
struct Symbol {
    kind: SymKind,
    ty: Type,
    regs: Vec<i32>,
    immutable: bool,
    global: bool,
    is_const: bool,
    konst: Vec<u32>,
    uniform: bool,
    host: Vec<i32>,
    sampler: i32,
    declaration: i32,
    /// A statement's registers it took over, given back when its scope ends.
    owned: Vec<i32>,
    /// The branches and loops around its declaration.
    depth: i32,
    /// An out or inout parameter: the caller reads it after the call.
    goes_out: bool,
}

impl Symbol {
    fn new() -> Symbol {
        Symbol {
            kind: SymKind::Variable,
            ty: Type::default(),
            regs: Vec::new(),
            immutable: false,
            global: false,
            is_const: false,
            konst: Vec::new(),
            uniform: false,
            host: Vec::new(),
            sampler: -1,
            declaration: -1,
            owned: Vec::new(),
            depth: 0,
            goes_out: false,
        }
    }
}

#[derive(Clone)]
struct FunctionFrame {
    ty: Type,
    /// Registers for the returned value.
    result: Vec<i32>,
    /// A function whose only return is its last statement hands that value
    /// straight to the caller, its registers and all, instead of copying it.
    tail: bool,
    forwarded: bool,
    value: Val,
    /// A return node is written: from here on some lanes may have left, to
    /// come back after the call and read its out parameters and the globals.
    left: bool,
}

enum GlobalInit<'u> {
    /// `out vec4 result`, clear to start with every pixel.
    Clear(Vec<i32>),
    Variable { init: Option<&'u Expr>, regs: Vec<i32>, ty: Type, line: i32, name: String },
}

/// An argument as the call site worked it out: a value, or for a parameter
/// that is written (out, inout) the place it goes back to.
struct Argument {
    value: Val,
    place: Place,
    is_place: bool,
}

#[derive(Clone, Copy)]
struct Arg {
    reg: i32,
    is_const: bool,
    bits: u32,
    uniform: bool,
}

fn arg(v: &Val, slot: i32) -> Arg {
    let s = slot as usize;
    Arg { reg: v.regs[s], is_const: v.is_const, bits: if v.is_const { v.konst[s] } else { 0 }, uniform: v.uniform }
}

/// Joins scalars into one value of type t.
fn join(t: Type, parts: &[Val]) -> Val {
    let mut v = Val { ty: t, is_const: true, uniform: true, owns: true, immutable: true, ..Val::default() };
    for s in parts {
        v.regs.push(s.regs[0]);
        v.is_const = v.is_const && s.is_const;
        if s.is_const {
            v.konst.push(s.konst[0]);
        }
        v.uniform = v.uniform && s.uniform;
        v.owns = v.owns && s.owns;
        v.immutable = v.immutable && s.immutable;
        v.global = v.global || s.global; // a global can change under a parameter that shares it
    }
    if !v.is_const {
        v.konst.clear();
    }
    v
}

fn slot(v: &Val, i: i32) -> Val {
    let i = i as usize;
    Val {
        ty: v.ty.scalar_type(),
        regs: vec![v.regs[i]],
        is_const: v.is_const,
        konst: if v.is_const { vec![v.konst[i]] } else { Vec::new() },
        uniform: v.uniform,
        owns: false,
        immutable: v.immutable,
        global: v.global,
    }
}

fn distinct(regs: &[i32]) -> bool {
    let seen: BTreeSet<i32> = regs.iter().copied().collect();
    seen.len() == regs.len()
}

/// Whether `from` may be used where `to` is wanted without saying so: GLSL's
/// int and uint to float, and (as the card's compilers allow) int to uint.
fn implicitly(from: &Type, to: &Type) -> bool {
    if from == to {
        return true;
    }
    if from.rows != to.rows || from.cols != to.cols || from.array != to.array {
        return false;
    }
    if to.k == K::Float {
        return from.k == K::Int || from.k == K::UInt;
    }
    if to.k == K::UInt {
        return from.k == K::Int;
    }
    false
}

/// The kind two operands meet at: float if either is, uint over int.
fn meet(a: K, b: K) -> K {
    if a == K::Float || b == K::Float {
        return K::Float;
    }
    if a == K::UInt || b == K::UInt {
        return K::UInt;
    }
    a
}

fn swizzle(field: &str, t: &Type, line: i32) -> R<Vec<i32>> {
    if t.array != 0 || t.matrix() {
        return fail(line, format!(".{} on a {}", field, t.name()));
    }
    if field.is_empty() || field.len() > 4 {
        return fail(line, format!("a bad swizzle .{field}"));
    }
    for set in ["xyzw", "rgba", "stpq"] {
        let mut picked = Vec::new();
        let mut ok = true;
        for c in field.bytes() {
            match set.bytes().position(|s| s == c) {
                None => {
                    ok = false;
                    break;
                }
                Some(k) => {
                    if k as i32 >= t.rows {
                        return fail(line, format!(".{} reaches past a {}", field, t.name()));
                    }
                    picked.push(k as i32);
                }
            }
        }
        if ok {
            return Ok(picked);
        }
    }
    fail(line, format!("a bad swizzle .{field}"))
}

fn contains_return(s: Option<&Stmt>) -> bool {
    let Some(s) = s else { return false };
    if s.kind == SK::Return {
        return true;
    }
    if s.children.iter().any(|c| contains_return(Some(c))) {
        return true;
    }
    contains_return(s.then_s.as_deref())
        || contains_return(s.else_s.as_deref())
        || contains_return(s.body.as_deref())
        || contains_return(s.init.as_deref())
}

fn count_instructions(blocks: &[Block], b: u32) -> i32 {
    let mut n = 0;
    for node in &blocks[b as usize].nodes {
        n += node.code.len() as i32;
        for child in [node.a, node.b, node.c] {
            if child != Node::NONE {
                n += count_instructions(blocks, child);
            }
        }
    }
    n
}

fn need_expr(e: &Option<Box<Expr>>) -> &Expr {
    // The parser always gives these statements their expression.
    static NOTHING: Expr = Expr {
        kind: EK::Bool,
        line: 0,
        op: String::new(),
        ty: TypeSpec { name: String::new(), array_size: 0, size_expr: None },
        f: 0.0,
        i: 0,
        args: Vec::new(),
        depth: 1,
    };
    e.as_deref().unwrap_or(&NOTHING)
}

pub struct Compiler<'u> {
    u: &'u Unit,
    p: Program,
    current: u32,
    next: i32,
    free_regs: Vec<i32>,
    pinned: BTreeSet<i32>,
    symbols: Vec<Symbol>,
    /// Name to symbol, innermost scope last.
    scopes: Vec<BTreeMap<String, usize>>,
    functions: BTreeMap<String, Vec<usize>>,
    global_inits: Vec<GlobalInit<'u>>,
    loops: Vec<i32>,
    frames: Vec<FunctionFrame>,
    call_stack: Vec<usize>,
    constant_regs: BTreeMap<u32, i32>,
    /// Declarations written after they are declared.
    written: BTreeSet<i32>,
    /// Function name to the positions taking out or inout.
    out_params: BTreeMap<String, Vec<bool>>,
    host_cache: BTreeMap<i32, Vec<i32>>,
    /// values[] constant index to register.
    value_cache: BTreeMap<i32, i32>,
    /// Temporaries made by the statements under way.
    statement_temps: Vec<Vec<i32>>,
    /// How many branches and loop blocks the code being written is inside.
    depth: i32,
    pure_functions: BTreeMap<usize, bool>,
    emitted: usize,
}

impl<'u> Compiler<'u> {
    pub fn new(u: &'u Unit) -> Compiler<'u> {
        Compiler {
            u,
            p: Program::default(),
            current: 0,
            next: 0,
            free_regs: Vec::new(),
            pinned: BTreeSet::new(),
            symbols: Vec::new(),
            scopes: Vec::new(),
            functions: BTreeMap::new(),
            global_inits: Vec::new(),
            loops: Vec::new(),
            frames: Vec::new(),
            call_stack: Vec::new(),
            constant_regs: BTreeMap::new(),
            written: BTreeSet::new(),
            out_params: BTreeMap::new(),
            host_cache: BTreeMap::new(),
            value_cache: BTreeMap::new(),
            statement_temps: Vec::new(),
            depth: 0,
            pure_functions: BTreeMap::new(),
            emitted: 0,
        }
    }

    pub fn compile(mut self, entry: &[u8]) -> R<Program> {
        self.p.serial = next_serial();
        self.p.blocks.push(Block::default());
        self.current = 0;
        let u = self.u;
        for (i, f) in u.functions.iter().enumerate() {
            self.functions.entry(f.name.clone()).or_default().push(i);
        }
        self.mark_writes();
        self.scopes.push(BTreeMap::new());
        // gl_FragCoord: registers 0..3, set for every B pixels.
        let regs = vec![self.next, self.next + 1, self.next + 2, self.next + 3];
        self.next += 4;
        let s = Symbol { kind: SymKind::Input, ty: vector_of(K::Float, 4), regs, immutable: true, ..Symbol::new() };
        self.set_symbol(0, "gl_FragCoord", s);
        self.declare_globals()?;
        let entry_name = String::from_utf8_lossy(entry).into_owned();
        let Some(found) = self.functions.get(&entry_name).cloned() else {
            return fail(1, [b"no function called ".as_slice(), entry].concat());
        };
        let mut chosen = None;
        for &c in &found {
            if u.functions[c].body.is_some() && u.functions[c].params.is_empty() {
                chosen = Some(c);
            }
        }
        let Some(fi) = chosen else {
            return fail(u.functions[found[0]].line, [entry, b" must take nothing".as_slice()].concat());
        };
        let f = &u.functions[fi];
        let result_type = self.type_of(&f.result, f.line)?;
        if entry == b"main" {
            if result_type != K_VOID {
                return fail(f.line, "main must return void");
            }
            let out = self.scopes[0].get("result").copied();
            match out {
                Some(s) if self.symbols[s].kind == SymKind::Output => {
                    for k in 0..4 {
                        self.p.result[k] = self.symbols[s].regs[k];
                    }
                }
                _ => return fail(f.line, "main writes no 'out vec4 result'"),
            }
            self.p.is_main = true;
        } else if !result_type.scalar() {
            return fail(f.line, [entry, b" must return a bool, int, uint or float".as_slice()].concat());
        }
        // Global variables are set up for every pixel, before the entry runs.
        let inits = std::mem::take(&mut self.global_inits);
        for init in &inits {
            self.global_init(init)?;
        }
        let returned = self.call(fi, Vec::new(), f.line)?;
        if !self.p.is_main {
            self.p.value = returned.regs.first().copied().unwrap_or(-1);
            self.p.value_kind = returned.ty.k;
            // Kept: the value must outlive the call it came from.
            self.pinned.insert(self.p.value);
        }
        self.p.regs = self.next;
        self.p.instructions = self.p.prologue.len() as i32 + count_instructions(&self.p.blocks, 0);
        self.grown(f.line)?;
        Ok(self.p)
    }

    /// Fails a shader that has grown past what is kept for one.
    fn grown(&self, line: i32) -> R<()> {
        if self.emitted > MOST_INSTRUCTIONS {
            return fail(line, "a shader of more than four million instructions with its calls written out");
        }
        if self.next > MOST_REGISTERS {
            return fail(line, "a shader needing more than 1,048,576 registers");
        }
        if self.p.lists.len() > MOST_LISTED {
            return fail(line, "a shader picking from more than sixteen million places at run time");
        }
        Ok(())
    }

    // ---- what is written where -------------------------------------------------

    fn mark_writes(&mut self) {
        let u = self.u;
        for f in &u.functions {
            for i in 0..f.params.len() {
                let positions = self.out_params.entry(f.name.clone()).or_default();
                if positions.len() < f.params.len() {
                    positions.resize(f.params.len(), false);
                }
                if f.params[i].qualifier != Qualifier::In {
                    positions[i] = true;
                }
            }
        }
        let mut names: Vec<BTreeMap<String, i32>> = vec![BTreeMap::new()];
        for g in &u.globals {
            for d in &g.decl.decls {
                if let Some(last) = names.last_mut() {
                    last.insert(d.name.clone(), d.id);
                }
            }
        }
        for f in &u.functions {
            let Some(body) = f.body.as_deref() else { continue };
            let mut scope = BTreeMap::new();
            for prm in &f.params {
                if !prm.name.is_empty() {
                    scope.insert(prm.name.clone(), prm.id);
                }
            }
            names.push(scope);
            self.walk_statement(Some(body), &mut names);
            names.pop();
        }
    }
    fn lookup_name(names: &[BTreeMap<String, i32>], n: &str) -> i32 {
        for scope in names.iter().rev() {
            if let Some(&id) = scope.get(n) {
                return id;
            }
        }
        -1
    }
    fn mark_target(&mut self, e: &Expr, names: &[BTreeMap<String, i32>]) {
        let mut e = e;
        while e.kind == EK::Index || e.kind == EK::Field {
            if e.kind == EK::Index {
                self.walk_expr(e.args.get(1), names);
            }
            e = &e.args[0];
        }
        if e.kind == EK::Name {
            let id = Self::lookup_name(names, &e.op);
            if id >= 0 {
                self.written.insert(id);
            }
        }
    }
    fn walk_expr(&mut self, e: Option<&Expr>, names: &[BTreeMap<String, i32>]) {
        let Some(e) = e else { return };
        if e.kind == EK::Assign {
            self.mark_target(&e.args[0], names);
        }
        if e.kind == EK::PostInc || e.kind == EK::PostDec || (e.kind == EK::Unary && (e.op == "++" || e.op == "--")) {
            self.mark_target(&e.args[0], names);
        }
        if e.kind == EK::Call {
            if let Some(outs) = self.out_params.get(&e.op).cloned() {
                for i in 0..e.args.len().min(outs.len()) {
                    if outs[i] {
                        self.mark_target(&e.args[i], names);
                    }
                }
            }
            if e.op == "modf" && e.args.len() == 2 {
                self.mark_target(&e.args[1], names);
            }
        }
        for a in &e.args {
            self.walk_expr(Some(a), names);
        }
    }
    fn walk_statement(&mut self, s: Option<&Stmt>, names: &mut Vec<BTreeMap<String, i32>>) {
        let Some(s) = s else { return };
        match s.kind {
            SK::Block => {
                names.push(BTreeMap::new());
                for c in &s.children {
                    self.walk_statement(Some(c), names);
                }
                names.pop();
            }
            SK::Decl => {
                for d in &s.decls {
                    self.walk_expr(d.init.as_deref(), names);
                    self.walk_expr(d.size_expr.as_deref(), names);
                    if let Some(last) = names.last_mut() {
                        last.insert(d.name.clone(), d.id);
                    }
                }
            }
            SK::For => {
                names.push(BTreeMap::new());
                self.walk_statement(s.init.as_deref(), names);
                self.walk_expr(s.cond.as_deref(), names);
                self.walk_expr(s.step.as_deref(), names);
                self.walk_statement(s.body.as_deref(), names);
                names.pop();
            }
            _ => {
                self.walk_expr(s.expr.as_deref(), names);
                self.walk_expr(s.cond.as_deref(), names);
                self.walk_expr(s.step.as_deref(), names);
                self.walk_statement(s.init.as_deref(), names);
                self.walk_statement(s.then_s.as_deref(), names);
                self.walk_statement(s.else_s.as_deref(), names);
                self.walk_statement(s.body.as_deref(), names);
            }
        }
    }

    // ---- registers ----------------------------------------------------------------

    fn fresh(&mut self) -> i32 {
        let r = match self.free_regs.pop() {
            Some(r) => r,
            None => {
                self.next += 1;
                self.next - 1
            }
        };
        if let Some(last) = self.statement_temps.last_mut() {
            last.push(r);
        }
        r
    }
    /// Never given back: uniform values, variables that live on.
    fn keep(&mut self) -> i32 {
        self.next += 1;
        self.next - 1
    }
    fn contiguous(&mut self, n: i32) -> Vec<i32> {
        (0..n).map(|_| self.keep()).collect()
    }
    /// Not a temporary: lives to the end of its scope.
    fn fresh_variable(&mut self) -> i32 {
        match self.free_regs.pop() {
            Some(r) => r,
            None => {
                self.next += 1;
                self.next - 1
            }
        }
    }
    fn temps_open(&mut self) {
        self.statement_temps.push(Vec::new());
    }
    fn temps_close(&mut self) {
        if let Some(made) = self.statement_temps.pop() {
            for r in made {
                if !self.pinned.contains(&r) {
                    self.free_regs.push(r);
                }
            }
        }
    }
    fn pin(&mut self, regs: &[i32]) {
        self.pinned.extend(regs.iter().copied());
    }
    /// A value's fresh registers, taken over by a variable that is only ever
    /// that value: no longer the statement's to free when it ends, but the
    /// variable's. Each register once, however many slots share it.
    fn adopt(&mut self, v: &Val) -> Vec<i32> {
        let mut taken = Vec::new();
        if !v.owns {
            return taken;
        }
        for &r in &v.regs {
            if taken.contains(&r) {
                continue;
            }
            for list in &mut self.statement_temps {
                if let Some(at) = list.iter().position(|&x| x == r) {
                    list.remove(at);
                    taken.push(r);
                    break;
                }
            }
        }
        taken
    }

    fn constant_reg(&mut self, bits: u32) -> i32 {
        if let Some(&r) = self.constant_regs.get(&bits) {
            return r;
        }
        let r = self.keep();
        self.constant_regs.insert(bits, r);
        self.p.constants.push((r, bits));
        r
    }
    fn constant(&mut self, t: Type, bits: &[u32]) -> Val {
        let mut v = Val { ty: t, is_const: true, konst: bits.to_vec(), uniform: true, immutable: true, ..Val::default() };
        for &b in bits {
            let r = self.constant_reg(b);
            v.regs.push(r);
        }
        v
    }
    fn const_float(&mut self, f: f32) -> Val {
        self.constant(K_FLOAT, &[fbits(f)])
    }
    fn const_int(&mut self, i: i32) -> Val {
        self.constant(K_INT, &[i as u32])
    }

    // ---- emitting -------------------------------------------------------------------

    fn code(&mut self) -> &mut Vec<Ins> {
        let block = &mut self.p.blocks[self.current as usize];
        if block.nodes.last().map_or(true, |n| n.t != NT::Code) {
            block.nodes.push(Node::new(NT::Code));
        }
        let last = block.nodes.len() - 1;
        &mut block.nodes[last].code
    }
    fn emit(&mut self, op: Op, d: i32, a: i32, b: i32, c: i32, e: i32) {
        self.emitted += 1;
        self.code().push(Ins { op, d, a, b, c, e });
    }
    fn emit_prologue(&mut self, op: Op, d: i32, a: i32, b: i32, c: i32, e: i32) {
        self.emitted += 1;
        self.p.prologue.push(Ins { op, d, a, b, c, e });
    }
    fn push_node(&mut self, n: Node) {
        self.p.blocks[self.current as usize].nodes.push(n);
    }
    fn new_block(&mut self) -> u32 {
        self.p.blocks.push(Block::default());
        (self.p.blocks.len() - 1) as u32
    }

    /// One instruction producing one number: folded when its inputs are
    /// constants, worked out once per run when they are uniform.
    fn one(&mut self, op: Op, kind: K, args: &[Arg]) -> Val {
        let all_const = args.iter().all(|a| a.is_const);
        let all_uniform = args.iter().all(|a| a.uniform);
        let field = |k: usize, f: fn(&Arg) -> u32| args.get(k).map_or(0, f);
        if all_const {
            let r = fold_lane(op, field(0, |a| a.bits), field(1, |a| a.bits), field(2, |a| a.bits));
            return self.constant(scalar_of(kind), &[r]);
        }
        let d = if all_uniform { self.keep() } else { self.fresh() };
        let (a, b, c) = (field(0, |a| a.reg as u32) as i32, field(1, |a| a.reg as u32) as i32, field(2, |a| a.reg as u32) as i32);
        if all_uniform {
            self.emit_prologue(op, d, a, b, c, 0);
        } else {
            self.emit(op, d, a, b, c, 0);
        }
        Val { ty: scalar_of(kind), regs: vec![d], uniform: all_uniform, owns: !all_uniform, immutable: all_uniform, ..Val::default() }
    }

    // ---- conversions --------------------------------------------------------------

    fn convert_scalar(&mut self, s: &Val, to: K) -> Val {
        let from = s.ty.k;
        if from == to {
            return s.clone();
        }
        let op = if to == K::Float {
            if from == K::UInt {
                Op::U2F
            } else {
                Op::I2F // int, and bool 0/1
            }
        } else if to == K::Int {
            if from == K::Float {
                Op::F2I
            } else {
                Op::MOV // uint/bool -> int: the bits
            }
        } else if to == K::UInt {
            if from == K::Float {
                Op::F2U
            } else {
                Op::MOV
            }
        } else if from == K::Float {
            Op::F2B
        } else {
            Op::I2B
        };
        if op == Op::MOV {
            let mut r = s.clone();
            r.ty.k = to;
            return r;
        }
        self.one(op, to, &[arg(s, 0)])
    }
    fn convert(&mut self, v: &Val, to: K) -> Val {
        if v.ty.k == to {
            return v.clone();
        }
        let mut parts = Vec::new();
        for i in 0..v.ty.cells() {
            let s = slot(v, i);
            parts.push(self.convert_scalar(&s, to));
        }
        join(v.ty.with_kind(to), &parts)
    }
    fn coerce(&mut self, v: &Val, to: Type, line: i32, what: &str) -> R<Val> {
        if v.ty == to {
            return Ok(v.clone());
        }
        if !implicitly(&v.ty, &to) {
            return fail(line, format!("cannot use a {} as a {} {}", v.ty.name(), to.name(), what));
        }
        Ok(self.convert(v, to.k))
    }

    // ---- variables ----------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<usize> {
        self.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }
    /// `scopes[scope][name] = sym`: the symbol there takes the new value.
    fn set_symbol(&mut self, scope: usize, name: &str, sym: Symbol) {
        if let Some(&at) = self.scopes[scope].get(name) {
            self.symbols[at] = sym;
            return;
        }
        self.symbols.push(sym);
        let at = self.symbols.len() - 1;
        self.scopes[scope].insert(name.to_string(), at);
    }
    fn set_symbol_last(&mut self, name: &str, sym: Symbol) {
        let last = self.scopes.len() - 1;
        self.set_symbol(last, name, sym);
    }
    fn type_of(&mut self, spec: &'u TypeSpec, line: i32) -> R<Type> {
        let mut t = type_from_name(&spec.name, line)?;
        if spec.array_size > 0 {
            t.array = self.array_size_of(spec.size_expr.as_deref(), line)?;
        } else if spec.array_size < 0 {
            t.array = -1;
        }
        Ok(t)
    }
    fn array_size_of(&mut self, e: Option<&'u Expr>, line: i32) -> R<i32> {
        let Some(e) = e else { return fail(line, "an array without a size") };
        self.temps_open();
        let v = self.expression(e, false)?;
        if !v.is_const || !v.ty.scalar() || !v.ty.integer() {
            return fail(line, "an array size must be a constant whole number");
        }
        let n = v.konst[0] as i32;
        if n <= 0 || n > 65536 {
            return fail(line, "an array size must be between 1 and 65536");
        }
        self.temps_close();
        Ok(n)
    }

    fn declare_globals(&mut self) -> R<()> {
        let u = self.u;
        for g in &u.globals {
            let s = &g.decl;
            for d in &s.decls {
                let mut t = self.type_of(&s.ty, d.line)?;
                if d.array_size > 0 {
                    t.array = self.array_size_of(d.size_expr.as_deref(), d.line)?;
                }
                if d.array_size < 0 {
                    t.array = -1;
                }
                if g.storage == Storage::Uniform {
                    self.declare_uniform(&d.name, t, d.line)?;
                    continue;
                }
                if g.storage == Storage::In {
                    return fail(d.line, format!("an input other than gl_FragCoord: {}", d.name));
                }
                if g.storage == Storage::Out {
                    if d.name != "result" || t != vector_of(K::Float, 4) {
                        return fail(d.line, "the only output is 'out vec4 result'");
                    }
                    let regs = self.contiguous(4);
                    let sym = Symbol { kind: SymKind::Output, ty: t, regs: regs.clone(), global: true, ..Symbol::new() };
                    self.set_symbol(0, &d.name, sym);
                    // Clear to start with, every pixel: a main that writes nothing leaves nothing.
                    self.global_inits.push(GlobalInit::Clear(regs));
                    continue;
                }
                if t.k == K::Sampler {
                    return fail(d.line, "a sampler must be a uniform");
                }
                self.declare_global_variable(d, t, g.storage == Storage::Const)?;
            }
        }
        Ok(())
    }
    fn declare_uniform(&mut self, name: &str, t: Type, line: i32) -> R<()> {
        let mut s = Symbol { uniform: true, immutable: true, global: true, ..Symbol::new() };
        if name == "values" {
            if t.k != K::Float || t.rows != 1 || t.cols != 1 || t.array <= 0 {
                return fail(line, "values must be 'uniform float values[256]'");
            }
            s.kind = SymKind::Values;
            s.ty = t;
        } else if name == "src" || name == "wavyOriginalTexture" {
            if t.k != K::Sampler {
                return fail(line, format!("{name} must be a sampler2D"));
            }
            s.kind = SymKind::Sampler;
            s.ty = t;
            s.sampler = if name == "src" { 0 } else { 1 };
        } else {
            let host: Option<(Type, Vec<i32>)> = match name {
                "sourceSize" => Some((vector_of(K::Float, 2), vec![H_SOURCE_W, H_SOURCE_H])),
                "processingDepth" => Some((K_INT, vec![H_DEPTH])),
                "wavySeconds" => Some((K_FLOAT, vec![H_SECONDS])),
                "wavyFrame" => Some((K_FLOAT, vec![H_FRAME])),
                "wavyScale" => Some((K_FLOAT, vec![H_SCALE])),
                "wavyBox" => Some((vector_of(K::Float, 4), vec![H_BOX0, H_BOX1, H_BOX2, H_BOX3])),
                "wavyPass" => Some((K_INT, vec![H_PASS])),
                "wavyPasses" => Some((K_INT, vec![H_PASSES])),
                _ => None,
            };
            let Some((wanted, reads)) = host else {
                return fail(line, format!("the uniform {name} is not one Wavy-Flo provides"));
            };
            if wanted != t {
                return fail(line, format!("the uniform {} must be a {}", name, wanted.name()));
            }
            s.kind = SymKind::HostValue;
            s.ty = t;
            s.host = reads;
        }
        self.set_symbol(0, name, s);
        Ok(())
    }
    fn declare_global_variable(&mut self, d: &'u Declarator, t: Type, is_const: bool) -> R<()> {
        let mut t = t;
        let mut s = Symbol { kind: SymKind::Variable, global: true, declaration: d.id, is_const, ..Symbol::new() };
        if let Some(init) = d.init.as_deref() {
            // Constant initializers are worked out here; the others for every pixel.
            self.temps_open();
            let mut v = self.expression(init, false)?;
            if t.array < 0 {
                t.array = v.ty.array;
            }
            v = self.coerce(&v, t, d.line, &format!("to start {}", d.name))?;
            if v.is_const && (is_const || !self.written.contains(&d.id)) {
                s.ty = t;
                s.regs = v.regs.clone();
                s.is_const = true;
                s.konst = v.konst.clone();
                s.immutable = true;
                s.uniform = true;
                self.set_symbol(0, &d.name, s);
                self.temps_close();
                return Ok(());
            }
            if v.uniform && !self.written.contains(&d.id) {
                self.pin(&v.regs);
                s.ty = t;
                s.regs = v.regs.clone();
                s.immutable = true;
                s.uniform = true;
                self.set_symbol(0, &d.name, s);
                self.temps_close();
                return Ok(());
            }
            self.temps_close();
        } else if t.array < 0 {
            return fail(d.line, format!("{} has no size", d.name));
        }
        s.ty = t;
        s.regs = self.contiguous(t.cells());
        let regs = s.regs.clone();
        self.set_symbol(0, &d.name, s);
        self.global_inits.push(GlobalInit::Variable { init: d.init.as_deref(), regs, ty: t, line: d.line, name: d.name.clone() });
        Ok(())
    }
    fn global_init(&mut self, init: &GlobalInit<'u>) -> R<()> {
        match init {
            GlobalInit::Clear(regs) => {
                for &r in regs {
                    let zero = self.constant_reg(0);
                    self.emit(Op::MOV, r, zero, 0, 0, 0);
                }
            }
            GlobalInit::Variable { init, regs, ty, line, name } => {
                self.temps_open();
                if let Some(e) = init {
                    let v = self.expression(e, false)?;
                    let v = self.coerce(&v, *ty, *line, &format!("to start {name}"))?;
                    for k in 0..regs.len() {
                        self.emit(Op::MOV, regs[k], v.regs[k], 0, 0, 0);
                    }
                } else {
                    for &r in regs {
                        let zero = self.constant_reg(0);
                        self.emit(Op::MOV, r, zero, 0, 0, 0);
                    }
                }
                self.temps_close();
            }
        }
        Ok(())
    }

    // ---- statements -----------------------------------------------------------------

    fn statement(&mut self, s: Option<&'u Stmt>) -> R<()> {
        let Some(s) = s else { return Ok(()) };
        self.grown(s.line)?;
        match s.kind {
            SK::Empty => Ok(()),
            SK::Block => {
                self.scopes.push(BTreeMap::new());
                let n = s.children.len();
                for k in 0..n {
                    // "if (c) return a; return b;" with nothing to change on either side
                    // is one return of a choice: no branch for the lanes to split over.
                    if k + 1 < n && self.return_choice(&s.children[k], &s.children[k + 1])? {
                        break;
                    }
                    self.statement(Some(&s.children[k]))?;
                }
                self.release_scope();
                Ok(())
            }
            SK::Decl => self.declaration(s),
            SK::ExprS => {
                self.temps_open();
                self.expression(need_expr(&s.expr), true)?;
                self.temps_close();
                Ok(())
            }
            SK::If => self.if_statement(s),
            SK::For | SK::While | SK::Do => self.loop_statement(s),
            SK::Break | SK::Continue => {
                let Some(&number) = self.loops.last() else {
                    let word = if s.kind == SK::Break { "break" } else { "continue" };
                    return fail(s.line, format!("{word} outside a loop"));
                };
                let mut n = Node::new(if s.kind == SK::Break { NT::Break } else { NT::Continue });
                n.loop_ = number;
                self.push_node(n);
                Ok(())
            }
            SK::Return => {
                let Some(frame) = self.frames.last() else { return fail(s.line, "return outside a function") };
                let ty = frame.ty;
                if let Some(e) = s.expr.as_deref() {
                    if ty == K_VOID {
                        return fail(s.line, "a void function returning a value");
                    }
                    self.temps_open();
                    let v = self.expression(e, false)?;
                    let v = self.coerce(&v, ty, s.line, "as the value returned")?;
                    self.return_value(&v);
                    self.temps_close();
                } else if ty != K_VOID {
                    return fail(s.line, format!("return without a value in a function returning {}", ty.name()));
                }
                // A function's last statement needs no node to leave it by.
                if !self.frames.last().is_some_and(|f| f.tail) {
                    self.push_node(Node::new(NT::Return));
                    if let Some(f) = self.frames.last_mut() {
                        f.left = true;
                    }
                }
                Ok(())
            }
            SK::Discard => {
                self.push_node(Node::new(NT::Discard));
                Ok(())
            }
            // (The parser gives the processor none.)
            SK::Switch | SK::Case => fail(s.line, "switch is not supported: use if and else"),
        }
    }
    /// `first` an if without else returning a value, `second` a return: the
    /// pair return_choice() compiles as one return. Gives first's return.
    fn return_pair(&mut self, first: &'u Stmt, second: &'u Stmt) -> Option<&'u Stmt> {
        if first.kind != SK::If || first.else_s.is_some() || second.kind != SK::Return || second.expr.is_none() {
            return None;
        }
        let mut t = first.then_s.as_deref();
        while let Some(x) = t {
            if x.kind == SK::Block && x.children.len() == 1 {
                t = Some(&x.children[0]);
            } else {
                break;
            }
        }
        let t = t?;
        if t.kind != SK::Return || t.expr.is_none() {
            return None;
        }
        if !self.pure(first.expr.as_deref()) || !self.pure(t.expr.as_deref()) || !self.pure(second.expr.as_deref()) {
            return None;
        }
        // Both sides are worked out for every lane: only when both are cheap.
        if self.cost(t.expr.as_deref()) > 16 || self.cost(second.expr.as_deref()) > 16 {
            return None;
        }
        Some(t)
    }
    /// Roughly how much working out an expression takes.
    fn cost(&self, e: Option<&Expr>) -> i32 {
        let Some(e) = e else { return 0 };
        if e.kind == EK::Call && self.functions.contains_key(&e.op) {
            return 1000;
        }
        1 + e.args.iter().map(|a| self.cost(Some(a))).sum::<i32>()
    }
    /// "if (c) return a; return b;" compiled as one return of c ? a : b, when
    /// working out all three changes nothing. False, compiling nothing, otherwise.
    fn return_choice(&mut self, first: &'u Stmt, second: &'u Stmt) -> R<bool> {
        if self.frames.is_empty() {
            return Ok(false);
        }
        let Some(then) = self.return_pair(first, second) else { return Ok(false) };
        let ty = self.frames.last().map_or(K_VOID, |f| f.ty);
        if ty == K_VOID || ty.array != 0 {
            return Ok(false);
        }
        self.temps_open();
        let c = self.condition(need_expr(&first.expr))?;
        if c.is_const {
            let taken = if c.konst[0] != 0 { then } else { second };
            let v = self.expression(need_expr(&taken.expr), false)?;
            let v = self.coerce(&v, ty, taken.line, "as the value returned")?;
            self.return_value(&v);
        } else {
            let a = self.expression(need_expr(&then.expr), false)?;
            let a = self.coerce(&a, ty, then.line, "as the value returned")?;
            let b = self.expression(need_expr(&second.expr), false)?;
            let b = self.coerce(&b, ty, second.line, "as the value returned")?;
            let mut parts = Vec::new();
            for k in 0..ty.cells() {
                parts.push(self.one(Op::SEL, ty.k, &[arg(&c, 0), arg(&a, k), arg(&b, k)]));
            }
            let v = join(ty, &parts);
            self.return_value(&v);
        }
        if !self.frames.last().is_some_and(|f| f.tail) {
            self.push_node(Node::new(NT::Return));
            if let Some(f) = self.frames.last_mut() {
                f.left = true;
            }
        }
        self.temps_close();
        Ok(true)
    }
    /// Whether a function's only way out is its last statement (or the pair
    /// return_choice() makes one return of).
    fn tail_only(&mut self, f: &'u Function) -> bool {
        let Some(body) = f.body.as_deref() else { return false };
        if body.kind != SK::Block || body.children.is_empty() {
            return false;
        }
        let c = &body.children;
        let last = &c[c.len() - 1];
        if last.kind != SK::Return || last.expr.is_none() {
            return false;
        }
        let mut before = c.len() - 1;
        if before >= 1 && self.return_pair(&c[before - 1], last).is_some() {
            before -= 1;
        }
        !c[..before].iter().any(|s| contains_return(Some(s)))
    }
    /// The value a function returns: handed over as it is from a tail return
    /// when nothing will write or free its registers before the caller reads
    /// them, otherwise copied into the function's result registers.
    fn return_value(&mut self, v: &Val) {
        let Some(f) = self.frames.last() else { return };
        if f.tail && (v.is_const || v.uniform || (v.owns && distinct(&v.regs))) {
            self.adopt(v); // the caller's from here: not freed with the return statement
            if let Some(f) = self.frames.last_mut() {
                f.forwarded = true;
                f.value = v.clone();
            }
            return;
        }
        if f.result.is_empty() {
            let ty = f.ty;
            let result = if ty.array != 0 { self.contiguous(ty.cells()) } else { (0..ty.cells()).map(|_| self.keep()).collect() };
            if let Some(f) = self.frames.last_mut() {
                f.result = result;
            }
        }
        let result = self.frames.last().map(|f| f.result.clone()).unwrap_or_default();
        for k in 0..result.len() {
            self.emit(Op::STORE, result[k], v.regs[k], 0, 0, 0);
        }
    }

    fn release_scope(&mut self) {
        let Some(scope) = self.scopes.pop() else { return };
        for &at in scope.values() {
            let sym = &self.symbols[at];
            self.free_regs.extend(sym.owned.iter().copied());
            if sym.kind != SymKind::Variable || sym.global || sym.immutable {
                continue;
            }
            if sym.ty.array != 0 {
                continue; // arrays are contiguous blocks, kept
            }
            for &r in &sym.regs {
                if !self.pinned.contains(&r) {
                    self.free_regs.push(r);
                }
            }
        }
    }

    fn declaration(&mut self, s: &'u Stmt) -> R<()> {
        for d in &s.decls {
            let mut t = self.type_of(&s.ty, d.line)?;
            if d.array_size > 0 {
                if t.array != 0 {
                    return fail(d.line, "an array of arrays");
                }
                t.array = self.array_size_of(d.size_expr.as_deref(), d.line)?;
            } else if d.array_size < 0 {
                t.array = -1;
            }
            if t.k == K::Sampler {
                return fail(d.line, "a sampler can only be one of the host's uniforms");
            }
            if t.k == K::Void {
                return fail(d.line, "a variable cannot be void");
            }
            if self.scopes.last().is_some_and(|sc| sc.contains_key(&d.name)) {
                return fail(d.line, format!("{} is declared twice", d.name));
            }
            let mut sym = Symbol { kind: SymKind::Variable, declaration: d.id, depth: self.depth, is_const: s.is_const, ..Symbol::new() };
            let never_written = !self.written.contains(&d.id);
            if let Some(init) = d.init.as_deref() {
                self.temps_open();
                let mut v = self.expression(init, false)?;
                if t.array < 0 {
                    t.array = v.ty.array;
                }
                v = self.coerce(&v, t, d.line, &format!("to start {}", d.name))?;
                if s.is_const && !never_written {
                    return fail(d.line, format!("the constant {} is written", d.name));
                }
                if never_written && (v.is_const || v.uniform || v.owns || v.immutable) {
                    // Only ever this value: the variable is its registers.
                    sym.ty = t;
                    sym.regs = v.regs.clone();
                    sym.is_const = v.is_const;
                    sym.konst = v.konst.clone();
                    sym.uniform = v.uniform;
                    sym.immutable = true;
                    sym.owned = self.adopt(&v);
                    self.set_symbol_last(&d.name, sym);
                    self.temps_close();
                    continue;
                }
                sym.ty = t;
                if t.array == 0 && v.owns && distinct(&v.regs) {
                    // A fresh value, written again later: its registers become the variable.
                    self.adopt(&v);
                    sym.regs = v.regs.clone();
                    self.set_symbol_last(&d.name, sym);
                    self.temps_close();
                    continue;
                }
                sym.regs = if t.array != 0 { self.contiguous(t.cells()) } else { Vec::new() };
                if t.array == 0 {
                    for _ in 0..t.cells() {
                        let r = self.fresh_variable();
                        sym.regs.push(r);
                    }
                }
                // A new variable: whatever lanes are not running cannot read it, so
                // it is filled whole, not under the mask.
                for k in 0..t.cells() as usize {
                    self.emit(Op::MOV, sym.regs[k], v.regs[k], 0, 0, 0);
                }
                self.set_symbol_last(&d.name, sym);
                self.temps_close();
                continue;
            }
            if t.array < 0 {
                return fail(d.line, format!("{} has no size", d.name));
            }
            sym.ty = t;
            if t.array != 0 {
                sym.regs = self.contiguous(t.cells());
            } else {
                for _ in 0..t.cells() {
                    let r = self.fresh_variable();
                    sym.regs.push(r);
                }
            }
            // Declared without a value: zero, so a lane never reads what another left.
            for k in 0..sym.regs.len() {
                let zero = self.constant_reg(0);
                self.emit(Op::MOV, sym.regs[k], zero, 0, 0, 0);
            }
            self.set_symbol_last(&d.name, sym);
        }
        Ok(())
    }

    fn condition(&mut self, e: &'u Expr) -> R<Val> {
        let c = self.expression(e, false)?;
        if c.ty != K_BOOL {
            return fail(e.line, format!("a condition must be a bool, not a {}", c.ty.name()));
        }
        Ok(c)
    }

    fn if_statement(&mut self, s: &'u Stmt) -> R<()> {
        // The condition's registers are the statement's until both branches are
        // done: the node reads them when it runs, after the branches are written.
        self.temps_open();
        let c = self.condition(need_expr(&s.expr))?;
        if c.is_const {
            // Known now: only that branch exists.
            if c.konst[0] != 0 {
                self.branch(s.then_s.as_deref())?;
            } else if s.else_s.is_some() {
                self.branch(s.else_s.as_deref())?;
            }
            self.temps_close();
            return Ok(());
        }
        let a = self.new_block();
        let b = self.new_block();
        let mut n = Node::new(NT::If);
        n.cond = c.regs[0];
        n.a = a;
        n.b = b;
        self.push_node(n);
        let outer = self.current;
        self.depth += 1;
        self.current = a;
        self.branch(s.then_s.as_deref())?;
        self.current = b;
        if s.else_s.is_some() {
            self.branch(s.else_s.as_deref())?;
        }
        self.current = outer;
        self.depth -= 1;
        self.temps_close();
        Ok(())
    }
    fn branch(&mut self, s: Option<&'u Stmt>) -> R<()> {
        self.scopes.push(BTreeMap::new());
        self.statement(s)?;
        self.release_scope();
        Ok(())
    }

    fn loop_statement(&mut self, s: &'u Stmt) -> R<()> {
        self.scopes.push(BTreeMap::new());
        if s.kind == SK::For && s.init.is_some() {
            self.statement(s.init.as_deref())?;
        }
        let number = self.p.loops;
        self.p.loops += 1;
        let (cond_block, body, step) = (self.new_block(), self.new_block(), self.new_block());
        let mut n = Node::new(NT::Loop);
        n.loop_ = number;
        n.cond_first = s.kind != SK::Do;
        n.a = cond_block;
        n.b = body;
        n.c = step;
        self.push_node(n);
        let outer = self.current;
        let placed = self.p.blocks[outer as usize].nodes.len() - 1;
        let cond_expr = if s.kind == SK::For { s.cond.as_deref() } else { s.expr.as_deref() };
        // The loop's blocks run turn after turn, some lanes stopping early: deeper.
        self.depth += 1;
        self.current = cond_block;
        if let Some(ce) = cond_expr {
            // Read by the loop as soon as its block has run, before anything else
            // can reuse the register: no copy of it is needed.
            self.temps_open();
            let r = self.condition(ce)?.regs[0];
            self.p.blocks[outer as usize].nodes[placed].cond_reg = r;
            self.temps_close();
        }
        self.loops.push(number);
        self.current = body;
        self.branch(s.body.as_deref())?;
        self.loops.pop();
        self.current = step;
        if s.kind == SK::For {
            if let Some(st) = s.step.as_deref() {
                self.temps_open();
                self.expression(st, true)?;
                self.temps_close();
            }
        }
        self.current = outer;
        self.release_scope();
        self.depth -= 1;
        Ok(())
    }

    // ---- calls ----------------------------------------------------------------------

    fn resolve(&mut self, name: &str, args: &[Val], line: i32) -> R<Option<usize>> {
        let Some(candidates) = self.functions.get(name).cloned() else { return Ok(None) };
        let u = self.u;
        let mut exact: Option<usize> = None;
        let mut loose: Option<usize> = None;
        for &ci in &candidates {
            let c = &u.functions[ci];
            if c.params.len() != args.len() {
                continue;
            }
            let (mut same, mut possible) = (true, true);
            for i in 0..args.len() {
                let want = self.type_of(&c.params[i].ty, line)?;
                if want != args[i].ty {
                    same = false;
                }
                let out = c.params[i].qualifier != Qualifier::In;
                if !(want == args[i].ty || (!out && implicitly(&args[i].ty, &want))) {
                    possible = false;
                }
            }
            if same {
                if c.body.is_none() && exact.is_some() {
                    continue;
                }
                if exact.is_none() || c.body.is_some() {
                    exact = Some(ci);
                }
            } else if possible && (loose.is_none() || loose.is_some_and(|l| u.functions[l].name != c.name) || c.body.is_some()) {
                loose = Some(ci);
            }
        }
        if let Some(ex) = exact {
            let e = &u.functions[ex];
            if e.body.is_none() {
                // A prototype: the definition with the same parameter types.
                for &ci in &candidates {
                    let c = &u.functions[ci];
                    if c.body.is_some() && c.params.len() == e.params.len() {
                        let mut same = true;
                        for i in 0..args.len() {
                            if same {
                                let x = self.type_of(&c.params[i].ty, line)?;
                                let y = self.type_of(&e.params[i].ty, line)?;
                                same = x == y;
                            }
                        }
                        if same {
                            return Ok(Some(ci));
                        }
                    }
                }
                return fail(line, format!("{name} is declared but never defined"));
            }
            return Ok(Some(ex));
        }
        if loose.is_some() {
            return Ok(loose);
        }
        let given = args.iter().map(|a| a.ty.name()).collect::<Vec<_>>().join(", ");
        fail(line, format!("no {name} takes ({given})"))
    }

    fn call(&mut self, fi: usize, mut args: Vec<Argument>, line: i32) -> R<Val> {
        let u = self.u;
        let f = &u.functions[fi];
        if self.call_stack.contains(&fi) {
            return fail(line, format!("{} calls itself: GLSL has no recursion", f.name));
        }
        if self.call_stack.len() > 64 {
            return fail(line, "calls nested too deep");
        }
        if args.len() != f.params.len() {
            return fail(line, format!("{} takes {} argument(s)", f.name, f.params.len()));
        }
        let result_type = self.type_of(&f.result, f.line)?;
        let mut values: Vec<Val> = vec![Val::default(); f.params.len()];
        for i in 0..f.params.len() {
            let prm = &f.params[i];
            let want = self.type_of(&prm.ty, line)?;
            let which = format!("argument {} of {}", i + 1, f.name);
            if prm.qualifier == Qualifier::In {
                if args[i].is_place {
                    let place = args[i].place.clone();
                    args[i].value = self.read(&place); // another overload writes it; this one only reads
                }
                values[i] = self.coerce(&args[i].value.clone(), want, line, &format!("as {which}"))?;
            } else {
                if !args[i].is_place {
                    return fail(line, format!("{which} must be a variable: it is written"));
                }
                if args[i].place.ty != want {
                    return fail(line, format!("{} must be a {}", which, want.name()));
                }
                if prm.qualifier == Qualifier::InOut {
                    let place = args[i].place.clone();
                    values[i] = self.read(&place);
                }
            }
        }
        let any_out = f.params.iter().any(|p| p.qualifier != Qualifier::In);
        self.scopes.push(BTreeMap::new());
        for i in 0..f.params.len() {
            let prm = &f.params[i];
            if prm.name.is_empty() {
                continue;
            }
            let want = self.type_of(&prm.ty, line)?;
            let mut s = Symbol { kind: SymKind::Variable, ty: want, declaration: prm.id, depth: self.depth, ..Symbol::new() };
            s.goes_out = prm.qualifier != Qualifier::In;
            let never_written = !self.written.contains(&prm.id);
            let v = values[i].clone();
            // A parameter the body never writes can be the argument's own registers.
            if prm.qualifier == Qualifier::In
                && never_written
                && (v.is_const || v.uniform || v.owns || v.immutable || (!v.global && !any_out))
            {
                s.regs = v.regs.clone();
                s.is_const = v.is_const;
                s.konst = v.konst.clone();
                s.uniform = v.uniform;
                s.immutable = true;
                s.owned = self.adopt(&v);
            } else if prm.qualifier == Qualifier::In && want.array == 0 && v.owns && distinct(&v.regs) {
                // A fresh argument the body writes: its registers become the parameter.
                self.adopt(&v);
                s.regs = v.regs.clone();
            } else {
                s.regs = if want.array != 0 { self.contiguous(want.cells()) } else { Vec::new() };
                if want.array == 0 {
                    for _ in 0..want.cells() {
                        let r = self.fresh_variable();
                        s.regs.push(r);
                    }
                }
                if prm.qualifier != Qualifier::Out {
                    for k in 0..want.cells() as usize {
                        self.emit(Op::MOV, s.regs[k], v.regs[k], 0, 0, 0);
                    }
                } else {
                    for k in 0..s.regs.len() {
                        let zero = self.constant_reg(0);
                        self.emit(Op::MOV, s.regs[k], zero, 0, 0, 0);
                    }
                }
            }
            self.set_symbol_last(&prm.name, s);
        }
        let tail = result_type != K_VOID && self.tail_only(f);
        let mut frame = FunctionFrame { ty: result_type, result: Vec::new(), tail, forwarded: false, value: Val::default(), left: false };
        if result_type != K_VOID && !frame.tail {
            // Returned from more than one place: one set of registers they all
            // store to, clear to start with for a lane that falls off the end.
            frame.result =
                if result_type.array != 0 { self.contiguous(result_type.cells()) } else { (0..result_type.cells()).map(|_| self.keep()).collect() };
            for k in 0..frame.result.len() {
                let zero = self.constant_reg(0);
                self.emit(Op::MOV, frame.result[k], zero, 0, 0, 0);
            }
        }
        // The body in a node of its own: lanes that return leave it, and all
        // come back together after it.
        let body = self.new_block();
        let mut n = Node::new(NT::Call);
        n.a = body;
        self.push_node(n);
        let outer = self.current;
        self.current = body;
        self.frames.push(frame);
        self.call_stack.push(fi);
        let saved_loops = std::mem::take(&mut self.loops);
        // A new set of temporaries for the body: its statements make and free their own.
        let saved_temps = std::mem::take(&mut self.statement_temps);
        self.statement(f.body.as_deref())?;
        self.statement_temps = saved_temps;
        self.loops = saved_loops;
        self.call_stack.pop();
        let done = self.frames.pop().unwrap_or(FunctionFrame {
            ty: result_type,
            result: Vec::new(),
            tail: false,
            forwarded: false,
            value: Val::default(),
            left: false,
        });
        self.current = outer;
        // Out and inout arguments go back to where they came from.
        for i in 0..f.params.len() {
            if f.params[i].qualifier == Qualifier::In || f.params[i].name.is_empty() {
                continue;
            }
            let Some(&at) = self.scopes.last().and_then(|sc| sc.get(&f.params[i].name)) else { continue };
            let v = Val { ty: self.symbols[at].ty, regs: self.symbols[at].regs.clone(), ..Val::default() };
            let mut place = args[i].place.clone();
            self.write(&mut place, &v, false);
        }
        self.release_scope();
        if done.forwarded {
            // The tail return's own value. What it owns is freed with the
            // statement that called it, as a copy would have been.
            let r = done.value;
            if r.owns {
                if let Some(last) = self.statement_temps.last_mut() {
                    let set: BTreeSet<i32> = r.regs.iter().copied().collect();
                    last.extend(set);
                }
            }
            return Ok(r);
        }
        let r = Val { ty: result_type, regs: done.result, owns: true, ..Val::default() };
        if !r.regs.is_empty() {
            // Free with the statement that called it.
            if let Some(last) = self.statement_temps.last_mut() {
                last.extend(r.regs.iter().copied());
            }
        }
        Ok(r)
    }

    // ---- places ---------------------------------------------------------------------

    fn place(&mut self, e: &'u Expr) -> R<Place> {
        match e.kind {
            EK::Name => {
                let Some(si) = self.lookup(&e.op) else { return fail(e.line, format!("unknown name {}", e.op)) };
                let s = &self.symbols[si];
                if s.kind == SymKind::Output {
                    let mut pl = Place::new();
                    pl.ty = s.ty;
                    pl.regs = s.regs.clone();
                    pl.global = true;
                    return Ok(pl);
                }
                if s.kind != SymKind::Variable {
                    return fail(e.line, format!("{} cannot be assigned", e.op));
                }
                if s.is_const || s.immutable {
                    if s.is_const {
                        return fail(e.line, format!("the constant {} cannot be assigned", e.op));
                    }
                    return fail(e.line, format!("{} cannot be assigned here", e.op));
                }
                let mut pl = Place::new();
                pl.ty = s.ty;
                pl.regs = s.regs.clone();
                pl.global = s.global;
                pl.declaration = s.declaration;
                pl.symbol = Some(si);
                pl.positions = (0..s.ty.cells()).collect();
                Ok(pl)
            }
            EK::Index => {
                let base = self.place(&e.args[0])?;
                if base.dynamic {
                    return fail(e.line, "an element of an element picked at run time");
                }
                let index = self.expression(&e.args[1], false)?;
                if !index.ty.scalar() || !index.ty.integer() {
                    return fail(e.line, "an index must be an int or a uint");
                }
                let t = base.ty;
                let (element_type, count, span) = if t.array != 0 {
                    (t.element_type(), t.array, t.element())
                } else if t.matrix() {
                    (t.column(), t.cols, t.rows)
                } else if t.vector() {
                    (t.scalar_type(), t.rows, 1)
                } else {
                    return fail(e.line, "only arrays, vectors and matrices can be indexed");
                };
                if index.is_const {
                    let i = index.konst[0] as i32;
                    if i < 0 || i >= count {
                        return fail(e.line, format!("index {} is outside 0..{}", i, count - 1));
                    }
                    let mut pl = Place::new();
                    pl.ty = element_type;
                    pl.global = base.global;
                    pl.declaration = base.declaration;
                    pl.symbol = base.symbol;
                    for k in 0..span {
                        let at = (i * span + k) as usize;
                        pl.regs.push(base.regs[at]);
                        if base.symbol.is_some() {
                            pl.positions.push(base.positions[at]);
                        }
                    }
                    return Ok(pl);
                }
                let mut pl = Place::new();
                pl.ty = element_type;
                pl.dynamic = true;
                pl.array_regs = base.regs.clone();
                pl.element_slots = span;
                pl.index = self.convert(&index, K::Int).regs[0];
                pl.components = (0..span).collect();
                pl.global = base.global;
                pl.declaration = base.declaration;
                Ok(pl)
            }
            EK::Field => {
                let base = self.place(&e.args[0])?;
                let picked = swizzle(&e.op, &base.ty, e.line)?;
                let unique: BTreeSet<i32> = picked.iter().copied().collect();
                if unique.len() != picked.len() {
                    return fail(e.line, format!("a swizzle written to may not repeat a component: {}", e.op));
                }
                let mut pl = base.clone();
                pl.ty = if picked.len() == 1 { base.ty.scalar_type() } else { vector_of(base.ty.k, picked.len() as i32) };
                if base.dynamic {
                    pl.components = picked.iter().map(|&k| base.components[k as usize]).collect();
                } else {
                    pl.regs.clear();
                    pl.positions.clear();
                    for &k in &picked {
                        pl.regs.push(base.regs[k as usize]);
                        if base.symbol.is_some() {
                            pl.positions.push(base.positions[k as usize]);
                        }
                    }
                }
                Ok(pl)
            }
            _ => fail(e.line, "this cannot be assigned to"),
        }
    }
    fn read(&mut self, pl: &Place) -> Val {
        if !pl.dynamic {
            return Val { ty: pl.ty, regs: pl.regs.clone(), global: pl.global, ..Val::default() };
        }
        let mut parts = Vec::new();
        for &comp in &pl.components {
            let list = self.p.lists.len() as i32;
            let count = pl.array_regs.len() as i32 / pl.element_slots;
            for i in 0..count {
                self.p.lists.push(pl.array_regs[(i * pl.element_slots + comp) as usize]);
            }
            let d = self.fresh();
            self.emit(Op::GATHER, d, pl.index, 0, count, list);
            parts.push(Val { ty: pl.ty.scalar_type(), owns: true, regs: vec![d], ..Val::default() });
        }
        let mut r = join(pl.ty, &parts);
        r.is_const = false;
        r.uniform = false;
        r.immutable = false;
        r
    }
    /// Whether lanes that left a function under way by a return come back
    /// after its call to read the variable: they read what it held when they
    /// left, so a value written since must not take its place for them.
    fn read_by_lanes_that_left(&self, s: &Symbol) -> bool {
        if s.goes_out {
            return self.frames.last().is_some_and(|f| f.left);
        }
        s.global && self.frames.iter().any(|f| f.left)
    }
    /// `whole`: a new variable's first value, not under the mask.
    fn write(&mut self, pl: &mut Place, v: &Val, whole: bool) {
        if let Some(si) = pl.symbol {
            let s = &self.symbols[si];
            if !pl.dynamic
                && !whole
                && s.kind == SymKind::Variable
                && !s.immutable
                && s.ty.array == 0
                && s.depth == self.depth
                && !self.read_by_lanes_that_left(s)
                && v.owns
                && distinct(&v.regs)
                && pl.positions.len() == v.regs.len()
            {
                // At its own depth: the variable takes the value's fresh registers,
                // and the ones it had are free -- what read them has been written already.
                self.adopt(v);
                for k in 0..pl.positions.len() {
                    let at = pl.positions[k] as usize;
                    let old = self.symbols[si].regs[at];
                    if !self.pinned.contains(&old) {
                        self.free_regs.push(old);
                    }
                    self.symbols[si].regs[at] = v.regs[k];
                    pl.regs[k] = v.regs[k]; // read back from where it now is
                }
                return;
            }
        }
        if !pl.dynamic {
            for k in 0..pl.regs.len() {
                self.emit(if whole { Op::MOV } else { Op::STORE }, pl.regs[k], v.regs[k], 0, 0, 0);
            }
            return;
        }
        let count = pl.array_regs.len() as i32 / pl.element_slots;
        for k in 0..pl.components.len() {
            let list = self.p.lists.len() as i32;
            for i in 0..count {
                self.p.lists.push(pl.array_regs[(i * pl.element_slots + pl.components[k]) as usize]);
            }
            self.emit(Op::SCATTER, 0, pl.index, v.regs[k], count, list);
        }
    }

    // ---- expressions --------------------------------------------------------------------

    fn expression(&mut self, e: &'u Expr, discarded: bool) -> R<Val> {
        self.grown(e.line)?;
        match e.kind {
            EK::Int => Ok(self.constant(K_INT, &[e.i as u32])),
            EK::UInt => Ok(self.constant(K_UINT, &[e.i as u32])),
            EK::Float => Ok(self.const_float(e.f as f32)),
            EK::Bool => Ok(self.constant(K_BOOL, &[u32::from(e.i != 0)])),
            EK::Name => self.name(e),
            EK::Binary => self.binary(e),
            EK::Unary => self.unary(e),
            EK::Assign => self.assign(e, discarded),
            EK::Ternary => self.ternary(e),
            EK::Call => self.call_expr(e),
            EK::Construct => self.construct(e),
            EK::Index => self.indexed(e),
            EK::Field => self.field(e),
            EK::PostInc => self.increment(e, 1, true),
            EK::PostDec => self.increment(e, -1, true),
            EK::Comma => {
                self.expression(&e.args[0], true)?;
                self.expression(&e.args[1], false)
            }
            EK::Length => {
                let v = self.expression(&e.args[0], false)?;
                if v.ty.array != 0 {
                    return Ok(self.const_int(v.ty.array));
                }
                if v.ty.matrix() {
                    return Ok(self.const_int(v.ty.cols));
                }
                if v.ty.vector() {
                    return Ok(self.const_int(v.ty.rows));
                }
                fail(e.line, ".length() of something that is not an array")
            }
        }
    }

    fn name(&mut self, e: &'u Expr) -> R<Val> {
        let Some(si) = self.lookup(&e.op) else { return fail(e.line, format!("unknown name {}", e.op)) };
        let s = &self.symbols[si];
        match s.kind {
            SymKind::Variable | SymKind::Input | SymKind::Output => Ok(Val {
                ty: s.ty,
                regs: s.regs.clone(),
                is_const: s.is_const && !s.konst.is_empty(),
                konst: s.konst.clone(),
                uniform: s.uniform,
                owns: false,
                immutable: s.immutable,
                global: s.global,
            }),
            SymKind::HostValue => {
                let (ty, host) = (s.ty, s.host.clone());
                let mut parts = Vec::new();
                for h in host {
                    parts.push(self.host_value(h));
                }
                Ok(join(ty, &parts))
            }
            SymKind::Values => fail(e.line, "values must be indexed: values[0]"),
            SymKind::Sampler => fail(e.line, format!("{} can only be passed to texelFetch, texture or textureSize", e.op)),
        }
    }
    fn host_value(&mut self, which: i32) -> Val {
        let ty = if which == H_DEPTH || which == H_PASS || which == H_PASSES { K_INT } else { K_FLOAT };
        let mut v = Val { ty, uniform: true, immutable: true, ..Val::default() };
        if let Some(r) = self.host_cache.get(&which) {
            v.regs = r.clone();
            return v;
        }
        let r = self.keep();
        self.emit_prologue(Op::HOST, r, which, 0, 0, 0);
        self.host_cache.insert(which, vec![r]);
        v.regs = vec![r];
        v
    }

    fn indexed(&mut self, e: &'u Expr) -> R<Val> {
        // values[i]: the host's sliders.
        if e.args[0].kind == EK::Name {
            if let Some(si) = self.lookup(&e.args[0].op) {
                if self.symbols[si].kind == SymKind::Values {
                    let array = self.symbols[si].ty.array;
                    let i = self.expression(&e.args[1], false)?;
                    if !i.ty.scalar() || !i.ty.integer() {
                        return fail(e.line, "an index must be an int or a uint");
                    }
                    if i.is_const {
                        let k = i.konst[0] as i32;
                        if k < 0 || k >= array {
                            return fail(e.line, format!("values[{k}] is outside the 256 values"));
                        }
                        let r = match self.value_cache.get(&k) {
                            Some(&r) => r,
                            None => {
                                let r = self.keep();
                                self.emit_prologue(Op::UVALUE, r, k, 0, 0, 0);
                                self.value_cache.insert(k, r);
                                r
                            }
                        };
                        return Ok(Val { ty: K_FLOAT, regs: vec![r], uniform: true, immutable: true, ..Val::default() });
                    }
                    let i = self.convert(&i, K::Int);
                    let d = if i.uniform { self.keep() } else { self.fresh() };
                    if i.uniform {
                        self.emit_prologue(Op::UGATHER, d, i.regs[0], array, 0, 0);
                    } else {
                        self.emit(Op::UGATHER, d, i.regs[0], array, 0, 0);
                    }
                    return Ok(Val { ty: K_FLOAT, regs: vec![d], uniform: i.uniform, immutable: i.uniform, owns: !i.uniform, ..Val::default() });
                }
            }
        }
        let base = self.expression(&e.args[0], false)?;
        let i = self.expression(&e.args[1], false)?;
        if !i.ty.scalar() || !i.ty.integer() {
            return fail(e.line, "an index must be an int or a uint");
        }
        let t = base.ty;
        let (element_type, count, span) = if t.array != 0 {
            (t.element_type(), t.array, t.element())
        } else if t.matrix() {
            (t.column(), t.cols, t.rows)
        } else if t.vector() {
            (t.scalar_type(), t.rows, 1)
        } else {
            return fail(e.line, "only arrays, vectors and matrices can be indexed");
        };
        if i.is_const {
            let k = i.konst[0] as i32;
            if k < 0 || k >= count {
                return fail(e.line, format!("index {} is outside 0..{}", k, count - 1));
            }
            let parts: Vec<Val> = (0..span).map(|s| slot(&base, k * span + s)).collect();
            let mut r = join(element_type, &parts);
            r.owns = false;
            r.global = base.global;
            return Ok(r);
        }
        let i = self.convert(&i, K::Int);
        let mut parts = Vec::new();
        for s in 0..span {
            let list = self.p.lists.len() as i32;
            for k in 0..count {
                self.p.lists.push(base.regs[(k * span + s) as usize]);
            }
            let uniform = base.uniform && i.uniform;
            let d = if uniform { self.keep() } else { self.fresh() };
            if uniform {
                self.emit_prologue(Op::GATHER, d, i.regs[0], 0, count, list);
            } else {
                self.emit(Op::GATHER, d, i.regs[0], 0, count, list);
            }
            parts.push(Val { ty: element_type.scalar_type(), regs: vec![d], uniform, immutable: uniform, owns: !uniform, ..Val::default() });
        }
        Ok(join(element_type, &parts))
    }

    fn field(&mut self, e: &'u Expr) -> R<Val> {
        let base = self.expression(&e.args[0], false)?;
        if base.ty.scalar() {
            // A scalar's .x (or .xx): the card's compilers take it.
            let mut parts = Vec::new();
            for c in e.op.bytes() {
                if c != b'x' && c != b'r' && c != b's' {
                    return fail(e.line, format!("a bad swizzle .{}", e.op));
                }
                parts.push(base.clone());
            }
            if parts.len() == 1 {
                return Ok(base);
            }
            return Ok(join(vector_of(base.ty.k, parts.len() as i32), &parts));
        }
        let picked = swizzle(&e.op, &base.ty, e.line)?;
        let parts: Vec<Val> = picked.iter().map(|&k| slot(&base, k)).collect();
        if parts.len() == 1 {
            let mut r = parts[0].clone();
            r.global = base.global;
            return Ok(r);
        }
        let mut r = join(vector_of(base.ty.k, parts.len() as i32), &parts);
        r.owns = false;
        r.global = base.global;
        Ok(r)
    }

    // ---- operators ------------------------------------------------------------------

    fn arithmetic(&mut self, op: &str, a: Val, b: Val, line: i32) -> R<Val> {
        if !a.ty.numeric() || !b.ty.numeric() {
            return fail(line, format!("'{}' needs numbers, not {} and {}", op, a.ty.name(), b.ty.name()));
        }
        if a.ty.array != 0 || b.ty.array != 0 {
            return fail(line, format!("'{op}' on an array"));
        }
        let k = meet(a.ty.k, b.ty.k);
        if op == "%" && k == K::Float {
            return fail(line, "'%' takes whole numbers: use mod() for floats");
        }
        let a = self.convert(&a, k);
        let b = self.convert(&b, k);
        // Linear algebra.
        if op == "*" && (a.ty.matrix() || b.ty.matrix()) && !(a.ty.scalar() || b.ty.scalar()) {
            return self.multiply_matrix(&a, &b, line);
        }
        let result = if a.ty.scalar() {
            b.ty
        } else if b.ty.scalar() || a.ty == b.ty {
            a.ty
        } else {
            return fail(line, format!("'{}' between a {} and a {}", op, a.ty.name(), b.ty.name()));
        };
        let o = match op {
            "+" => {
                if k == K::Float {
                    Op::FADD
                } else {
                    Op::IADD
                }
            }
            "-" => {
                if k == K::Float {
                    Op::FSUB
                } else {
                    Op::ISUB
                }
            }
            "*" => {
                if k == K::Float {
                    Op::FMUL
                } else {
                    Op::IMUL
                }
            }
            "/" => {
                if k == K::Float {
                    Op::FDIV
                } else if k == K::UInt {
                    Op::UDIV
                } else {
                    Op::IDIV
                }
            }
            _ => {
                if k == K::UInt {
                    Op::UMOD
                } else {
                    Op::IMOD
                }
            }
        };
        let mut parts = Vec::new();
        for i in 0..result.cells() {
            let x = slot(&a, if a.ty.scalar() { 0 } else { i });
            let y = slot(&b, if b.ty.scalar() { 0 } else { i });
            parts.push(self.one(o, k, &[arg(&x, 0), arg(&y, 0)]));
        }
        Ok(join(result, &parts))
    }
    fn dot_of(&mut self, xs: &[Val], ys: &[Val]) -> Val {
        let mut sum = self.one(Op::FMUL, K::Float, &[arg(&xs[0], 0), arg(&ys[0], 0)]);
        for i in 1..xs.len() {
            let prod = self.one(Op::FMUL, K::Float, &[arg(&xs[i], 0), arg(&ys[i], 0)]);
            sum = self.one(Op::FADD, K::Float, &[arg(&sum, 0), arg(&prod, 0)]);
        }
        sum
    }
    fn multiply_matrix(&mut self, a: &Val, b: &Val, line: i32) -> R<Val> {
        // m * v: a vector; v * m: a vector; m * m: a matrix. Column-major.
        let at = |m: &Val, col: i32, row: i32| slot(m, col * m.ty.rows + row);
        let refused = || format!("a {} times a {}", a.ty.name(), b.ty.name());
        if a.ty.matrix() && b.ty.vector() {
            if a.ty.cols != b.ty.rows {
                return fail(line, refused());
            }
            let mut parts = Vec::new();
            for r in 0..a.ty.rows {
                let xs: Vec<Val> = (0..a.ty.cols).map(|c| at(a, c, r)).collect();
                let ys: Vec<Val> = (0..a.ty.cols).map(|c| slot(b, c)).collect();
                parts.push(self.dot_of(&xs, &ys));
            }
            return Ok(join(vector_of(K::Float, a.ty.rows), &parts));
        }
        if a.ty.vector() && b.ty.matrix() {
            if a.ty.rows != b.ty.rows {
                return fail(line, refused());
            }
            let mut parts = Vec::new();
            for c in 0..b.ty.cols {
                let xs: Vec<Val> = (0..b.ty.rows).map(|r| slot(a, r)).collect();
                let ys: Vec<Val> = (0..b.ty.rows).map(|r| at(b, c, r)).collect();
                parts.push(self.dot_of(&xs, &ys));
            }
            return Ok(join(vector_of(K::Float, b.ty.cols), &parts));
        }
        if a.ty.matrix() && b.ty.matrix() {
            if a.ty.cols != b.ty.rows {
                return fail(line, refused());
            }
            let mut parts = Vec::new();
            for c in 0..b.ty.cols {
                for r in 0..a.ty.rows {
                    let xs: Vec<Val> = (0..a.ty.cols).map(|k| at(a, k, r)).collect();
                    let ys: Vec<Val> = (0..a.ty.cols).map(|k| at(b, c, k)).collect();
                    parts.push(self.dot_of(&xs, &ys));
                }
            }
            return Ok(join(Type { k: K::Float, rows: a.ty.rows, cols: b.ty.cols, array: 0 }, &parts));
        }
        fail(line, refused())
    }
    fn compare(&mut self, op: &str, a: Val, b: Val, line: i32) -> R<Val> {
        let (mut a, mut b) = (a, b);
        if op == "==" || op == "!=" {
            if a.ty != b.ty {
                if !(a.ty.numeric() && b.ty.numeric() && a.ty.rows == b.ty.rows && a.ty.cols == b.ty.cols && a.ty.array == 0 && b.ty.array == 0) {
                    return fail(line, format!("'{}' between a {} and a {}", op, a.ty.name(), b.ty.name()));
                }
                let k = meet(a.ty.k, b.ty.k);
                a = self.convert(&a, k);
                b = self.convert(&b, k);
            }
            let k = a.ty.k;
            let o = if k == K::Float {
                if op == "==" {
                    Op::FEQ
                } else {
                    Op::FNE
                }
            } else if op == "==" {
                Op::IEQ
            } else {
                Op::INE
            };
            let mut all = Val::default();
            for i in 0..a.ty.cells() {
                let c = self.one(o, K::Bool, &[arg(&a, i), arg(&b, i)]);
                if i == 0 {
                    all = c;
                } else {
                    all = self.one(if op == "==" { Op::IAND } else { Op::IOR }, K::Bool, &[arg(&all, 0), arg(&c, 0)]);
                }
            }
            return Ok(all);
        }
        if !a.ty.scalar() || !b.ty.scalar() || !a.ty.numeric() || !b.ty.numeric() {
            return fail(line, format!("'{op}' compares two numbers; for vectors use lessThan() and the like"));
        }
        let k = meet(a.ty.k, b.ty.k);
        a = self.convert(&a, k);
        b = self.convert(&b, k);
        let o = match (k, op) {
            (K::Float, "<") => Op::FLT,
            (K::Float, "<=") => Op::FLE,
            (K::Float, ">") => Op::FGT,
            (K::Float, _) => Op::FGE,
            (K::UInt, "<") => Op::ULT,
            (K::UInt, "<=") => Op::ULE,
            (K::UInt, ">") => Op::UGT,
            (K::UInt, _) => Op::UGE,
            (_, "<") => Op::ILT,
            (_, "<=") => Op::ILE,
            (_, ">") => Op::IGT,
            _ => Op::IGE,
        };
        Ok(self.one(o, K::Bool, &[arg(&a, 0), arg(&b, 0)]))
    }
    fn bitwise(&mut self, op: &str, a: Val, b: Val, line: i32) -> R<Val> {
        if !a.ty.integer() || !b.ty.integer() || a.ty.array != 0 || b.ty.array != 0 {
            return fail(line, format!("'{}' takes ints or uints, not {} and {}", op, a.ty.name(), b.ty.name()));
        }
        if op == "<<" || op == ">>" {
            // The result is the left one's type; the right may be int or uint.
            let result = a.ty;
            if a.ty.scalar() && !b.ty.scalar() {
                return fail(line, "a scalar shifted by a vector");
            }
            if !b.ty.scalar() && b.ty.cells() < result.cells() {
                // The C++ read past the end of the shorter one. Different on purpose.
                return fail(line, format!("a {} shifted by a {}", a.ty.name(), b.ty.name()));
            }
            let o = if op == "<<" {
                Op::ISHL
            } else if a.ty.k == K::UInt {
                Op::USHR
            } else {
                Op::ISHR
            };
            let mut parts = Vec::new();
            for i in 0..result.cells() {
                let mut y = slot(&b, if b.ty.scalar() { 0 } else { i });
                y.ty.k = K::Int;
                parts.push(self.one(o, a.ty.k, &[arg(&a, i), arg(&y, 0)]));
            }
            return Ok(join(result, &parts));
        }
        let k = meet(a.ty.k, b.ty.k);
        let a = self.convert(&a, k);
        let b = self.convert(&b, k);
        let result = if a.ty.scalar() {
            b.ty
        } else if b.ty.scalar() || a.ty == b.ty {
            a.ty
        } else {
            return fail(line, format!("'{}' between a {} and a {}", op, a.ty.name(), b.ty.name()));
        };
        let o = match op {
            "&" => Op::IAND,
            "|" => Op::IOR,
            _ => Op::IXOR,
        };
        let mut parts = Vec::new();
        for i in 0..result.cells() {
            parts.push(self.one(o, k, &[arg(&a, if a.ty.scalar() { 0 } else { i }), arg(&b, if b.ty.scalar() { 0 } else { i })]));
        }
        Ok(join(result, &parts))
    }
    /// Whether working out `e` changes nothing: it may then be worked out for
    /// lanes that do not need it, and && || ?: need no branch.
    fn pure(&mut self, e: Option<&'u Expr>) -> bool {
        let Some(e) = e else { return true };
        match e.kind {
            EK::Assign | EK::PostInc | EK::PostDec => return false,
            EK::Unary => {
                if e.op == "++" || e.op == "--" {
                    return false;
                }
            }
            EK::Call => {
                if e.op == "modf" {
                    return false;
                }
                if let Some(fs) = self.functions.get(&e.op).cloned() {
                    if self.out_params.get(&e.op).is_some_and(|o| o.iter().any(|&x| x)) {
                        return false;
                    }
                    for fi in fs {
                        if self.u.functions[fi].body.is_some() && !self.function_pure(fi) {
                            return false;
                        }
                    }
                }
            }
            _ => {}
        }
        for a in &e.args {
            if !self.pure(Some(a)) {
                return false;
            }
        }
        true
    }
    /// A function is pure when running it for a lane that did not need it
    /// changes nothing that lane can see.
    fn function_pure(&mut self, fi: usize) -> bool {
        if let Some(&known) = self.pure_functions.get(&fi) {
            return known;
        }
        self.pure_functions.insert(fi, false); // while it is being looked at
        let u = self.u;
        let f = &u.functions[fi];
        let mut locals: BTreeSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
        let mut ok = true;
        self.pure_statement(f.body.as_deref(), &mut locals, &mut ok);
        self.pure_functions.insert(fi, ok);
        ok
    }
    fn local(target: &Expr, locals: &BTreeSet<String>) -> bool {
        let mut t = target;
        while t.kind == EK::Index || t.kind == EK::Field {
            t = &t.args[0];
        }
        t.kind == EK::Name && locals.contains(&t.op)
    }
    fn pure_expression(&mut self, e: Option<&'u Expr>, locals: &BTreeSet<String>, ok: &mut bool) {
        let Some(e) = e else { return };
        if !*ok {
            return;
        }
        if e.kind == EK::Assign || e.kind == EK::PostInc || e.kind == EK::PostDec || (e.kind == EK::Unary && (e.op == "++" || e.op == "--")) {
            *ok = *ok && Self::local(&e.args[0], locals);
        }
        if e.kind == EK::Call {
            if e.op == "modf" && e.args.len() == 2 {
                *ok = *ok && Self::local(&e.args[1], locals);
            }
            if let Some(fs) = self.functions.get(&e.op).cloned() {
                for fi in fs {
                    if self.u.functions[fi].body.is_some() && !self.function_pure(fi) {
                        *ok = false;
                    }
                }
                if let Some(outs) = self.out_params.get(&e.op).cloned() {
                    for i in 0..e.args.len().min(outs.len()) {
                        if outs[i] {
                            *ok = *ok && Self::local(&e.args[i], locals);
                        }
                    }
                }
            }
        }
        for a in &e.args {
            self.pure_expression(Some(a), locals, ok);
        }
    }
    fn pure_statement(&mut self, s: Option<&'u Stmt>, locals: &mut BTreeSet<String>, ok: &mut bool) {
        let Some(s) = s else { return };
        if !*ok {
            return;
        }
        if s.kind == SK::Discard {
            *ok = false;
            return;
        }
        for d in &s.decls {
            self.pure_expression(d.init.as_deref(), locals, ok);
            locals.insert(d.name.clone());
        }
        for c in &s.children {
            self.pure_statement(Some(c), locals, ok);
        }
        self.pure_statement(s.init.as_deref(), locals, ok);
        self.pure_expression(s.expr.as_deref(), locals, ok);
        self.pure_expression(s.cond.as_deref(), locals, ok);
        self.pure_expression(s.step.as_deref(), locals, ok);
        self.pure_statement(s.then_s.as_deref(), locals, ok);
        self.pure_statement(s.else_s.as_deref(), locals, ok);
        self.pure_statement(s.body.as_deref(), locals, ok);
    }
    fn logical(&mut self, e: &'u Expr) -> R<Val> {
        let op = e.op.as_str();
        let refused = || format!("'{op}' takes bools");
        let a = self.expression(&e.args[0], false)?;
        if a.ty != K_BOOL {
            return fail(e.line, refused());
        }
        if op == "^^" {
            let b = self.expression(&e.args[1], false)?;
            if b.ty != K_BOOL {
                return fail(e.line, refused());
            }
            return Ok(self.one(Op::IXOR, K::Bool, &[arg(&a, 0), arg(&b, 0)]));
        }
        if a.is_const {
            // Decided by the left: the right is not even looked at.
            if op == "&&" && a.konst[0] == 0 {
                return Ok(a);
            }
            if op == "||" && a.konst[0] != 0 {
                return Ok(a);
            }
            let b = self.expression(&e.args[1], false)?;
            if b.ty != K_BOOL {
                return fail(e.line, refused());
            }
            return Ok(b);
        }
        if self.pure(Some(&e.args[1])) {
            let b = self.expression(&e.args[1], false)?;
            if b.ty != K_BOOL {
                return fail(e.line, refused());
            }
            return Ok(self.one(if op == "&&" { Op::IAND } else { Op::IOR }, K::Bool, &[arg(&a, 0), arg(&b, 0)]));
        }
        // The right side changes something: only the lanes that need it run it.
        let result = self.keep();
        self.emit(Op::MOV, result, a.regs[0], 0, 0, 0);
        let mut test = a.regs[0];
        if op == "||" {
            test = self.one(Op::BNOT, K::Bool, &[arg(&a, 0)]).regs[0];
        }
        let then = self.new_block();
        let other = self.new_block();
        let mut n = Node::new(NT::If);
        n.cond = test;
        n.a = then;
        n.b = other;
        self.push_node(n);
        let outer = self.current;
        self.current = then;
        self.depth += 1;
        let b = self.expression(&e.args[1], false)?;
        if b.ty != K_BOOL {
            return fail(e.line, refused());
        }
        self.emit(Op::STORE, result, b.regs[0], 0, 0, 0);
        self.depth -= 1;
        self.current = outer;
        Ok(Val { ty: K_BOOL, regs: vec![result], ..Val::default() })
    }
    fn binary(&mut self, e: &'u Expr) -> R<Val> {
        let op = e.op.as_str();
        if op == "&&" || op == "||" || op == "^^" {
            return self.logical(e);
        }
        let a = self.expression(&e.args[0], false)?;
        let b = self.expression(&e.args[1], false)?;
        match op {
            "+" | "-" | "*" | "/" | "%" => self.arithmetic(op, a, b, e.line),
            "<" | ">" | "<=" | ">=" | "==" | "!=" => self.compare(op, a, b, e.line),
            "&" | "|" | "^" | "<<" | ">>" => self.bitwise(op, a, b, e.line),
            _ => fail(e.line, format!("an unknown operator {op}")),
        }
    }
    fn unary(&mut self, e: &'u Expr) -> R<Val> {
        let op = e.op.as_str();
        if op == "++" || op == "--" {
            return self.increment(e, if op == "++" { 1 } else { -1 }, false);
        }
        let a = self.expression(&e.args[0], false)?;
        match op {
            "+" => {
                if !a.ty.numeric() {
                    return fail(e.line, format!("'+' on a {}", a.ty.name()));
                }
                Ok(a)
            }
            "-" => {
                if !a.ty.numeric() || a.ty.array != 0 {
                    return fail(e.line, format!("'-' on a {}", a.ty.name()));
                }
                let mut parts = Vec::new();
                for i in 0..a.ty.cells() {
                    parts.push(self.one(if a.ty.k == K::Float { Op::FNEG } else { Op::INEG }, a.ty.k, &[arg(&a, i)]));
                }
                Ok(join(a.ty, &parts))
            }
            "!" => {
                if a.ty != K_BOOL {
                    return fail(e.line, "'!' takes a bool");
                }
                Ok(self.one(Op::BNOT, K::Bool, &[arg(&a, 0)]))
            }
            "~" => {
                if !a.ty.integer() || a.ty.array != 0 {
                    return fail(e.line, "'~' takes ints or uints");
                }
                let mut parts = Vec::new();
                for i in 0..a.ty.cells() {
                    parts.push(self.one(Op::INOT, a.ty.k, &[arg(&a, i)]));
                }
                Ok(join(a.ty, &parts))
            }
            _ => fail(e.line, format!("an unknown operator {op}")),
        }
    }
    fn increment(&mut self, e: &'u Expr, by: i32, post: bool) -> R<Val> {
        let mut pl = self.place(&e.args[0])?;
        if !pl.ty.numeric() || pl.ty.array != 0 || pl.ty.matrix() {
            return fail(e.line, "++ and -- take numbers");
        }
        let before = self.read(&pl);
        // The old value, kept: the place is about to change.
        let mut kept = Vec::new();
        let mut parts = Vec::new();
        for i in 0..pl.ty.cells() {
            let s = slot(&before, i);
            if post {
                kept.push(self.one(Op::MOV, pl.ty.k, &[arg(&s, 0)]));
            }
            let step = if pl.ty.k == K::Float { self.const_float(by as f32) } else { self.constant(scalar_of(pl.ty.k), &[by as u32]) };
            parts.push(self.one(if pl.ty.k == K::Float { Op::FADD } else { Op::IADD }, pl.ty.k, &[arg(&s, 0), arg(&step, 0)]));
        }
        let after = join(pl.ty, &parts);
        self.write(&mut pl, &after, false);
        Ok(if post { join(pl.ty, &kept) } else { after })
    }
    fn assign(&mut self, e: &'u Expr, discarded: bool) -> R<Val> {
        let op = e.op.as_str();
        let mut pl = self.place(&e.args[0])?;
        let mut v = self.expression(&e.args[1], false)?;
        if op != "=" {
            let base = &op[..op.len() - 1];
            let now = self.read(&pl);
            v = if matches!(base, "+" | "-" | "*" | "/" | "%") { self.arithmetic(base, now, v, e.line)? } else { self.bitwise(base, now, v, e.line)? };
        }
        v = self.coerce(&v, pl.ty, e.line, "in an assignment")?;
        self.write(&mut pl, &v, false);
        if discarded {
            return Ok(Val::default()); // a statement of its own: nobody reads it back
        }
        Ok(self.read(&pl))
    }
    fn ternary(&mut self, e: &'u Expr) -> R<Val> {
        let c = self.condition(&e.args[0])?;
        if c.is_const {
            return self.expression(&e.args[if c.konst[0] != 0 { 1 } else { 2 }], false);
        }
        if self.pure(Some(&e.args[1])) && self.pure(Some(&e.args[2])) {
            let mut a = self.expression(&e.args[1], false)?;
            let mut b = self.expression(&e.args[2], false)?;
            self.unify(&mut a, &mut b, e.line)?;
            let mut parts = Vec::new();
            for i in 0..a.ty.cells() {
                parts.push(self.one(Op::SEL, a.ty.k, &[arg(&c, 0), arg(&a, i), arg(&b, i)]));
            }
            return Ok(join(a.ty, &parts));
        }
        // A side changes something: each lane runs only its own. The type first,
        // without emitting: both compiled into a scratch block, deeper, so that
        // no variable takes registers this code never fills.
        let t;
        {
            self.depth += 1;
            let scratch = self.new_block();
            let outer = self.current;
            self.current = scratch;
            let mut a = self.expression(&e.args[1], false)?;
            let mut b = self.expression(&e.args[2], false)?;
            self.unify(&mut a, &mut b, e.line)?;
            t = a.ty;
            self.current = outer;
            self.depth -= 1;
        }
        let result: Vec<i32> = if t.array != 0 { self.contiguous(t.cells()) } else { (0..t.cells()).map(|_| self.keep()).collect() };
        let (then, other) = (self.new_block(), self.new_block());
        let mut n = Node::new(NT::If);
        n.cond = c.regs[0];
        n.a = then;
        n.b = other;
        self.push_node(n);
        let outer = self.current;
        self.depth += 1;
        self.current = then;
        let v = self.expression(&e.args[1], false)?;
        let v = self.coerce(&v, t, e.line, "in ?:")?;
        for k in 0..t.cells() as usize {
            self.emit(Op::STORE, result[k], v.regs[k], 0, 0, 0);
        }
        self.current = other;
        let v = self.expression(&e.args[2], false)?;
        let v = self.coerce(&v, t, e.line, "in ?:")?;
        for k in 0..t.cells() as usize {
            self.emit(Op::STORE, result[k], v.regs[k], 0, 0, 0);
        }
        self.current = outer;
        self.depth -= 1;
        Ok(Val { ty: t, regs: result, ..Val::default() })
    }
    fn unify(&mut self, a: &mut Val, b: &mut Val, line: i32) -> R<()> {
        if a.ty == b.ty {
            return Ok(());
        }
        if implicitly(&a.ty, &b.ty) {
            *a = self.convert(a, b.ty.k);
        } else if implicitly(&b.ty, &a.ty) {
            *b = self.convert(b, a.ty.k);
        } else {
            return fail(line, format!("the two sides of ?: are a {} and a {}", a.ty.name(), b.ty.name()));
        }
        Ok(())
    }

    // ---- constructors -----------------------------------------------------------------

    fn construct(&mut self, e: &'u Expr) -> R<Val> {
        let mut t = type_from_name(&e.ty.name, e.line)?;
        let mut args = Vec::new();
        for a in &e.args {
            args.push(self.expression(a, false)?);
        }
        if e.ty.array_size != 0 {
            // float[3](...) and float[](...)
            let n = if e.ty.array_size < 0 { args.len() as i32 } else { self.array_size_of(e.ty.size_expr.as_deref(), e.line)? };
            if args.len() as i32 != n {
                return fail(e.line, format!("an array of {} given {} values", n, args.len()));
            }
            if n == 0 {
                // The C++ made an array of nothing that read past its end. Different on purpose.
                return fail(e.line, "an array of no values");
            }
            let element = t;
            let mut parts = Vec::new();
            for a in &args {
                let v = self.coerce(a, element, e.line, "in an array")?;
                for i in 0..v.ty.cells() {
                    parts.push(slot(&v, i));
                }
            }
            t.array = n;
            return Ok(join(t, &parts));
        }
        if t.k == K::Void || t.k == K::Sampler {
            return fail(e.line, format!("cannot make a {}", t.name()));
        }
        if args.is_empty() {
            return fail(e.line, format!("{}() needs something to make it from", t.name()));
        }
        if args.iter().any(|a| a.ty.array != 0) {
            return fail(e.line, format!("an array cannot make a {}", t.name()));
        }
        if t.matrix() {
            return self.construct_matrix(t, &args, e.line);
        }
        // Scalars and vectors: a single scalar fills every slot; otherwise the
        // arguments' slots in order.
        let mut scalars = Vec::new();
        if args.len() == 1 && args[0].ty.scalar() {
            let s = self.convert_scalar(&args[0], t.k);
            for _ in 0..t.cells() {
                scalars.push(s.clone());
            }
            return Ok(join(t, &scalars));
        }
        for a in &args {
            for i in 0..a.ty.cells() {
                scalars.push(slot(a, i));
            }
        }
        if (scalars.len() as i32) < t.cells() {
            return fail(e.line, format!("not enough values to make a {}", t.name()));
        }
        if scalars.len() as i32 > t.cells() && args.len() > 1 {
            // GLSL: every argument must be used; only a single larger one is cut down.
            let used: i32 = args[..args.len() - 1].iter().map(|a| a.ty.cells()).sum();
            if used >= t.cells() {
                return fail(e.line, format!("too many values to make a {}", t.name()));
            }
        }
        let mut parts = Vec::new();
        for i in 0..t.cells() as usize {
            parts.push(self.convert_scalar(&scalars[i], t.k));
        }
        Ok(join(t, &parts))
    }
    fn construct_matrix(&mut self, t: Type, args: &[Val], line: i32) -> R<Val> {
        let n = t.cols;
        let mut parts = Vec::new();
        if args.len() == 1 && args[0].ty.scalar() {
            let s = self.convert_scalar(&args[0], K::Float);
            let zero = self.const_float(0.0);
            for c in 0..n {
                for r in 0..n {
                    parts.push(if c == r { s.clone() } else { zero.clone() });
                }
            }
            return Ok(join(t, &parts));
        }
        if args.len() == 1 && args[0].ty.matrix() {
            let m = &args[0];
            for c in 0..n {
                for r in 0..n {
                    if c < m.ty.cols && r < m.ty.rows {
                        parts.push(slot(m, c * m.ty.rows + r));
                    } else {
                        parts.push(self.const_float(if c == r { 1.0 } else { 0.0 }));
                    }
                }
            }
            return Ok(join(t, &parts));
        }
        let mut scalars = Vec::new();
        for a in args {
            for i in 0..a.ty.cells() {
                let s = slot(a, i);
                scalars.push(self.convert_scalar(&s, K::Float));
            }
        }
        if scalars.len() as i32 != t.cells() {
            return fail(line, format!("{} needs {} values", t.name(), t.cells()));
        }
        Ok(join(t, &scalars))
    }

    // ---- calls --------------------------------------------------------------------

    fn call_expr(&mut self, e: &'u Expr) -> R<Val> {
        if !self.functions.contains_key(&e.op) {
            return self.builtin(e);
        }
        // Arguments are worked out left to right, each as the call site sees it
        // then: one written by a later argument (f(x, x += 1.)) is copied first.
        let mut all_pure = true;
        for a in &e.args {
            all_pure = all_pure && self.pure(Some(a));
        }
        let outs = self.out_params.get(&e.op).cloned();
        let mut args = Vec::new();
        let mut types = Vec::new();
        for (i, x) in e.args.iter().enumerate() {
            let mut a = Argument { value: Val::default(), place: Place::new(), is_place: false };
            if outs.as_ref().is_some_and(|o| i < o.len() && o[i]) {
                a.place = self.place(x)?;
                a.is_place = true;
                a.value.ty = a.place.ty;
            } else {
                a.value = self.expression(x, false)?;
                if !all_pure {
                    a.value = self.snapshot(&a.value);
                }
            }
            types.push(a.value.clone());
            args.push(a);
        }
        let Some(f) = self.resolve(&e.op, &types, e.line)? else {
            return fail(e.line, format!("unknown function {}", e.op));
        };
        self.call(f, args, e.line)
    }
    /// A copy of a value whose registers something may write before it is used.
    fn snapshot(&mut self, v: &Val) -> Val {
        if v.is_const || v.uniform || v.owns || v.immutable {
            return v.clone();
        }
        let mut parts = Vec::new();
        for i in 0..v.ty.cells() {
            parts.push(self.one(Op::MOV, v.ty.k, &[arg(v, i)]));
        }
        join(v.ty, &parts)
    }

    // ---- built-in functions ---------------------------------------------------------

    fn floats(&mut self, v: &Val, line: i32, f: &str) -> R<Val> {
        if !v.ty.numeric() || v.ty.array != 0 || v.ty.matrix() {
            return fail(line, format!("{} takes floats, not a {}", f, v.ty.name()));
        }
        Ok(self.convert(v, K::Float))
    }
    /// A function of one value, slot by slot.
    fn map1(&mut self, op: Op, a: &Val, result_kind: K) -> Val {
        let mut parts = Vec::new();
        for i in 0..a.ty.cells() {
            parts.push(self.one(op, result_kind, &[arg(a, i)]));
        }
        join(a.ty.with_kind(result_kind), &parts)
    }
    /// Of two: a scalar on either side goes with every slot of the other.
    fn map2(&mut self, op: Op, a: &Val, b: &Val, result_kind: K, line: i32, f: &str) -> R<Val> {
        let t = if a.ty == b.ty || b.ty.scalar() {
            a.ty
        } else if a.ty.scalar() {
            b.ty
        } else {
            return fail(line, format!("{} between a {} and a {}", f, a.ty.name(), b.ty.name()));
        };
        let mut parts = Vec::new();
        for i in 0..t.cells() {
            parts.push(self.one(op, result_kind, &[arg(a, if a.ty.scalar() { 0 } else { i }), arg(b, if b.ty.scalar() { 0 } else { i })]));
        }
        Ok(join(t.with_kind(result_kind), &parts))
    }
    #[allow(clippy::too_many_arguments)]
    fn map3(&mut self, op: Op, a: &Val, b: &Val, c: &Val, result_kind: K, line: i32, f: &str) -> R<Val> {
        let mut t = a.ty;
        for v in [b, c] {
            if !v.ty.scalar() {
                if !t.scalar() && t != v.ty {
                    return fail(line, format!("{f} with mismatched sizes"));
                }
                t = v.ty;
            }
        }
        for v in [a, b, c] {
            if !v.ty.scalar() && v.ty != t {
                return fail(line, format!("{f} with mismatched sizes"));
            }
        }
        let mut parts = Vec::new();
        for i in 0..t.cells() {
            let at = |v: &Val| arg(v, if v.ty.scalar() { 0 } else { i });
            parts.push(self.one(op, result_kind, &[at(a), at(b), at(c)]));
        }
        Ok(join(t.with_kind(result_kind), &parts))
    }
    fn dot(&mut self, a: &Val, b: &Val, line: i32, f: &str) -> R<Val> {
        if b.ty.cells() < a.ty.cells() {
            // The C++ read past the end of the shorter one. Different on purpose.
            return fail(line, format!("{} of a {} and a {}: sizes that do not match", f, a.ty.name(), b.ty.name()));
        }
        let mut sum = self.one(Op::FMUL, K::Float, &[arg(a, 0), arg(b, 0)]);
        for i in 1..a.ty.cells() {
            let prod = self.one(Op::FMUL, K::Float, &[arg(a, i), arg(b, i)]);
            sum = self.one(Op::FADD, K::Float, &[arg(&sum, 0), arg(&prod, 0)]);
        }
        Ok(sum)
    }
    /// Two floats() arguments, as MSVC worked out a call's arguments: the
    /// second first.
    fn floats2(&mut self, a: &Val, b: &Val, line: i32, f: &str) -> R<(Val, Val)> {
        let y = self.floats(b, line, f)?;
        let x = self.floats(a, line, f)?;
        Ok((x, y))
    }
    fn floats3(&mut self, a: &Val, b: &Val, c: &Val, line: i32, f: &str) -> R<(Val, Val, Val)> {
        let z = self.floats(c, line, f)?;
        let y = self.floats(b, line, f)?;
        let x = self.floats(a, line, f)?;
        Ok((x, y, z))
    }

    fn builtin(&mut self, e: &'u Expr) -> R<Val> {
        let f = e.op.as_str();
        let line = e.line;
        let n = e.args.len();
        let need = |count: usize| -> R<()> {
            if n != count {
                return fail(line, format!("{f} takes {count} argument(s)"));
            }
            Ok(())
        };
        // The pictures: the sampler is a name, not a value.
        if f == "texelFetch" || f == "texture" || f == "textureSize" {
            if n < 1 || e.args[0].kind != EK::Name {
                return fail(line, format!("{f} needs src or wavyOriginalTexture first"));
            }
            let Some(si) = self.lookup(&e.args[0].op).filter(|&si| self.symbols[si].kind == SymKind::Sampler) else {
                return fail(line, format!("{f} needs src or wavyOriginalTexture first"));
            };
            let sampler = self.symbols[si].sampler;
            if f == "textureSize" {
                need(2)?;
                self.expression(&e.args[1], false)?;
                let w = self.host_value(if sampler == 0 { H_SOURCE_W } else { H_ORIGINAL_W });
                let h = self.host_value(if sampler == 0 { H_SOURCE_H } else { H_ORIGINAL_H });
                let size = join(vector_of(K::Float, 2), &[w, h]);
                return Ok(self.convert(&size, K::Int));
            }
            if f == "texelFetch" {
                need(3)?;
            } else if n != 2 && n != 3 {
                return fail(line, "texture takes a sampler, a vec2 and maybe a bias");
            }
            let mut place = self.expression(&e.args[1], false)?;
            if n == 3 {
                self.expression(&e.args[2], false)?;
            }
            if f == "texelFetch" {
                if place.ty != vector_of(K::Int, 2) && place.ty != vector_of(K::UInt, 2) {
                    return fail(line, "texelFetch takes an ivec2 position");
                }
                place = self.convert(&place, K::Int);
            } else if place.ty != vector_of(K::Float, 2) {
                return fail(line, "texture takes a vec2 position");
            }
            let list = self.p.lists.len() as i32;
            let uniform = place.uniform;
            let mut parts = Vec::new();
            for _ in 0..4 {
                let d = if uniform { self.keep() } else { self.fresh() };
                self.p.lists.push(d);
                parts.push(Val { ty: K_FLOAT, regs: vec![d], uniform, immutable: uniform, owns: !uniform, ..Val::default() });
            }
            let op = if f == "texelFetch" { Op::TEXEL } else { Op::TEXTURE };
            if uniform {
                self.emit_prologue(op, 0, place.regs[0], place.regs[1], sampler, list);
            } else {
                self.emit(op, 0, place.regs[0], place.regs[1], sampler, list);
            }
            return Ok(join(vector_of(K::Float, 4), &parts));
        }
        let mut a = Vec::new();
        for x in &e.args {
            a.push(self.expression(x, false)?);
        }
        let unary_float = match f {
            "sin" => Some(Op::FSIN),
            "cos" => Some(Op::FCOS),
            "tan" => Some(Op::FTAN),
            "asin" => Some(Op::FASIN),
            "acos" => Some(Op::FACOS),
            "sinh" => Some(Op::FSINH),
            "cosh" => Some(Op::FCOSH),
            "tanh" => Some(Op::FTANH),
            "asinh" => Some(Op::FASINH),
            "acosh" => Some(Op::FACOSH),
            "atanh" => Some(Op::FATANH),
            "exp" => Some(Op::FEXP),
            "log" => Some(Op::FLOG),
            "exp2" => Some(Op::FEXP2),
            "log2" => Some(Op::FLOG2),
            "sqrt" => Some(Op::FSQRT),
            "inversesqrt" => Some(Op::FINVSQRT),
            "floor" => Some(Op::FFLOOR),
            "ceil" => Some(Op::FCEIL),
            "fract" => Some(Op::FFRACT),
            "trunc" => Some(Op::FTRUNC),
            "round" => Some(Op::FROUND),
            "roundEven" => Some(Op::FROUNDEVEN),
            _ => None,
        };
        if let Some(op) = unary_float {
            need(1)?;
            let x = self.floats(&a[0], line, f)?;
            return Ok(self.map1(op, &x, K::Float));
        }
        match f {
            "radians" | "degrees" => {
                need(1)?;
                let x = self.floats(&a[0], line, f)?;
                let factor = if f == "radians" { (std::f64::consts::PI / 180.0) as f32 } else { (180.0 / std::f64::consts::PI) as f32 };
                let k = self.const_float(factor);
                self.map2(Op::FMUL, &x, &k, K::Float, line, f)
            }
            "atan" => {
                if n == 1 {
                    let x = self.floats(&a[0], line, f)?;
                    return Ok(self.map1(Op::FATAN, &x, K::Float));
                }
                need(2)?;
                let (y, x) = self.floats2(&a[0], &a[1], line, f)?;
                self.map2(Op::FATAN2, &y, &x, K::Float, line, f)
            }
            "pow" => {
                need(2)?;
                let (x, y) = self.floats2(&a[0], &a[1], line, f)?;
                self.map2(Op::FPOW, &x, &y, K::Float, line, f)
            }
            "abs" | "sign" => {
                need(1)?;
                if a[0].ty.k == K::Float {
                    return Ok(self.map1(if f == "abs" { Op::FABS } else { Op::FSIGN }, &a[0], K::Float));
                }
                if a[0].ty.k == K::Int {
                    return Ok(self.map1(if f == "abs" { Op::IABS } else { Op::ISIGN }, &a[0], K::Int));
                }
                fail(line, format!("{f} takes floats or ints"))
            }
            "min" | "max" => {
                need(2)?;
                let k = meet(a[0].ty.k, a[1].ty.k);
                if !a[0].ty.numeric() || !a[1].ty.numeric() {
                    return fail(line, format!("{f} takes numbers"));
                }
                let x = self.convert(&a[0], k);
                let y = self.convert(&a[1], k);
                let op = match (k, f) {
                    (K::Float, "min") => Op::FMIN,
                    (K::Float, _) => Op::FMAX,
                    (K::UInt, "min") => Op::UMIN,
                    (K::UInt, _) => Op::UMAX,
                    (_, "min") => Op::IMIN,
                    _ => Op::IMAX,
                };
                self.map2(op, &x, &y, k, line, f)
            }
            "clamp" => {
                need(3)?;
                let k = meet(meet(a[0].ty.k, a[1].ty.k), a[2].ty.k);
                if !a[0].ty.numeric() {
                    return fail(line, "clamp takes numbers");
                }
                let op = match k {
                    K::Float => Op::FCLAMP,
                    K::UInt => Op::UCLAMP,
                    _ => Op::ICLAMP,
                };
                let z = self.convert(&a[2], k);
                let y = self.convert(&a[1], k);
                let x = self.convert(&a[0], k);
                self.map3(op, &x, &y, &z, k, line, f)
            }
            "mix" => {
                need(3)?;
                if a[2].ty.k == K::Bool {
                    // mix(x, y, bvec): y where true, x where false.
                    let (mut x, mut y) = (a[0].clone(), a[1].clone());
                    self.unify(&mut x, &mut y, line)?;
                    if !a[2].ty.scalar() && a[2].ty.cells() < x.ty.cells() {
                        // The C++ read past the end of the choices. Different on purpose.
                        return fail(line, "mix with mismatched sizes");
                    }
                    let mut parts = Vec::new();
                    for i in 0..x.ty.cells() {
                        let choice = arg(&a[2], if a[2].ty.scalar() { 0 } else { i });
                        parts.push(self.one(Op::SEL, x.ty.k, &[choice, arg(&y, i), arg(&x, i)]));
                    }
                    return Ok(join(x.ty, &parts));
                }
                let (x, y, t) = self.floats3(&a[0], &a[1], &a[2], line, f)?;
                self.map3(Op::FMIX, &x, &y, &t, K::Float, line, f)
            }
            "step" => {
                need(2)?;
                let (edge, x) = self.floats2(&a[0], &a[1], line, f)?;
                self.map2(Op::FSTEP, &edge, &x, K::Float, line, f)
            }
            "smoothstep" => {
                need(3)?;
                let (e0, e1, x) = self.floats3(&a[0], &a[1], &a[2], line, f)?;
                self.map3(Op::FSMOOTH, &e0, &e1, &x, K::Float, line, f)
            }
            "mod" => {
                need(2)?;
                if a[0].ty.integer() && a[1].ty.integer() {
                    return fail(line, "mod takes floats: use % for whole numbers");
                }
                let (x, y) = self.floats2(&a[0], &a[1], line, f)?;
                self.map2(Op::FMOD, &x, &y, K::Float, line, f)
            }
            "modf" => {
                need(2)?;
                let x = self.floats(&a[0], line, f)?;
                let whole = self.map1(Op::FTRUNC, &x, K::Float);
                let mut pl = self.place(&e.args[1])?;
                if pl.ty != whole.ty {
                    return fail(line, format!("modf's second argument must be a {}", whole.ty.name()));
                }
                self.write(&mut pl, &whole, false);
                self.map2(Op::FSUB, &x, &whole, K::Float, line, f)
            }
            "isnan" | "isinf" => {
                need(1)?;
                let x = self.floats(&a[0], line, f)?;
                Ok(self.map1(if f == "isnan" { Op::FISNAN } else { Op::FISINF }, &x, K::Bool))
            }
            "floatBitsToInt" | "floatBitsToUint" => {
                // The same bits, read as a whole number: a register holds either.
                need(1)?;
                let mut r = self.floats(&a[0], line, f)?;
                r.ty.k = if f == "floatBitsToInt" { K::Int } else { K::UInt };
                Ok(r)
            }
            "intBitsToFloat" | "uintBitsToFloat" => {
                need(1)?;
                let mut r = a[0].clone();
                if !r.ty.integer() {
                    return fail(line, format!("{f} takes whole numbers"));
                }
                r.ty.k = K::Float;
                Ok(r)
            }
            "length" => {
                need(1)?;
                let x = self.floats(&a[0], line, f)?;
                let d = self.dot(&x, &x, line, f)?;
                Ok(self.one(Op::FSQRT, K::Float, &[arg(&d, 0)]))
            }
            "distance" => {
                need(2)?;
                let (x, y) = self.floats2(&a[0], &a[1], line, f)?;
                let d = self.map2(Op::FSUB, &x, &y, K::Float, line, f)?;
                let dd = self.dot(&d, &d, line, f)?;
                Ok(self.one(Op::FSQRT, K::Float, &[arg(&dd, 0)]))
            }
            "dot" => {
                need(2)?;
                let x = self.floats(&a[0], line, f)?;
                let y = self.floats(&a[1], line, f)?;
                if x.ty != y.ty {
                    return fail(line, format!("dot of a {} and a {}", x.ty.name(), y.ty.name()));
                }
                self.dot(&x, &y, line, f)
            }
            "normalize" => {
                need(1)?;
                let x = self.floats(&a[0], line, f)?;
                let d = self.dot(&x, &x, line, f)?;
                let inv = self.one(Op::FINVSQRT, K::Float, &[arg(&d, 0)]);
                self.map2(Op::FMUL, &x, &inv, K::Float, line, f)
            }
            "cross" => {
                need(2)?;
                let x = self.floats(&a[0], line, f)?;
                let y = self.floats(&a[1], line, f)?;
                if x.ty != vector_of(K::Float, 3) || y.ty != x.ty {
                    return fail(line, "cross takes two vec3");
                }
                let mut c = |i: i32, j: i32| {
                    let p1 = self.one(Op::FMUL, K::Float, &[arg(&x, i), arg(&y, j)]);
                    let p2 = self.one(Op::FMUL, K::Float, &[arg(&x, j), arg(&y, i)]);
                    self.one(Op::FSUB, K::Float, &[arg(&p1, 0), arg(&p2, 0)])
                };
                let parts = [c(1, 2), c(2, 0), c(0, 1)];
                Ok(join(x.ty, &parts))
            }
            "reflect" => {
                need(2)?;
                let i = self.floats(&a[0], line, f)?;
                let nn = self.floats(&a[1], line, f)?;
                let d = self.dot(&nn, &i, line, f)?;
                let two = self.const_float(2.0);
                let twice = self.one(Op::FMUL, K::Float, &[arg(&two, 0), arg(&d, 0)]);
                let scaled = self.map2(Op::FMUL, &nn, &twice, K::Float, line, f)?;
                self.map2(Op::FSUB, &i, &scaled, K::Float, line, f)
            }
            "refract" => {
                need(3)?;
                let i = self.floats(&a[0], line, f)?;
                let nn = self.floats(&a[1], line, f)?;
                let eta = self.floats(&a[2], line, f)?;
                let d = self.dot(&nn, &i, line, f)?;
                let one_v = self.const_float(1.0);
                let d2 = self.one(Op::FMUL, K::Float, &[arg(&d, 0), arg(&d, 0)]);
                let e2 = self.one(Op::FMUL, K::Float, &[arg(&eta, 0), arg(&eta, 0)]);
                let left = self.one(Op::FSUB, K::Float, &[arg(&one_v, 0), arg(&d2, 0)]);
                let scaled = self.one(Op::FMUL, K::Float, &[arg(&e2, 0), arg(&left, 0)]);
                let k = self.one(Op::FSUB, K::Float, &[arg(&one_v, 0), arg(&scaled, 0)]);
                let zero = self.const_float(0.0);
                let negative = self.one(Op::FLT, K::Bool, &[arg(&k, 0), arg(&zero, 0)]);
                let root = self.one(Op::FSQRT, K::Float, &[arg(&k, 0)]);
                let ed = self.one(Op::FMUL, K::Float, &[arg(&eta, 0), arg(&d, 0)]);
                let factor = self.one(Op::FADD, K::Float, &[arg(&ed, 0), arg(&root, 0)]);
                // map2(FSUB, map2(FMUL, i, eta), map2(FMUL, nn, factor)): the second first.
                let along = self.map2(Op::FMUL, &nn, &factor, K::Float, line, f)?;
                let bent = self.map2(Op::FMUL, &i, &eta, K::Float, line, f)?;
                let r = self.map2(Op::FSUB, &bent, &along, K::Float, line, f)?;
                let mut parts = Vec::new();
                for s in 0..r.ty.cells() {
                    parts.push(self.one(Op::SEL, K::Float, &[arg(&negative, 0), arg(&zero, 0), arg(&r, s)]));
                }
                Ok(join(r.ty, &parts))
            }
            "faceforward" => {
                need(3)?;
                let nn = self.floats(&a[0], line, f)?;
                let i = self.floats(&a[1], line, f)?;
                let nref = self.floats(&a[2], line, f)?;
                let d = self.dot(&nref, &i, line, f)?;
                let zero = self.const_float(0.0);
                let negative = self.one(Op::FLT, K::Bool, &[arg(&d, 0), arg(&zero, 0)]);
                let mut parts = Vec::new();
                for s in 0..nn.ty.cells() {
                    let neg = self.one(Op::FNEG, K::Float, &[arg(&nn, s)]);
                    parts.push(self.one(Op::SEL, K::Float, &[arg(&negative, 0), arg(&nn, s), arg(&neg, 0)]));
                }
                Ok(join(nn.ty, &parts))
            }
            "lessThan" | "lessThanEqual" | "greaterThan" | "greaterThanEqual" | "equal" | "notEqual" => {
                need(2)?;
                if !a[0].ty.vector() || a[0].ty.rows != a[1].ty.rows {
                    return fail(line, format!("{f} takes two vectors of the same size"));
                }
                let k = meet(a[0].ty.k, a[1].ty.k);
                let x = self.convert(&a[0], k);
                let y = self.convert(&a[1], k);
                let (fl, uu) = (k == K::Float, k == K::UInt);
                let pick = |fo: Op, uo: Op, io: Op| if fl { fo } else if uu { uo } else { io };
                let op = match f {
                    "lessThan" => pick(Op::FLT, Op::ULT, Op::ILT),
                    "lessThanEqual" => pick(Op::FLE, Op::ULE, Op::ILE),
                    "greaterThan" => pick(Op::FGT, Op::UGT, Op::IGT),
                    "greaterThanEqual" => pick(Op::FGE, Op::UGE, Op::IGE),
                    "equal" => {
                        if fl {
                            Op::FEQ
                        } else {
                            Op::IEQ
                        }
                    }
                    _ => {
                        if fl {
                            Op::FNE
                        } else {
                            Op::INE
                        }
                    }
                };
                self.map2(op, &x, &y, K::Bool, line, f)
            }
            "any" | "all" => {
                need(1)?;
                if a[0].ty.k != K::Bool || !a[0].ty.vector() {
                    return fail(line, format!("{f} takes a bvec"));
                }
                let mut r = slot(&a[0], 0);
                for i in 1..a[0].ty.cells() {
                    r = self.one(if f == "any" { Op::IOR } else { Op::IAND }, K::Bool, &[arg(&r, 0), arg(&a[0], i)]);
                }
                Ok(r)
            }
            "not" => {
                need(1)?;
                if a[0].ty.k != K::Bool {
                    return fail(line, "not takes a bvec");
                }
                Ok(self.map1(Op::BNOT, &a[0], K::Bool))
            }
            "matrixCompMult" => {
                need(2)?;
                if !a[0].ty.matrix() || a[0].ty != a[1].ty {
                    return fail(line, "matrixCompMult takes two matrices of the same size");
                }
                self.map2(Op::FMUL, &a[0], &a[1], K::Float, line, f)
            }
            "transpose" => {
                need(1)?;
                if !a[0].ty.matrix() {
                    return fail(line, "transpose takes a matrix");
                }
                let m = a[0].ty.cols;
                let mut parts = Vec::new();
                for c in 0..m {
                    for r in 0..m {
                        parts.push(slot(&a[0], r * m + c));
                    }
                }
                Ok(join(a[0].ty, &parts))
            }
            "determinant" => {
                need(1)?;
                if !a[0].ty.matrix() {
                    return fail(line, "determinant takes a matrix");
                }
                let m = a[0].clone();
                let at = |c: i32, r: i32| slot(&m, c * m.ty.rows + r);
                let mul = |s: &mut Self, x: Val, y: Val| s.one(Op::FMUL, K::Float, &[arg(&x, 0), arg(&y, 0)]);
                let sub = |s: &mut Self, x: Val, y: Val| s.one(Op::FSUB, K::Float, &[arg(&x, 0), arg(&y, 0)]);
                let add = |s: &mut Self, x: Val, y: Val| s.one(Op::FADD, K::Float, &[arg(&x, 0), arg(&y, 0)]);
                // sub(mul(..), mul(..)) and the like: the second argument first.
                if m.ty.cols == 2 {
                    let q = mul(self, at(1, 0), at(0, 1));
                    let p = mul(self, at(0, 0), at(1, 1));
                    return Ok(sub(self, p, q));
                }
                if m.ty.cols == 3 {
                    let q0 = mul(self, at(2, 1), at(1, 2));
                    let p0 = mul(self, at(1, 1), at(2, 2));
                    let c0 = sub(self, p0, q0);
                    let q1 = mul(self, at(2, 1), at(0, 2));
                    let p1 = mul(self, at(0, 1), at(2, 2));
                    let c1 = sub(self, p1, q1);
                    let q2 = mul(self, at(1, 1), at(0, 2));
                    let p2 = mul(self, at(0, 1), at(1, 2));
                    let c2 = sub(self, p2, q2);
                    let last = mul(self, at(2, 0), c2);
                    let second = mul(self, at(1, 0), c1);
                    let first = mul(self, at(0, 0), c0);
                    let both = sub(self, first, second);
                    return Ok(add(self, both, last));
                }
                fail(line, "determinant of a mat4 is not supported")
            }
            "dFdx" | "dFdy" | "fwidth" => fail(line, format!("{f} is not supported: a pixel here does not know its neighbours' values")),
            _ => fail(line, format!("unknown function {f}")),
        }
    }
}
