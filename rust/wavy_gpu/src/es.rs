//! OpenGL ES, spoken to in OpenGL's words (gl.rs): what an Android device's graphics chip is
//! reached through, by EGL and with no window.
//!
//! Most of the words are the same there, and go on as they are. What is not:
//!  * the shaders are told again in its language (wavy_core's teller.rs), and what they are
//!    told by name goes by the name it has there;
//!  * it has no tables: the rows of one are put into a picture, `ACROSS` of them side by side,
//!    and read from there. A table is filled anew for every frame, while the card still reads
//!    the last: so each has a few pictures, filled by turns (`Rows`);
//!  * a chip of this kind goes over a picture tile by tile, and fetches what is there before it
//!    draws: where all of it is drawn over it is made clear first, which spares it that
//!    (`Es::only`; to be told that nothing there matters is not understood by all of them);
//!  * not every one has a clock. Where there is none the processor's is read, with the card
//!    waited for before and after (`Clock`): so what something takes is asked but now and then.
//!
//! No more is asked for than every device of OpenGL ES 3.0 has, but for this one: that it draws
//! into pictures of floats. Whether it adds to what is in them is tried, not read off its list
//! (`Es::adds`).
//!
//! (On a Mac the same is there to be tried: `WAVY_FLO_CARD=es`, with `WAVY_FLO_ES` the folder of
//! an OpenGL ES made of Metal, such as Android's emulator has with it.)

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::num::NonZeroU32;
use std::ops::Deref;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use glow::HasContext;
use wavy_core::shader::teller::{self, es_name, Stage, Tongue, ACROSS};

/// How many pictures a table has: the card is seldom more than two frames behind.
const TURNS: usize = 3;

/// Rows of a table, down: as many as every device lets a picture have.
const DOWN: usize = 2048;

/// The rows of one table: the pictures they are put in by turns, and how many times `ACROSS`
/// of them there is room for in each.
#[derive(Default)]
struct Rows {
    turn: usize,
    held: [Option<(glow::Texture, usize)>; TURNS],
}

impl Rows {
    fn now(&self) -> Option<glow::Texture> {
        self.held[self.turn].map(|(texture, _)| texture)
    }
}

/// A shader: which kind it is, why it cannot be told, where it cannot, and whether it may
/// leave out some of the pixels it is drawn over.
struct Shader {
    stage: Stage,
    wrong: Option<String>,
    leaves: bool,
}

/// What is known of the programs, by whichever thread they were made.
#[derive(Default)]
struct Programs {
    /// Those that may leave out some.
    leaving: HashSet<glow::Program>,
    /// How many fours of floats there are to an array, by where it is told: no more than are
    /// read, and not every driver passes over the rest.
    fours: HashMap<(glow::Program, glow::UniformLocation), usize>,
}

type Known = Arc<Mutex<Programs>>;

/// What tells how long the card takes.
enum Clock {
    /// Its own.
    Own,
    /// The processor's, the card waited for.
    Waited { since: Instant, told: RefCell<HashMap<u32, u64>>, begun: Cell<Option<(u32, u64)>> },
}

pub(crate) struct Es {
    gl: glow::Context,
    shaders: RefCell<HashMap<glow::Shader, Shader>>,
    clock: Clock,
    /// The unit that is spoken of, and the picture bound to each.
    unit: Cell<usize>,
    bound: RefCell<[Option<glow::Texture>; UNITS]>,
    /// The tables, by the texture each is known as; the one spoken of, and how many bytes
    /// there are in its buffer.
    tables: RefCell<HashMap<glow::Texture, Rows>>,
    table: Cell<Option<glow::Texture>>,
    bytes: Cell<usize>,
    /// Of what is drawn into, so much is used and none of it drawn yet.
    fresh: Cell<Option<(i32, i32)>>,
    viewport: Cell<[i32; 4]>,
    scissor: Cell<[i32; 4]>,
    scissors: Cell<bool>,
    blends: Cell<bool>,
    program: Cell<Option<glow::Program>>,
    known: Known,
    /// Whether what it draws is added to whole floats.
    adds: bool,
}

/// So many units there are at the least.
const UNITS: usize = 16;

impl Deref for Es {
    type Target = glow::Context;
    fn deref(&self) -> &glow::Context {
        &self.gl
    }
}

/// A target of a buffer as it is here: a table's is what a picture is filled from.
fn target(of: u32) -> u32 {
    if of == glow::TEXTURE_BUFFER { glow::PIXEL_UNPACK_BUFFER } else { of }
}

/// How the rows of a kind of table are told: their layout, their channels, and the bytes of one.
fn layout(inner: u32) -> (u32, u32, usize) {
    match inner {
        glow::RG32UI => (glow::RG_INTEGER, glow::UNSIGNED_INT, 8),
        glow::RGBA32UI => (glow::RGBA_INTEGER, glow::UNSIGNED_INT, 16),
        glow::R32F => (glow::RED, glow::FLOAT, 4),
        _ => (glow::RGBA, glow::FLOAT, 16),
    }
}

/// The words of OpenGL's that are others here.
///
/// # Safety
/// As the OpenGL call of each name: on the thread its context is current on.
#[allow(clippy::missing_safety_doc)]
impl Es {
    /// `clock`: it has one of its own. `adds`: what is known of that by now.
    unsafe fn new(gl: glow::Context, clock: bool, known: Known, adds: Option<bool>) -> Result<Es, String> {
        let version = gl.version();
        let version = (version.major, version.minor);
        if version < (3, 0) {
            return Err(format!("its OpenGL ES is {}.{}, and 3.0 is needed", version.0, version.1));
        }
        if version < (3, 2) && !gl.supported_extensions().contains("GL_EXT_color_buffer_float") {
            return Err("it cannot draw into pictures of floats".into());
        }
        let adds = adds.unwrap_or_else(|| unsafe { adds_floats(&gl) }.unwrap_or(false));
        Ok(Es {
            gl,
            shaders: RefCell::default(),
            clock: if clock { Clock::Own } else { Clock::Waited { since: Instant::now(), told: RefCell::default(), begun: Cell::new(None) } },
            unit: Cell::new(0),
            bound: RefCell::new([None; UNITS]),
            tables: RefCell::default(),
            table: Cell::new(None),
            bytes: Cell::new(0),
            fresh: Cell::new(None),
            viewport: Cell::new([0; 4]),
            scissor: Cell::new([0; 4]),
            scissors: Cell::new(false),
            blends: Cell::new(false),
            program: Cell::new(None),
            known,
            adds,
        })
    }

    /// Whether it adds what it draws to whole floats.
    pub(crate) fn adds_floats(&self) -> bool {
        self.adds
    }

    /// Whether it has a clock of its own: else the card is waited for wherever one is read.
    pub(crate) fn has_a_clock(&self) -> bool {
        matches!(self.clock, Clock::Own)
    }

    fn known(&self) -> MutexGuard<'_, Programs> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ---- shaders ----------------------------------------------------------------------

    pub(crate) unsafe fn create_shader(&self, kind: u32) -> Result<glow::Shader, String> {
        let shader = unsafe { self.gl.create_shader(kind) }?;
        let stage = if kind == glow::VERTEX_SHADER { Stage::Vertex } else { Stage::Fragment };
        self.shaders.borrow_mut().insert(shader, Shader { stage, wrong: None, leaves: false });
        Ok(shader)
    }

    pub(crate) unsafe fn shader_source(&self, shader: glow::Shader, text: &str) {
        let mut shaders = self.shaders.borrow_mut();
        let Some(known) = shaders.get_mut(&shader) else { return };
        // (An effect's is in the host's wrapper: any but ours.)
        let ours = !text.contains("wavyEffect");
        match teller::told(Tongue::Es, text, known.stage, &crate::gl::rows, ours) {
            Ok(told) => {
                (known.wrong, known.leaves) = (None, told.text.contains("discard;"));
                unsafe { self.gl.shader_source(shader, &told.text) };
            }
            Err(why) => known.wrong = Some(why),
        }
    }

    /// Why it was not even handed to the card.
    fn wrong(&self, shader: glow::Shader) -> Option<String> {
        self.shaders.borrow().get(&shader).and_then(|s| s.wrong.clone())
    }

    pub(crate) unsafe fn compile_shader(&self, shader: glow::Shader) {
        if self.wrong(shader).is_none() {
            unsafe { self.gl.compile_shader(shader) };
        }
    }

    pub(crate) unsafe fn get_shader_compile_status(&self, shader: glow::Shader) -> bool {
        self.wrong(shader).is_none() && unsafe { self.gl.get_shader_compile_status(shader) }
    }

    pub(crate) unsafe fn get_shader_info_log(&self, shader: glow::Shader) -> String {
        self.wrong(shader).unwrap_or_else(|| unsafe { self.gl.get_shader_info_log(shader) })
    }

    pub(crate) unsafe fn attach_shader(&self, program: glow::Program, shader: glow::Shader) {
        if self.shaders.borrow().get(&shader).is_some_and(|s| s.leaves) {
            self.known().leaving.insert(program);
        }
        unsafe { self.gl.attach_shader(program, shader) };
    }

    pub(crate) unsafe fn delete_program(&self, program: glow::Program) {
        {
            let mut known = self.known();
            known.leaving.remove(&program);
            known.fours.retain(|(of, _), _| *of != program);
        }
        unsafe { self.gl.delete_program(program) };
    }

    pub(crate) unsafe fn delete_shader(&self, shader: glow::Shader) {
        self.shaders.borrow_mut().remove(&shader);
        unsafe { self.gl.delete_shader(shader) };
    }

    pub(crate) unsafe fn use_program(&self, program: Option<glow::Program>) {
        self.program.set(program);
        unsafe { self.gl.use_program(program) };
    }

    pub(crate) unsafe fn get_uniform_location(&self, program: glow::Program, name: &str) -> Option<glow::UniformLocation> {
        unsafe { self.gl.get_uniform_location(program, &es_name(name)) }
    }

    pub(crate) unsafe fn get_uniform_block_index(&self, program: glow::Program, name: &str) -> Option<u32> {
        unsafe { self.gl.get_uniform_block_index(program, &es_name(name)) }
    }

    /// An array of floats, which the shader has as fours of them.
    pub(crate) unsafe fn uniform_1_f32_slice(&self, at: Option<&glow::UniformLocation>, v: &[f32]) {
        let (Some(at), Some(program)) = (at, self.program.get()) else { return };
        let there = unsafe { self.fours(program, at) }.saturating_mul(4);
        unsafe {
            if v.len().is_multiple_of(4) {
                return self.gl.uniform_4_f32_slice(Some(at), &v[..v.len().min(there)]);
            }
            let mut fours = v.to_vec();
            fours.resize(v.len().next_multiple_of(4).min(there), 0.0);
            self.gl.uniform_4_f32_slice(Some(at), &fours);
        }
    }

    unsafe fn fours(&self, program: glow::Program, at: &glow::UniformLocation) -> usize {
        if let Some(many) = self.known().fours.get(&(program, *at)) {
            return *many;
        }
        let gl = &self.gl;
        let many = unsafe {
            let mut all = (0..gl.get_active_uniforms(program)).filter_map(|k| gl.get_active_uniform(program, k));
            all.find(|u| gl.get_uniform_location(program, &u.name).as_ref() == Some(at)).map_or(usize::MAX, |u| u.size.max(1) as usize)
        };
        self.known().fours.insert((program, *at), many);
        many
    }

    // ---- textures, and tables that are some ----------------------------------------------

    pub(crate) unsafe fn active_texture(&self, unit: u32) {
        self.unit.set((unit - glow::TEXTURE0) as usize % UNITS);
        unsafe { self.gl.active_texture(unit) };
    }

    pub(crate) unsafe fn bind_texture(&self, target: u32, texture: Option<glow::Texture>) {
        if target != glow::TEXTURE_BUFFER {
            self.bound.borrow_mut()[self.unit.get()] = texture;
            return unsafe { self.gl.bind_texture(target, texture) };
        }
        self.table.set(texture);
        let rows = texture.and_then(|t| self.tables.borrow_mut().entry(t).or_default().now());
        if rows.is_some() {
            unsafe { self.gl.bind_texture(glow::TEXTURE_2D, rows) };
        }
    }

    pub(crate) unsafe fn delete_texture(&self, texture: glow::Texture) {
        self.bound.borrow_mut().iter_mut().filter(|b| **b == Some(texture)).for_each(|b| *b = None);
        if let Some(rows) = self.tables.borrow_mut().remove(&texture) {
            rows.held.iter().flatten().for_each(|held| unsafe { self.gl.delete_texture(held.0) });
        }
        unsafe { self.gl.delete_texture(texture) };
    }

    /// Nothing has been asked for a while: what the tables were in let go. (Every one is filled
    /// before it is next read.)
    pub(crate) unsafe fn rest(&self) {
        for rows in self.tables.borrow_mut().values_mut() {
            rows.held.iter_mut().filter_map(Option::take).for_each(|(texture, _)| unsafe { self.gl.delete_texture(texture) });
        }
    }

    /// The rows in the buffer that is bound put into the table's next picture.
    pub(crate) unsafe fn tex_buffer(&self, _target: u32, inner: u32, _buffer: Option<glow::Buffer>) {
        let Some(table) = self.table.get() else { return };
        let mut tables = self.tables.borrow_mut();
        let rows = tables.entry(table).or_default();
        rows.turn = (rows.turn + 1) % TURNS;
        let (order, channel, one) = layout(inner);
        let many = self.bytes.get() / one;
        let (whole, rest) = (many / ACROSS, many % ACROSS);
        let down = (whole + usize::from(rest > 0)).max(1);
        unsafe {
            let place = &mut rows.held[rows.turn];
            if place.is_none_or(|(_, room)| room < down) {
                if let Some((old, _)) = place.take() {
                    self.gl.delete_texture(old);
                }
                let Ok(texture) = self.gl.create_texture() else { return };
                let room = down.next_power_of_two().max(4);
                self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                for (what, how) in [(glow::TEXTURE_MIN_FILTER, glow::NEAREST), (glow::TEXTURE_MAG_FILTER, glow::NEAREST), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
                    self.gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
                }
                self.gl.tex_storage_2d(glow::TEXTURE_2D, 1, inner, ACROSS as i32, room as i32);
                *place = Some((texture, room));
            }
            self.gl.bind_texture(glow::TEXTURE_2D, place.map(|(texture, _)| texture));
            if whole > 0 {
                self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, ACROSS as i32, whole as i32, order, channel, glow::PixelUnpackData::BufferOffset(0));
            }
            if rest > 0 {
                self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, whole as i32, rest as i32, 1, order, channel, glow::PixelUnpackData::BufferOffset((whole * ACROSS * one) as u32));
            }
            // (What was bound here is what is to be read here.)
            self.gl.bind_texture(glow::TEXTURE_2D, self.bound.borrow()[self.unit.get()]);
        }
    }

    // ---- buffers ------------------------------------------------------------------------

    pub(crate) unsafe fn bind_buffer(&self, of: u32, buffer: Option<glow::Buffer>) {
        unsafe { self.gl.bind_buffer(target(of), buffer) };
    }

    pub(crate) unsafe fn buffer_data_size(&self, of: u32, bytes: i32, usage: u32) {
        if of == glow::TEXTURE_BUFFER {
            self.bytes.set(bytes as usize);
        }
        unsafe { self.gl.buffer_data_size(target(of), bytes, usage) };
    }

    pub(crate) unsafe fn buffer_data_u8_slice(&self, of: u32, data: &[u8], usage: u32) {
        if of == glow::TEXTURE_BUFFER {
            self.bytes.set(data.len());
        }
        unsafe { self.gl.buffer_data_u8_slice(target(of), data, usage) };
    }

    pub(crate) unsafe fn map_buffer_range(&self, of: u32, from: i32, bytes: i32, access: u32) -> *mut u8 {
        unsafe { self.gl.map_buffer_range(target(of), from, bytes, access) }
    }

    pub(crate) unsafe fn unmap_buffer(&self, of: u32) {
        unsafe { self.gl.unmap_buffer(target(of)) };
    }

    // ---- drawing ------------------------------------------------------------------------

    pub(crate) unsafe fn bind_framebuffer(&self, of: u32, framebuffer: Option<glow::Framebuffer>) {
        self.fresh.set(None);
        unsafe { self.gl.bind_framebuffer(of, framebuffer) };
    }

    pub(crate) unsafe fn framebuffer_texture_2d(&self, of: u32, attachment: u32, texture_target: u32, texture: Option<glow::Texture>, level: i32) {
        self.fresh.set(None);
        unsafe { self.gl.framebuffer_texture_2d(of, attachment, texture_target, texture, level) };
    }

    /// As `Gl::only` has it.
    pub(crate) fn only(&self, width: i32, height: i32) {
        self.fresh.set(Some((width, height)));
    }

    /// Whether the program in use may leave out some of the pixels it is drawn over.
    fn leaves(&self) -> bool {
        self.program.get().is_none_or(|p| self.known().leaving.contains(&p))
    }

    /// Clear before the first thing that is drawn into a picture of which no more than so much
    /// is used, where that is drawn over all of it.
    pub(crate) unsafe fn draw_arrays(&self, kind: u32, first: i32, count: i32) {
        unsafe {
            if let Some((width, height)) = self.fresh.take() {
                let all = [0, 0, width, height];
                let over = !self.blends.get() && (kind, first, count) == (glow::TRIANGLES, 0, 3) && self.viewport.get() == all;
                if over && (!self.scissors.get() || self.scissor.get() == all) && !self.leaves() {
                    self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    self.clear_all(glow::COLOR_BUFFER_BIT);
                }
            }
            self.gl.draw_arrays(kind, first, count);
        }
    }

    /// Of the whole picture, whatever part of it is drawn into.
    unsafe fn clear_all(&self, what: u32) {
        unsafe {
            if self.scissors.get() {
                self.gl.disable(glow::SCISSOR_TEST);
            }
            self.gl.clear(what);
            if self.scissors.get() {
                self.gl.enable(glow::SCISSOR_TEST);
            }
        }
    }

    pub(crate) unsafe fn clear(&self, what: u32) {
        let used = self.fresh.take().is_some_and(|(width, height)| self.scissor.get() == [0, 0, width, height]);
        if used { unsafe { self.clear_all(what) } } else { unsafe { self.gl.clear(what) } }
    }

    pub(crate) unsafe fn draw_arrays_instanced(&self, kind: u32, first: i32, count: i32, many: i32) {
        self.fresh.set(None);
        unsafe { self.gl.draw_arrays_instanced(kind, first, count, many) };
    }

    pub(crate) unsafe fn viewport(&self, x: i32, y: i32, width: i32, height: i32) {
        self.viewport.set([x, y, width, height]);
        unsafe { self.gl.viewport(x, y, width, height) };
    }

    pub(crate) unsafe fn scissor(&self, x: i32, y: i32, width: i32, height: i32) {
        self.scissor.set([x, y, width, height]);
        unsafe { self.gl.scissor(x, y, width, height) };
    }

    pub(crate) unsafe fn enable(&self, what: u32) {
        self.switched(what, true);
        unsafe { self.gl.enable(what) };
    }

    pub(crate) unsafe fn disable(&self, what: u32) {
        self.switched(what, false);
        // (Nothing it draws is ever turned into another scale of light there.)
        if what != glow::FRAMEBUFFER_SRGB {
            unsafe { self.gl.disable(what) };
        }
    }

    fn switched(&self, what: u32, on: bool) {
        match what {
            glow::BLEND => self.blends.set(on),
            glow::SCISSOR_TEST => self.scissors.set(on),
            _ => {}
        }
    }

    // ---- the clock ------------------------------------------------------------------------

    /// The time by the processor's clock, once the card has done all it was told.
    unsafe fn waited(&self, since: &Instant) -> u64 {
        unsafe { self.gl.finish() };
        since.elapsed().as_nanos() as u64
    }

    pub(crate) unsafe fn create_query(&self) -> Result<glow::Query, String> {
        match &self.clock {
            Clock::Own => unsafe { self.gl.create_query() },
            Clock::Waited { told, .. } => {
                let mut told = told.borrow_mut();
                let next = told.len() as u32 + 1;
                told.insert(next, 0);
                Ok(glow::NativeQuery(NonZeroU32::new(next).unwrap_or(NonZeroU32::MIN)))
            }
        }
    }

    pub(crate) unsafe fn begin_query(&self, what: u32, query: glow::Query) {
        match &self.clock {
            Clock::Own => unsafe { self.gl.begin_query(what, query) },
            Clock::Waited { since, begun, .. } => begun.set(Some((query.0.get(), unsafe { self.waited(since) }))),
        }
    }

    pub(crate) unsafe fn end_query(&self, what: u32) {
        match &self.clock {
            Clock::Own => unsafe { self.gl.end_query(what) },
            Clock::Waited { since, begun, told } => {
                if let Some((query, from)) = begun.take() {
                    let now = unsafe { self.waited(since) };
                    told.borrow_mut().insert(query, now.saturating_sub(from));
                }
            }
        }
    }

    pub(crate) unsafe fn query_counter(&self, query: glow::Query, what: u32) {
        match &self.clock {
            Clock::Own => unsafe { self.gl.query_counter(query, what) },
            Clock::Waited { since, told, .. } => {
                let now = unsafe { self.waited(since) };
                told.borrow_mut().insert(query.0.get(), now);
            }
        }
    }

    pub(crate) unsafe fn get_query_parameter_u32(&self, query: glow::Query, what: u32) -> u32 {
        match &self.clock {
            Clock::Own => unsafe { self.gl.get_query_parameter_u32(query, what) },
            Clock::Waited { told, .. } => told.borrow().get(&query.0.get()).map_or(0, |v| u32::try_from(*v).unwrap_or(u32::MAX)),
        }
    }

    pub(crate) unsafe fn get_query_parameter_u64(&self, query: glow::Query, what: u32) -> u64 {
        match &self.clock {
            Clock::Own => unsafe { self.gl.get_query_parameter_u64(query, what) },
            Clock::Waited { told, .. } => told.borrow().get(&query.0.get()).copied().unwrap_or(0),
        }
    }

    // ---- what it is -------------------------------------------------------------------------

    pub(crate) unsafe fn get_parameter_i32(&self, what: u32) -> i32 {
        match what {
            // The rows a table has room for.
            glow::MAX_TEXTURE_BUFFER_SIZE => (ACROSS * DOWN) as i32,
            _ => unsafe { self.gl.get_parameter_i32(what) },
        }
    }
}

/// Whether a card adds what it draws to what is there in pictures of whole floats: tried, four
/// of a bit more than a quarter laid over one another, and what comes of it read back.
unsafe fn adds_floats(gl: &glow::Context) -> Result<bool, String> {
    const EVERYWHERE: &str = "#version 300 es\nvoid main() { vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }\n";
    const PART: &str = "#version 300 es\nprecision highp float;\nout vec4 drawn;\nvoid main() { drawn = vec4(0.25000003); }\n";
    unsafe {
        while gl.get_error() != glow::NO_ERROR {}
        let program = gl.create_program()?;
        for (kind, text) in [(glow::VERTEX_SHADER, EVERYWHERE), (glow::FRAGMENT_SHADER, PART)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, text);
            gl.compile_shader(shader);
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        let (array, frame) = (gl.create_vertex_array()?, gl.create_framebuffer()?);
        gl.bind_vertex_array(Some(array));
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
        gl.use_program(Some(program));
        gl.viewport(0, 0, 2, 2);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.enable(glow::BLEND);
        gl.blend_func(glow::ONE, glow::ONE);
        let mut all = true;
        for inner in [glow::RGBA32F, glow::R32F] {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, inner, 2, 2);
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            for _ in 0..4 {
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            let mut came = [0f32; 16];
            let bytes = std::slice::from_raw_parts_mut(came.as_mut_ptr().cast::<u8>(), size_of_val(&came));
            gl.read_pixels(0, 0, 2, 2, glow::RGBA, glow::FLOAT, glow::PixelPackData::Slice(Some(bytes)));
            // (To more digits than half a float has.)
            all &= came.chunks_exact(4).all(|pixel| (pixel[0] - 1.000_000_1).abs() < 3e-7);
            gl.delete_texture(texture);
        }
        gl.disable(glow::BLEND);
        gl.use_program(None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.bind_vertex_array(None);
        gl.delete_framebuffer(frame);
        gl.delete_vertex_array(array);
        gl.delete_program(program);
        let well = gl.get_error() == glow::NO_ERROR;
        while gl.get_error() != glow::NO_ERROR {}
        Ok(all && well)
    }
}

// ---- the way there ------------------------------------------------------------------------

extern "C" {
    fn dlopen(name: *const c_char, how: i32) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}
const RTLD_NOW: i32 = 2;

type Handle = *mut c_void;

/// EGL, as far as it is needed: found by name, for none of it to be asked of a system that
/// has it not.
#[derive(Clone, Copy)]
struct Egl {
    egl: Handle,
    gles: Handle,
}

macro_rules! ask {
    ($egl:expr, $name:literal, ($($t:ty),*) -> $gives:ty, ($($a:expr),*)) => {{
        let at = $egl.function($name);
        if at.is_null() {
            Default::default()
        } else {
            // SAFETY: EGL's function of that name, as its header has it.
            let call: unsafe extern "C" fn($($t),*) -> $gives = unsafe { std::mem::transmute(at) };
            unsafe { call($($a),*) }
        }
    }};
}

/// A handle, or none.
#[repr(transparent)]
#[derive(Clone, Copy)]
struct Given(Handle);

impl Default for Given {
    fn default() -> Given {
        Given(null_mut())
    }
}

impl Given {
    fn some(self) -> Option<Handle> {
        (!self.0.is_null()).then_some(self.0)
    }
}

const NONE: i32 = 0x3038;

impl Egl {
    fn open() -> Result<Egl, String> {
        let open = |name: &str| {
            let name = CString::new(name).unwrap_or_default();
            // SAFETY: a library of the system's, or, on a Mac, of the one who names it.
            unsafe { dlopen(name.as_ptr(), RTLD_NOW) }
        };
        let names = if cfg!(target_os = "android") {
            [vec!["libEGL.so".to_string()], vec!["libGLESv3.so".into(), "libGLESv2.so".into()]]
        } else {
            let folder = std::env::var("WAVY_FLO_ES").map_err(|_| "no OpenGL ES here")?;
            [vec![format!("{folder}/libEGL.dylib")], vec![format!("{folder}/libGLESv2.dylib")]]
        };
        let [egl, gles] = names.map(|names| names.iter().map(|name| open(name)).find(|h| !h.is_null()).unwrap_or(null_mut()));
        if egl.is_null() || gles.is_null() { Err("no OpenGL ES here".into()) } else { Ok(Egl { egl, gles }) }
    }

    fn function(&self, name: &CStr) -> *const c_void {
        // SAFETY: a name asked for in a library that is there.
        unsafe { dlsym(self.egl, name.as_ptr()) }
    }

    /// One of OpenGL ES's, whichever way it is had.
    fn drawing(&self, name: &CStr) -> *const c_void {
        let given: Given = ask!(self, c"eglGetProcAddress", (*const c_char) -> Given, (name.as_ptr()));
        // SAFETY: as above.
        given.some().unwrap_or_else(|| unsafe { dlsym(self.gles, name.as_ptr()) })
    }

    fn error(&self) -> String {
        let error: i32 = ask!(self, c"eglGetError", () -> i32, ());
        format!("EGL error 0x{error:x}")
    }

    fn display(&self) -> Option<Handle> {
        #[cfg(target_os = "macos")]
        {
            // (The one made of Metal, where there are several.)
            const ANGLE: u32 = 0x3202;
            const KIND: i32 = 0x3203;
            const METAL: i32 = 0x3489;
            let wanted = [KIND, METAL, NONE];
            let given: Given = ask!(self, c"eglGetPlatformDisplayEXT", (u32, Handle, *const i32) -> Given, (ANGLE, null_mut(), wanted.as_ptr()));
            if given.some().is_some() {
                return given.some();
            }
        }
        let given: Given = ask!(self, c"eglGetDisplay", (Handle) -> Given, (null_mut()));
        given.some()
    }

    /// A context, sharing what another has, and a surface nobody sees for it to be current with.
    fn context(&self, display: Handle, config: Handle, beside: Handle) -> Result<(Handle, Handle), String> {
        const VERSION: i32 = 0x3098;
        const WIDTH: i32 = 0x3057;
        const HEIGHT: i32 = 0x3056;
        let (three, small) = ([VERSION, 3, NONE], [WIDTH, 1, HEIGHT, 1, NONE]);
        let context: Given = ask!(self, c"eglCreateContext", (Handle, Handle, Handle, *const i32) -> Given, (display, config, beside, three.as_ptr()));
        let context = context.some().ok_or_else(|| format!("no OpenGL ES 3 ({})", self.error()))?;
        let surface: Given = ask!(self, c"eglCreatePbufferSurface", (Handle, Handle, *const i32) -> Given, (display, config, small.as_ptr()));
        let surface = surface.some().ok_or_else(|| format!("no surface for OpenGL ES ({})", self.error()))?;
        Ok((context, surface))
    }

    /// Whether the card has a clock of its own that tells how long something takes, and when
    /// it comes to something: some have the words for it and no more.
    fn has_a_clock(&self, gl: &glow::Context) -> bool {
        const BITS: u32 = 0x8864;
        let ask = self.drawing(c"glGetQueryivEXT");
        if ask.is_null() || !gl.supported_extensions().contains("GL_EXT_disjoint_timer_query") {
            return false;
        }
        // SAFETY: OpenGL ES's function of that name, as its header has it.
        let ask: unsafe extern "C" fn(u32, u32, *mut i32) = unsafe { std::mem::transmute(ask) };
        [glow::TIMESTAMP, glow::TIME_ELAPSED].into_iter().all(|what| {
            let mut bits = 0;
            unsafe { ask(what, BITS, &mut bits) };
            bits > 0
        })
    }

    fn take_up(&self, display: Handle, surface: Handle, context: Handle, known: Known, adds: Option<bool>) -> Result<Es, String> {
        let there: u32 = ask!(self, c"eglMakeCurrent", (Handle, Handle, Handle, Handle) -> u32, (display, surface, surface, context));
        if there == 0 {
            return Err(format!("its OpenGL ES would not be taken up ({})", self.error()));
        }
        // SAFETY: from here on that context is current on this thread.
        unsafe {
            let gl = glow::Context::from_loader_function_cstr(|name| {
                // (What asks for the time has names of its own there, all of it.)
                let own = match name.to_bytes() {
                    b"glGenQueries" => c"glGenQueriesEXT",
                    b"glDeleteQueries" => c"glDeleteQueriesEXT",
                    b"glBeginQuery" => c"glBeginQueryEXT",
                    b"glEndQuery" => c"glEndQueryEXT",
                    b"glQueryCounter" => c"glQueryCounterEXT",
                    b"glGetQueryObjectuiv" => c"glGetQueryObjectuivEXT",
                    b"glGetQueryObjectui64v" => c"glGetQueryObjectui64vEXT",
                    b"glGetQueryBufferObjectiv" => return null(),
                    _ => return self.drawing(name),
                };
                let own = self.drawing(own);
                if own.is_null() { self.drawing(name) } else { own }
            });
            let clock = self.has_a_clock(&gl);
            Es::new(gl, clock, known, adds)
        }
    }
}

/// A second context sharing the first one's textures and programs, for another thread to
/// take up.
pub(crate) struct Spare {
    egl: Egl,
    display: Handle,
    surface: Handle,
    context: Handle,
    known: Known,
    adds: bool,
}

// SAFETY: a context is any thread's, one at a time; this is its only holder.
unsafe impl Send for Spare {}

impl Spare {
    /// # Safety
    /// Called on the thread that will use the context.
    pub(crate) unsafe fn take_up(self) -> Result<Es, String> {
        self.egl.take_up(self.display, self.surface, self.context, self.known, Some(self.adds))
    }
}

/// The context, current on this thread, and one that shares its programs, where the system
/// gives that.
///
/// # Safety
/// Called on the thread that will use the context, once.
pub(crate) unsafe fn make() -> Result<(Es, Option<Spare>), String> {
    const SURFACE: i32 = 0x3033;
    const HIDDEN: i32 = 0x1;
    const RENDERS: i32 = 0x3040;
    const THREE: i32 = 0x40;
    const RED: i32 = 0x3024;
    const GREEN: i32 = 0x3023;
    const BLUE: i32 = 0x3022;
    const ALPHA: i32 = 0x3021;
    let egl = Egl::open()?;
    let display = egl.display().ok_or_else(|| format!("no display for OpenGL ES ({})", egl.error()))?;
    let up: u32 = ask!(egl, c"eglInitialize", (Handle, *mut i32, *mut i32) -> u32, (display, null_mut(), null_mut()));
    if up == 0 {
        return Err(format!("OpenGL ES did not start ({})", egl.error()));
    }
    let wanted = [SURFACE, HIDDEN, RENDERS, THREE, RED, 8, GREEN, 8, BLUE, 8, ALPHA, 8, NONE];
    let (mut config, mut many): (Handle, i32) = (null_mut(), 0);
    let found: u32 = ask!(egl, c"eglChooseConfig", (Handle, *const i32, *mut Handle, i32, *mut i32) -> u32, (display, wanted.as_ptr(), &mut config, 1, &mut many));
    if found == 0 || many < 1 {
        return Err(format!("no OpenGL ES 3 ({})", egl.error()));
    }
    let (context, surface) = egl.context(display, config, null_mut())?;
    let es = egl.take_up(display, surface, context, Known::default(), None)?;
    let spare = egl.context(display, config, context).ok().map(|(context, surface)| Spare { egl, display, surface, context, known: es.known.clone(), adds: es.adds });
    Ok((es, spare))
}
