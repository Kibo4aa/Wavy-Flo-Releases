//! The Main and its layers as engine.h's Scene and Layer hold them, member
//! for member, with the same values to begin with. What a layer only holds
//! while the program runs (its picture once read, the size its footage shows
//! at) belongs to the program, not to the model.

use std::sync::Arc;

use crate::keys::{self, Key};
use crate::property_expression::{self as record, PropertyExpression};

use super::color::Color;
use super::text::{simplified16, Wtf8};
use super::value::{Json, Object};

// ---- A property ---------------------------------------------------------------------

/// A property's keys: a block the core counts and shares between copies
/// until one of them writes (keys.rs) -- what engine.h's `Keys` holds.
pub struct KeyList(*mut keys::Block);

// SAFETY: a block is written only by the one handle that holds it alone
// (keys::unique); shared, it is only read. Its count is atomic.
unsafe impl Send for KeyList {}
unsafe impl Sync for KeyList {}

impl KeyList {
    pub const fn new() -> KeyList {
        KeyList(std::ptr::null_mut())
    }

    pub fn from_keys(list: &[Key]) -> KeyList {
        let mut made = KeyList::new();
        made.edit(|l| {
            for k in list {
                l.push(*k);
            }
        });
        made
    }

    pub fn keys(&self) -> &[Key] {
        // SAFETY: null or a live block this handle holds, not written while
        // shared.
        unsafe { keys::slice(self.0) }
    }

    pub fn len(&self) -> usize {
        self.keys().len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys().is_empty()
    }

    /// The keys to be written: the block made this handle's own first.
    pub fn edit<R>(&mut self, f: impl FnOnce(&mut keys::List) -> R) -> R {
        // SAFETY: the slot is this handle's, used by nothing else meanwhile.
        let mut list = unsafe { keys::List::new(&mut self.0) };
        f(&mut list)
    }

    /// The block, for the core's calls (null for none).
    pub fn block(&self) -> *const keys::Block {
        self.0
    }
}

impl Default for KeyList {
    fn default() -> KeyList {
        KeyList::new()
    }
}

impl Clone for KeyList {
    fn clone(&self) -> KeyList {
        if !self.0.is_null() {
            // SAFETY: a live block this handle holds.
            unsafe { keys::retain(self.0) };
        }
        KeyList(self.0)
    }
}

impl Drop for KeyList {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the block this handle held.
            unsafe { keys::release(self.0) };
        }
    }
}

impl std::fmt::Debug for KeyList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} keys", self.len())
    }
}

/// A property's expression: a record the core counts and shares, never
/// changed once made (property_expression.rs) -- engine.h's
/// `PropertyExpression`.
pub struct Expression(*mut PropertyExpression);

// SAFETY: a record never changes once made; its count is atomic.
unsafe impl Send for Expression {}
unsafe impl Sync for Expression {}

impl Expression {
    pub const fn none() -> Expression {
        Expression(std::ptr::null_mut())
    }

    /// `PropertyExpression::read`: text with nothing but spaces in it is no
    /// expression; any other is kept, read as a program when it reads as one.
    pub fn read(text: &[u16]) -> Expression {
        if text.iter().all(|&u| crate::qchar::is_space(u)) {
            return Expression::none();
        }
        Expression(PropertyExpression::make(text))
    }

    pub fn text(&self) -> &[u16] {
        if self.0.is_null() {
            &[]
        } else {
            // SAFETY: a live record this handle holds.
            unsafe { (*self.0).text() }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text().is_empty()
    }

    /// The program the text reads as.
    pub fn program(&self) -> Option<&crate::WavyExpression> {
        if self.0.is_null() {
            None
        } else {
            // SAFETY: a live record this handle holds.
            unsafe { (*self.0).read_program() }
        }
    }

    /// Why the text does not read as a program (empty when it does, or
    /// when there is none): `PropertyExpression::read`'s error.
    pub fn error(&self) -> &[u16] {
        if self.0.is_null() {
            &[]
        } else {
            // SAFETY: a live record this handle holds.
            unsafe { (*self.0).error() }
        }
    }

    /// Whether the text reads as a program.
    pub fn reads(&self) -> bool {
        // SAFETY: as text.
        !self.0.is_null() && unsafe { (*self.0).reads() }
    }

    /// The record, for the core's calls (null for none).
    pub fn record(&self) -> *const PropertyExpression {
        self.0
    }
}

impl Default for Expression {
    fn default() -> Expression {
        Expression::none()
    }
}

impl Clone for Expression {
    fn clone(&self) -> Expression {
        if !self.0.is_null() {
            // SAFETY: a live record this handle holds.
            unsafe { record::retain(self.0) };
        }
        Expression(self.0)
    }
}

impl Drop for Expression {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the record this handle held.
            unsafe { record::release(self.0) };
        }
    }
}

impl std::fmt::Debug for Expression {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", String::from_utf16_lossy(self.text()))
    }
}

/// A property: its value when not keyed, its keys and its expression.
#[derive(Clone, Debug)]
pub struct Property {
    pub base: f64,
    pub keys: KeyList,
    pub expression: Expression,
    pub expression_on: bool,
}

impl Default for Property {
    fn default() -> Property {
        Property { base: 0.0, keys: KeyList::new(), expression: Expression::none(), expression_on: true }
    }
}

impl Property {
    pub fn with_base(base: f64) -> Property {
        Property { base, ..Property::default() }
    }

    /// The value the keys (or the base) give at `frame`, before any
    /// expression.
    pub fn keyed_at(&self, frame: f64) -> f64 {
        let k = self.keys.keys();
        if k.is_empty() {
            self.base
        } else {
            keys::value(k, self.base, frame)
        }
    }

    pub fn has_expression(&self) -> bool {
        self.expression.reads() && self.expression_on
    }

    /// Whether the value can differ from one frame to the next.
    pub fn varies(&self) -> bool {
        self.keys.len() > 1 || self.has_expression()
    }
}

// ---- The fixed properties --------------------------------------------------------------

/// The fixed properties' places (engine.h's enum).
pub mod slot {
    pub const POSITION_X: usize = 0;
    pub const POSITION_Y: usize = 1;
    pub const SCALE_X: usize = 2;
    pub const SCALE_Y: usize = 3;
    pub const ROTATION: usize = 4;
    pub const OPACITY: usize = 5;
    pub const STRENGTH_IN: usize = 6;
    pub const STRENGTH_OUT: usize = 7;
    pub const ANCHOR_X: usize = 8;
    pub const ANCHOR_Y: usize = 9;
    pub const ANCHOR_Z: usize = 10;
    pub const POSITION_Z: usize = 11;
    pub const ROTATION_X: usize = 12;
    pub const ROTATION_Y: usize = 13;
    pub const SCALE_Z: usize = 14;
    pub const CAMERA_ZOOM: usize = 15;
    pub const SHAPE_WIDTH: usize = 16;
    pub const SHAPE_HEIGHT: usize = 17;
    pub const SHAPE_ROUNDNESS: usize = 18;
    pub const SHAPE_POINTS: usize = 19;
    pub const OUTER_RADIUS: usize = 20;
    pub const INNER_RADIUS: usize = 21;
    pub const PATH_ROTATION: usize = 22;
    pub const SHAPE_TRIM_START: usize = 23;
    pub const SHAPE_TRIM_OFFSET: usize = 24;
    pub const SHAPE_TRIM_END: usize = 25;
    pub const SHAPE_ROUND_CORNERS: usize = 26;
    pub const SHAPE_PUCKER_BLOAT: usize = 27;
    pub const SHAPE_ZIG_ZAG_SIZE: usize = 28;
    pub const SHAPE_ZIG_ZAG_RIDGES: usize = 29;
    pub const SHAPE_TWIST: usize = 30;
    pub const SHAPE_OFFSET_PATH: usize = 31;
    // Dashes: the stroke cut into dashes Dash long and Dash Gap apart.
    pub const SHAPE_DASH: usize = 32;
    pub const SHAPE_DASH_GAP: usize = 33;
    pub const SHAPE_DASH_OFFSET: usize = 34;
    pub const WIPE_LINEAR_COMPLETION: usize = 35;
    pub const WIPE_LINEAR_ANGLE: usize = 36;
    pub const WIPE_LINEAR_FEATHER: usize = 37;
    pub const WIPE_RADIAL_COMPLETION: usize = 38;
    pub const WIPE_RADIAL_START: usize = 39;
    pub const WIPE_RADIAL_FEATHER: usize = 40;
    pub const EXTRUDE_DEPTH: usize = 41;
    pub const EXTRUDE_SHADE: usize = 42;
    pub const EXTRUDE_BEVEL: usize = 43;
    pub const EXTRUDE_BEVEL_ROUND: usize = 44;
    pub const PARTICLE_RATE: usize = 45;
    pub const PARTICLE_LIFE: usize = 46;
    pub const PARTICLE_SPEED: usize = 47;
    pub const PARTICLE_DIRECTION: usize = 48;
    pub const PARTICLE_SPREAD: usize = 49;
    pub const PARTICLE_SIZE: usize = 50;
    pub const PARTICLE_GRAVITY: usize = 51;
    pub const PARTICLE_WIND: usize = 52;
    pub const PARTICLE_TURBULENCE: usize = 53;
    pub const PARTICLE_SPIN: usize = 54;
    pub const TIME_REMAP: usize = 55;
    pub const LIGHT_INTENSITY: usize = 56;
    pub const LIGHT_CONE_ANGLE: usize = 57;
    pub const LIGHT_CONE_FEATHER: usize = 58;
    pub const LIGHT_RADIUS: usize = 59;
    pub const LIGHT_FALLOFF_DISTANCE: usize = 60;
    pub const LIGHT_AIM_X: usize = 61;
    pub const LIGHT_AIM_Y: usize = 62;
    pub const LIGHT_AIM_Z: usize = 63;
    pub const SURFACE_SHINE: usize = 64;
    pub const SURFACE_GLOSS: usize = 65;
    pub const LIGHT_SHADOW_DARKNESS: usize = 66;
    pub const LIGHT_SHADOW_SOFTNESS: usize = 67;
    // Wiggle Paths, Stroke Taper and Audio Levels, numbered last as engine.h
    // numbers them: C++ animation presets keep these numbers.
    pub const SHAPE_WIGGLE_SIZE: usize = 68;
    pub const SHAPE_WIGGLE_DETAIL: usize = 69;
    pub const SHAPE_WIGGLE_SPEED: usize = 70;
    pub const SHAPE_WIGGLE_SEED: usize = 71;
    pub const SHAPE_TAPER_START_LENGTH: usize = 72;
    pub const SHAPE_TAPER_END_LENGTH: usize = 73;
    pub const SHAPE_TAPER_START_WIDTH: usize = 74;
    pub const SHAPE_TAPER_END_WIDTH: usize = 75;
    pub const SHAPE_TAPER_START_EASE: usize = 76;
    pub const SHAPE_TAPER_END_EASE: usize = 77;
    pub const AUDIO_LEVELS: usize = 78;
    /// How much softer a light's shadows get for every unit they fall farther
    /// behind what throws them, in percent.
    pub const LIGHT_SHADOW_DIFFUSION: usize = 79;
    // How a layer in depth stands turned besides its rotations (orientation.rs).
    pub const ORIENTATION_X: usize = 80;
    pub const ORIENTATION_Y: usize = 81;
    pub const ORIENTATION_Z: usize = 82;
    pub const COUNT: usize = 83;
}

pub const PROPERTY_COUNT: usize = slot::COUNT;

/// The properties' names in the interface (engine.cpp's propNames).
/// Picture Projection (engine.h's projectPictureId and the rest): the layer
/// cast, the camera it is cast from (empty: the Main's own), and whether the
/// camera is held at `frame` or followed.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    pub picture: Wtf8,
    pub camera: Wtf8,
    pub held: bool,
    pub frame: f64,
    pub keep_own: bool,
}

impl Default for Projection {
    fn default() -> Projection {
        Projection { picture: Wtf8::new(), camera: Wtf8::new(), held: true, frame: 0.0, keep_own: false }
    }
}

pub const PROPERTY_NAMES: [&str; PROPERTY_COUNT] = [
    "Position X", "Position Y", "Scale X", "Scale Y", "Rotation", "Opacity", "Strength In", "Strength Out", "Anchor X",
    "Anchor Y", "Anchor Z", "Position Z", "Rotation X", "Rotation Y", "Scale Z", "Zoom", "Width", "Height", "Roundness",
    "Points", "Outer Radius", "Inner Radius", "Path Rotation", "Trim Start", "Trim Offset", "Trim End", "Round Corners",
    "Pucker & Bloat", "Zig Zag Size", "Zig Zag Ridges", "Twist", "Offset Path", "Dash", "Dash Gap", "Dash Offset", "Linear Wipe Completion",
    "Linear Wipe Angle", "Linear Wipe Feather", "Radial Wipe Completion", "Radial Wipe Start", "Radial Wipe Feather",
    "Extrude Depth", "Extrude Shade", "Extrude Bevel", "Extrude Bevel Roundness", "Emission Rate", "Particle Life",
    "Particle Speed", "Direction", "Spread", "Particle Size", "Gravity", "Wind", "Turbulence", "Spin", "Time Remap",
    "Intensity", "Cone Angle", "Cone Feather", "Radius", "Falloff Distance", "Aim X", "Aim Y", "Aim Z", "Shine", "Gloss",
    "Shadow Darkness", "Shadow Softness", "Wiggle Size", "Wiggle Detail", "Wiggle Speed", "Wiggle Seed", "Taper Start",
    "Taper End", "Start Width", "End Width", "Start Ease", "End Ease", "Audio Levels", "Shadow Diffusion",
    "Orientation X", "Orientation Y", "Orientation Z",
];

/// What property `p` of `l`, one of its own, is called: a transform's dimension as After Effects
/// calls one on a row of its own.
pub fn name_of(l: &Layer, p: usize) -> &'static str {
    match p {
        slot::ANCHOR_X => "X Anchor Point",
        slot::ANCHOR_Y => "Y Anchor Point",
        slot::ANCHOR_Z => "Z Anchor Point",
        slot::POSITION_X => "X Position",
        slot::POSITION_Y => "Y Position",
        slot::POSITION_Z => "Z Position",
        slot::SCALE_X => "X Scale",
        slot::SCALE_Y => "Y Scale",
        slot::SCALE_Z => "Z Scale",
        slot::ROTATION_X => "X Rotation",
        slot::ROTATION_Y => "Y Rotation",
        slot::ROTATION if l.three_d => "Z Rotation",
        slot::ORIENTATION_X => "X Orientation",
        slot::ORIENTATION_Y => "Y Orientation",
        slot::ORIENTATION_Z => "Z Orientation",
        _ => PROPERTY_NAMES[p],
    }
}

/// The properties' keys in a project file (engine.cpp's propKeys).
pub const PROPERTY_KEYS: [&str; PROPERTY_COUNT] = [
    "positionX", "positionY", "scaleX", "scaleY", "rotation", "opacity", "strengthIn", "strengthOut", "anchorX", "anchorY",
    "anchorZ", "positionZ", "rotationX", "rotationY", "scaleZ", "cameraZoom", "shapeWidth", "shapeHeight",
    "shapeRoundness", "shapePoints", "outerRadius", "innerRadius", "pathRotation", "shapeTrimStart", "shapeTrimOffset",
    "shapeTrimEnd", "shapeRoundCorners", "shapePuckerBloat", "shapeZigZagSize", "shapeZigZagRidges", "shapeTwist",
    "shapeOffsetPath", "shapeDash", "shapeDashGap", "shapeDashOffset", "wipeLinearCompletion", "wipeLinearAngle", "wipeLinearFeather", "wipeRadialCompletion",
    "wipeRadialStart", "wipeRadialFeather", "extrudeDepth", "extrudeShade", "extrudeBevel", "extrudeBevelRound",
    "particleRate", "particleLife", "particleSpeed", "particleDirection", "particleSpread", "particleSize",
    "particleGravity", "particleWind", "particleTurbulence", "particleSpin", "timeRemap", "lightIntensity",
    "lightConeAngle", "lightConeFeather", "lightRadius", "lightFalloffDistance", "lightAimX", "lightAimY", "lightAimZ",
    "surfaceShine", "surfaceGloss", "lightShadowDarkness", "lightShadowSoftness",
    "shapeWiggleSize", "shapeWiggleDetail", "shapeWiggleSpeed", "shapeWiggleSeed", "shapeTaperStartLength",
    "shapeTaperEndLength", "shapeTaperStartWidth", "shapeTaperEndWidth", "shapeTaperStartEase", "shapeTaperEndEase",
    "audioLevels", "lightShadowDiffusion", "orientationX", "orientationY", "orientationZ",
];

/// The blend modes a layer can have, by the name a project keeps and the
/// name shown (engine.cpp's layerBlendModes).
pub const BLEND_MODES: [(&str, &str); 29] = [
    ("normal", "Normal"),
    ("darken", "Darken"),
    ("multiply", "Multiply"),
    ("colorBurn", "Color Burn"),
    ("linearBurn", "Linear Burn"),
    ("darkerColor", "Darker Color"),
    ("lighten", "Lighten"),
    ("screen", "Screen"),
    ("colorDodge", "Color Dodge"),
    ("add", "Add"),
    ("lighterColor", "Lighter Color"),
    ("overlay", "Overlay"),
    ("softLight", "Soft Light"),
    ("hardLight", "Hard Light"),
    ("linearLight", "Linear Light"),
    ("vividLight", "Vivid Light"),
    ("pinLight", "Pin Light"),
    ("hardMix", "Hard Mix"),
    ("difference", "Difference"),
    ("exclusion", "Exclusion"),
    ("subtract", "Subtract"),
    ("divide", "Divide"),
    ("hue", "Hue"),
    ("saturation", "Saturation"),
    ("color", "Color"),
    ("luminosity", "Luminosity"),
    ("clipToBelow", "Clip to Below"),
    ("revealBelow", "Reveal Below"),
    ("cutOutBelow", "Cut Out Below"),
];

/// The layer types a project may hold (what Scene::loadText takes).
pub const LAYER_TYPES: [&str; 18] = [
    "text", "rect", "circle", "image", "video", "audio", "empty", "camera", "shape", "star", "polygon", "fill", "group", "effect",
    "particles", "light", "structure", "model",
];

/// The most layers one composition may carry (engine.h).
pub const MAX_LAYERS_PER_COMPOSITION: usize = 2000;

// ---- A layer ----------------------------------------------------------------------------

/// One of a text layer's Character strokes (engine.h's TextStrokeStyle).
#[derive(Clone, Debug, PartialEq)]
pub struct TextStroke {
    pub width: f64,
    pub color: Color,
    /// 0 inside, 1 outside, 2 centre.
    pub mode: i32,
    /// 0 miter, 1 round.
    pub join: i32,
}

impl Default for TextStroke {
    fn default() -> TextStroke {
        TextStroke { width: 4.0, color: Color::BLACK, mode: 1, join: 0 }
    }
}

/// A transform stacked on a layer's own (engine.h's AdditionalTransform);
/// its values are the layer's extra curves "Xform/<id>/...".
#[derive(Clone, Debug, PartialEq)]
pub struct AdditionalTransform {
    pub id: Wtf8,
    pub name: Wtf8,
    pub expanded: bool,
    pub separate_position: bool,
    pub separate_scale: bool,
    /// Kept for the file alone, where the Qt program looks: here each rotation of a layer in
    /// depth always has its own row and keys.
    pub separate_rotation: bool,
    pub separate_anchor: bool,
    pub lock_scale: bool,
}

impl Default for AdditionalTransform {
    fn default() -> AdditionalTransform {
        AdditionalTransform {
            id: new_id(),
            name: Wtf8::new(),
            expanded: false,
            separate_position: false,
            separate_scale: false,
            separate_rotation: false,
            separate_anchor: false,
            lock_scale: true,
        }
    }
}

/// A picture layer's picture as the project holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    None,
    /// "imageData": the picture as a data URL ("data:image/png;base64,...").
    Data(Wtf8),
    /// "floatImage": a deep picture as precision.cpp's encodeFloatImage
    /// keeps it.
    Floats(Object),
}

/// A layer (engine.h's Layer), with the same values to begin with.
#[derive(Clone, Debug)]
pub struct Layer {
    pub id: Wtf8,
    pub parent_id: Wtf8,
    pub group_id: Wtf8,
    pub structure_id: Wtf8,
    pub group_expanded: bool,
    pub shares_main_view: bool,
    pub group_fitted: bool,
    /// x, y, width, height.
    pub group_box: [f64; 4],
    /// m11, m12, m21, m22, dx, dy.
    pub parent_bind: [f64; 6],
    /// Row by row: (row, column) at row * 4 + column.
    pub parent_bind_3d: [f32; 16],
    /// Whether parent_bind_3d was written (read from a file, or worked
    /// out), which makes it a matrix QMatrix4x4 knows nothing about --
    /// otherwise it is the identity, and known to be one. Not saved.
    pub parent_bind_3d_general: bool,
    pub three_d: bool,
    pub name: Wtf8,
    /// "text", "image", "shape"... (engine.h's `type`).
    pub kind: Wtf8,
    pub text: Wtf8,
    pub font: Wtf8,
    pub path: Wtf8,
    pub rich_html: Wtf8,
    pub shape_kind: Wtf8,
    pub color: Color,
    pub label_color: Color,
    pub font_size: f64,
    pub tracking: f64,
    pub leading: f64,
    pub stroke_width: f64,
    pub blur: f64,
    pub glow: f64,
    pub shadow: f64,
    pub stroke_color: Color,
    pub stroke_mode: i32,
    pub shape_stroke_cap: i32,
    pub text_strokes: Vec<TextStroke>,
    pub text_stroke_only: bool,
    pub surface_effects: Object,
    pub bold: bool,
    pub expanded: bool,
    pub separate_position: bool,
    pub separate_scale: bool,
    pub motion_blur: bool,
    pub lock_scale: bool,
    pub font_style: Wtf8,
    pub faux_bold: bool,
    pub faux_italic: bool,
    pub capitals: i32,
    pub scale_ratio: f64,
    pub transform_expanded: bool,
    pub effects_expanded: bool,
    pub text_animation_expanded: bool,
    pub masks_expanded: bool,
    pub folded_text_animations: Vec<Wtf8>,
    pub separate_anchor: bool,
    /// As [`AdditionalTransform::separate_rotation`], for the file alone.
    pub separate_rotation: bool,
    pub transform_filter: i32,
    /// Shown besides it: what the reveal keys added with Shift. Not saved.
    pub also_shown: Vec<i32>,
    pub align: i32,
    pub paragraph_width: f64,
    pub start: f64,
    pub duration: f64,
    pub source_duration_ms: f64,
    pub source_offset_ms: f64,
    pub pending_video_duration: bool,
    pub time_remap: bool,
    pub frame_blend: i32,
    pub visible: bool,
    pub isolated: bool,
    pub locked: bool,
    pub audio_enabled: bool,
    pub blend_mode: Wtf8,
    pub track_matte_id: Wtf8,
    pub track_matte_inverted: bool,
    pub named_by_hand: bool,
    pub picture: Picture,
    pub character_animation: Object,
    pub applied_effects: Object,
    pub hidden_effects: Object,
    pub main_anchor_x: f64,
    pub main_anchor_y: f64,
    pub main_x: f64,
    pub main_y: f64,
    pub main_z: f64,
    pub main_scale_x: f64,
    pub main_scale_y: f64,
    pub main_rotation: f64,
    pub main_scale_locked: bool,
    pub effect_order: Vec<Json>,
    pub shape_points: Vec<Json>,
    pub masks: Vec<Json>,
    pub shape_closed: bool,
    pub shape_fill: bool,
    pub repeater_enabled: bool,
    pub repeater_copies: i32,
    pub repeater_offset: f64,
    pub repeater_position_x: f64,
    pub repeater_position_y: f64,
    pub repeater_position_z: f64,
    pub repeater_scale: f64,
    pub repeater_rotation: f64,
    pub repeater_spiral: bool,
    /// Rows of those copies, and the step from one row to the next, in the
    /// layer's own px (`repeated` says how many there are in all).
    pub repeater_rows: i32,
    pub repeater_row_x: f64,
    pub repeater_row_y: f64,
    pub repeater_row_z: f64,
    /// How many frames each copy runs behind the one before it, and each row
    /// behind the one before; and after how many frames that begins again (0:
    /// never). See `Layer::lateness`.
    pub repeater_time_offset: f64,
    pub repeater_row_time_offset: f64,
    pub repeater_time_loop: f64,
    /// The one of its copies that is drawn, where only one is: of a layer moved
    /// to the moment that copy shows. (Not saved, nor are the next two.)
    pub repeater_only: Option<u32>,
    /// How many frames later than it lies on the timeline it is drawn: all it
    /// shows, its expressions too, is as it was so long before.
    pub late: f64,
    /// How far from where it stands it is drawn, in the space of what it hangs
    /// from.
    pub aside: [f64; 3],
    pub lens_focal_length: f64,
    pub dof_enabled: bool,
    pub dof_focus_distance: f64,
    pub dof_f_stop: f64,
    pub dof_blur_level: f64,
    /// Follow Focus: the layer (by id) the camera keeps sharp, or none.
    pub dof_follow_id: Wtf8,
    /// Depth Fog: on, where it begins and is full (px ahead of the camera), how
    /// much of the fog colour at full (percent), and its colour.
    pub fog_enabled: bool,
    pub fog_start: f64,
    pub fog_end: f64,
    pub fog_amount: f64,
    pub fog_color: Color,
    pub contents_expanded: bool,
    pub path_expanded: bool,
    pub extrude_expanded: bool,
    pub particles: Object,
    pub particles_expanded: bool,
    pub particles_on: bool,
    pub tracks: Vec<Json>,
    pub light_kind: i32,
    pub light_falloff: i32,
    pub light_expanded: bool,
    pub accepts_lights: bool,
    pub light_shadows: bool,
    pub casts_shadows: bool,
    pub surface_expanded: bool,
    /// The fixed properties, PROPERTY_COUNT of them, at their places.
    pub p: Vec<Property>,
    /// Curves for values that are not fixed properties, addressed from
    /// PROPERTY_COUNT on; their ids read "<effect name>/<parameter id>".
    pub extra_curves: Vec<Property>,
    pub extra_curve_ids: Vec<Wtf8>,
    /// Keys of the layer's JSON this version does not read, written back.
    pub extra: Object,
    pub additional_transforms: Vec<AdditionalTransform>,
}

impl Default for Layer {
    fn default() -> Layer {
        Layer::new()
    }
}

impl Layer {
    /// Keep Aimed At: the id of the layer a camera or light keeps aimed at
    /// (engine.h's aimAtId), empty when it keeps none. Kept in the layer's
    /// own `keepAimedAt` member.
    pub fn aim_at_id(&self) -> Wtf8 {
        self.extra.text("keepAimedAt")
    }

    /// Shadow Catcher: only the shadows on the layer show (engine.h's
    /// shadowsOnly), kept in the layer's own `shadowsOnly` member.
    pub fn shadows_only(&self) -> bool {
        self.extra.bool_or("shadowsOnly", false)
    }

    pub fn set_shadows_only(&mut self, on: bool) {
        if on {
            self.extra.insert("shadowsOnly", Json::Bool(true));
        } else {
            self.extra.remove("shadowsOnly");
        }
    }

    fn mark(&mut self, member: &str, on: bool) {
        if on {
            self.extra.insert(member, Json::Bool(true));
        } else {
            self.extra.remove(member);
        }
    }

    /// Showing only the shadows on it, whether it does so itself, in its own
    /// colours, instead of a shadow's: a layer that is there in the shadow. Kept in
    /// its own `shownInShadow` member.
    pub fn shown_in_shadow(&self) -> bool {
        self.extra.bool_or("shownInShadow", false)
    }

    pub fn set_shown_in_shadow(&mut self, on: bool) {
        self.mark("shownInShadow", on);
    }

    /// Whether the layer throws its shadows without being seen itself. Kept in its
    /// own `castsShadowOnly` member.
    pub fn casts_only(&self) -> bool {
        self.casts_shadows && self.three_d && self.extra.bool_or("castsShadowOnly", false)
    }

    pub fn set_casts_only(&mut self, on: bool) {
        self.mark("castsShadowOnly", on);
    }

    /// Whether its shadow has the shape its effects give it, and what comes with
    /// that: as fine as it is seen, as soft as where it falls makes it, blurred as
    /// it moves. (Not in projects from before 0.57, whose shadows stay as they
    /// were.) Kept in its own `shadowOfEffects` member.
    pub fn casts_its_effects(&self) -> bool {
        self.extra.bool_or("shadowOfEffects", false)
    }

    pub fn set_casts_its_effects(&mut self, on: bool) {
        self.mark("shadowOfEffects", on);
    }

    /// The colour of the shadows a light throws: black unless chosen. Kept in its
    /// own `shadowColor` member.
    pub fn shadow_colour(&self) -> Color {
        let named = self.extra.text("shadowColor");
        if named.is_empty() { Color::from_str("#000000") } else { Color::from_str(&named.to_str()) }
    }

    pub fn set_shadow_colour(&mut self, colour: &Color) {
        if colour.rgba_f()[..3] == [0.0; 3] {
            self.extra.remove("shadowColor");
        } else {
            self.extra.insert("shadowColor", Json::String(colour.name().into()));
        }
    }

    /// The layer whose picture an Environment light wraps round the scene
    /// (engine.h's lightPictureId), empty when none: its colour then. Kept in
    /// the layer's own `lightPicture` member.
    pub fn light_picture(&self) -> Wtf8 {
        self.extra.text("lightPicture")
    }

    pub fn set_light_picture(&mut self, id: &Wtf8) {
        if id.is_empty() {
            self.extra.remove("lightPicture");
        } else {
            self.extra.insert("lightPicture", Json::String(id.clone()));
        }
    }

    /// The picture cast onto the layer from a camera ("projection").
    pub fn projection(&self) -> Projection {
        let Some(o) = self.extra.get("projection").and_then(Json::as_object) else { return Projection::default() };
        let frame = o.double_or("frame", 0.0);
        Projection {
            picture: o.text("picture"),
            camera: o.text("camera"),
            held: o.bool_or("held", true),
            frame: if frame.is_finite() { frame } else { 0.0 },
            keep_own: o.bool_or("keepOwn", false),
        }
    }

    /// Casts that picture onto the layer; none chosen casts nothing.
    pub fn set_projection(&mut self, p: &Projection) {
        if p.picture.is_empty() {
            self.extra.remove("projection");
            return;
        }
        let mut o = Object::new();
        if !p.camera.is_empty() {
            o.insert("camera", Json::String(p.camera.clone()));
        }
        o.insert("frame", Json::Double(p.frame));
        o.insert("held", Json::Bool(p.held));
        if p.keep_own {
            o.insert("keepOwn", Json::Bool(true));
        }
        o.insert("picture", Json::String(p.picture.clone()));
        self.extra.insert("projection", Json::Object(o));
    }

    /// Keeps the layer aimed at `id`; an empty id stops it.
    pub fn set_aim_at_id(&mut self, id: &Wtf8) {
        if id.is_empty() {
            self.extra.remove("keepAimedAt");
        } else {
            self.extra.insert("keepAimedAt", Json::String(id.clone()));
        }
    }

    /// A layer as engine.h's Layer() makes one: a new id, a white text
    /// layer, its properties at their first values.
    pub fn new() -> Layer {
        Layer { id: new_id(), ..Layer::without_id() }
    }

    /// The same with no id yet: for a layer about to be given one.
    pub fn without_id() -> Layer {
        use slot::*;
        let mut p = vec![Property::default(); PROPERTY_COUNT];
        let mut set = |at: usize, v: f64| p[at].base = v;
        set(POSITION_X, 640.0);
        set(POSITION_Y, 360.0);
        set(SCALE_X, 1.0);
        set(SCALE_Y, 1.0);
        set(OPACITY, 1.0);
        set(STRENGTH_IN, 100.0);
        set(SCALE_Z, 1.0);
        set(CAMERA_ZOOM, 1000.0);
        set(SHAPE_WIDTH, 200.0);
        set(SHAPE_HEIGHT, 120.0);
        set(SHAPE_POINTS, 5.0);
        set(OUTER_RADIUS, 100.0);
        set(INNER_RADIUS, 50.0);
        set(SHAPE_TRIM_START, 0.0);
        set(SHAPE_TRIM_OFFSET, 0.0);
        set(SHAPE_TRIM_END, 100.0);
        set(SHAPE_ZIG_ZAG_RIDGES, 4.0);
        set(SHAPE_DASH_GAP, 10.0); // ready for a Dash, which starts at nothing: a solid stroke
        set(SHAPE_WIGGLE_DETAIL, 3.0); // Wiggle Paths waits at Size 0
        set(SHAPE_WIGGLE_SPEED, 2.0);
        set(WIPE_LINEAR_ANGLE, 90.0);
        set(WIPE_RADIAL_START, 0.0);
        set(EXTRUDE_SHADE, 55.0);
        set(PARTICLE_RATE, 40.0);
        set(PARTICLE_LIFE, 3.0);
        set(PARTICLE_SPEED, 150.0);
        set(PARTICLE_SPREAD, 30.0);
        set(PARTICLE_SIZE, 12.0);
        set(LIGHT_INTENSITY, 100.0);
        set(LIGHT_CONE_ANGLE, 90.0);
        set(LIGHT_CONE_FEATHER, 50.0);
        set(LIGHT_RADIUS, 500.0);
        set(LIGHT_FALLOFF_DISTANCE, 500.0);
        set(LIGHT_AIM_X, 960.0);
        set(LIGHT_AIM_Y, 540.0);
        set(SURFACE_SHINE, 20.0);
        set(SURFACE_GLOSS, 30.0);
        set(LIGHT_SHADOW_DARKNESS, 100.0);
        set(LIGHT_SHADOW_SOFTNESS, 6.0);
        let mut identity3d = [0f32; 16];
        for i in 0..4 {
            identity3d[i * 4 + i] = 1.0;
        }
        Layer {
            id: Wtf8::new(),
            parent_id: Wtf8::new(),
            group_id: Wtf8::new(),
            structure_id: Wtf8::new(),
            group_expanded: true,
            shares_main_view: false,
            group_fitted: false,
            group_box: [0.0; 4],
            parent_bind: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            parent_bind_3d: identity3d,
            parent_bind_3d_general: false,
            three_d: false,
            name: "Text".into(),
            kind: "text".into(),
            text: "Wavy-Flo".into(),
            font: "Arial".into(),
            path: Wtf8::new(),
            rich_html: Wtf8::new(),
            shape_kind: "path".into(),
            color: Color::WHITE,
            label_color: Color::INVALID,
            font_size: 80.0,
            tracking: 0.0,
            leading: 1.2,
            stroke_width: 0.0,
            blur: 0.0,
            glow: 0.0,
            shadow: 0.0,
            stroke_color: Color::BLACK,
            stroke_mode: 1,
            shape_stroke_cap: 0,
            text_strokes: Vec::new(),
            text_stroke_only: false,
            surface_effects: Object::new(),
            bold: true,
            expanded: false,
            separate_position: false,
            separate_scale: false,
            motion_blur: false,
            lock_scale: true,
            font_style: Wtf8::new(),
            faux_bold: false,
            faux_italic: false,
            capitals: 0,
            scale_ratio: 1.0,
            transform_expanded: false,
            effects_expanded: false,
            text_animation_expanded: true,
            masks_expanded: true,
            folded_text_animations: Vec::new(),
            separate_anchor: false,
            separate_rotation: false,
            transform_filter: -1,
            also_shown: Vec::new(),
            align: 1,
            paragraph_width: 0.0,
            start: 0.0,
            duration: 180.0,
            source_duration_ms: 0.0,
            source_offset_ms: 0.0,
            pending_video_duration: false,
            time_remap: false,
            frame_blend: 0,
            visible: true,
            isolated: false,
            locked: false,
            audio_enabled: true,
            blend_mode: "normal".into(),
            track_matte_id: Wtf8::new(),
            track_matte_inverted: false,
            named_by_hand: false,
            picture: Picture::None,
            character_animation: Object::new(),
            applied_effects: Object::new(),
            hidden_effects: Object::new(),
            main_anchor_x: 0.0,
            main_anchor_y: 0.0,
            main_x: 0.0,
            main_y: 0.0,
            main_z: 0.0,
            main_scale_x: 1.0,
            main_scale_y: 1.0,
            main_rotation: 0.0,
            main_scale_locked: true,
            effect_order: Vec::new(),
            shape_points: Vec::new(),
            masks: Vec::new(),
            shape_closed: true,
            shape_fill: true,
            repeater_enabled: false,
            repeater_copies: 3,
            repeater_offset: 0.0,
            repeater_position_x: 100.0,
            repeater_position_y: 0.0,
            repeater_position_z: 0.0,
            repeater_scale: 100.0,
            repeater_rotation: 0.0,
            repeater_spiral: false,
            repeater_rows: 1,
            repeater_row_x: 0.0,
            repeater_row_y: 100.0,
            repeater_row_z: 0.0,
            repeater_time_offset: 0.0,
            repeater_row_time_offset: 0.0,
            repeater_time_loop: 0.0,
            repeater_only: None,
            late: 0.0,
            aside: [0.0; 3],
            lens_focal_length: 50.0,
            dof_enabled: false,
            dof_focus_distance: 1000.0,
            dof_f_stop: 2.8,
            dof_blur_level: 100.0,
            dof_follow_id: Wtf8::new(),
            fog_enabled: false,
            fog_start: 3000.0,
            fog_end: 10000.0,
            fog_amount: 100.0,
            fog_color: Color::rgba8(170, 182, 200, 255),
            contents_expanded: true,
            path_expanded: true,
            extrude_expanded: true,
            particles: Object::new(),
            particles_expanded: true,
            particles_on: false,
            tracks: Vec::new(),
            light_kind: 1,
            light_falloff: 0,
            light_expanded: true,
            accepts_lights: true,
            light_shadows: false,
            casts_shadows: false,
            surface_expanded: true,
            p,
            extra_curves: Vec::new(),
            extra_curve_ids: Vec::new(),
            extra: Object::new(),
            additional_transforms: Vec::new(),
        }
    }

    /// A property by index, the extra curves from PROPERTY_COUNT on
    /// (`Layer::at`). None past the end.
    pub fn at(&self, index: usize) -> Option<&Property> {
        if index < PROPERTY_COUNT {
            self.p.get(index)
        } else {
            self.extra_curves.get(index - PROPERTY_COUNT)
        }
    }

    pub fn at_mut(&mut self, index: usize) -> Option<&mut Property> {
        if index < PROPERTY_COUNT {
            self.p.get_mut(index)
        } else {
            self.extra_curves.get_mut(index - PROPERTY_COUNT)
        }
    }

    /// The index of the extra curve `id` (layerFindExtra).
    pub fn find_extra(&self, id: &Wtf8) -> Option<usize> {
        self.extra_curve_ids.iter().position(|x| x == id).map(|at| PROPERTY_COUNT + at)
    }

    /// The extra curve `id`, made at `initial` when there is none
    /// (layerAddExtra); its index.
    pub fn add_extra(&mut self, id: &Wtf8, initial: f64) -> usize {
        if let Some(at) = self.find_extra(id) {
            return at;
        }
        self.extra_curves.push(Property::with_base(initial));
        self.extra_curve_ids.push(id.clone());
        PROPERTY_COUNT + self.extra_curves.len() - 1
    }

    /// The extra curve `id` taken away (layerRemoveExtra).
    pub fn remove_extra(&mut self, id: &Wtf8) {
        if let Some(at) = self.extra_curve_ids.iter().position(|x| x == id) {
            if at < self.extra_curves.len() {
                self.extra_curves.remove(at);
                self.extra_curve_ids.remove(at);
            }
        }
    }

    pub fn is_structure(&self) -> bool {
        self.kind == "structure"
    }

    /// A Reference Layer: seen (and heard) in the viewer, left out of a
    /// render. The switch is kept among the layer's other settings.
    pub fn is_reference(&self) -> bool {
        self.extra.get("reference").is_some_and(|v| v.to_bool(false))
    }

    /// The legacy single stroke made the first of the stack's
    /// (syncLegacyTextStroke).
    pub fn sync_legacy_text_stroke(&mut self) {
        if self.kind != "text" {
            return;
        }
        match self.text_strokes.first() {
            None => self.stroke_width = 0.0,
            Some(first) => {
                self.stroke_width = first.width;
                self.stroke_color = first.color;
                self.stroke_mode = first.mode.clamp(0, 2);
            }
        }
    }

    /// A text from before Smooth Strength went: each animator that had it on
    /// gets the same ease drawn into its In and Out keys, and the setting is
    /// dropped (character_animation.h's settleSmoothStrength).
    pub fn settle_smooth_strength(&mut self) {
        if self.character_animation.is_empty() {
            return;
        }
        let mut a = self.character_animation.clone();
        let mut changed = false;
        if a.contains("smooth") {
            if a.get("smooth").is_some_and(|v| v.to_bool(false)) {
                ease_straight_stretches(&mut self.p[slot::STRENGTH_IN]);
                ease_straight_stretches(&mut self.p[slot::STRENGTH_OUT]);
            }
            a.remove("smooth");
            changed = true;
        }
        let mut stack: Vec<Json> = a.get("stack").and_then(Json::as_array).map(<[Json]>::to_vec).unwrap_or_default();
        for i in 0..stack.len() {
            let mut waiting = stack[i].as_object().cloned().unwrap_or_default();
            if !waiting.contains("smooth") {
                continue;
            }
            if waiting.get("smooth").is_some_and(|v| v.to_bool(false)) {
                let uid = waiting.text("uid");
                for name in ["In", "Out"] {
                    let id = text_animation_curve(&uid, name);
                    if let Some(at) = self.find_extra(&id) {
                        if let Some(curve) = self.at_mut(at) {
                            ease_straight_stretches(curve);
                        }
                    }
                }
            }
            waiting.remove("smooth");
            stack[i] = Json::Object(waiting);
            a.insert("stack", Json::Array(stack.clone()));
            changed = true;
        }
        if changed {
            self.character_animation = a;
        }
    }
}

/// "TextAnim/<uid>/<name>": the extra curve of a Text Animation's value.
pub fn text_animation_curve(uid: &Wtf8, name: &str) -> Wtf8 {
    let mut id = b"TextAnim/".to_vec();
    id.extend_from_slice(uid.as_bytes());
    id.push(b'/');
    id.extend_from_slice(name.as_bytes());
    Wtf8::from_wtf8(&id)
}

/// "Xform/<id>/<name>": the extra curve of an additional transform's value.
pub fn transform_curve(id: &Wtf8, name: &str) -> Wtf8 {
    let mut made = b"Xform/".to_vec();
    made.extend_from_slice(id.as_bytes());
    made.push(b'/');
    made.extend_from_slice(name.as_bytes());
    Wtf8::from_wtf8(&made)
}

/// Every stretch of a curve that runs straight (linear, not custom) eased
/// as Smooth Strength eased it (character_animation.h's
/// easeStraightStretches).
pub fn ease_straight_stretches(curve: &mut Property) {
    curve.keys.edit(|list| {
        keys::msvc_sort(list.keys_mut(), &|a: &Key, b: &Key| a.frame < b.frame);
        let all = list.keys_mut();
        let n = all.len();
        for k in all.iter_mut().take(n.saturating_sub(1)) {
            if k.ease.kind != keys::KIND_LINEAR || k.custom {
                continue;
            }
            k.custom = true;
            k.absolute = false;
            k.ease = keys::Ease::CUSTOM;
            k.curve = [1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0];
        }
    });
}

/// The name a text layer takes from its text: its first line, its spaces
/// made single, cut to 40 units with an ellipsis (engine.cpp's nameFromText).
pub fn name_from_text(text: &Wtf8) -> Vec<u16> {
    let units = text.utf16();
    let first = units.split(|&u| u == 0x0A).next().unwrap_or(&[]);
    let line = simplified16(first);
    const MOST: usize = 40;
    if line.len() <= MOST {
        line
    } else {
        let mut cut = line[..MOST - 1].to_vec();
        cut.push(0x2026);
        cut
    }
}

/// A new layer's id, as QUuid::createUuid().toString(WithoutBraces) makes one.
pub fn new_id() -> Wtf8 {
    let mut b = random_bytes();
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    let hex: String = b.iter().map(|v| format!("{v:02x}")).collect();
    Wtf8::from(format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32]))
}

#[cfg(windows)]
fn random_bytes() -> [u8; 16] {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, buffer: *mut u8, length: u32, flags: u32) -> i32;
    }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let mut b = [0u8; 16];
    // SAFETY: a buffer of 16 bytes, the system's generator.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), 16, USE_SYSTEM_PREFERRED_RNG) };
    if status != 0 {
        return random_bytes_hashed();
    }
    b
}

#[cfg(not(windows))]
fn random_bytes() -> [u8; 16] {
    random_bytes_hashed()
}

fn random_bytes_hashed() -> [u8; 16] {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut b = [0u8; 16];
    for half in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
        b[half * 8..half * 8 + 8].copy_from_slice(&h.finish().to_le_bytes());
    }
    b
}

// ---- The Main ---------------------------------------------------------------------------

/// A named point in time on the Main (engine.h's Marker).
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub frame: f64,
    pub label: Wtf8,
    pub beat: bool,
    /// A numbered marker (0-9), gone to by its number key; -1 for none.
    pub number: i32,
    /// How many frames it lasts: a stretch of the song. 0 for a moment.
    pub duration: f64,
    /// A label colour, 1 to 16; 0 for the marker's usual one.
    pub color: i32,
}

impl Default for Marker {
    fn default() -> Marker {
        Marker { frame: 0.0, label: Wtf8::new(), beat: false, number: -1, duration: 0.0, color: 0 }
    }
}

/// What a render, the Render Queue, Save Frame As and a script's frame draw:
/// the Main with its Reference Layers hidden, so neither seen nor heard
/// (engine.h's leaveOutReferenceLayers).
pub fn leave_out_reference_layers(scene: &mut Scene) {
    for l in &mut scene.layers {
        if l.is_reference() && l.visible {
            std::sync::Arc::make_mut(l).visible = false;
        }
    }
}

/// The Main (engine.h's Scene). Its layers are each held on their own, so
/// a step of the history shares every layer it did not change.
#[derive(Clone, Debug)]
pub struct Scene {
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub frames: i32,
    pub processing_depth: i32,
    pub frame: f64,
    pub layers: Vec<Arc<Layer>>,
    pub assets: Vec<Json>,
    pub plugin_settings: Object,
    pub background: Color,
    pub selected: i32,
    pub motion_blur: bool,
    pub exposure: f64,
    pub markers: Vec<Marker>,
    pub render_queue: Vec<Json>,
    pub linear_light: bool,
    pub play_start: i32,
    pub play_end: i32,
    /// Set on the copy a viewer draws while it looks at the Main from another
    /// side (View > 3D View), never saved: the camera looked through instead
    /// of the Main's own (cameraView, aimThreeDView). A layer set to face the
    /// camera still faces the Main's, and no camera's lens blurs anything.
    pub view_camera_on: bool,
    /// The Main to the eye, as cameraView's view.
    pub view_camera: crate::project::matrix::Matrix4,
    pub view_camera_zoom: f64,
    /// What the project holds that this version does not read, written back.
    pub extra: Object,
    pub composition_extra: Object,
}

impl Default for Scene {
    fn default() -> Scene {
        Scene {
            width: 1920,
            height: 1080,
            fps: 30,
            frames: 180,
            processing_depth: 8,
            frame: 0.0,
            layers: Vec::new(),
            assets: Vec::new(),
            plugin_settings: Object::new(),
            background: Color::rgba8(0x10, 0x10, 0x14, 0xff),
            selected: -1,
            motion_blur: true,
            exposure: 0.0,
            markers: Vec::new(),
            render_queue: Vec::new(),
            linear_light: false,
            play_start: -1,
            play_end: -1,
            view_camera_on: false,
            view_camera: crate::project::matrix::Matrix4::identity(),
            view_camera_zoom: 1000.0,
            extra: Object::new(),
            composition_extra: Object::new(),
        }
    }
}

impl Scene {
    /// The shutter motion blur is taken over, in degrees: how long it stays
    /// open and where it opens against each frame. Kept as "shutter" only
    /// where not 180 and -90.
    pub fn shutter(&self) -> (f64, f64) {
        match self.extra.get("shutter").and_then(Json::as_array) {
            Some(a) if a.len() == 2 => (a[0].to_double(180.0).clamp(0.0, 720.0), a[1].to_double(-90.0).clamp(-360.0, 360.0)),
            _ => (180.0, -90.0),
        }
    }

    pub fn set_shutter(&mut self, angle: f64, phase: f64) {
        if angle != 180.0 || phase != -90.0 {
            self.extra.insert("shutter", Json::Array(vec![Json::Double(angle), Json::Double(phase)]));
        } else {
            self.extra.remove("shutter");
        }
    }

    /// Where the shutter opens, in frames from the frame (shutterOpens).
    pub fn shutter_opens(&self) -> f64 {
        self.shutter().1 / 360.0
    }

    pub fn shutter_length(&self) -> f64 {
        self.shutter().0 / 360.0
    }

    pub fn shutter_closes(&self) -> f64 {
        self.shutter_opens() + self.shutter_length()
    }

    /// The k-th of `samples` moments across the shutter about `frame`.
    pub fn shutter_moment(&self, frame: f64, k: usize, samples: usize) -> f64 {
        frame + (self.shutter_opens() + (k as f64 + 0.5) / samples as f64 * self.shutter_length())
    }

    /// Whether a Play Range is set that makes sense for this Main.
    pub fn has_play_range(&self) -> bool {
        self.play_start >= 0 && self.play_end > self.play_start && self.play_start < self.frames
    }

    /// The first and last frame playback runs over.
    pub fn play_first(&self) -> i32 {
        if self.has_play_range() {
            self.play_start
        } else {
            0
        }
    }

    pub fn play_last(&self) -> i32 {
        if self.has_play_range() {
            self.play_end.min((self.frames - 1).max(0))
        } else {
            (self.frames - 1).max(0)
        }
    }
}

/// Markers put in frame order, those on one frame as they were
/// (engine.cpp's sortMarkers: a stable sort).
pub fn sort_markers(markers: &mut [Marker]) {
    markers.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
}

/// A layer's own markers ("markers", kept with the layer), their frames
/// counted from where its source begins, so they move with it.
pub fn layer_markers(l: &Layer) -> Vec<Marker> {
    let Some(list) = l.extra.get("markers").and_then(Json::as_array) else { return Vec::new() };
    list.iter()
        .filter_map(|v| {
            let o = v.as_object()?;
            let number = |key: &str, none: f64| match o.get(key) {
                Some(Json::Double(d)) => *d,
                Some(Json::Integer(i)) => *i as f64,
                _ => none,
            };
            let frame = number("frame", -1.0);
            frame.is_finite().then(|| Marker {
                frame,
                label: o.text("label"),
                beat: o.bool_or("beat", false),
                number: number("number", -1.0) as i32,
                duration: number("duration", 0.0).clamp(0.0, 1e7),
                color: (number("color", 0.0) as i32).clamp(0, 16),
            })
        })
        .collect()
}

pub fn set_layer_markers(l: &mut Layer, markers: &[Marker]) {
    if markers.is_empty() {
        l.extra.remove("markers");
        return;
    }
    let list = markers
        .iter()
        .map(|m| {
            let mut o = Object::new();
            o.insert("frame", Json::Double(m.frame));
            if !m.label.is_empty() {
                o.insert("label", Json::String(m.label.clone()));
            }
            if m.beat {
                o.insert("beat", Json::Bool(true));
            }
            if m.number >= 0 {
                o.insert("number", Json::Integer(i64::from(m.number)));
            }
            if m.duration > 0.0 {
                o.insert("duration", Json::Double(m.duration));
            }
            if m.color > 0 {
                o.insert("color", Json::Integer(i64::from(m.color)));
            }
            Json::Object(o)
        })
        .collect();
    l.extra.insert("markers", Json::Array(list));
}

/// Where a layer's markers count from (layerSourceStart).
pub fn layer_source_start(l: &Layer, fps: i32) -> f64 {
    l.start - l.source_offset_ms * f64::from(fps.max(1)) / 1000.0
}

/// Where one of a layer's own markers falls in the Main (layerMarkerFrame).
pub fn layer_marker_frame(l: &Layer, m: &Marker, fps: i32) -> f64 {
    layer_source_start(l, fps) + m.frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_version_four() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        let s = a.to_string();
        assert_eq!(s.len(), 36);
        assert_eq!(&s[14..15], "4");
        assert!(matches!(&s[19..20], "8" | "9" | "a" | "b"));
    }

    #[test]
    fn name_from_the_text() {
        let name = |t: &str| String::from_utf16(&name_from_text(&t.into())).unwrap();
        assert_eq!(name("  Hello \t world \nsecond"), "Hello world");
        assert_eq!(name(&"x".repeat(41)), format!("{}\u{2026}", "x".repeat(39)));
        assert_eq!(name(&"x".repeat(40)), "x".repeat(40));
    }

    #[test]
    fn keys_shared_until_written() {
        let mut p = Property::default();
        p.keys.edit(|l| keys::set(l, 3.0, 7.0));
        let q = p.clone();
        assert_eq!(p.keys.block(), q.keys.block());
        p.keys.edit(|l| keys::set(l, 5.0, 1.0));
        assert_ne!(p.keys.block(), q.keys.block());
        assert_eq!(q.keys.len(), 1);
        assert_eq!(p.keys.len(), 2);
    }
}
