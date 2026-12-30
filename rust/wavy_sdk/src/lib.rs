//! The effect SDK (sdk/wavy_effect.h, ABI 10) for Wavy-Flo's effect packs
//! written in Rust: the same C structures, laid out as C lays them out, and
//! the helpers plugins/pack_common.h gives the C++ packs, doing what they do.
//!
//! A pack is a `cdylib` exporting `wfxEffectCount` and `wfxEffectAt` (see
//! `export_effects!`), its descriptions statics that live as long as the
//! library. Everything that comes from the host -- pixels, values, a context
//! of an older, shorter kind -- is read as the C++ read it, and nothing in a
//! pack may panic: a release build ends the program on one.

use std::alloc::{GlobalAlloc, Layout};
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null;

pub mod memory;
pub mod plugin;
pub mod noise;
pub mod quick;
pub mod warp_mesh;

pub use wavy_lanes::squares::{runs, Runs, Squares, SQUARE};

pub const WFX_ABI_VERSION: u32 = 10;

// Parameter kinds.
pub const WFX_FLOAT: u32 = 1;
pub const WFX_BOOL: u32 = 2;
pub const WFX_CHOICE: u32 = 3;
pub const WFX_COLOR: u32 = 4;
pub const WFX_CURVE: u32 = 5;
pub const WFX_DATA: u32 = 6;
pub const WFX_BUTTON: u32 = 7;
pub const WFX_GROUP: u32 = 8;
pub const WFX_GROUP_END: u32 = 9;
pub const WFX_LAYER: u32 = 10;
pub const WFX_MASK: u32 = 11;
pub const WFX_POINT: u32 = 12;
pub const WFX_POINT_3D: u32 = 13;
/// Added after ABI 10, without changing it: a gradient of colour stops, in
/// WFX_GRADIENT_FLOATS values -- how many stops, then each stop's place (0 to
/// 1), red, green, blue and alpha (straight), and where its colour is half
/// way to the next one's (0 to 1; a half is the even blend), in order of
/// place. `gradient_at` reads one.
pub const WFX_GRADIENT: u32 = 14;
/// The most stops a gradient holds.
pub const WFX_GRADIENT_STOPS: usize = 12;
/// The values a gradient takes.
pub const WFX_GRADIENT_FLOATS: usize = 1 + WFX_GRADIENT_STOPS * 6;

// Parameter flags.
pub const WFX_PARAM_WHEEL: u32 = 1;
pub const WFX_PARAM_STILL: u32 = 2;
pub const WFX_PARAM_COLLAPSED: u32 = 4;
pub const WFX_PARAM_ANGLE: u32 = 8;
pub const WFX_PARAM_ALL_MASKS: u32 = 16;

// Effect flags.
pub const WFX_MOVES_ALONE: u32 = 1;
pub const WFX_PREMULTIPLIED: u32 = 2;
pub const WFX_WHOLE_LAYER: u32 = 4;
pub const WFX_PER_PIXEL: u32 = 8;
/// Added after ABI 10, without changing it: the picture follows the Main's sound (`Context::sound`).
pub const WFX_HEARS_SOUND: u32 = 16;
/// Added after ABI 10: its WFX_LAYER values name pictures it takes as inputs (`Context::layer_picture`).
pub const WFX_SEES_LAYERS: u32 = 32;
/// Added after ABI 10: it reads its own layer at other moments (`Context::layer_picture_at`).
pub const WFX_SEES_TIMES: u32 = 64;
/// Added after ABI 10: its shader draws what its process() draws, pixel for
/// pixel to the eye, at every setting it gives rounds for: the program may run
/// either, whichever is the quicker. Without it an effect that has both is
/// drawn by process().
pub const WFX_CARD: u32 = 128;
/// Added after ABI 10: half floats do for its shader, both for the picture it
/// reads and for what its rounds hand to one another -- colours, which it only
/// moves, mixes or blurs, so that one a hair off comes out a hair off. Not for
/// one that cuts by a threshold, counts levels, or whose rounds pass on places
/// or distances. The card then takes about a third less for it.
pub const WFX_HALVES: u32 = 256;
/// Added after ABI 10: what lies past the edges of the picture it is given it
/// takes for clear, wherever they are. Of a layer far larger than the frame it is
/// then given none of the clear room round the layer but what shows
/// (`Effect::reads`): room for long rays is many times the layer. Not for one
/// that minds where the picture ends -- that counts the pixels it blurs over, or
/// holds the last of them.
pub const WFX_CLEAR_BEYOND: u32 = 512;
/// Added after ABI 10, for one that takes all of its layer (WFX_WHOLE_LAYER): what
/// it draws lies along the layer's edges, within them -- a shadow or a glow inside, a
/// bevel, a ragged rim. On an Effect Layer over a part of the frame they are that
/// part's, whatever else it wears: it is then given no more of what lies beneath
/// than that and what it draws round it itself. Any other is given as much as all
/// of them draw round that and as those after it read, and what this one draws would
/// lie along the edges of that, out where nothing shows. Its process() is handed that
/// part where it lies in a larger picture: `stride` is then more than a row takes, as
/// `Pixels` minds.
pub const WFX_ALONG_EDGES: u32 = 1024;

/// Added after ABI 10: its process() goes by the squares it is told of. It makes no more
/// than what is wanted of its picture (`Context::wanted`), and reads for that nothing past
/// what it is given of it (`Context::given`), which is as far off as `reads` or
/// `reads_where` says it reads. Of a layer whose picture is another at every frame, and of
/// which the frame shows a part, only so much is then made -- a floor in perspective is six
/// times as large as what shows of it. Any other effect is given the whole of the picture
/// and makes the whole of it, and then so must every effect before it. (A text effect is
/// run so by itself, and so is one that says WFX_PER_PIXEL.)
pub const WFX_IN_PARTS: u32 = 2048;
/// Added after ABI 10: the rounds of its shader keep to what it says of how far it reads
/// (`reads`, `reads_where`): all of them together take nothing from further round a pixel
/// than that, and none leaves anything for the next at a place of its own in the picture,
/// as a table in a corner is. Of a layer of which the frame shows a part the graphics card
/// then draws every round over no more than that is made from; without it, every round but
/// the last over all of the picture. (One that runs in a single round need not say so.)
pub const WFX_ROUNDS_IN_PARTS: u32 = 4096;

/// What `Effect::any_size` answers of an effect that looks the same however large the
/// picture is that it is run over; and of one that does but along the picture's edges.
pub const WFX_ALIKE: i32 = 1;
pub const WFX_ALIKE_INSIDE: i32 = 2;

/// What a SoundRequest asks for (WfxSoundKind): bands' loudness, the sound's
/// shape, or one loudness.
pub const WFX_SOUND_SPECTRUM: i32 = 0;
pub const WFX_SOUND_WAVE: i32 = 1;
pub const WFX_SOUND_LEVEL: i32 = 2;

// Control states.
pub const WFX_CONTROL_DIMMED: u32 = 1;
pub const WFX_CONTROL_HIDDEN: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Parameter {
    pub struct_size: u32,
    pub kind: u32,
    pub id: *const c_char,
    pub label: *const c_char,
    pub minimum: f32,
    pub maximum: f32,
    pub initial: f32,
    pub step: f32,
    pub choices: *const c_char,
    pub unit: *const c_char,
    pub section: *const c_char,
    pub flags: u32,
    pub initial_color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Data {
    pub id: *const c_char,
    pub bytes: *const u8,
    pub size: i32,
}

pub type Job = unsafe extern "C" fn(begin: i32, end: i32, user: *mut c_void);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub struct_size: u32,
    pub depth: i32,
    pub seconds: f64,
    pub frame: f64,
    pub scale: f64,
    pub box_x: f64,
    pub box_y: f64,
    pub box_width: f64,
    pub box_height: f64,
    pub parallel_for: Option<unsafe extern "C" fn(count: i32, job: Option<Job>, user: *mut c_void)>,
    pub data_count: i32,
    pub data: *const Data,
    pub origin_x: i32,
    pub origin_y: i32,
    pub raster_width: i32,
    pub raster_height: i32,
    // Added after ABI 10 without changing it: read only when `struct_size` reaches
    // them (`Context::read` leaves what a smaller host did not give nought, so
    // None and null there). Each call below is handed the host's own context
    // pointer -- the one `process()` was given -- not the copy `read` makes.
    /// For WFX_HEARS_SOUND: the Main's sound at the moment drawn; fills `out[0..count)`
    /// and returns how many it measured (0, `out` cleared, where there is nothing to hear).
    pub sound: Option<unsafe extern "C" fn(context: *const Context, request: *const SoundRequest, out: *mut f32, count: i32) -> i32>,
    pub sound_host: *const c_void,
    /// For WFX_SEES_LAYERS: the picture of the layer a WFX_LAYER value names, over the
    /// whole raster, `stride` bytes a row; `placed` 0 where it lies in the Main, 1
    /// stretched over this layer's box. 1, or 0 with `out` cleared where there is none.
    /// Call it from process() itself, not from inside parallel_for.
    pub layer_picture: Option<unsafe extern "C" fn(context: *const Context, layer: i32, placed: i32, out: *mut c_void, stride: i32) -> i32>,
    pub layer_host: *const c_void,
    /// For WFX_SEES_TIMES: this layer's own picture `frames` frames from the moment
    /// drawn (below 0 before it), filled as `layer_picture` does.
    pub layer_picture_at: Option<unsafe extern "C" fn(context: *const Context, frames: f64, out: *mut c_void, stride: i32) -> i32>,
    pub times_host: *const c_void,
    /// The Main's frame rate (0 where the host does not say).
    pub frames_per_second: f64,
    /// For WFX_IN_PARTS: which parts of what process() makes are looked at after it, in
    /// squares of SQUARE pixels a side, a byte each, `squares_across` of them a row, row by
    /// row. Where one is nought nobody sees what lies there, and it may be left as it is.
    /// Null: all of it is looked at. (`Context::wanted` has it as `each_run` and its like
    /// take it.)
    pub wanted: *const u8,
    /// The same of the picture as it is given: where one is nought there is nothing in
    /// it that means anything, and nothing that is wanted is made from there -- by what
    /// the effect says of how far it reads (`Effect::reads`, `Effect::reads_where`).
    pub given: *const u8,
    pub squares_across: i32,
    pub squares_down: i32,
}
const _: () = assert!(std::mem::size_of::<Context>() == 184, "the ABI-10 WfxContext, with what was added after it");

/// What `Context::sound` is asked (WfxSoundRequest).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SoundRequest {
    pub struct_size: u32,
    pub kind: i32,
    pub layer: i32,
    pub reserved: i32,
    pub offset: f64,
    pub span: f64,
    pub low_hz: f32,
    pub high_hz: f32,
    pub range: f32,
    pub tilt: f32,
    pub fall: f32,
}
const _: () = assert!(std::mem::size_of::<SoundRequest>() == 56);

impl Context {
    /// The host's context, as much of it as it gave (`struct_size`), the rest
    /// nought -- what a C++ pack reading only what the size covers sees.
    /// None for none.
    ///
    /// # Safety
    /// `context` is null or the host's context, valid for its `struct_size` bytes.
    pub unsafe fn read(context: *const Context) -> Option<Context> {
        if context.is_null() {
            return None;
        }
        let size = (std::ptr::read_unaligned(context as *const u32) as usize).min(std::mem::size_of::<Context>());
        let mut out = std::mem::MaybeUninit::<Context>::zeroed();
        std::ptr::copy_nonoverlapping(context as *const u8, out.as_mut_ptr() as *mut u8, size);
        Some(out.assume_init())
    }

    /// The squares of what the effect makes that are looked at; None where all is.
    pub fn wanted(&self) -> Option<Squares<'_>> {
        self.squares(self.wanted)
    }

    /// The squares of the picture it is given that hold what they should; None where
    /// all do.
    pub fn given(&self) -> Option<Squares<'_>> {
        self.squares(self.given)
    }

    fn squares(&self, on: *const u8) -> Option<Squares<'_>> {
        let (across, down) = (usize::try_from(self.squares_across).ok()?, usize::try_from(self.squares_down).ok()?);
        if on.is_null() || across == 0 {
            return None;
        }
        // SAFETY: so many bytes, by the host's word, for as long as the call lasts.
        Some(Squares::new(unsafe { std::slice::from_raw_parts(on, across * down) }, across))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub struct_size: u32,
    pub context: *const Context,
    pub values: *const f32,
    pub value_count: i32,
    pub picture: *const f32,
    pub picture_width: i32,
    pub picture_height: i32,
    pub picture_stride: i32,
    pub picture_note: *const c_char,
    pub host: *mut c_void,
    pub set_data: Option<unsafe extern "C" fn(host: *mut c_void, id: *const c_char, bytes: *const u8, size: i32)>,
    pub message: Option<unsafe extern "C" fn(host: *mut c_void, text: *const c_char)>,
}

pub type Process = unsafe extern "C" fn(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    values: *const f32,
    value_count: i32,
    context: *const Context,
) -> i32;
pub type Inert = unsafe extern "C" fn(values: *const f32, value_count: i32) -> i32;
pub type Reach = unsafe extern "C" fn(values: *const f32, value_count: i32, scale: f64) -> f64;
pub type Prepare = unsafe extern "C" fn(values: *const f32, value_count: i32, context: *const Context) -> *mut c_void;
pub type Span = unsafe extern "C" fn(rgba: *mut f32, pixels: i32, prepared: *const c_void);
pub type Release = unsafe extern "C" fn(prepared: *mut c_void);
pub type ReachWithData = unsafe extern "C" fn(values: *const f32, value_count: i32, scale: f64, context: *const Context) -> f64;
pub type Pressed = unsafe extern "C" fn(button: *const c_char, press: *const Press) -> i32;
pub type Describe = unsafe extern "C" fn(context: *const Context, text: *mut c_char, capacity: i32) -> i32;
pub type ControlState = unsafe extern "C" fn(values: *const f32, value_count: i32, parameter: i32) -> u32;
pub type ShaderPasses = unsafe extern "C" fn(values: *const f32, value_count: i32, context: *const Context) -> i32;
/// `Effect::covers`: `height` rows of `width` floats, `stride` bytes apart, `prepared`
/// what the effect's `prepare` made. 0 where it wrote them all.
pub type Covers = unsafe extern "C" fn(amount: *mut f32, width: i32, height: i32, stride: i32, prepared: *const c_void, context: *const Context) -> i32;
/// `Effect::lies`: into `out` the left, the top, the right and the bottom of the box, in
/// the raster's pixels; what comes back is LIES_ANYWHERE, LIES_BY_ITSELF or LIES_AS_CUT.
pub type Lies = unsafe extern "C" fn(values: *const f32, value_count: i32, context: *const Context, out: *mut f64) -> i32;
/// `Effect::reads_where`: `made` the left, the top, the right and the bottom of a part of
/// what it makes, in the raster's pixels as `context` tells them; into `from` the same of
/// the part of the picture it is given that all of that is made from. (The pixel or two
/// that reading between pixels takes need not be counted, nor need it lie in the picture.)
/// 1 where it is told; 0 where that may be anywhere.
pub type ReadsWhere = unsafe extern "C" fn(values: *const f32, value_count: i32, context: *const Context, made: *const f64, from: *mut f64) -> i32;
/// Nothing is told of where it draws at these values: it leaves the picture it is given
/// about it, say.
pub const LIES_ANYWHERE: i32 = 0;
/// All that it leaves lies in the box, and is what it is whatever the picture it is
/// given.
pub const LIES_BY_ITSELF: i32 = 1;
/// All that it leaves lies in the box, and each pixel is made from that pixel of the
/// picture it is given, and none beside it: the layer cut to a shape.
pub const LIES_AS_CUT: i32 = 2;

/// `Effect::draws`: tells `drawing` the outlines of all that it draws at these values,
/// and what they are painted with. 1 where that is all it leaves, whatever the picture it
/// is given; 0 where at these values it cannot be told so, and is drawn as it is.
pub type Draws = unsafe extern "C" fn(values: *const f32, value_count: i32, context: *const Context, drawing: *mut Drawing) -> i32;
/// Takes one more closed outline: the x and the y of each of its `count` corners, in the
/// raster's pixels, straight from each to the next and from the last to the first. Which
/// way round it goes is all the same, and where several lie over one another they are
/// one. `cuts` 1: it is cut out of all the others.
pub type TakesOutline = unsafe extern "C" fn(host: *mut c_void, corners: *const f64, count: i32, cuts: i32);

/// What an effect draws, told as a drawing and not as pixels (`Effect::draws`): the
/// program hands it over with `outline` to be called for each of its outlines, and the
/// rest as what is left alone: black, hard, no halo.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Drawing {
    pub struct_size: u32,
    /// Nought.
    pub reserved: u32,
    pub host: *mut c_void,
    pub outline: Option<TakesOutline>,
    /// From one of these places to the other, in the raster's pixels, it goes from one
    /// colour to the other -- red, green, blue and alpha, 0 to 1, not multiplied by that
    /// -- and from one softness to the other; past them it stays as it is there.
    pub near: [f64; 2],
    pub far: [f64; 2],
    pub near_colour: [f32; 4],
    pub far_colour: [f32; 4],
    /// How soft its edges are at both: a Gaussian's sigma in the raster's pixels.
    pub near_softness: f64,
    pub far_softness: f64,
    /// The faint shade round it, seen where the drawing itself does not cover: how strong,
    /// 0 to 1, and how soft, as the edges are.
    pub halo: f64,
    pub halo_softness: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Effect {
    pub struct_size: u32,
    pub abi_version: u32,
    pub id: *const c_char,
    pub name: *const c_char,
    pub category: *const c_char,
    pub supported_depths: u32,
    pub flags: u32,
    pub parameter_count: i32,
    pub parameters: *const Parameter,
    pub process: Option<Process>,
    pub inert: Option<Inert>,
    pub varies: Option<Inert>,
    pub reach: Option<Reach>,
    pub prepare: Option<Prepare>,
    pub span: Option<Span>,
    pub release: Option<Release>,
    pub shader: *const c_char,
    pub reach_with_data: Option<ReachWithData>,
    pub pressed: Option<Pressed>,
    pub describe: Option<Describe>,
    pub help: *const *const c_char,
    pub control_state: Option<ControlState>,
    pub shader_passes: Option<ShaderPasses>,
    /// Added after ABI 10, without changing it (a description may still end
    /// before it): how far from a pixel lie the pixels it is made from, in the
    /// layer's own units at scale 1, `context` telling the layer's box in them;
    /// infinite where that may be anywhere on the layer. The most it is at any
    /// moment, at these values; the pixel or two that reading between pixels
    /// takes need not be counted.
    ///
    /// Not what `reach` says, which is how far past the layer it *draws*: a
    /// twirl reads across half the layer and draws nothing past it. A layer far
    /// larger than the frame is made only as far as it shows, and this much
    /// round that; for an effect that takes all of the layer (WFX_WHOLE_LAYER,
    /// WFX_SEES_LAYERS, WFX_SEES_TIMES) of the layer's box besides, so that it
    /// says here only how far it reads what it drew itself past that. An effect
    /// that does not say is given all of such a layer, the clear room round it
    /// too: always right, and slower.
    pub reads: Option<ReachWithData>,
    /// Added after `reads`, without changing the ABI either: how far past the
    /// picture it is to make lie the pixels it is made from, where there are any to
    /// be had there -- on an Effect Layer over a part of the frame, whose box that
    /// part is: what lies beneath goes on all round it. For an effect that takes all
    /// of its layer (WFX_WHOLE_LAYER) and moves its pixels about, as a mirror, a
    /// spin or a shake does; infinite where they may lie anywhere. `context` tells
    /// the picture it is to make, in the layer's own units at scale 1: the part it
    /// acts on, its box, and `box_x` and `box_y` round that on either side
    /// (`raster_width` and `raster_height` are that in whole pixels);
    /// `past_the_picture` works it out from where each place is taken from.
    ///
    /// One that takes all of its layer and says nothing here goes by its box, on an
    /// Effect Layer too: it is given that part, and as much round it as it draws
    /// there. So one wants it that draws along its layer's edges -- an inner shadow,
    /// a bevel, a torn edge --: given more, it would draw along that.
    pub reads_beneath: Option<ReachWithData>,
    /// Added after `reads_beneath`, without changing the ABI either: how much of each
    /// pixel is covered by what it draws, 0 to 1 -- the alpha its process() leaves
    /// there -- and nothing of its colours, which nobody looks at in a shadow. For an
    /// effect that draws by itself, whatever the picture it is given: a bird, a shape,
    /// a pattern of holes.
    ///
    /// Its `prepare` makes of the values, and of the context as the whole raster has
    /// it, what every part of that is drawn from: null where at these values it goes by
    /// the picture after all, and is drawn in full. This is asked for the raster a part
    /// at a time, several at once on several threads, each told where it lies
    /// (`raster_place`); `release` is given back what was prepared when all are done.
    /// What a layer throws its shadow with in 3D is drawn so, at every moment the
    /// shutter is open: a tenth of the work of as many pictures.
    pub covers: Option<Covers>,
    /// Added after `covers`, without changing the ABI either: where on the raster all of
    /// what process() leaves there lies at these values; beyond, every pixel comes out
    /// clear. `context` tells the raster (`raster_width`, `raster_height`), the layer's
    /// box on it and the scale, as process() is told them. For an effect that draws by
    /// itself, or cuts the layer to what it draws.
    ///
    /// The program then makes no more of the layer's picture than that: a bird in the
    /// middle of a layer as large as the frame, or in one room enough for all the ways
    /// its wings beat, is a picture as large as the bird. So the box is to hold all of it,
    /// what is soft round it too, and no more than about that.
    pub lies: Option<Lies>,
    /// Added after `lies`, without changing the ABI either: what it draws, told as
    /// outlines and what they are painted with. For an effect that draws shapes by itself.
    ///
    /// The program then draws them where they are seen, as large as they are there, at
    /// every moment the shutter is open at once, and softens them once, instead of making a
    /// picture for each of those moments and reading it through the camera. It does so for
    /// a layer that lies in depth, for a flat one that moves while what it shows does too,
    /// and for copies of a Repeater in depth that are seen large; process() draws all the
    /// others, and is to draw the same. They are asked for at a `scale` of the program's
    /// own choosing: a curve is to be made of as many straight pieces as it takes there.
    pub draws: Option<Draws>,
    /// Added after `draws`, without changing the ABI either: from which box of the picture
    /// it is given one box of what it makes is made. For an effect that reads far, but
    /// always in one place for one place: a twirl, a spin, a zoom. `reads` would have to
    /// say half the layer, though what lies at one side of it never comes from the other.
    /// Asked of what is wanted, a square or a few at a time, of an effect that says
    /// WFX_IN_PARTS, and of one whose shader the graphics card draws.
    pub reads_where: Option<ReadsWhere>,
    /// Added after `reads_where`, without changing the ABI either: whether at these values
    /// it looks the same however large the picture is that it is run over, but for what is
    /// smaller than one of its pixels. All it draws is measured on the layer
    /// (`Context::scale`); nothing goes by the picture's own pixels, as a grain, a dither
    /// or a mosaic of them does, or a threshold, whose edge lies between two rows of them.
    /// WFX_ALIKE where that is so. WFX_ALIKE_INSIDE where it is so
    /// but along the picture's edges, which lie at whole pixels and so elsewhere in
    /// another: it fills the picture to them, or pushes what it holds past them. 0 where it
    /// is not.
    ///
    /// Where a layer's effects end in a blur the program then draws its picture no finer
    /// than that blur leaves it, for all the effects before it as well: most often a
    /// fifth or a tenth of the pixels. (Not while an edge of the picture shows, where one of
    /// them says WFX_ALIKE_INSIDE.)
    pub any_size: Option<Inert>,
}

const _: () = assert!(
    std::mem::size_of::<Parameter>() == 88
        && std::mem::size_of::<Context>() == 184
        && std::mem::size_of::<Effect>() == 224
        && std::mem::offset_of!(Effect, reads) == 168
        && std::mem::offset_of!(Effect, reads_beneath) == 176
        && std::mem::offset_of!(Effect, covers) == 184
        && std::mem::offset_of!(Effect, lies) == 192
        && std::mem::offset_of!(Effect, draws) == 200
        && std::mem::offset_of!(Effect, reads_where) == 208
        && std::mem::offset_of!(Effect, any_size) == 216
        && std::mem::size_of::<Drawing>() == 120
        && std::mem::size_of::<Data>() == 24
);

/// The `reads` of an effect that reads just as far from a pixel as it draws
/// past the layer -- a blur, a glow, a shadow, a push --, out of its `reach`:
/// `.reading(reads_like!(blur_reach))`.
#[macro_export]
macro_rules! reads_like {
    ($reach:path) => {{
        unsafe extern "C" fn reads(values: *const f32, value_count: i32, scale: f64, _: *const $crate::Context) -> f64 {
            $reach(values, value_count, scale)
        }
        reads as $crate::ReachWithData
    }};
}

/// The `reads` of an effect that makes a pixel from that pixel alone, though it
/// is not to be run a strip at a time (WFX_PER_PIXEL), or from what lies in the
/// layer's box alone, which it takes all of (WFX_WHOLE_LAYER).
pub unsafe extern "C" fn reads_itself(_: *const f32, _: i32, _: f64, _: *const Context) -> f64 {
    0.0
}

/// The `reads` of an effect that may make a pixel from any other, or that goes
/// by the picture it is given -- its size, its corners, round its edges -- and not
/// by the layer's box in it: it is given all a small layer's picture would hold,
/// the clear room round the layer too.
pub unsafe extern "C" fn reads_all(_: *const f32, _: i32, _: f64, _: *const Context) -> f64 {
    f64::INFINITY
}

/// A pack's effects, those that take all of their layer (WFX_WHOLE_LAYER,
/// WFX_SEES_LAYERS, WFX_SEES_TIMES) and say nothing of how far they read said to
/// go by the layer's box (`reads_itself`): `Shared(going_by_the_box([...]))`. For
/// a pack whose every effect has been through the program's check
/// (`--check-effect`), which finds the one that should say `reads_all`.
pub const fn going_by_the_box<const N: usize>(mut effects: [Effect; N]) -> [Effect; N] {
    let mut i = 0;
    while i < N {
        if effects[i].flags & (WFX_WHOLE_LAYER | WFX_SEES_LAYERS | WFX_SEES_TIMES) != 0 && effects[i].reads.is_none() {
            effects[i].reads = Some(reads_itself);
        }
        i += 1;
    }
    effects
}

/// The `reads_beneath` of an effect that makes the pixel at each place of a
/// picture out of the one at `from` that place, both counted from the corner of the
/// picture it is to make (`context`, what it is told there): how far past that lie
/// the furthest. It is looked at closely all along the edges, and at places between
/// them: no more need be where neighbours are taken from neighbours, as a mirror, a
/// turn or a lens takes them. (A place that is not a number is taken from anywhere.)
pub fn past_the_picture(context: &Context, from: impl Fn(f64, f64) -> (f64, f64)) -> f64 {
    const ALONG: u32 = 64;
    const BETWEEN: u32 = 4;
    let (w, h) = picture_to_make(context);
    let mut past = 0f64;
    for (row, column) in (0..=ALONG).flat_map(|row| (0..=ALONG).map(move |column| (row, column))) {
        let edge = row % ALONG == 0 || column % ALONG == 0;
        if !edge && (row % BETWEEN != 0 || column % BETWEEN != 0) {
            continue;
        }
        let at = |k: u32, size: f64| f64::from(k) / f64::from(ALONG) * size;
        let (x, y) = from(at(column, w), at(row, h));
        if x.is_nan() || y.is_nan() {
            return f64::INFINITY;
        }
        past = [-x, x - w, -y, y - h].into_iter().fold(past, f64::max);
    }
    past
}

/// How large that picture is.
fn picture_to_make(context: &Context) -> (f64, f64) {
    (context.box_width + 2.0 * context.box_x, context.box_height + 2.0 * context.box_y)
}

/// The same of an effect that turns the picture about (x, y), by up to `angle`
/// either way, in radians: exactly, however far that is. What it takes may lie up to
/// `moved` further off besides, and is drawn `larger` times as large.
pub fn past_the_picture_turned(context: &Context, (x, y): (f64, f64), angle: f64, moved: f64, larger: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (w, h) = picture_to_make(context);
    let (right, down) = (w - x, h - y);
    let corners = [(-x, -y), (right, -y), (-x, down), (right, down)];
    // Each side in turn, a quarter further round than the one before: a corner comes
    // as far that way as it is from (x, y) once it is turned to face it.
    [right, down, x, y].into_iter().zip(0..4).fold(0f64, |past, (side, quarter)| {
        let far = corners.iter().fold(f64::NEG_INFINITY, |far, (dx, dy)| {
            let off = (dy.atan2(*dx) - f64::from(quarter) * FRAC_PI_2).rem_euclid(2.0 * PI);
            far.max(dx.hypot(*dy) * (off.min(2.0 * PI - off) - angle).max(0.0).cos())
        });
        past.max((far + moved) / larger - side)
    })
}

/// The box that a part of a picture -- its left, top, right and bottom -- comes to lie in,
/// turned about (x, y) by any angle from one to another, in radians: for the `reads_where`
/// of an effect that turns what it is given, by so much here and so much there.
pub fn turned([left, top, right, bottom]: [f64; 4], (x, y): (f64, f64), (from, to): (f64, f64)) -> [f64; 4] {
    // Its middle goes round, and none of it is further from that than its corners are.
    let (dx, dy) = ((left + right) / 2.0 - x, (top + bottom) / 2.0 - y);
    let (far, round) = (dx.hypot(dy), (right - left).hypot(bottom - top) / 2.0);
    let mut b = [-far, -far, far, far];
    if to - from < std::f64::consts::PI {
        let at = |angle: f64| (dx * angle.cos() - dy * angle.sin(), dx * angle.sin() + dy * angle.cos());
        let ((ax, ay), (zx, zy)) = (at(from), at(to));
        // On its way it is furthest off where it goes over one of the axes, or else at an end.
        if !(ay >= 0.0 && zy < 0.0) {
            b[0] = ax.min(zx);
        }
        if !(ax < 0.0 && zx >= 0.0) {
            b[1] = ay.min(zy);
        }
        if !(ay < 0.0 && zy >= 0.0) {
            b[2] = ax.max(zx);
        }
        if !(ax >= 0.0 && zx < 0.0) {
            b[3] = ay.max(zy);
        }
    }
    [x + b[0] - round, y + b[1] - round, x + b[2] + round, y + b[3] + round]
}

/// The boxes of a `reads_where`: the part that is made, and the place for the one it is
/// made from.
///
/// # Safety
/// `made` holds the four numbers the host gives.
pub unsafe fn part_made(made: *const f64) -> [f64; 4] {
    std::ptr::read_unaligned(made as *const [f64; 4])
}

/// So at any values.
unsafe extern "C" fn alike(_values: *const f32, _value_count: i32) -> i32 {
    WFX_ALIKE
}
unsafe extern "C" fn alike_inside(_values: *const f32, _value_count: i32) -> i32 {
    WFX_ALIKE_INSIDE
}

impl Effect {
    /// The effect drawn by its process() alone, though it carries a shader:
    /// there are settings the two draw apart (WFX_CARD taken off).
    pub const fn by_process(mut self) -> Effect {
        self.flags &= !WFX_CARD;
        self
    }

    /// The effect, half floats doing for its shader (WFX_HALVES).
    pub const fn halves(mut self) -> Effect {
        self.flags |= WFX_HALVES;
        self
    }

    /// The effect, all clear to it past the picture's edges (WFX_CLEAR_BEYOND).
    pub const fn clear_beyond(mut self) -> Effect {
        self.flags |= WFX_CLEAR_BEYOND;
        self
    }

    /// The effect, what it draws lying along its layer's edges, within them
    /// (WFX_ALONG_EDGES).
    pub const fn along_edges(mut self) -> Effect {
        self.flags |= WFX_ALONG_EDGES;
        self
    }

    /// The effect, making no more of its picture than is wanted (WFX_IN_PARTS).
    pub const fn in_parts(mut self) -> Effect {
        self.flags |= WFX_IN_PARTS;
        self
    }

    /// The effect, the rounds of its shader together reading no further than it says
    /// (WFX_ROUNDS_IN_PARTS).
    pub const fn rounds_in_parts(mut self) -> Effect {
        self.flags |= WFX_ROUNDS_IN_PARTS;
        self
    }

    /// The effect, looking the same however large the picture is that it is run over,
    /// whatever its values (`any_size`).
    pub const fn at_any_size(mut self) -> Effect {
        self.any_size = Some(alike);
        self
    }

    /// The effect, looking so but along the picture's edges (`any_size`).
    pub const fn at_any_size_inside(mut self) -> Effect {
        self.any_size = Some(alike_inside);
        self
    }

    /// The effect, looking so where `at` says it does at its values (`any_size`).
    pub const fn at_any_size_where(mut self, at: Inert) -> Effect {
        self.any_size = Some(at);
        self
    }

    /// The effect, telling how far from a pixel it reads (`reads`).
    pub const fn reading(mut self, reads: ReachWithData) -> Effect {
        self.reads = Some(reads);
        self
    }

    /// The effect, telling how far past the picture it is to make it reads what lies
    /// beneath an Effect Layer (`reads_beneath`).
    pub const fn reading_beneath(mut self, reads: ReachWithData) -> Effect {
        self.reads_beneath = Some(reads);
        self
    }

    /// The effect, telling how much of each pixel it covers by itself (`covers`), out
    /// of what `prepare` makes and `release` takes back.
    pub const fn covering(mut self, prepare: Prepare, covers: Covers, release: Release) -> Effect {
        (self.prepare, self.covers, self.release) = (Some(prepare), Some(covers), Some(release));
        self
    }

    /// The effect, telling where all of what it leaves lies (`lies`).
    pub const fn lying(mut self, lies: Lies) -> Effect {
        self.lies = Some(lies);
        self
    }

    /// The effect, telling what it draws as outlines (`draws`).
    pub const fn drawing(mut self, draws: Draws) -> Effect {
        self.draws = Some(draws);
        self
    }

    /// The effect, telling from where a part of what it makes is made (`reads_where`).
    pub const fn reading_where(mut self, reads: ReadsWhere) -> Effect {
        self.reads_where = Some(reads);
        self
    }

    /// An effect with nothing optional: the C++ packs' `{sizeof(WfxEffect),
    /// WFX_ABI_VERSION, id, name, category, depths, flags, COUNT(parameters)}`.
    pub const fn new(id: &CStr, name: &CStr, category: &CStr, supported_depths: u32, flags: u32, parameters: &'static [Parameter]) -> Effect {
        Effect {
            struct_size: std::mem::size_of::<Effect>() as u32,
            abi_version: WFX_ABI_VERSION,
            id: id.as_ptr(),
            name: name.as_ptr(),
            category: category.as_ptr(),
            supported_depths,
            flags,
            parameter_count: parameters.len() as i32,
            parameters: parameters.as_ptr(),
            process: None,
            inert: None,
            varies: None,
            reach: None,
            prepare: None,
            span: None,
            release: None,
            shader: null(),
            reach_with_data: None,
            pressed: None,
            describe: None,
            help: null(),
            control_state: None,
            shader_passes: None,
            reads: None,
            reads_beneath: None,
            covers: None,
            lies: None,
            draws: None,
            reads_where: None,
            any_size: None,
        }
    }
}

/// Descriptions held in statics: they point at other statics only, and are
/// never changed, so every thread may read them.
#[repr(transparent)]
pub struct Shared<T>(pub T);
// SAFETY: what is shared is read only, and points at 'static data.
unsafe impl<T> Sync for Shared<T> {}

/// A static C text from a `&'static str` that ends in a NUL (the shaders,
/// put together with `concat!`).
pub const fn text(s: &'static str) -> *const c_char {
    let bytes = s.as_bytes();
    assert!(!bytes.is_empty() && bytes[bytes.len() - 1] == 0, "a C text ends in a NUL");
    bytes.as_ptr() as *const c_char
}

const fn or_null(s: Option<&CStr>) -> *const c_char {
    match s {
        Some(s) => s.as_ptr(),
        None => null(),
    }
}

// Declarations, written the way they read in the panel (pack_common.h).
pub const fn number(
    id: &CStr,
    label: &CStr,
    minimum: f32,
    maximum: f32,
    initial: f32,
    step: f32,
    unit: Option<&CStr>,
    section: Option<&CStr>,
) -> Parameter {
    Parameter {
        struct_size: std::mem::size_of::<Parameter>() as u32,
        kind: WFX_FLOAT,
        id: id.as_ptr(),
        label: label.as_ptr(),
        minimum,
        maximum,
        initial,
        step,
        choices: null(),
        unit: or_null(unit),
        section: or_null(section),
        flags: 0,
        initial_color: [0.0; 4],
    }
}
pub const fn toggle(id: &CStr, label: &CStr, initial: bool, section: Option<&CStr>) -> Parameter {
    Parameter {
        struct_size: std::mem::size_of::<Parameter>() as u32,
        kind: WFX_BOOL,
        id: id.as_ptr(),
        label: label.as_ptr(),
        minimum: 0.0,
        maximum: 1.0,
        initial: if initial { 1.0 } else { 0.0 },
        step: 1.0,
        choices: null(),
        unit: null(),
        section: or_null(section),
        flags: 0,
        initial_color: [0.0; 4],
    }
}
pub const fn choice(id: &CStr, label: &CStr, choices: &CStr, count: i32, initial: i32) -> Parameter {
    Parameter {
        struct_size: std::mem::size_of::<Parameter>() as u32,
        kind: WFX_CHOICE,
        id: id.as_ptr(),
        label: label.as_ptr(),
        minimum: 0.0,
        maximum: (count - 1) as f32,
        initial: initial as f32,
        step: 1.0,
        choices: choices.as_ptr(),
        unit: null(),
        section: null(),
        flags: 0,
        initial_color: [0.0; 4],
    }
}
const fn plain(kind: u32, id: *const c_char, label: &CStr) -> Parameter {
    Parameter {
        struct_size: std::mem::size_of::<Parameter>() as u32,
        kind,
        id,
        label: label.as_ptr(),
        minimum: 0.0,
        maximum: 0.0,
        initial: 0.0,
        step: 0.0,
        choices: null(),
        unit: null(),
        section: null(),
        flags: 0,
        initial_color: [0.0; 4],
    }
}
/// A twirl in Effect Setting holding the controls up to its group_end() (SDK 7).
pub const fn group(label: &CStr, collapsed: bool) -> Parameter {
    let mut p = plain(WFX_GROUP, null(), label);
    p.flags = if collapsed { WFX_PARAM_COLLAPSED } else { 0 };
    p
}
pub const fn group_end() -> Parameter {
    plain(WFX_GROUP_END, null(), c"")
}
pub const fn color(id: &CStr, label: &CStr, r: f32, g: f32, b: f32, a: f32) -> Parameter {
    let mut p = plain(WFX_COLOR, id.as_ptr(), label);
    p.maximum = 1.0;
    p.initial_color = [r, g, b, a];
    p
}
/// A colour chosen on a wheel, starting at the middle grey the wheels rest on.
pub const fn wheel(id: &CStr, label: &CStr) -> Parameter {
    let grey = 128.0f32 / 255.0;
    let mut p = color(id, label, grey, grey, grey, 1.0);
    p.flags = WFX_PARAM_WHEEL;
    p
}
pub const fn curve(id: &CStr, label: &CStr) -> Parameter {
    let mut p = plain(WFX_CURVE, id.as_ptr(), label);
    p.maximum = 1.0;
    p
}
pub const fn layer(id: &CStr, label: &CStr, section: Option<&CStr>) -> Parameter {
    let mut p = plain(WFX_LAYER, id.as_ptr(), label);
    p.minimum = -1.0;
    p.maximum = 10000.0;
    p.initial = -1.0;
    p.step = 1.0;
    p.section = or_null(section);
    p.flags = WFX_PARAM_STILL;
    p
}
pub const fn mask(id: &CStr, label: &CStr, allow_all: bool, section: Option<&CStr>) -> Parameter {
    let mut p = plain(WFX_MASK, id.as_ptr(), label);
    p.minimum = if allow_all { -2.0 } else { -1.0 };
    p.maximum = 10000.0;
    p.initial = -1.0;
    p.step = 1.0;
    p.section = or_null(section);
    p.flags = WFX_PARAM_STILL | if allow_all { WFX_PARAM_ALL_MASKS } else { 0 };
    p
}
/// A point in percent of the layer's box from its top-left (50, 50 the middle).
pub const fn point(id: &CStr, label: &CStr, x: f32, y: f32, section: Option<&CStr>) -> Parameter {
    let mut p = plain(WFX_POINT, id.as_ptr(), label);
    p.minimum = -100000.0;
    p.maximum = 100000.0;
    p.step = 1.0;
    p.unit = c" %".as_ptr();
    p.section = or_null(section);
    p.initial_color = [x, y, 0.0, 0.0];
    p
}
/// A gradient of colour stops: black to white until it is set.
pub const fn gradient(id: &CStr, label: &CStr, section: Option<&CStr>) -> Parameter {
    let mut p = plain(WFX_GRADIENT, id.as_ptr(), label);
    p.section = or_null(section);
    p.initial_color = [0.0, 0.0, 0.0, 1.0];
    p
}

/// One stop of a gradient: its place along it (0 to 1), its colour (straight
/// RGBA) and where, between it and the next stop, the colour is half the one
/// and half the other (0 to 1; 0.5 blends evenly).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub at: f32,
    pub rgba: [f32; 4],
    pub mid: f32,
}

impl GradientStop {
    pub const fn new(at: f32, rgba: [f32; 4]) -> GradientStop {
        GradientStop { at, rgba, mid: 0.5 }
    }
}

/// Black to white: a gradient no one has set.
pub const PLAIN_GRADIENT: [GradientStop; 2] = [GradientStop::new(0.0, [0.0, 0.0, 0.0, 1.0]), GradientStop::new(1.0, [1.0, 1.0, 1.0, 1.0])];

/// Stops put right: places, colours and halfway points within 0 and 1 (what
/// is not a number taken as 0), in order of place, at most
/// WFX_GRADIENT_STOPS of them; a lone stop doubled and none at all black to
/// white, so there are always two.
pub fn gradient_tidied(stops: &[GradientStop]) -> Vec<GradientStop> {
    let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let mut out: Vec<GradientStop> = stops
        .iter()
        .take(WFX_GRADIENT_STOPS)
        .map(|s| GradientStop { at: unit(s.at), rgba: s.rgba.map(unit), mid: if s.mid.is_finite() { s.mid.clamp(0.01, 0.99) } else { 0.5 } })
        .collect();
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    match out.len() {
        0 => PLAIN_GRADIENT.to_vec(),
        1 => vec![GradientStop { at: 0.0, ..out[0] }, GradientStop { at: 1.0, ..out[0] }],
        _ => out,
    }
}

/// A gradient's values (WFX_GRADIENT) from its stops, put right first.
pub fn gradient_values(stops: &[GradientStop]) -> [f32; WFX_GRADIENT_FLOATS] {
    let stops = gradient_tidied(stops);
    let mut v = [0.0; WFX_GRADIENT_FLOATS];
    v[0] = stops.len() as f32;
    for (k, s) in stops.iter().enumerate() {
        v[1 + k * 6..1 + k * 6 + 6].copy_from_slice(&[s.at, s.rgba[0], s.rgba[1], s.rgba[2], s.rgba[3], s.mid]);
    }
    v
}

/// A gradient's stops, read back from its values.
pub fn gradient_stops(values: &[f32]) -> Vec<GradientStop> {
    if values.len() < WFX_GRADIENT_FLOATS {
        return PLAIN_GRADIENT.to_vec();
    }
    let n = if values[0].is_finite() { (values[0].round() as usize).clamp(0, WFX_GRADIENT_STOPS) } else { 0 };
    let stops: Vec<GradientStop> = (0..n)
        .map(|k| {
            let s = &values[1 + k * 6..1 + k * 6 + 6];
            GradientStop { at: s[0], rgba: [s[1], s[2], s[3], s[4]], mid: s[5] }
        })
        .collect();
    gradient_tidied(&stops)
}

/// A gradient's colour at `t` (0 to 1), straight RGBA, from its values as the
/// host hands them over (WFX_GRADIENT): the very sum a shader's wavyGradient
/// makes. Between two stops the blend bends so it is half and half at their
/// halfway point.
pub fn gradient_at(values: &[f32], t: f32) -> [f32; 4] {
    if values.len() < WFX_GRADIENT_FLOATS {
        return [0.0; 4];
    }
    let n = if values[0].is_finite() { (values[0] + 0.5).clamp(1.0, WFX_GRADIENT_STOPS as f32) as usize } else { 1 };
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let stop = |k: usize| &values[1 + k * 6..1 + k * 6 + 6];
    let colour = |s: &[f32]| [s[1], s[2], s[3], s[4]];
    if t <= stop(0)[0] {
        return colour(stop(0));
    }
    for k in 0..n - 1 {
        let (a, b) = (stop(k), stop(k + 1));
        if t <= b[0] {
            let f = if b[0] > a[0] { (t - a[0]) / (b[0] - a[0]) } else { 1.0 };
            let f = f.powf(0.5f32.ln() / a[5].clamp(0.01, 0.99).ln());
            return [0, 1, 2, 3].map(|c| a[1 + c] * (1.0 - f) + b[1 + c] * f);
        }
    }
    colour(stop(n - 1))
}

/// The same with a depth: x and y in percent, z in layer pixels.
pub const fn point_3d(id: &CStr, label: &CStr, x: f32, y: f32, z: f32, section: Option<&CStr>) -> Parameter {
    let mut p = plain(WFX_POINT_3D, id.as_ptr(), label);
    p.minimum = -100000.0;
    p.maximum = 100000.0;
    p.step = 1.0;
    p.section = or_null(section);
    p.initial_color = [x, y, z, 0.0];
    p
}
pub const fn angle(id: &CStr, label: &CStr, initial: f32, section: Option<&CStr>) -> Parameter {
    let mut p = plain(WFX_FLOAT, id.as_ptr(), label);
    p.minimum = -360000.0;
    p.maximum = 360000.0;
    p.initial = initial;
    p.step = 1.0;
    p.unit = c"\u{b0}".as_ptr();
    p.section = or_null(section);
    p.flags = WFX_PARAM_ANGLE;
    p
}

/// A value by position, or its default when the host sent fewer, or one
/// that is not a number.
#[inline]
pub fn value(values: &[f32], index: usize, fallback: f32) -> f32 {
    match values.get(index) {
        Some(&v) if v.is_finite() => v,
        _ => fallback,
    }
}
/// The same, divided in double precision, the way the effects always divided
/// a saved setting: 40 / 100. rounds to a float once, not twice.
#[inline]
pub fn divided(values: &[f32], index: usize, fallback: f32, by: f64) -> f32 {
    (f64::from(value(values, index, fallback)) / by) as f32
}

/// The host's values as a slice: none for a null pointer or a count below one.
///
/// # Safety
/// `values` holds `count` floats when it is not null.
pub unsafe fn values<'a>(values: *const f32, count: i32) -> &'a [f32] {
    if values.is_null() || count <= 0 {
        &[]
    } else {
        std::slice::from_raw_parts(values, count as usize)
    }
}

/// Where the pixels handed over lie in the layer's raster, and the raster's
/// size: the whole buffer for a host that does not say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterPlace {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
pub fn raster_place(context: &Context, width: i32, height: i32) -> RasterPlace {
    // Context::read leaves what an older host did not give at nought.
    if context.raster_width > 0 && context.raster_height > 0 {
        return RasterPlace { x: context.origin_x, y: context.origin_y, width: context.raster_width, height: context.raster_height };
    }
    RasterPlace { x: 0, y: 0, width, height }
}

/// Makes a function, and with it whatever it is told to put in place, a second time
/// for the processors of a PC that work on eight numbers at once (see
/// `wavy_lanes::at_best`), and calls the one this processor runs best. What it is
/// handed is all it does: the compiler sees a loop by itself, with the pixels it
/// writes and what it reads apart, before it is put among the rest.
macro_rules! made_twice {
    ($name:ident<$f:ident: $kind:path>($($arg:ident: $ty:ty),*) $body:block) => {
        #[inline(always)]
        fn $name<$f: $kind>($($arg: $ty),*) {
            fn plain<$f: $kind>($($arg: $ty),*) $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt,f16c,movbe")]
                fn wide<$f: $kind>($($arg: $ty),*) $body
                if wavy_lanes::eight_at_once() {
                    // SAFETY: the processor has what it is made for.
                    return unsafe { wide($($arg),*) };
                }
            }
            plain($($arg),*)
        }
    };
}
made_twice!(some_rows<F: Fn(i32, i32)>(f: &F, begin: i32, end: i32) { f(begin, end) });
made_twice!(one_row<F: Fn(i32, &mut [f32])>(row: &F, y: i32, pixels: &mut [f32]) { row(y, pixels) });

/// Rows split across the host's workers; each call of `f` gets rows of its own.
///
/// `f` is made twice, the second time for processors that work on eight numbers at
/// once, up to twice as fast: write it in the call and `#[inline(always)]` before it,
/// and before the small functions it calls for every pixel. (Without it the compiler
/// may make a long one once only, the slower way.)
///
/// ```ignore
/// for_rows(&context, height, #[inline(always)] |from, to| { ... });
/// ```
pub fn for_rows<F: Fn(i32, i32) + Sync>(context: &Context, rows: i32, f: F) {
    unsafe extern "C" fn job<F: Fn(i32, i32)>(begin: i32, end: i32, user: *mut c_void) {
        // SAFETY: `user` is the `f` below, alive until parallelFor returns.
        some_rows(unsafe { &*(user as *const F) }, begin, end);
    }
    on_workers(context, rows, job::<F>, &f as *const F as *mut c_void);
}

/// Every row of a picture on the host's workers: `row(y, pixels)` with row y's
/// `width` pixels, four floats each. Made twice as `for_rows` makes `f`.
pub fn each_row<F: Fn(i32, &mut [f32]) + Sync>(pixels: Pixels, width: i32, height: i32, context: &Context, row: F) {
    struct Rows<'a, F> {
        pixels: Pixels,
        floats: usize,
        row: &'a F,
    }
    unsafe extern "C" fn job<F: Fn(i32, &mut [f32])>(begin: i32, end: i32, user: *mut c_void) {
        // SAFETY: `user` is the `all` below, alive until parallelFor returns.
        let all = unsafe { &*(user as *const Rows<F>) };
        for y in begin..end {
            // SAFETY: row y of the host's picture, this worker's alone.
            one_row(all.row, y, unsafe { all.pixels.floats(y, all.floats) });
        }
    }
    let all = Rows { pixels, floats: width.max(0) as usize * 4, row: &row };
    on_workers(context, height, job::<F>, &all as *const Rows<F> as *mut c_void);
}

/// The same with only what is looked at afterwards (`Context::wanted`): `run(y, x, pixels)`
/// with the pixels of row y from column x on, so many as are wanted of it at a stretch. A
/// run begins at a whole number of SQUARE pixels, and ends at one or at the row's end.
pub fn each_run<F: Fn(i32, i32, &mut [f32]) + Sync>(pixels: Pixels, width: i32, height: i32, context: &Context, run: F) {
    let wanted = context.wanted();
    let across = width.max(0) as usize;
    each_row(pixels, width, height, context, #[inline(always)] |y, row| {
        for (from, to) in runs(wanted, y as usize, across) {
            run(y, from as i32, &mut row[from * 4..to * 4]);
        }
    });
}

/// A stretch of pixels handed over by itself, as an effect's `span` gets it: made
/// twice as `for_rows` makes its `f`.
pub fn stretch<F: Fn(&mut [f32])>(pixels: &mut [f32], f: F) {
    let row = {
        #[inline(always)]
        |_: i32, pixels: &mut [f32]| f(pixels)
    };
    one_row(&row, 0, pixels);
}

/// `job` over 0..rows on the host's workers, or here where it has none.
fn on_workers(context: &Context, rows: i32, job: unsafe extern "C" fn(i32, i32, *mut c_void), user: *mut c_void) {
    // SAFETY: the host's call returns when every worker has, and `user` lives longer.
    unsafe {
        match context.parallel_for {
            Some(parallel_for) => parallel_for(rows, Some(job), user),
            None => job(0, rows, user),
        }
    }
}

/// A picture handed over: rows of `stride` bytes. Rows handed to different
/// threads are different rows.
#[derive(Clone, Copy)]
pub struct Pixels {
    base: *mut u8,
    stride: isize,
}
// SAFETY: each worker touches only the rows it was given (for_rows).
unsafe impl Sync for Pixels {}
unsafe impl Send for Pixels {}
impl Pixels {
    pub fn new(base: *mut c_void, stride: i32) -> Pixels {
        Pixels { base: base as *mut u8, stride: stride as isize }
    }
    /// Row `y` as `count` floats.
    ///
    /// # Safety
    /// Row `y` exists, holds `count` floats, and no other thread has it.
    #[allow(clippy::mut_from_ref)]
    #[inline(always)]
    pub unsafe fn floats(&self, y: i32, count: usize) -> &mut [f32] {
        std::slice::from_raw_parts_mut(self.base.offset(y as isize * self.stride) as *mut f32, count)
    }
    /// Row `y`'s first float, for reading a row other workers read too
    /// (no reference to it is made).
    ///
    /// # Safety
    /// Row `y` exists.
    #[inline(always)]
    pub unsafe fn row_ptr(&self, y: i32) -> *mut f32 {
        self.base.offset(y as isize * self.stride) as *mut f32
    }
}

/// std::clamp: `low` when below it, `high` when above, else itself (NaN
/// stays NaN).
#[inline]
pub fn clamp<T: PartialOrd>(v: T, low: T, high: T) -> T {
    if v < low {
        low
    } else if high < v {
        high
    } else {
        v
    }
}
/// std::max(a, b): the first unless the second is strictly beyond it.
#[inline]
pub fn max<T: PartialOrd>(a: T, b: T) -> T {
    if a < b {
        b
    } else {
        a
    }
}
/// std::min(a, b): the first unless the second is strictly below it.
#[inline]
pub fn min<T: PartialOrd>(a: T, b: T) -> T {
    if b < a {
        b
    } else {
        a
    }
}
/// A float to an int as MSVC converts one: past the range, or NaN, the lowest
/// -- the processor's own conversion (cvttss2si), which is what MSVC emits.
#[inline(always)]
pub fn trunc_i32(v: f32) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE is part of every x86-64 processor.
        unsafe { std::arch::x86_64::_mm_cvttss_si32(std::arch::x86_64::_mm_set_ss(v)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if v.is_nan() || v >= 2147483648.0 || v < -2147483648.0 {
            i32::MIN
        } else {
            v as i32
        }
    }
}
/// A double to an int as MSVC converts one (cvttsd2si): past the range, or
/// NaN, the lowest.
#[inline(always)]
pub fn trunc_f64_i32(v: f64) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE2 is part of every x86-64 processor.
        unsafe { std::arch::x86_64::_mm_cvttsd_si32(std::arch::x86_64::_mm_set_sd(v)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if v.is_nan() || v <= -2147483649.0 || v >= 2147483648.0 {
            i32::MIN
        } else {
            v as i32
        }
    }
}
/// std::lround of a float as MSVC's lroundf gives it: halves away from
/// nought; 0 for what is not a number and past the long's range -- but for
/// 2^31 itself, which its range check lets through and the conversion makes
/// the lowest long (a small program built with the same compiler said so).
#[inline]
pub fn lround(v: f32) -> i32 {
    if !v.is_finite() || v > 2147483648.0 || v < -2147483648.0 {
        return 0;
    }
    let r = v.round();
    if r >= 2147483648.0 {
        i32::MIN
    } else {
        r as i32
    }
}
/// std::lround of a double, as MSVC's lround gives it: halves away from
/// nought, 0 for what is not a number or rounds past a 32-bit long.
#[inline]
pub fn lround_f64(v: f64) -> i32 {
    if !v.is_finite() || v >= 2147483647.5 || v <= -2147483648.5 {
        return 0;
    }
    v.round() as i32
}
/// std::max({...}) of floats as MSVC's library works it out -- its
/// vector_algorithms.cpp (`__std_max_element_f`), read, and a small program
/// built with the same compiler asked. Fewer than four go one by one from
/// minus infinity, a later one kept only when strictly higher: a value that is
/// no number never stays unless all are, and then the first does. Four to
/// seven are first one SSE register (on a processor with SSE4.2, as the
/// library checks), reduced across its lanes with maxps; what lane 0 ends
/// with decides, so where one is no number the answer turns on where it sits
/// -- of {NaN, .5, .3, .7} it is NaN, of {.5, .3, NaN, .7} .5 -- and the rest
/// go one by one after. Eight or more the library takes in AVX2 lanes where it
/// can; no effect asks for that many, and here they go one by one.
#[inline]
pub fn max_list(values: &[f32]) -> f32 {
    extreme::<true>(values)
}
/// std::min({...}) of floats, the same way round (`__std_min_element_f`).
#[inline]
pub fn min_list(values: &[f32]) -> f32 {
    extreme::<false>(values)
}
#[inline(always)]
fn extreme<const MAX: bool>(values: &[f32]) -> f32 {
    let Some(&first) = values.first() else { return 0.0 };
    let better = |best: f32, v: f32| if MAX { best < v } else { v < best };
    let (mut result, mut best) = (first, if MAX { f32::NEG_INFINITY } else { f32::INFINITY });
    #[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
    let mut rest = values;
    // Without a value that is no number among the four, the lanes come to
    // what one by one does (the first of the highest; -inf throughout leaves
    // the first): only with one is the register's way taken.
    #[cfg(target_arch = "x86_64")]
    if (4..8).contains(&values.len())
        && values[..4].iter().any(|v| v.is_nan())
        && std::arch::is_x86_feature_detected!("sse4.2")
    {
        use std::arch::x86_64::*;
        // SAFETY: four floats are there to load; SSE is part of x86-64.
        unsafe {
            let cur = _mm_loadu_ps(values.as_ptr());
            let pair = |a: __m128, b: __m128| if MAX { _mm_max_ps(a, b) } else { _mm_min_ps(a, b) };
            let once = pair(_mm_shuffle_ps(cur, cur, 0xB1), cur);
            let across = pair(_mm_shuffle_ps(once, once, 0x4E), once);
            let lane0 = _mm_cvtss_f32(across);
            if better(best, lane0) {
                best = lane0;
                // The first lane equal to where its reduction ended. (The
                // library takes one to exist; were none, it would read a
                // position never set.)
                let lanes = _mm_movemask_ps(_mm_cmpeq_ps(across, cur));
                if lanes != 0 {
                    result = values[lanes.trailing_zeros() as usize];
                }
            }
        }
        rest = &values[4..];
    }
    for &v in rest {
        if better(best, v) {
            result = v;
            best = v;
        }
    }
    result
}

/// `x % by`, `by` above nought: the very number, without the C library where that
/// is `x` itself or one step from it, as it is for all but a few of the places a
/// picture is mirrored or tiled from. (`%` on floats is a call, twenty times the
/// price of the rest of such a place.)
#[inline(always)]
pub fn remainder(x: f64, by: f64) -> f64 {
    let size = x.abs();
    if size < by {
        x
    } else if size < 2.0 * by {
        // (Exact: neither is more than twice the other.)
        (size - by).copysign(x)
    } else {
        x % by
    }
}

/// A picture-sized buffer to write a picture into (pack_common.h `Scratch`).
/// Its contents are whatever was left there: every float is written ahead of
/// being read. (The memory is one that was in use a moment ago, memory.rs.)
pub struct Scratch {
    data: *mut f32,
    count: usize,
}
// SAFETY: its floats are its own, as a Vec's are.
unsafe impl Send for Scratch {}
unsafe impl Sync for Scratch {}
impl Scratch {
    fn layout(count: usize) -> Layout {
        Layout::array::<f32>(count).expect("a picture's floats")
    }
    pub fn new(count: usize) -> Scratch {
        if count == 0 {
            return Scratch { data: std::ptr::NonNull::dangling().as_ptr(), count };
        }
        // (Asked of the keeper by its name: a pack that hands over its effects some other
        // way than by `export_effects!`, and has another allocator, has it here all the same.)
        // SAFETY: a layout of some size.
        let data = unsafe { memory::Kept.alloc(Scratch::layout(count)) };
        if data.is_null() {
            std::alloc::handle_alloc_error(Scratch::layout(count));
        }
        Scratch { data: data.cast(), count }
    }
    /// Its first `count` floats, for workers that each write their own part.
    #[inline(always)]
    pub fn as_mut_ptr(&mut self) -> *mut f32 {
        self.data
    }
    /// What was written.
    #[inline(always)]
    pub fn as_slice(&self) -> &[f32] {
        // SAFETY: there is room for `count`, and they were written, as said above.
        unsafe { std::slice::from_raw_parts(self.data, self.count) }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        if self.count > 0 {
            // SAFETY: the piece asked for in `new`, given back once.
            unsafe { memory::Kept.dealloc(self.data.cast(), Scratch::layout(self.count)) };
        }
    }
}

/// Floats many workers write at once, each its own part (a Scratch's rows).
#[derive(Clone, Copy)]
pub struct Shared32(pub *mut f32);
// SAFETY: each worker writes only the part it was given.
unsafe impl Sync for Shared32 {}
unsafe impl Send for Shared32 {}
impl Shared32 {
    /// The float `offset` along. (`inline(always)`, as every small function here that a
    /// loop may call: nothing of another crate's is laid into a pack's loop unasked in the
    /// builds that go by parts, and a call out of a loop that works on eight at once has
    /// its registers emptied before it and filled again after.)
    ///
    /// # Safety
    /// `offset` lies within what the pointer holds.
    #[inline(always)]
    pub unsafe fn at(&self, offset: usize) -> *mut f32 {
        self.0.add(offset)
    }
}

/// Entries many workers write at once, each its own (per-row results, a
/// table's rows): the C++'s `vector[i] = ...` from inside a forRows job.
pub struct Slots<T>(*mut T, usize);
// SAFETY: each worker writes only the entries it was given.
unsafe impl<T> Sync for Slots<T> {}
unsafe impl<T> Send for Slots<T> {}
impl<T> Slots<T> {
    pub fn new(entries: &mut [T]) -> Slots<T> {
        Slots(entries.as_mut_ptr(), entries.len())
    }
    /// Entry `index`.
    ///
    /// # Safety
    /// No other worker touches this entry meanwhile, and the slice it was made
    /// from outlives every use.
    #[allow(clippy::mut_from_ref)]
    #[inline(always)]
    pub unsafe fn at(&self, index: usize) -> &mut T {
        assert!(index < self.1, "slot {index} of {}", self.1);
        &mut *self.0.add(index)
    }
}

/// A panic inside a pack ends the program at once (the packs are built to
/// abort) and never reaches the program's own panic hook: the message is handed
/// to the program first, so its crash report names it. Wavy-Flo exports
/// WavyReportPanic for this; a host that does not is left as it was.
#[doc(hidden)]
pub fn report_panics() {
    #[cfg(windows)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            #[link(name = "kernel32")]
            extern "system" {
                fn GetModuleHandleW(name: *const u16) -> *mut c_void;
                fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
            }
            // SAFETY: asks the program's own module for one function by name.
            let found = unsafe { GetProcAddress(GetModuleHandleW(std::ptr::null()), b"WavyReportPanic\0".as_ptr()) };
            if found.is_null() {
                return;
            }
            // SAFETY: Wavy-Flo exports it with this signature.
            let report = unsafe { std::mem::transmute::<*mut c_void, extern "C" fn(*const u8, usize)>(found) };
            let before = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                let text = info.to_string();
                report(text.as_ptr(), text.len());
                before(info);
            }));
        });
    }
}

/// The functions a pack exports, over a static list of its effects, or `from` a list that
/// is made as it is first asked for (`export_effects!(from table())`); and the allocator of
/// its large pieces of memory, which are the program's own where it lends them (memory.rs).
/// (The last two are why no pack writes these functions itself: one that did asked the
/// system for every picture it worked in, 8 ms each at full HD on Windows.)
///
/// With this crate's feature `built_in` a pack is no file of its own but part of the
/// program, which asks it for its list (`effects()`): an iPad opens no library.
#[cfg(not(feature = "built_in"))]
#[macro_export]
macro_rules! export_effects {
    (from $effects:expr) => {
        #[global_allocator]
        static MEMORY: $crate::memory::Kept = $crate::memory::Kept;
        /// The program lends the pack its memory, ahead of anything else.
        ///
        /// # Safety
        /// As `wavy_sdk::memory::borrow` has it.
        #[no_mangle]
        #[allow(non_snake_case)]
        pub unsafe extern "C" fn wfxMemory(lender: *const $crate::memory::Lender) {
            // SAFETY: the caller's.
            unsafe { $crate::memory::borrow(lender) }
        }
        #[no_mangle]
        #[allow(non_snake_case)]
        pub extern "C" fn wfxEffectCount() -> i32 {
            $crate::report_panics();
            $effects.len() as i32
        }
        #[no_mangle]
        #[allow(non_snake_case)]
        pub extern "C" fn wfxEffectAt(index: i32) -> *const $crate::Effect {
            match usize::try_from(index).ok().and_then(|i| $effects.get(i)) {
                Some(effect) => effect as *const $crate::Effect,
                None => std::ptr::null(),
            }
        }
    };
    ($effects:expr) => {
        $crate::export_effects!(from $effects.0);
    };
}

/// The same for a pack that is part of the program: its list, and nothing else -- the
/// allocator is the program's, and no two packs may export one name.
#[cfg(feature = "built_in")]
#[macro_export]
macro_rules! export_effects {
    (from $effects:expr) => {
        /// The pack's effects.
        pub fn effects() -> &'static [$crate::Effect] {
            &$effects[..]
        }
    };
    ($effects:expr) => {
        $crate::export_effects!(from $effects.0);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_as_msvc_does() {
        assert_eq!(lround(2.5), 3);
        assert_eq!(lround(-2.5), -3);
        assert_eq!(lround(1e20), 0);
        assert_eq!(lround(2147483648.0), i32::MIN);
        assert_eq!(lround(-2147483648.0), i32::MIN);
        assert_eq!(lround(f32::NAN), 0);
        assert_eq!(trunc_i32(3e9), i32::MIN);
        assert_eq!(trunc_i32(-2.7), -2);
    }

    #[test]
    fn remainders_are_the_c_librarys() {
        let mut n = 1u64;
        let mut next = || {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (n >> 11) as f64 / (1u64 << 53) as f64
        };
        for round in 0..200_000 {
            let by = [1920.0, 1e-3, 0.1, 2160.5, next() * 5000.0 + 1e-9][round % 5];
            let x = match round % 7 {
                0 => by,
                1 => -by,
                2 => 2.0 * by,
                3 => by * (1.0 + next() * 1e-15),
                _ => (next() - 0.5) * by * [1.0, 3.9, 4.0, 60.0][round % 4],
            };
            assert_eq!(remainder(x, by).to_bits(), (x % by).to_bits(), "{x} % {by}");
        }
        for (x, by) in [(f64::NAN, 1.0), (1.0, f64::NAN), (f64::INFINITY, 2.0), (3.0, f64::INFINITY), (-0.0, 1.0), (5.0, 0.0), (5.0, -3.0)] {
            assert!(remainder(x, by).to_bits() == (x % by).to_bits() || (x % by).is_nan() && remainder(x, by).is_nan(), "{x} % {by}");
        }
    }

    #[test]
    fn a_short_context_reads_as_nought_beyond_it() {
        let mut full: Context = unsafe { std::mem::zeroed() };
        full.struct_size = 64;
        full.depth = 32;
        full.raster_width = 99;
        let read = unsafe { Context::read(&full) }.unwrap();
        assert_eq!(read.depth, 32);
        assert_eq!(read.raster_width, 0);
    }

    /// `going_by_the_box` speaks for those that take all of their layer and say
    /// nothing themselves, and for no other.
    #[test]
    fn those_that_take_all_of_a_layer_go_by_its_box() {
        const fn one(flags: u32) -> Effect {
            Effect::new(c"one", c"One", c"Test", 32, flags, &[])
        }
        let said = |e: &Effect| e.reads.map(|reads| unsafe { reads(null(), 0, 1.0, null()) });
        let pack = going_by_the_box([one(WFX_WHOLE_LAYER), one(WFX_SEES_LAYERS), one(WFX_SEES_TIMES | WFX_CARD), one(WFX_WHOLE_LAYER).reading(reads_all), one(0), one(WFX_PER_PIXEL)]);
        assert_eq!(pack.each_ref().map(said), [Some(0.0), Some(0.0), Some(0.0), Some(f64::INFINITY), None, None]);
    }

    /// How far past a picture lies what it is made from: nothing for one that stays
    /// in it, a fold's far half, a corner turned to face a side.
    #[test]
    fn how_far_past_the_picture() {
        let context = Context { box_x: 20.0, box_y: 30.0, box_width: 360.0, box_height: 240.0, ..unsafe { std::mem::zeroed() } };
        let past = |from: &dyn Fn(f64, f64) -> (f64, f64)| past_the_picture(&context, from);
        assert_eq!(past(&|x, y| (x, y)), 0.0);
        assert_eq!(past(&|x, y| (400.0 - x, y * 0.5)), 0.0);
        // Folded a quarter of the way in: what lies right of that is taken from left of it.
        assert_eq!(past(&|x, y| (if x > 100.0 { 200.0 - x } else { x }, y)), 200.0);
        assert_eq!(past(&|x, y| (x, y + 25.0)), 25.0);
        assert_eq!(past(&|x, y| (x / (y - 150.0), y)), f64::INFINITY);
        let turned = |at: (f64, f64), degrees: f64, moved: f64, larger: f64| past_the_picture_turned(&context, at, degrees.to_radians(), moved, larger);
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} for {b}");
        near(turned((200.0, 150.0), 0.0, 0.0, 1.0), 0.0);
        // A little: the top's corners sink past the bottom's line. A lot: a corner straight down.
        near(turned((200.0, 150.0), 10.0, 0.0, 1.0), 200.0 * 10f64.to_radians().sin() - 150.0 * (1.0 - 10f64.to_radians().cos()));
        near(turned((200.0, 150.0), 180.0, 0.0, 1.0), 250.0 - 150.0);
        near(turned((0.0, 0.0), 180.0, 0.0, 1.0), 500.0);
        near(turned((200.0, 150.0), 0.0, 30.0, 1.0), 30.0);
        // Larger, it goes past by less, or not at all.
        near(turned((200.0, 150.0), 0.0, 30.0, 1.1), 180.0 / 1.1 - 150.0);
        near(turned((200.0, 150.0), 0.0, 30.0, 1.3), 0.0);
        // And no place of it is taken from further off, turned that far or less.
        for (at, most) in [((200.0, 150.0), 35.0), ((-50.0, 90.0), 70.0), ((390.0, 310.0), 140.0)] {
            let far = turned(at, most, 0.0, 1.0);
            for k in 0..=40 {
                let (sin, cos) = (most * (f64::from(k) / 20.0 - 1.0)).to_radians().sin_cos();
                let past = past(&|x, y| (at.0 + (x - at.0) * cos - (y - at.1) * sin, at.1 + (x - at.0) * sin + (y - at.1) * cos));
                assert!(past <= far + 1e-9, "{past} past, {far} said");
            }
        }
    }
}

#[cfg(test)]
mod conversions {
    use super::*;

    #[test]
    fn as_msvc_converts() {
        assert_eq!(trunc_i32(f32::NAN), i32::MIN);
        assert_eq!(trunc_i32(3e9), i32::MIN);
        assert_eq!(trunc_i32(-3e9), i32::MIN);
        assert_eq!(trunc_i32(-2147483648.0), i32::MIN);
        assert_eq!(trunc_i32(2147483520.0), 2147483520);
        assert_eq!(trunc_i32(-2.9), -2);
        assert_eq!(trunc_f64_i32(f64::INFINITY), i32::MIN);
        assert_eq!(trunc_f64_i32(2147483647.9), 2147483647);
        assert_eq!(trunc_f64_i32(-2147483648.9), -2147483648);
        assert_eq!(trunc_f64_i32(-2147483649.0), i32::MIN);
    }

    #[test]
    fn lists_as_msvcs_library_takes_them() {
        // What a program built with the same compiler printed
        // (scratchpad maxlist4), on a processor with SSE4.2.
        #[cfg(not(target_arch = "x86_64"))]
        return;
        #[cfg(target_arch = "x86_64")]
        if !std::arch::is_x86_feature_detected!("sse4.2") {
            return;
        }
        let (n, a, b, c, m) = (f32::NAN, 0.5f32, 0.3f32, 0.7f32, -0.5f32);
        let bits = |v: f32| v.to_bits();
        assert!(max_list(&[n, a, b, c]).is_nan());
        assert_eq!(max_list(&[a, n, b, c]), c);
        assert_eq!(max_list(&[a, b, n, c]), a);
        assert_eq!(max_list(&[a, b, c, n]), c);
        assert_eq!(max_list(&[c, b, a, n]), c);
        assert!(max_list(&[n, n, b, c]).is_nan());
        assert_eq!(max_list(&[a, n, n, b]), a);
        assert!(max_list(&[n, n, n, n]).is_nan());
        assert!(min_list(&[n, a, b, c]).is_nan());
        assert_eq!(min_list(&[a, n, b, c]), b);
        assert_eq!(min_list(&[a, b, c, n]), b);
        assert_eq!(bits(max_list(&[0.0, -0.0, m, m])), bits(0.0));
        assert_eq!(bits(max_list(&[-0.0, 0.0, m, m])), bits(-0.0));
        assert_eq!(bits(max_list(&[m, m, -0.0, 0.0])), bits(-0.0));
        assert_eq!(bits(max_list(&[m, m, 0.0, -0.0])), bits(0.0));
        assert_eq!(bits(max_list(&[m, 0.0, m, -0.0])), bits(0.0));
        assert_eq!(max_list(&[n, a, b]), a);
        assert_eq!(max_list(&[n, a, b, c, m]), m);
        assert_eq!(max_list(&[a, n, b, c, m]), c);
        assert_eq!(max_list(&[n, a]), a);
    }
}

#[cfg(test)]
mod gradient_tests {
    use super::*;

    /// A gradient's values round trip; its colour is each stop's at the stop,
    /// the even blend halfway between two with an even halfway point, a
    /// quarter of the way with the halfway point moved there, and the end
    /// stops' beyond them.
    #[test]
    fn a_gradient_reads_as_its_stops_say() {
        let red = [1.0, 0.0, 0.0, 1.0];
        let clear_blue = [0.0, 0.0, 1.0, 0.0];
        let stops = [GradientStop::new(0.8, clear_blue), GradientStop::new(0.2, red)];
        let v = gradient_values(&stops);
        assert_eq!(v[0], 2.0);
        assert_eq!(gradient_stops(&v), vec![GradientStop::new(0.2, red), GradientStop::new(0.8, clear_blue)]);
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(gradient_at(&v, 0.0), red) && near(gradient_at(&v, 0.2), red));
        assert!(near(gradient_at(&v, 0.5), [0.5, 0.0, 0.5, 0.5]), "{:?}", gradient_at(&v, 0.5));
        assert!(near(gradient_at(&v, 1.0), clear_blue));
        let mut moved = gradient_tidied(&stops);
        moved[0].mid = 0.25;
        let v = gradient_values(&moved);
        assert!(near(gradient_at(&v, 0.2 + 0.6 * 0.25), [0.5, 0.0, 0.5, 0.5]));
        // None, or one, still make two; more than the most are cut.
        assert_eq!(gradient_tidied(&[]), PLAIN_GRADIENT.to_vec());
        assert_eq!(gradient_tidied(&[GradientStop::new(0.3, red)]).len(), 2);
        assert_eq!(gradient_tidied(&[GradientStop::new(0.5, red); 20]).len(), WFX_GRADIENT_STOPS);
        assert_eq!(gradient_stops(&[0.0; 3]), PLAIN_GRADIENT.to_vec());
    }
}
