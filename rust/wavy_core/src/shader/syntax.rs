//! The syntax tree and the parser: shader_cpu.cpp's `Parser`, term for term.
//! (Read `for_a_card` it takes what only a card's shaders have as well:
//! structs, switch, blocks of uniforms, tables. The processor's have none.)

use super::lex::{Tok, Token};
use super::{fail, R};

/// How deep an expression may be, and how deep statements may nest: past
/// these the C++ ran out of stack -- in the parser, the compiler, or freeing
/// the tree. Different on purpose.
pub const MOST_DEPTH: u32 = 256;

#[derive(Clone, Default, Debug)]
pub struct TypeSpec {
    pub name: String,
    /// 0: none; -1: [] (sized by its initializer); 1: sized by `size_expr`.
    pub array_size: i32,
    pub size_expr: Option<Box<Expr>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EK {
    #[default]
    Int,
    UInt,
    Float,
    Bool,
    Name,
    Binary,
    Unary,
    Assign,
    Ternary,
    Call,
    Construct,
    Index,
    Field,
    PostInc,
    PostDec,
    Comma,
    Length,
}

#[derive(Clone, Default, Debug)]
pub struct Expr {
    pub kind: EK,
    pub line: i32,
    /// The operator, or the name called, or the field.
    pub op: String,
    /// Construct's type.
    pub ty: TypeSpec,
    pub f: f64,
    pub i: u64,
    pub args: Vec<Expr>,
    pub(super) depth: u32,
}

impl Expr {
    fn leaf(kind: EK, line: i32) -> Expr {
        Expr { kind, line, depth: 1, ..Expr::default() }
    }
    /// A node over `args`, no deeper than MOST_DEPTH.
    fn node(kind: EK, line: i32, op: &str, args: Vec<Expr>, ty: TypeSpec) -> R<Expr> {
        let below = args.iter().map(|a| a.depth).chain(ty.size_expr.iter().map(|s| s.depth)).max().unwrap_or(0);
        if below + 1 > MOST_DEPTH {
            return fail(line, "an expression nested more than 256 deep");
        }
        Ok(Expr { kind, line, op: op.to_string(), ty, f: 0.0, i: 0, args, depth: below + 1 })
    }
}

#[derive(Clone, Default, Debug)]
pub struct Declarator {
    pub name: String,
    /// 0 none, -1 sized by its initializer, 1 sized by `size_expr`.
    pub array_size: i32,
    pub size_expr: Option<Box<Expr>>,
    pub init: Option<Box<Expr>>,
    pub line: i32,
    /// A number for this declaration, for what is known about it.
    pub id: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SK {
    Block,
    Decl,
    ExprS,
    If,
    For,
    While,
    Do,
    Break,
    Continue,
    Return,
    Discard,
    /// A card's: over `expr`, its statements `children`, `Case`s among them.
    Switch,
    /// `case expr:`, or `default:` where it has none.
    Case,
    #[default]
    Empty,
}

#[derive(Clone, Default, Debug)]
pub struct Stmt {
    pub kind: SK,
    pub line: i32,
    pub children: Vec<Stmt>,
    pub ty: TypeSpec,
    pub is_const: bool,
    pub decls: Vec<Declarator>,
    /// ExprS, Return, and the condition of If, While and Do.
    pub expr: Option<Box<Expr>>,
    pub then_s: Option<Box<Stmt>>,
    pub else_s: Option<Box<Stmt>>,
    pub init: Option<Box<Stmt>>,
    pub body: Option<Box<Stmt>>,
    pub cond: Option<Box<Expr>>,
    pub step: Option<Box<Expr>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Qualifier {
    In,
    Out,
    InOut,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub ty: TypeSpec,
    pub name: String,
    pub qualifier: Qualifier,
    pub id: i32,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub result: TypeSpec,
    pub name: String,
    pub params: Vec<Param>,
    /// None for a prototype.
    pub body: Option<Box<Stmt>>,
    pub line: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Storage {
    Plain,
    Const,
    Uniform,
    Out,
    In,
}

#[derive(Clone, Debug)]
pub struct GlobalDecl {
    pub storage: Storage,
    /// A Decl statement.
    pub decl: Stmt,
    /// `layout(..., index = 1)`: the second colour of an output, which the card
    /// blends by.
    pub second: bool,
    /// Handed over as it is, not between the corners.
    pub flat: bool,
}

/// A struct, or a block of uniforms: its name and its members, Decl statements.
#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    pub members: Vec<Stmt>,
}

#[derive(Default, Debug)]
pub struct Unit {
    pub functions: Vec<Function>,
    pub globals: Vec<GlobalDecl>,
    pub declarators: i32,
    /// A card's only.
    pub structs: Vec<Group>,
    pub blocks: Vec<Group>,
}

const TYPE_NAMES: [&str; 24] = [
    "void", "bool", "int", "uint", "float", "vec2", "vec3", "vec4", "ivec2", "ivec3", "ivec4", "uvec2", "uvec3", "uvec4", "bvec2",
    "bvec3", "bvec4", "mat2", "mat3", "mat4", "mat2x2", "mat3x3", "mat4x4", "sampler2D",
];
fn is_type_name(s: &str) -> bool {
    TYPE_NAMES.contains(&s)
}
/// Those only a card has.
const CARDS_TYPE_NAMES: [&str; 11] =
    ["usampler2D", "isampler2D", "samplerBuffer", "usamplerBuffer", "isamplerBuffer", "mat2x3", "mat2x4", "mat3x2", "mat3x4", "mat4x2", "mat4x3"];
fn is_precision(s: &str) -> bool {
    s == "highp" || s == "mediump" || s == "lowp"
}
fn is_interpolation(s: &str) -> bool {
    s == "flat" || s == "smooth" || s == "noperspective" || s == "invariant" || s == "centroid"
}
fn qualifier_name(s: Storage) -> &'static str {
    match s {
        Storage::Uniform => "uniform",
        Storage::Out => "out",
        Storage::In => "in",
        _ => "const",
    }
}
fn precedence(op: &str) -> i32 {
    match op {
        "||" => 1,
        "^^" => 2,
        "&&" => 3,
        "|" => 4,
        "^" => 5,
        "&" => 6,
        "==" | "!=" => 7,
        "<" | ">" | "<=" | ">=" => 8,
        "<<" | ">>" => 9,
        "+" | "-" => 10,
        "*" | "/" | "%" => 11,
        _ => -1,
    }
}
const ASSIGN_OPS: [&str; 11] = ["=", "+=", "-=", "*=", "/=", "%=", "<<=", ">>=", "&=", "^=", "|="];

pub struct Parser {
    t: Vec<Token>,
    at: usize,
    /// Every declaration and parameter gets a number of its own.
    declarators: i32,
    end: Token,
    nesting: u32,
    /// What only a card's shaders have is taken too; the structs so far.
    card: bool,
    structs: Vec<Group>,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Parser {
        let line = tokens.last().map_or(1, |t| t.line);
        let end = Token { text: "<end>".to_string(), line, ..Token::default() };
        Parser { t: tokens, at: 0, declarators: 0, end, nesting: 0, card: false, structs: Vec::new() }
    }
    pub fn for_a_card(tokens: Vec<Token>) -> Parser {
        Parser { card: true, ..Parser::new(tokens) }
    }

    pub fn unit(mut self) -> R<Unit> {
        let mut u = Unit::default();
        while !self.done() {
            if self.peek(0).is(";") {
                self.at += 1;
                continue;
            }
            if self.peek_ident("precision", 0) {
                while !self.done() && !self.peek(0).is(";") {
                    self.at += 1;
                }
                self.expect(";")?;
                continue;
            }
            if self.peek_ident("struct", 0) {
                if !self.card {
                    return fail(self.peek(0).line, "structs are not supported");
                }
                self.at += 1;
                let group = self.group()?;
                self.structs.push(group);
                self.expect(";")?;
                continue;
            }
            let mut storage = Storage::Plain;
            let (mut second, mut flat) = (false, false);
            loop {
                if self.peek_ident("layout", 0) {
                    self.at += 1;
                    self.expect("(")?;
                    let mut depth = 1;
                    while !self.done() && depth > 0 {
                        second |= self.peek_ident("index", 0) && self.peek(1).is("=") && self.peek(2).i == 1;
                        if self.peek(0).is("(") {
                            depth += 1;
                        }
                        if self.peek(0).is(")") {
                            depth -= 1;
                        }
                        self.at += 1;
                    }
                    continue;
                }
                if self.peek_ident("const", 0) {
                    storage = Storage::Const;
                } else if self.peek_ident("uniform", 0) {
                    storage = Storage::Uniform;
                } else if self.peek_ident("out", 0) {
                    storage = Storage::Out;
                } else if self.peek_ident("in", 0) {
                    storage = Storage::In;
                } else if self.peek(0).kind == Tok::Ident && (is_precision(&self.peek(0).text) || is_interpolation(&self.peek(0).text)) {
                    flat |= self.peek_ident("flat", 0);
                } else {
                    break;
                }
                self.at += 1;
            }
            if self.card && storage == Storage::Uniform && self.peek(0).kind == Tok::Ident && self.peek(1).is("{") {
                let block = self.group()?;
                u.blocks.push(block);
                self.expect(";")?;
                continue;
            }
            let line = self.peek(0).line;
            let ty = self.type_spec()?;
            if self.peek(0).kind != Tok::Ident {
                return fail(line, format!("a name expected after {}", ty.name));
            }
            let name = self.peek(0).text.clone();
            if self.at + 1 < self.t.len() && self.t[self.at + 1].is("(") && storage != Storage::Uniform {
                if storage != Storage::Plain && storage != Storage::Const {
                    return fail(line, format!("a function cannot be {}", qualifier_name(storage)));
                }
                let f = self.function(ty, name, line)?;
                u.functions.push(f);
                continue;
            }
            let decl = self.declaration_after_type(ty, storage == Storage::Const, line)?;
            u.globals.push(GlobalDecl { storage, decl, second, flat });
        }
        u.declarators = self.declarators;
        u.structs = self.structs;
        Ok(u)
    }

    /// A name and members between braces.
    fn group(&mut self) -> R<Group> {
        if self.peek(0).kind != Tok::Ident {
            return fail(self.peek(0).line, "a name expected");
        }
        let mut g = Group { name: self.peek(0).text.clone(), members: Vec::new() };
        self.at += 1;
        self.expect("{")?;
        while !self.accept("}") {
            let line = self.peek(0).line;
            let ty = self.type_spec()?;
            let members = self.declaration_after_type(ty, false, line)?;
            g.members.push(members);
        }
        Ok(g)
    }

    fn done(&self) -> bool {
        self.at >= self.t.len()
    }
    fn peek(&self, ahead: usize) -> &Token {
        self.t.get(self.at + ahead).unwrap_or(&self.end)
    }
    fn peek_ident(&self, word: &str, ahead: usize) -> bool {
        let k = self.peek(ahead);
        k.kind == Tok::Ident && k.text == word
    }
    fn expect(&mut self, p: &str) -> R<()> {
        if !self.peek(0).is(p) {
            let k = self.peek(0);
            return fail(k.line, format!("'{}' expected, found '{}'", p, k.text));
        }
        self.at += 1;
        Ok(())
    }
    fn accept(&mut self, p: &str) -> bool {
        if !self.peek(0).is(p) {
            return false;
        }
        self.at += 1;
        true
    }
    fn is_type_at(&self, ahead: usize) -> bool {
        let mut k = ahead;
        while self.peek(k).kind == Tok::Ident && is_precision(&self.peek(k).text) {
            k += 1;
        }
        self.peek(k).kind == Tok::Ident && self.names_a_type(&self.peek(k).text)
    }
    fn names_a_type(&self, s: &str) -> bool {
        is_type_name(s) || self.card && (CARDS_TYPE_NAMES.contains(&s) || self.structs.iter().any(|g| g.name == s))
    }
    /// One more level of statements or of operators taking what follows.
    fn deeper(&mut self) -> R<()> {
        self.nesting += 1;
        if self.nesting > MOST_DEPTH {
            return fail(self.peek(0).line, "statements or expressions nested more than 256 deep");
        }
        Ok(())
    }

    fn type_spec(&mut self) -> R<TypeSpec> {
        while self.peek(0).kind == Tok::Ident && is_precision(&self.peek(0).text) {
            self.at += 1;
        }
        let k = self.peek(0).clone();
        if k.kind != Tok::Ident || !self.names_a_type(&k.text) {
            if k.kind == Tok::Ident {
                return fail(k.line, format!("unknown type '{}'", k.text));
            }
            return fail(k.line, format!("a type expected, found '{}'", k.text));
        }
        let mut s = TypeSpec { name: k.text.clone(), ..TypeSpec::default() };
        match s.name.as_str() {
            "mat2x2" => s.name = "mat2".to_string(),
            "mat3x3" => s.name = "mat3".to_string(),
            "mat4x4" => s.name = "mat4".to_string(),
            _ => {}
        }
        self.at += 1;
        if self.peek(0).is("[") {
            self.at += 1;
            if self.accept("]") {
                s.array_size = -1;
            } else {
                s.size_expr = Some(Box::new(self.expression()?));
                s.array_size = 1;
                self.expect("]")?;
            }
        }
        Ok(s)
    }

    fn function(&mut self, result: TypeSpec, name: String, line: i32) -> R<Function> {
        let mut f = Function { result, name, params: Vec::new(), body: None, line };
        self.at += 1; // name
        self.expect("(")?;
        if self.peek_ident("void", 0) && self.peek(1).is(")") {
            self.at += 1;
        }
        if !self.peek(0).is(")") {
            loop {
                let mut p = Param { ty: TypeSpec::default(), name: String::new(), qualifier: Qualifier::In, id: -1 };
                loop {
                    if self.peek_ident("const", 0) {
                        self.at += 1;
                    } else if self.peek_ident("in", 0) {
                        p.qualifier = Qualifier::In;
                        self.at += 1;
                    } else if self.peek_ident("out", 0) {
                        p.qualifier = Qualifier::Out;
                        self.at += 1;
                    } else if self.peek_ident("inout", 0) {
                        p.qualifier = Qualifier::InOut;
                        self.at += 1;
                    } else if self.peek(0).kind == Tok::Ident && is_precision(&self.peek(0).text) {
                        self.at += 1;
                    } else {
                        break;
                    }
                }
                p.ty = self.type_spec()?;
                if self.peek(0).kind == Tok::Ident {
                    p.name = self.peek(0).text.clone();
                    self.at += 1;
                    if self.accept("[") {
                        if p.ty.array_size != 0 {
                            return fail(self.peek(0).line, "an array of arrays");
                        }
                        p.ty.size_expr = Some(Box::new(self.expression()?));
                        p.ty.array_size = 1;
                        self.expect("]")?;
                    }
                }
                p.id = self.declarators;
                self.declarators += 1;
                f.params.push(p);
                if self.accept(",") {
                    continue;
                }
                break;
            }
        }
        self.expect(")")?;
        if self.accept(";") {
            return Ok(f); // a prototype
        }
        f.body = Some(Box::new(self.block()?));
        Ok(f)
    }

    fn declaration_after_type(&mut self, ty: TypeSpec, is_const: bool, line: i32) -> R<Stmt> {
        let array = ty.array_size;
        let mut s = Stmt { kind: SK::Decl, line, ty, is_const, ..Stmt::default() };
        loop {
            let mut d = Declarator { line: self.peek(0).line, id: -1, ..Declarator::default() };
            if self.peek(0).kind != Tok::Ident {
                return fail(self.peek(0).line, "a name expected in a declaration");
            }
            d.name = self.peek(0).text.clone();
            self.at += 1;
            if self.accept("[") {
                if array != 0 {
                    return fail(d.line, "an array of arrays");
                }
                if self.accept("]") {
                    d.array_size = -1;
                } else {
                    d.size_expr = Some(Box::new(self.expression()?));
                    d.array_size = 1;
                    self.expect("]")?;
                }
            }
            if self.accept("=") {
                d.init = Some(Box::new(self.assignment()?));
            }
            d.id = self.declarators;
            self.declarators += 1;
            s.decls.push(d);
            if self.accept(",") {
                continue;
            }
            break;
        }
        self.expect(";")?;
        Ok(s)
    }

    fn block(&mut self) -> R<Stmt> {
        let mut s = Stmt { kind: SK::Block, line: self.peek(0).line, ..Stmt::default() };
        self.expect("{")?;
        while !self.peek(0).is("}") {
            if self.done() {
                return fail(s.line, "a { without its }");
            }
            s.children.push(self.statement()?);
        }
        self.at += 1;
        Ok(s)
    }

    fn statement(&mut self) -> R<Stmt> {
        self.deeper()?;
        let s = self.statement_in();
        self.nesting -= 1;
        s
    }

    fn statement_in(&mut self) -> R<Stmt> {
        let k = self.peek(0).clone();
        if k.is("{") {
            return self.block();
        }
        if k.is(";") {
            self.at += 1;
            return Ok(Stmt { kind: SK::Empty, line: k.line, ..Stmt::default() });
        }
        let mut s = Stmt { line: k.line, ..Stmt::default() };
        if k.kind == Tok::Ident {
            match k.text.as_str() {
                "if" => {
                    self.at += 1;
                    s.kind = SK::If;
                    self.expect("(")?;
                    s.expr = Some(Box::new(self.expression()?));
                    self.expect(")")?;
                    s.then_s = Some(Box::new(self.statement()?));
                    if self.peek_ident("else", 0) {
                        self.at += 1;
                        s.else_s = Some(Box::new(self.statement()?));
                    }
                    return Ok(s);
                }
                "for" => {
                    self.at += 1;
                    s.kind = SK::For;
                    self.expect("(")?;
                    if !self.accept(";") {
                        s.init = Some(Box::new(self.simple_statement()?));
                    }
                    if !self.peek(0).is(";") {
                        s.cond = Some(Box::new(self.expression()?));
                    }
                    self.expect(";")?;
                    if !self.peek(0).is(")") {
                        s.step = Some(Box::new(self.expression()?));
                    }
                    self.expect(")")?;
                    s.body = Some(Box::new(self.statement()?));
                    return Ok(s);
                }
                "while" => {
                    self.at += 1;
                    s.kind = SK::While;
                    self.expect("(")?;
                    s.expr = Some(Box::new(self.expression()?));
                    self.expect(")")?;
                    s.body = Some(Box::new(self.statement()?));
                    return Ok(s);
                }
                "do" => {
                    self.at += 1;
                    s.kind = SK::Do;
                    s.body = Some(Box::new(self.statement()?));
                    if !self.peek_ident("while", 0) {
                        return fail(self.peek(0).line, "'while' expected after do");
                    }
                    self.at += 1;
                    self.expect("(")?;
                    s.expr = Some(Box::new(self.expression()?));
                    self.expect(")")?;
                    self.expect(";")?;
                    return Ok(s);
                }
                "return" => {
                    self.at += 1;
                    s.kind = SK::Return;
                    if !self.peek(0).is(";") {
                        s.expr = Some(Box::new(self.expression()?));
                    }
                    self.expect(";")?;
                    return Ok(s);
                }
                "break" | "continue" | "discard" => {
                    self.at += 1;
                    s.kind = match k.text.as_str() {
                        "break" => SK::Break,
                        "continue" => SK::Continue,
                        _ => SK::Discard,
                    };
                    self.expect(";")?;
                    return Ok(s);
                }
                "switch" if self.card => {
                    self.at += 1;
                    s.kind = SK::Switch;
                    self.expect("(")?;
                    s.expr = Some(Box::new(self.expression()?));
                    self.expect(")")?;
                    s.children = self.block()?.children;
                    return Ok(s);
                }
                "case" | "default" if self.card => {
                    self.at += 1;
                    s.kind = SK::Case;
                    if k.text == "case" {
                        s.expr = Some(Box::new(self.expression()?));
                    }
                    self.expect(":")?;
                    return Ok(s);
                }
                "switch" | "case" | "default" => return fail(k.line, "switch is not supported: use if and else"),
                "struct" => return fail(k.line, "structs are not supported"),
                _ => {}
            }
        }
        self.simple_statement()
    }

    /// A declaration or an expression, up to and including its ';'.
    fn simple_statement(&mut self) -> R<Stmt> {
        let line = self.peek(0).line;
        let mut is_const = false;
        let mut k = 0;
        if self.peek_ident("const", 0) {
            is_const = true;
            k = 1;
        }
        if self.is_type_at(k) {
            // "vec3(" and "float[3](" begin expressions; "vec3 x" and "float[3] x" declarations.
            let mut m = k;
            while self.peek(m).kind == Tok::Ident && is_precision(&self.peek(m).text) {
                m += 1;
            }
            m += 1; // the type
            let mut declaration = self.peek(m).kind == Tok::Ident;
            if self.peek(m).is("[") {
                let mut depth: usize = 0;
                let mut n = m;
                loop {
                    if self.peek(n).is("[") {
                        depth += 1;
                    } else if self.peek(n).is("]") {
                        depth = depth.wrapping_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    if self.at + n >= self.t.len() {
                        break;
                    }
                    n += 1;
                }
                declaration = self.peek(n + 1).kind == Tok::Ident;
            }
            if declaration || is_const {
                if is_const {
                    self.at += 1;
                }
                let ty = self.type_spec()?;
                return self.declaration_after_type(ty, is_const, line);
            }
        }
        let e = self.expression()?;
        let s = Stmt { kind: SK::ExprS, line, expr: Some(Box::new(e)), ..Stmt::default() };
        self.expect(";")?;
        Ok(s)
    }

    // ---- expressions ----------------------------------------------------------

    pub fn expression(&mut self) -> R<Expr> {
        let mut left = self.assignment()?;
        while self.peek(0).is(",") {
            let line = self.peek(0).line;
            self.at += 1;
            let right = self.assignment()?;
            left = Expr::node(EK::Comma, line, ",", vec![left, right], TypeSpec::default())?;
        }
        Ok(left)
    }

    fn assignment(&mut self) -> R<Expr> {
        self.deeper()?;
        let e = self.assignment_in();
        self.nesting -= 1;
        e
    }

    fn assignment_in(&mut self) -> R<Expr> {
        let left = self.conditional()?;
        if self.peek(0).kind == Tok::Punct && ASSIGN_OPS.contains(&self.peek(0).text.as_str()) {
            let op = self.peek(0).clone();
            self.at += 1;
            let right = self.assignment()?;
            return Expr::node(EK::Assign, op.line, &op.text, vec![left, right], TypeSpec::default());
        }
        Ok(left)
    }

    fn conditional(&mut self) -> R<Expr> {
        let c = self.binary(1)?;
        if self.peek(0).is("?") {
            let line = self.peek(0).line;
            self.at += 1;
            let a = self.expression()?;
            self.expect(":")?;
            let b = self.assignment()?;
            return Expr::node(EK::Ternary, line, "?", vec![c, a, b], TypeSpec::default());
        }
        Ok(c)
    }

    fn binary(&mut self, minimum: i32) -> R<Expr> {
        let mut left = self.unary()?;
        loop {
            if self.peek(0).kind != Tok::Punct {
                break;
            }
            let p = precedence(&self.peek(0).text);
            if p < minimum {
                break;
            }
            let op = self.peek(0).clone();
            self.at += 1;
            let right = self.binary(p + 1)?;
            left = Expr::node(EK::Binary, op.line, &op.text, vec![left, right], TypeSpec::default())?;
        }
        Ok(left)
    }

    fn unary(&mut self) -> R<Expr> {
        let k = self.peek(0).clone();
        if k.kind == Tok::Punct && matches!(k.text.as_str(), "++" | "--" | "+" | "-" | "!" | "~") {
            self.at += 1;
            self.deeper()?;
            let a = self.unary();
            self.nesting -= 1;
            return Expr::node(EK::Unary, k.line, &k.text, vec![a?], TypeSpec::default());
        }
        let p = self.primary()?;
        self.postfix(p)
    }

    fn postfix(&mut self, mut e: Expr) -> R<Expr> {
        loop {
            let k = self.peek(0).clone();
            if k.is("[") {
                self.at += 1;
                let index = self.expression()?;
                e = Expr::node(EK::Index, k.line, "[]", vec![e, index], TypeSpec::default())?;
                self.expect("]")?;
            } else if k.is(".") {
                self.at += 1;
                if self.peek(0).kind != Tok::Ident {
                    return fail(self.peek(0).line, "a name expected after '.'");
                }
                let field = self.peek(0).text.clone();
                self.at += 1;
                if field == "length" && self.peek(0).is("(") {
                    self.at += 1;
                    self.expect(")")?;
                    e = Expr::node(EK::Length, k.line, "length", vec![e], TypeSpec::default())?;
                } else {
                    e = Expr::node(EK::Field, k.line, &field, vec![e], TypeSpec::default())?;
                }
            } else if k.is("++") || k.is("--") {
                self.at += 1;
                let kind = if k.is("++") { EK::PostInc } else { EK::PostDec };
                e = Expr::node(kind, k.line, &k.text, vec![e], TypeSpec::default())?;
            } else {
                break;
            }
        }
        Ok(e)
    }

    fn arguments(&mut self) -> R<Vec<Expr>> {
        let mut args = Vec::new();
        self.expect("(")?;
        if self.peek_ident("void", 0) && self.peek(1).is(")") {
            self.at += 1;
        }
        if !self.peek(0).is(")") {
            loop {
                args.push(self.assignment()?);
                if self.accept(",") {
                    continue;
                }
                break;
            }
        }
        self.expect(")")?;
        Ok(args)
    }

    fn primary(&mut self) -> R<Expr> {
        let k = self.peek(0).clone();
        if k.kind == Tok::Int || k.kind == Tok::UInt {
            self.at += 1;
            let mut e = Expr::leaf(if k.kind == Tok::Int { EK::Int } else { EK::UInt }, k.line);
            e.i = k.i;
            return Ok(e);
        }
        if k.kind == Tok::Float {
            self.at += 1;
            let mut e = Expr::leaf(EK::Float, k.line);
            e.f = k.f;
            return Ok(e);
        }
        if k.is("(") {
            self.at += 1;
            let e = self.expression()?;
            self.expect(")")?;
            return Ok(e);
        }
        if k.kind == Tok::Ident {
            if k.text == "true" || k.text == "false" {
                self.at += 1;
                let mut e = Expr::leaf(EK::Bool, k.line);
                e.i = u64::from(k.text == "true");
                return Ok(e);
            }
            if self.is_type_at(0) {
                let ty = self.type_spec()?;
                if !self.peek(0).is("(") {
                    return fail(k.line, format!("'(' expected after the type {}", ty.name));
                }
                let args = self.arguments()?;
                let name = ty.name.clone();
                return Expr::node(EK::Construct, k.line, &name, args, ty);
            }
            self.at += 1;
            if self.peek(0).is("(") {
                let args = self.arguments()?;
                return Expr::node(EK::Call, k.line, &k.text, args, TypeSpec::default());
            }
            let mut e = Expr::leaf(EK::Name, k.line);
            e.op = k.text;
            return Ok(e);
        }
        fail(k.line, format!("an expression expected, found '{}'", k.text))
    }
}
