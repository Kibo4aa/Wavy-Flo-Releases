//! The Preview: the frame, drawn by wavy_render at the size it is shown
//! (the Main's at most), again whenever the frame, the size, the Main or
//! the footage arrived changes -- and the viewer's Select tool, as the Qt
//! Preview has it: the wheel zooms about the pointer, the middle button
//! pans; a press picks the layer whose pixels are under it (viewer_pick:
//! a picture by its pixels, a group by its layers, else its box; Alt takes
//! the one beneath), on nothing picks nothing; a drag moves the
//! picked layers (their Position, a key at the playhead when animated).
//! The picked layers are outlined, and the one under the pointer.

use eframe::egui::{self, Color32, PointerButton, Pos2, Sense, Shape, Stroke, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::cameratool::CameraMove;
use wavy_core::project::{slot, Scene};

use crate::app::State;
use crate::{edit, theme};
use crate::touch::small::Held as _;

/// The viewer's tools (the Qt viewer's toolbar), After Effects' keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Hand,
    Zoom,
    Rotate,
    Anchor,
    Rect,
    Circle,
    Polygon,
    Star,
    Pen,
    Mask,
    FeatherPoint,
    Text,
    /// The Vertical Type tool: new text runs down in columns.
    VText,
    Pin,
    Subject,
    /// The Camera tool (C).
    Camera,
    /// The Brush, Clone Stamp and Eraser tools (Ctrl+B).
    Brush,
    Clone,
    Eraser,
    /// The Warp Brush (Ctrl+B after the Eraser).
    Warp,
}

/// The Vertical Type tool's tip.
pub const VTEXT_TIP: &str = "Vertical Type Tool \u{B7} Ctrl+T again \u{B7} Add text whose lines run down in columns, the first on the right";

/// The Camera tool's tip.
pub const CAMERA_TIP: &str = "Camera Tool \u{B7} C \u{B7} Drag to turn the camera round what it looks at; Shift+drag or the middle button slides it, Ctrl+drag or the right button pushes it in and out (keyed where it is animated)";

pub const BRUSH_TIP: &str = "Brush Tool \u{B7} Ctrl+B \u{B7} Draw by hand: each stroke a shape layer, smoothed through what you drew, round-ended \u{B7} right-click for size, color, smoothing and Write On";
pub const CLONE_TIP: &str = "Clone Stamp Tool \u{B7} Ctrl+B again \u{B7} Alt+click where to clone from, then paint: each stroke brings what is there to where you paint (a copy of the layer, moved and cut to the stroke) \u{B7} right-click for size, smoothing and Aligned";
pub const ERASER_TIP: &str = "Eraser Tool \u{B7} Ctrl+B again \u{B7} Erase by hand from the selected layer (or the one under the stroke): each stroke a Subtract mask, switched off to bring it back \u{B7} right-click for size and smoothing";

pub const WARP_TIP: &str = "Warp Brush Tool \u{B7} Ctrl+B again \u{B7} Push, twirl, pinch or swell the picture of the selected layer (or the one under the brush) where you paint, kept by its Liquify effect; Alt turns the other way \u{B7} right-click for size, pressure and what it does";

/// The Feather Point tool's tip.
pub const FEATHER_TIP: &str = "Feather Point Tool \u{B7} G again \u{B7} Click a mask's outline on the selected layer for a feather point and drag out of the mask or into it for how wide its edge fades there, eased from one feather point to the next; drag a point to change it, Ctrl+click to take it away";

impl Tool {
    pub const ALL: [(Tool, &'static str, &'static str); 21] = [
        (Tool::Select, "\u{2196}", "Selection Tool \u{B7} V"),
        (Tool::Hand, "\u{270B}", "Hand Tool \u{B7} H \u{B7} Pan the viewer (or hold Spacebar)"),
        (Tool::Zoom, "\u{1F50D}", "Zoom Tool \u{B7} Z \u{B7} Click to zoom in, Alt-click to zoom out"),
        (Tool::Rotate, "\u{27F3}", "Rotation Tool \u{B7} W"),
        (Tool::Anchor, "\u{2316}", "Pan Behind / Anchor Point Tool \u{B7} Y \u{B7} Move layer anchor without moving layer"),
        (Tool::Camera, "\u{1F3A5}", CAMERA_TIP),
        (Tool::Rect, "\u{25AD}", "Rectangle Tool \u{B7} Q"),
        (Tool::Circle, "\u{25EF}", "Ellipse Tool \u{B7} Q"),
        (Tool::Polygon, "\u{2B20}", "Polygon Tool \u{B7} Q"),
        (Tool::Star, "\u{2606}", "Star Tool \u{B7} Q"),
        (Tool::Pen, "\u{2712}", "Pen Tool \u{B7} G \u{B7} Click for corners, drag for curves"),
        (Tool::Mask, "\u{25CC}", "Mask Tool \u{B7} Draw a mask on the selected layer"),
        (Tool::FeatherPoint, "\u{25C7}", FEATHER_TIP),
        (Tool::Text, "T", "Horizontal Type Tool \u{B7} Ctrl+T \u{B7} Add or edit text layers"),
        (Tool::VText, "T\u{2193}", VTEXT_TIP),
        (
            Tool::Pin,
            "\u{1F4CD}",
            "Pin Tool \u{B7} D \u{B7} Click a layer's picture for pins; drag a pin to pose it (a key at this frame, as After Effects' Puppet Pin tool), Alt+drag to move where it rests; the Sway panel makes pins sway",
        ),
        (Tool::Brush, "\u{1F58C}", BRUSH_TIP),
        (Tool::Clone, "\u{2398}", CLONE_TIP),
        (Tool::Eraser, "\u{232B}", ERASER_TIP),
        (Tool::Warp, "\u{1F300}", WARP_TIP),
        (Tool::Subject, "\u{1F464}", crate::subjectcmds::TIP),
    ];

    fn shape(self) -> Option<&'static str> {
        match self {
            Tool::Rect => Some("rect"),
            Tool::Circle => Some("circle"),
            Tool::Polygon => Some("polygon"),
            Tool::Star => Some("star"),
            _ => None,
        }
    }
}

/// The viewer's zoom (1 fits the Main), pan, and what is being dragged.
#[derive(Default)]
pub struct View {
    pub zoom: f32,
    pub pan: Vec2,
    pub drag: Option<Drag>,
    /// The press that picked a point, until it is let go: the tools leave
    /// it alone.
    pub held: bool,
    pub hover: Option<usize>,
    pub tool: Tool,
    /// Preview Audio Only: playing with the picture held.
    pub audio_only: bool,
    /// A path being drawn with the Pen or the Mask tool.
    pub path: Option<crate::pen::Draft>,
    /// A shape tool's box over a layer that is not a shape: its mask to be.
    pub shape_mask: Option<(wavy_core::project::Wtf8, &'static str, (f64, f64), (f64, f64))>,
    /// A text layer being typed into on the canvas.
    pub typing: Option<crate::typing::Typing>,
    /// The press held is the typing's: the tools leave it.
    typing_press: bool,
    /// The guides a moved layer is caught on, across and down, in the Main.
    pub snap: (Option<f64>, Option<f64>),
    /// What the bar under the viewer sets: the grids, snapping, the layer
    /// controls, the safe areas, the resolution, the snapshot.
    pub shows: Shows,
    /// Asked by the menu, done by the viewer, which knows its size: the
    /// Main's pixels one to a screen pixel, and Frame Selected Layers.
    pub full_size: bool,
    pub frame_selected: bool,
    /// What of the Main the viewer shows, its share each way (left, top,
    /// right, bottom): zoomed in past it, or a Region of Interest on, only
    /// that is drawn (previewwork::part_to_draw). None: all of it.
    pub seen: Option<[f32; 4]>,
    /// View > 3D View: the side the Main is looked at from.
    pub side: SideView,
    /// A 3D layer dragged across the side.
    pub side_drag: Option<crate::sideview::SideDrag>,
    /// The Main as it was last drawn from a side, for the marks over it.
    pub(crate) side_shown: Option<Box<Scene>>,
    /// The right-click menu's: opened on a layer.
    pub menu_on_layer: bool,
    /// The last press was on the viewer: the arrows nudge layers.
    pub focused: bool,
}

impl View {
    /// Whether something is being dragged in it.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

/// View > 3D View: the viewer looks at the Main from a side (1 Front to 6
/// Back, 7 the Custom View) or through its camera again (0). Never saved,
/// never rendered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideView {
    pub view: usize,
    /// The Custom View turned: degrees about the up-down axis, and down from above.
    pub yaw: f64,
    pub pitch: f64,
    /// A drag turning the Custom View: where the pointer was, and the turns then.
    pub turning: Option<(Pos2, f64, f64)>,
    /// What the side frames, and the Main it was framed for.
    pub framed: Option<(wavy_core::view3d::ViewBox, u64)>,
}

impl Default for SideView {
    fn default() -> SideView {
        SideView { view: 0, yaw: 30.0, pitch: 25.0, turning: None, framed: None }
    }
}

impl SideView {
    /// A stamp that changes with what the viewer looks from.
    pub(crate) fn stamp(&self) -> u64 {
        (self.view as u64) << 56 ^ self.yaw.to_bits().rotate_left(11) ^ self.pitch.to_bits().rotate_left(23)
    }

    /// Looking from `view` (View > 3D View), framed afresh and no turn under way.
    pub(crate) fn look_from(&mut self, view: usize) {
        self.view = view.min(wavy_core::view3d::COUNT - 1);
        self.turning = None;
        self.framed = None;
    }
}

/// The viewer's Main as it is looked at from the side now: what a side view
/// frames over all of the Main's frames, aimed.
#[cfg(test)]
pub fn side_scene(s: &mut State, base: Scene) -> Scene {
    let mut side = s.viewer.side;
    let dragging = s.viewer.side_drag.is_some();
    let aimed = side_scene_for(s, base, &mut side, dragging);
    s.viewer.side = side;
    aimed
}

/// The same for a side of its own, as a pane of a layout has one; `dragging`:
/// a 3D layer is being dragged across that side, which then holds still.
pub(crate) fn side_scene_for(s: &mut State, base: Scene, side: &mut SideView, dragging: bool) -> Scene {
    let mut aimed = base;
    if side.view == 0 {
        return aimed;
    }
    let framed = side_box_for(s, &aimed, side, dragging);
    wavy_core::view3d::aim(&mut aimed, side.view, &framed, 0.8, side.yaw, side.pitch);
    aimed
}

/// What a side view frames: the Main's frame and its 3D layers' corners over
/// sixteen moments of the Main, so the view holds still while they move. Once
/// framed it stays where it is while all of the Main still shows in it, so an
/// edit does not jump the view, and while a layer is dragged across it, so the
/// layer stays under the pointer (threeDViewFraming).
pub fn side_box(s: &mut State, scene: &Scene) -> wavy_core::view3d::ViewBox {
    let mut side = s.viewer.side;
    let dragging = s.viewer.side_drag.is_some();
    let framed = side_box_for(s, scene, &mut side, dragging);
    s.viewer.side = side;
    framed
}

/// `side_box` for a side of its own.
pub(crate) fn side_box_for(s: &mut State, scene: &Scene, side: &mut SideView, dragging: bool) -> wavy_core::view3d::ViewBox {
    use std::hash::{Hash, Hasher};
    if let (Some((framed, _)), true) = (side.framed, dragging) {
        return framed;
    }
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (s.changes, &s.group, scene.layers.len(), scene.width, scene.height, scene.frames).hash(&mut key);
    let key = key.finish();
    if let Some((framed, _)) = side.framed.filter(|&(_, was)| was == key) {
        return framed;
    }
    // What the Main frames is the same from every side: found once for all the
    // panes of a layout.
    let fresh = match s.panes.fresh.filter(|&(was, _)| was == key) {
        Some((_, fresh)) => fresh,
        None => {
            let last = f64::from((scene.frames - 1).max(0));
            let moments: Vec<f64> = (0..=16).map(|k| (last * f64::from(k) / 16.0).round()).collect();
            let fresh = s.renderer_ready().three_d_view_box(scene, &moments);
            s.panes.fresh = Some((key, fresh));
            fresh
        }
    };
    let framed = match side.framed {
        Some((old, _)) if side.view != 0 && still_shows(scene, side.view, side.yaw, side.pitch, &old, &fresh) => old,
        _ => fresh,
    };
    side.framed = Some((framed, key));
    framed
}

/// Whether all of `fresh` is inside the picture of a side framed as `old`.
fn still_shows(scene: &Scene, view: usize, yaw: f64, pitch: f64, old: &wavy_core::view3d::ViewBox, fresh: &wavy_core::view3d::ViewBox) -> bool {
    let mut probe = Scene { width: scene.width, height: scene.height, ..Scene::default() };
    wavy_core::view3d::aim(&mut probe, view, old, 0.8, yaw, pitch);
    (0..8).all(|corner: usize| {
        let point = [0, 1, 2].map(|i| f64::from(if corner & (1 << i) != 0 { fresh.high[i] } else { fresh.low[i] }));
        crate::camerasolve::project_scene_point(&probe, probe.frame, point).is_some_and(|(x, y)| x >= -0.5 && y >= -0.5 && x <= f64::from(scene.width) + 0.5 && y <= f64::from(scene.height) + 0.5)
    })
}

pub enum Drag {
    Pan,
    Move { base: Scene, from: (f64, f64), moved: bool },
    /// The Rotation tool: a pixel across is a degree (Shift: to 45 degrees).
    Rotate { base: Scene, layer: usize, from_x: f32, moved: bool },
    /// A handle of the chosen layer's box, After Effects' Selection tool on its
    /// bounding box: scaled about its anchor point (Shift, or Scale's padlock,
    /// keeping its proportions). `which`: 0 to 3 the corners from the top left
    /// round, 4 to 7 the middles of the top, right, bottom and left sides; its
    /// box and anchor in its own space, and Scale when the press came.
    Scale { base: Scene, layer: usize, which: u8, bounds: (f64, f64, f64, f64), anchor: (f64, f64), was: (f64, f64), moved: bool },
    /// The Anchor Point tool: the pivot moved, the layer kept where it is.
    Anchor { base: Scene, layer: usize, moved: bool },
    /// A shape tool: the new layer drawn over the box dragged.
    Shape { base: Scene, layer: usize, origin: (f64, f64), size: (f64, f64) },
    /// A track point's box: the layer, the point, from the pointer to the
    /// box's middle on the screen.
    Track { layer: usize, point: usize, grab: Vec2 },
    /// The chosen layer's motion path: a key or a handle of it, from where
    /// the press was (in the Main), where it was, its other handle's length.
    Path { base: Scene, layer: usize, part: crate::motionpath::Part, from: (f64, f64), was: (f64, f64), other: f64, moved: bool },
    /// A point an OpenFX effect on the chosen layer works with: the layer,
    /// the point, from the pointer to it (in the Main).
    OfxPoint { layer: usize, handle: crate::ofxhost::PointHandle, grab: (f64, f64) },
    /// Record Motion: a layer drawn where the pointer takes it (record.rs).
    Record,
    /// The Camera tool: the camera as it stood when the button went down,
    /// how it moves, where the press was (on screen) and how far ahead the
    /// point it turns round is.
    Camera { base: Scene, camera: usize, how: CameraMove, from: Pos2, distance: f64, moved: bool },
    /// The Brush, Clone Stamp or Eraser: the stroke so far, in the Main, and
    /// when it began.
    Paint { points: Vec<(f64, f64)>, began: std::time::Instant },
    /// The Selection tool dragged from where no layer is: a box drawn round
    /// layers, on the screen, those it touches picked as it grows -- with
    /// those picked before it, Shift held -- as After Effects' viewer does.
    Marquee { from: Pos2, to: Pos2, kept: Vec<usize> },
}

/// The layers a box on the screen touches (their boxes in the Main at the
/// frame), picked with `kept`: one alone, several together, none let go.
/// Layers that cannot be picked there are left: another group's, hidden,
/// locked, not there at the frame, or with nothing to see (a camera, a
/// light, a sound).
pub(crate) fn pick_boxed(s: &mut State, from: (f64, f64), to: (f64, f64), kept: &[usize]) {
    let (left, top, right, bottom) = (from.0.min(to.0), from.1.min(to.1), from.0.max(to.0), from.1.max(to.1));
    picture_ready(s);
    let frame = s.scene.frame;
    let mut inside: std::collections::BTreeSet<usize> = kept.iter().copied().filter(|&i| i < s.scene.layers.len()).collect();
    if let Some(renderer) = s.renderer.as_mut() {
        // In a group open in the timeline, its layers as it is seen alone.
        let isolated = (!s.group.is_empty()).then(|| wavy_core::edit::composition_scene(&s.scene, &s.group));
        let shown = isolated.as_ref().unwrap_or(&s.scene);
        let frames = Frames::new(shown);
        for (local, l) in shown.layers.iter().enumerate() {
            let Some(i) = (if isolated.is_none() { Some(local) } else { s.scene.layers.iter().position(|o| o.id == l.id) }) else { continue };
            let o = &s.scene.layers[i];
            let t = frame - o.start;
            if o.group_id != s.group || matches!(o.kind.as_bytes(), b"camera" | b"light" | b"audio") || !o.visible || o.locked || t < 0.0 || t >= o.duration {
                continue;
            }
            if let Some((l0, t0, r0, b0)) = world_box(renderer, &frames, shown, local) {
                if l0 <= right && r0 >= left && t0 <= bottom && b0 >= top {
                    inside.insert(i);
                }
            }
        }
    }
    s.chosen = inside.first().copied();
    s.picked = if inside.len() > 1 { inside } else { Default::default() };
    s.scene.selected = s.chosen.map_or(-1, |c| c as i32);
}

/// The stroke let go: what the tool in hand makes of it.
fn paint(s: &mut State, tool: Tool, points: &[(f64, f64)], seconds: f64) {
    match tool {
        Tool::Brush => {
            crate::brush::add_stroke(s, points, seconds);
        }
        Tool::Clone => {
            crate::brush::clone_stroke(s, points);
        }
        Tool::Eraser => {
            crate::brush::erase_stroke(s, points);
        }
        _ => {}
    }
}

/// A press with the Camera tool: the camera the Main is seen through, taken up.
fn camera_press(s: &mut State, button: PointerButton, shift: bool, control: bool, from: Pos2) {
    let frame = s.scene.frame.round();
    let shown = if s.group.is_empty() { s.scene.clone() } else { wavy_core::edit::composition_scene(&s.scene, &s.group) };
    let seen = wavy_core::depth::active_camera(&shown, frame);
    let Some(at) = seen.filter(|&i| !shown.layers[i].locked) else {
        if button != PointerButton::Secondary {
            s.status = match seen {
                None => "No camera sees the Main here: add one with Layer \u{2192} Add Camera (Ctrl+Alt+Shift+C).".to_string(),
                Some(i) => format!("{} is locked: unlock it to move it.", shown.layers[i].name),
            };
        }
        return;
    };
    let id = shown.layers[at].id.clone();
    let Some(camera) = s.scene.layers.iter().position(|l| l.id == id) else { return };
    let how = if button == PointerButton::Middle || (button == PointerButton::Primary && shift) {
        CameraMove::Slide
    } else if button == PointerButton::Secondary || control {
        CameraMove::Push
    } else {
        CameraMove::Orbit
    };
    let distance = wavy_core::cameratool::pivot_distance(&s.scene, camera, frame);
    s.viewer.drag = Some(Drag::Camera { base: s.scene.clone(), camera, how, from, distance, moved: false });
}

/// Another tool: a path being drawn is put where it goes first.
pub fn set_tool(s: &mut State, tool: Tool) {
    if s.viewer.tool != tool && s.viewer.path.is_some() {
        crate::pen::finish(s, false);
    }
    if s.viewer.tool != tool {
        crate::typing::finish(s);
    }
    // The Sway panel comes with the Pin tool.
    if tool == Tool::Pin {
        s.sway.shown = true;
    }
    if s.viewer.tool != tool {
        crate::featherpt::release(s);
    }
    // Out of the Subject Brush: a stroke under way is finished, and its ring goes.
    if s.viewer.tool == Tool::Subject && tool != Tool::Subject {
        crate::subjectcmds::finish(s);
        s.subject.pointer = None;
    }
    // Out of the Warp Brush: a stroke under way is kept as far as it went,
    // and its ring goes.
    if s.viewer.tool == Tool::Warp && tool != Tool::Warp {
        crate::warp::release(s);
        s.warp.pointer = None;
    }
    s.viewer.tool = tool;
}

/// A move on the canvas in the space a layer's Position is written in: its
/// parent's (layerPositionDelta).
pub(crate) fn in_parent(frames: &Frames, base: &Scene, li: usize, dx: f64, dy: f64) -> (f64, f64) {
    let l = &base.layers[li];
    if l.three_d && l.kind != "camera" {
        if let Some(moved) = position_delta_3d(base, li, base.frame, (dx, dy)) {
            return moved;
        }
    }
    match base.layers.iter().position(|c| !l.parent_id.is_empty() && c.id == l.parent_id) {
        Some(parent) => {
            let pw = frames.world_transform(parent, base.frame);
            let (a, b, c, d) = (pw.m11(), pw.m12(), pw.m21(), pw.m22());
            let det = a * d - b * c;
            if det.abs() < 1e-12 {
                (dx, dy)
            } else {
                ((d * dx - c * dy) / det, (-b * dx + a * dy) / det)
            }
        }
        None => (dx, dy),
    }
}


/// The Main with layer `li`'s Position X and Y held at `x`, `y` (no keys,
/// no expression): where a 3D layer would be, moved so.
pub(crate) fn with_position(base: &Scene, li: usize, x: f64, y: f64) -> Scene {
    let mut moved = base.clone();
    let l = std::sync::Arc::make_mut(&mut moved.layers[li]);
    l.p[slot::POSITION_X] = wavy_core::project::Property::with_base(x);
    l.p[slot::POSITION_Y] = wavy_core::project::Property::with_base(y);
    moved
}

/// squareToQuad: the homography taking the unit square onto `q`.
fn square_to_quad(q: [(f64, f64); 4]) -> Option<wavy_core::project::transform::Transform> {
    use wavy_core::project::transform::Transform;
    let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = q;
    let (ax, ay) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
    if ax.abs() < 1e-12 && ay.abs() < 1e-12 {
        return Some(Transform::projective(x1 - x0, y1 - y0, 0.0, x2 - x1, y2 - y1, 0.0, x0, y0, 1.0));
    }
    let (dx1, dx2, dy1, dy2) = (x1 - x2, x3 - x2, y1 - y2, y3 - y2);
    let det = dx1 * dy2 - dx2 * dy1;
    if det.abs() < 1e-12 {
        return None;
    }
    let g = (ax * dy2 - dx2 * ay) / det;
    let h = (dx1 * ay - ax * dy1) / det;
    Some(Transform::projective(x1 - x0 + g * x1, y1 - y0 + g * y1, g, x3 - x0 + h * x3, y3 - y0 + h * y3, h, x0, y0, 1.0))
}

/// quadToQuad: the homography taking quad `from` onto quad `to`.
fn quad_to_quad(from: [(f64, f64); 4], to: [(f64, f64); 4]) -> Option<wavy_core::project::transform::Transform> {
    let back = wavy_render::raster::inverted(&square_to_quad(from)?)?;
    Some(back.then(&square_to_quad(to)?))
}

/// layerPositionDelta for a 3D layer: a move on the screen as a move of
/// its Position X and Y, across the plane Position sweeps at its Z --
/// parents, camera and all.
pub(crate) fn position_delta_3d(base: &Scene, li: usize, frame: f64, delta: (f64, f64)) -> Option<(f64, f64)> {
    let l = &base.layers[li];
    let frames = Frames::new(base);
    let t = frame - l.start;
    let (x, y) = (frames.value(li, slot::POSITION_X as i32, t), frames.value(li, slot::POSITION_Y as i32, t));
    let local = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
    let mut projected = [(0.0, 0.0); 4];
    for (k, &(ox, oy)) in local.iter().enumerate() {
        let moved = with_position(base, li, x + ox, y + oy);
        projected[k] = Frames::new(&moved).project_layer(li, frame).map(0.0, 0.0);
    }
    let mapping = quad_to_quad(projected, local)?;
    let (a, b) = (mapping.map(projected[0].0 + delta.0, projected[0].1 + delta.1), mapping.map(projected[0].0, projected[0].1));
    let moved = (a.0 - b.0, a.1 - b.1);
    (moved.0.is_finite() && moved.1.is_finite()).then_some(moved)
}

/// A press with the Selection, Rotation or Anchor Point tool: the layer there
/// (Alt: the one beneath the chosen) chosen alone, or nothing -- though a
/// layer of a Layer Struktur chosen among others keeps them all.
fn press_layer(s: &mut State, at: (f64, f64), reach: f64, beneath: bool) -> Option<usize> {
    let hit = layer_under_pointer(s, at, reach, beneath);
    let keep = hit.is_some_and(|hit| {
        s.picked.len() > 1
            && s.picked.contains(&hit)
            && s.picked.iter().any(|&c| s.scene.layers.get(c).is_some_and(|l| l.is_structure()) && edit::structure_contents(&s.scene, c).contains(&hit))
    });
    match hit {
        Some(i) if keep => s.chosen = Some(i),
        Some(i) => s.pick(i, egui::Modifiers::NONE),
        None => s.deselect(),
    }
    hit
}

/// Whether `at`, a point of the Main, is within layer `i`'s box.
fn on_layer(s: &mut State, i: usize, at: (f64, f64)) -> bool {
    let frame = s.scene.frame;
    picture_ready(s);
    let Some(renderer) = s.renderer.as_mut() else { return false };
    let b = renderer.selection_bounds(&s.scene, i, frame);
    let Some(back) = Frames::new(&s.scene).world_transform(i, frame).inverted() else { return false };
    let (x, y) = back.map(at.0, at.1);
    !b.is_null() && x >= b.x - 5.0 && x <= b.right() + 5.0 && y >= b.y - 5.0 && y <= b.bottom() + 5.0
}

/// Where a layer box's handles are in its own space (`b` its box: left, top,
/// width, height): the corners from the top left round, then the middles of
/// the top, right, bottom and left sides.
fn handle_places(b: (f64, f64, f64, f64)) -> [(f64, f64); 8] {
    let (x, y, w, h) = b;
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x + w / 2.0, y), (x + w, y + h / 2.0), (x + w / 2.0, y + h), (x, y + h / 2.0)]
}

/// What a drag of handle `which` to `at` (in the layer's own space, where
/// its box `bounds` and its anchor are) scales the layer by, across and down:
/// the handle brought to the pointer, scaled about the anchor -- a corner both
/// ways, a side's middle one way; `keep` keeps the proportions, a corner along
/// its line through the anchor.
fn handle_scale(which: u8, bounds: (f64, f64, f64, f64), anchor: (f64, f64), at: (f64, f64), keep: bool) -> (f64, f64) {
    let h = handle_places(bounds)[usize::from(which.min(7))];
    let (dx, dy) = (h.0 - anchor.0, h.1 - anchor.1);
    let (px, py) = (at.0 - anchor.0, at.1 - anchor.1);
    let corner = which < 4;
    let (across, down) = (corner || which == 5 || which == 7, corner || which == 4 || which == 6);
    let ratio = |v: f64, of: f64| if of.abs() > 1e-6 { v / of } else { 1.0 };
    let (fx, fy) = (if across { ratio(px, dx) } else { 1.0 }, if down { ratio(py, dy) } else { 1.0 });
    if !keep {
        return (fx, fy);
    }
    let f = if corner {
        let length = dx * dx + dy * dy;
        if length > 1e-9 {
            (px * dx + py * dy) / length
        } else {
            1.0
        }
    } else if across {
        fx
    } else {
        fy
    };
    (f, f)
}

/// Whether a layer is scaled by its box's handles: a 2D layer that draws, free to change.
fn scales_by_handles(l: &wavy_core::project::Layer) -> bool {
    !l.three_d && !l.locked && !l.is_structure() && !["camera", "light", "audio", "empty", "effect"].iter().any(|k| l.kind == *k)
}

/// The chosen layer's box handle within six pixels of `p` on the screen: the
/// layer, which handle, and its box in its own space.
fn scale_handle_under(s: &mut State, p: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<(usize, u8, (f64, f64, f64, f64))> {
    if !s.viewer.shows.layer_box || crate::pathedit::editing(s) {
        return None;
    }
    let li = s.chosen.filter(|&i| i < s.scene.layers.len())?;
    let l = &s.scene.layers[li];
    let t = s.scene.frame - l.start;
    if !scales_by_handles(l) || l.group_id != s.group || t < 0.0 || t >= l.duration {
        return None;
    }
    let frame = s.scene.frame;
    let renderer = s.renderer.as_mut()?;
    let b = renderer.selection_bounds(&s.scene, li, frame);
    if b.is_null() || !(b.w > 0.0 && b.h > 0.0) {
        return None;
    }
    let world = Frames::new(&s.scene).world_transform(li, frame);
    let bounds = (b.x, b.y, b.w, b.h);
    handle_places(bounds)
        .iter()
        .position(|&(x, y)| {
            let (mx, my) = world.map(x, y);
            to_screen(mx, my).distance(p) <= 6.0
        })
        .map(|k| (li, k as u8, bounds))
}

/// The box a layer covers in the Main at the frame (its selection box
/// carried by its world transform), as left, top, right, bottom.
fn world_box(renderer: &mut wavy_render::Renderer, frames: &Frames, scene: &Scene, li: usize) -> Option<(f64, f64, f64, f64)> {
    let b = renderer.selection_bounds(scene, li, scene.frame);
    if b.is_null() {
        return None;
    }
    let w = frames.world_transform(li, scene.frame);
    let corners = [w.map(b.x, b.y), w.map(b.right(), b.y), w.map(b.x, b.bottom()), w.map(b.right(), b.bottom())];
    let mut found = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in corners {
        found = (found.0.min(x), found.1.min(y), found.2.max(x), found.3.max(y));
    }
    found.0.is_finite().then_some(found)
}

/// collectGuides: the Main's edges and middle, the guides and the grid, and
/// the boxes of the layers seen at the frame but `without`.
fn snap_guides(s: &mut State, base: &Scene, without: &[usize]) -> Option<(Vec<f64>, Vec<f64>)> {
    picture_ready(s);
    let group = s.group.clone();
    let frames = Frames::new(base);
    let (w, h) = (f64::from(base.width), f64::from(base.height));
    let snapping = s.viewer.shows.snapping;
    let mut xs = if snapping { vec![0.0, w / 2.0, w] } else { Vec::new() };
    let mut ys = if snapping { vec![0.0, h / 2.0, h] } else { Vec::new() };
    crate::guides::snap_lines(s, base, snapping, &mut xs, &mut ys);
    let renderer = s.renderer.as_mut()?;
    for (i, l) in base.layers.iter().enumerate().filter(|_| snapping) {
        let t = base.frame - l.start;
        if without.contains(&i) || !l.visible || l.group_id != group || ["camera", "light", "empty"].contains(&&*l.kind.to_str()) || t < 0.0 || t >= l.duration {
            continue;
        }
        if let Some((a, b, c, e)) = world_box(renderer, &frames, base, i) {
            xs.extend([a, (a + c) / 2.0, c]);
            ys.extend([b, (b + e) / 2.0, e]);
        }
    }
    Some((xs, ys))
}

/// snapped: a point caught on the nearest guide within `reach`, each way, and
/// the guides caught.
fn snap_point(s: &mut State, at: (f64, f64), own: Option<usize>, reach: f64) -> ((f64, f64), (Option<f64>, Option<f64>)) {
    let base = s.scene.clone();
    let without: Vec<usize> = own.into_iter().collect();
    let Some((xs, ys)) = snap_guides(s, &base, &without) else { return (at, (None, None)) };
    let catch = |v: f64, guides: &[f64]| guides.iter().copied().filter(|g| (g - v).abs() < reach).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
    let (x, y) = (catch(at.0, &xs), catch(at.1, &ys));
    ((x.unwrap_or(at.0), y.unwrap_or(at.1)), (x, y))
}

/// A shape tool pressed on the picture: a mask begun on a chosen layer that is
/// not a shape, else a new shape layer there, tiny until dragged.
fn shape_press(s: &mut State, tool: Tool, at: (f64, f64), modifiers: egui::Modifiers) {
    let Some(kind) = tool.shape() else { return };
    if let Some(id) = crate::pen::masks_with_shapes(s, modifiers.command) {
        s.viewer.shape_mask = Some((id, kind, at, at));
        return;
    }
    let base = s.scene.clone();
    let group = s.group.clone();
    let Some(li) = edit::add_layer(&mut s.scene, kind, &group) else { return };
    let l = std::sync::Arc::make_mut(&mut s.scene.layers[li]);
    l.p[slot::POSITION_X].base = at.0;
    l.p[slot::POSITION_Y].base = at.1;
    let natural = {
        picture_ready(s);
        let r = s.renderer.as_mut().expect("made above").bounds(&s.scene, li, s.scene.frame);
        (f64::from(r.w as f32).max(1.0), f64::from(r.h as f32).max(1.0))
    };
    let l = std::sync::Arc::make_mut(&mut s.scene.layers[li]);
    if matches!(kind, "rect" | "circle") {
        l.p[slot::SHAPE_WIDTH].base = 0.01;
        l.p[slot::SHAPE_HEIGHT].base = 0.01;
    } else {
        l.p[slot::SCALE_X].base = 0.01;
        l.p[slot::SCALE_Y].base = 0.01;
    }
    s.chosen = Some(li);
    s.picked.clear();
    s.viewer.drag = Some(Drag::Shape { base, layer: li, origin: at, size: natural });
    s.changes += 1;
}

/// snapBox: how far the chosen layer's box, moved by `d`, must go on for
/// one of its edges or its middle to sit on a guide within `reach` -- the
/// Main's edges and middle, and the boxes of the other layers seen at the
/// frame (collectGuides). The correction, and the guides caught.
fn snap_move(s: &mut State, base: &Scene, moving: &[usize], d: (f64, f64), reach: f64) -> Option<(f64, f64, Option<f64>, Option<f64>)> {
    let li = s.chosen.filter(|i| moving.contains(i))?;
    let (xs, ys) = snap_guides(s, base, moving)?;
    let frames = Frames::new(base);
    let renderer = s.renderer.as_mut()?;
    let (a, b, c, e) = world_box(renderer, &frames, base, li)?;
    let (a, c, b, e) = (a + d.0, c + d.0, b + d.1, e + d.1);
    let catch = |edges: [f64; 3], guides: &[f64]| -> Option<(f64, f64)> {
        // The nearest of any edge to any guide wins: the correction, the guide, the gap.
        let mut best: Option<(f64, f64, f64)> = None;
        for edge in edges {
            for &guide in guides {
                let gap = (guide - edge).abs();
                if gap < reach && best.is_none_or(|(_, _, g)| gap < g) {
                    best = Some((guide - edge, guide, gap));
                }
            }
        }
        best.map(|(correction, guide, _)| (correction, guide))
    };
    let x = catch([a, (a + c) / 2.0, c], &xs);
    let y = catch([b, (b + e) / 2.0, e], &ys);
    Some((x.map_or(0.0, |v| v.0), y.map_or(0.0, |v| v.0), x.map(|v| v.1), y.map(|v| v.1)))
}


/// A track point whose box is under the pointer, the active one first: the
/// layer, the point, and from the pointer to the box's middle.
fn track_box_under(s: &State, pointer: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<(usize, usize, Vec2)> {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    {
        let li = crate::tracker::tracked(s).filter(|_| !s.tracker.busy())?;
        let (point, grab) = crate::tracker::box_under(&s.scene, li, s.tracker.active, pointer, to_screen)?;
        Some((li, point, grab))
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    {
        let _ = (s, pointer, to_screen);
        None
    }
}

fn picture_ready(s: &mut State) {
    s.renderer_ready();
}

/// The layer under a point of the Main (layerUnderPointer): the top one
/// whose pixels are there, among those of the group being edited that are
/// seen, unlocked and on at the frame; else the chosen one, the point in its
/// box.
pub(crate) fn layer_under(s: &mut State, at: (f64, f64), reach: f64) -> Option<usize> {
    layer_under_pointer(s, at, reach, false)
}

/// The same; `beneath` (Alt): the one under the chosen among those there.
pub(crate) fn layer_under_pointer(s: &mut State, at: (f64, f64), reach: f64, beneath: bool) -> Option<usize> {
    picture_ready(s);
    let frame = s.scene.frame;
    let renderer = s.renderer.as_mut()?;
    // In a group open in the timeline, its layers as it is seen alone,
    // found again in the Main by their ids.
    let isolated = (!s.group.is_empty()).then(|| wavy_core::edit::composition_scene(&s.scene, &s.group));
    let shown = isolated.as_ref().unwrap_or(&s.scene);
    let mut order = renderer.draw_order(shown, frame);
    for (i, l) in shown.layers.iter().enumerate().rev() {
        if l.kind == "empty" && !order.contains(&i) {
            order.push(i);
        }
    }
    let original = |local: usize| -> Option<usize> {
        if isolated.is_none() {
            return Some(local);
        }
        let id = &shown.layers[local].id;
        s.scene.layers.iter().position(|l| l.id == *id)
    };
    let takes = |i: usize| {
        let l = &s.scene.layers[i];
        let t = frame - l.start;
        l.group_id == s.group && l.kind != "camera" && l.visible && !l.locked && t >= 0.0 && t < l.duration
    };
    let chosen = s.chosen;
    let mut found = Vec::new();
    for local in order.into_iter().rev() {
        if let Some(i) = original(local).filter(|&i| takes(i) && renderer.shows_at(shown, local, frame, at, reach, 0)) {
            found.push(i);
            if !beneath {
                break;
            }
        }
    }
    if beneath && !found.is_empty() {
        let next = found.iter().position(|&i| Some(i) == chosen).and_then(|k| found.get(k + 1));
        return next.or_else(|| found.first()).copied();
    }
    if let Some(&i) = found.first() {
        return Some(i);
    }
    // Nothing drawn there: the chosen layer, when the point is in its box.
    let i = chosen.filter(|&i| i < s.scene.layers.len() && takes(i))?;
    let b = renderer.selection_bounds(&s.scene, i, frame);
    let back = Frames::new(&s.scene).world_transform(i, frame).inverted()?;
    let (x, y) = back.map(at.0, at.1);
    (!b.is_null() && x >= b.x - 5.0 && x <= b.right() + 5.0 && y >= b.y - 5.0 && y <= b.bottom() + 5.0).then_some(i)
}

pub fn show(ui: &mut egui::Ui, s: &mut State) {
    // The viewer, and the bar under it (on a phone what is done to the picture, and its
    // playing).
    let full = ui.available_size();
    let small = crate::touch::small::now();
    let under = if small { crate::touch::phone::under(crate::touch::phone::unit(ui.ctx())) } else { 35.0 };
    let room = Vec2::new(full.x, (full.y - under).max(40.0));
    ui.spacing_mut().item_spacing.y = 0.0;
    if s.panes.layout == crate::panes::Layout::One {
        ui.allocate_ui_with_layout(room, egui::Layout::top_down(egui::Align::Min), |ui| plate(ui, s));
    } else {
        let (area, _) = ui.allocate_exact_size(room, Sense::hover());
        crate::panes::show(ui, s, area);
    }
    if small { crate::touch::phone::under_the_picture(ui, s) } else { crate::viewbar::footer(ui, s) }
}

/// The Main as the viewer draws it where that is not the Main itself: a group
/// open in the timeline seen alone, as a Main of its own
/// (activeCompositionScene), Draft without motion blur, or the Main from the
/// side the viewer looks from.
fn viewed(s: &mut State) -> Option<Scene> {
    let mut side = s.viewer.side;
    let dragging = s.viewer.side_drag.is_some();
    let shown = viewed_from(s, &mut side, dragging);
    s.viewer.side = side;
    if side.view != 0 {
        s.viewer.side_shown = shown.clone().map(Box::new);
    }
    shown
}

/// The same from a side of its own, as a pane of a layout looks from one.
pub(crate) fn viewed_from(s: &mut State, side: &mut SideView, dragging: bool) -> Option<Scene> {
    let mut isolated = (!s.group.is_empty()).then(|| wavy_core::edit::composition_scene(&s.scene, &s.group));
    if s.draft {
        isolated.get_or_insert_with(|| s.scene.clone()).motion_blur = false;
    }
    if side.view != 0 {
        let base = isolated.take().unwrap_or_else(|| s.scene.clone());
        isolated = Some(side_scene_for(s, base, side, dragging));
    }
    isolated
}

/// `picture` put on the screen, as the viewer's exposure and channel show it.
pub(crate) fn upload(ctx: &egui::Context, s: &mut State, picture: std::sync::Arc<tiny_skia::Pixmap>, key: crate::previewwork::Key) {
    let mut image = as_colours(&picture);
    crate::viewbar::looked(&mut image, s.viewer.shows.exposure, s.viewer.shows.channel);
    match &mut s.picture {
        Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
        None => s.picture = Some(ctx.load_texture("frame", image, egui::TextureOptions::LINEAR)),
    }
    s.shown_frame = Some(picture);
    s.drawn = Some(key);
    s.live.stale = false;
    s.live.shown_dragged = false;
    s.live.shown_lacked = false;
    s.live.shown_region = None;
}

/// A picture as the window takes it: the same bytes, copied as they lie. (Colour by
/// colour, as egui does it, was the most costly part of a frame shown, dearer than
/// handing it to the card.)
fn as_colours(picture: &tiny_skia::Pixmap) -> egui::ColorImage {
    const _: () = assert!(std::mem::size_of::<Color32>() == 4);
    let (size, from) = ([picture.width() as usize, picture.height() as usize], picture.data());
    let many = size[0] * size[1];
    assert_eq!(from.len(), many * 4);
    let mut pixels = Vec::<Color32>::with_capacity(many);
    // SAFETY: both are red, green, blue and alpha in a byte each, the colour multiplied by
    // the alpha already; there is room for `many`, and all of them are written.
    unsafe {
        std::ptr::copy_nonoverlapping(from.as_ptr(), pixels.as_mut_ptr().cast::<u8>(), many * 4);
        pixels.set_len(many);
    }
    egui::ColorImage::new(size, pixels)
}

/// A frame just drawn put up, with what it took.
fn put_up(ctx: &egui::Context, s: &mut State, drawn: crate::previewwork::Drawn) {
    s.frame_ms = Some(drawn.ms);
    s.frame_on_card = drawn.on_card;
    s.live.shown_seq = drawn.seq;
    s.live.shown_blur_cap = drawn.blur_cap;
    s.live.from_worker = true;
    let (dragged, lacked, region) = (drawn.dragged, drawn.lacked, drawn.region);
    upload(ctx, s, drawn.picture, drawn.key);
    s.live.shown_dragged = dragged;
    s.live.shown_lacked = lacked;
    s.live.shown_region = region;
}

/// Whether the picture up is the frame at the playhead as it is: nothing quicker
/// in its place, nothing of it to come.
pub(crate) fn shown_as_it_is(s: &State) -> bool {
    let stamp = s.live.stamp(s.changes, s.viewer.side.stamp(), &s.group, s.draft);
    s.drawn.is_some_and(|k| k.0 == s.scene.frame && k.2 == stamp) && !s.live.shown_lacked && !s.live.shown_dragged && s.live.shown_blur_cap == 0
}

/// The picture the viewer shows brought up to date (Preview::paintEvent's
/// scheduling). A frame is drawn on the preview's worker while the window
/// carries on; here only where there is nothing to show yet, or a drag whose
/// steps are quick enough to answer it at once. Playing, the frame drawn is
/// the one the playhead will have reached, and what cannot be kept up with is
/// drawn with fewer motion-blur samples, then fewer pixels. Otherwise a change
/// is drawn at once, and then as it is (`settle`). `context`: what the frames
/// ahead are drawn for, `still` the size of the frame at rest.
fn present(ui: &mut egui::Ui, s: &mut State, context: &crate::prerender::Context, still: [usize; 2]) {
    use crate::previewwork::{ahead_of, lead, scaled, wrap, Gesture, Want, Worker, JOBS, QUICK_HERE};
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    let arrived = s.media.arrived.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    let arrived = 0;
    // Preview Audio Only: the picture on screen when it began holds while the
    // sound and the playhead run on; after it, the frame it stopped at is drawn.
    let playing = s.playing.is_some();
    // The playhead goes with the frames as they are drawn ahead (playback.rs):
    // whole, by the pre-render alone.
    let waits = playing && !crate::playback::by_the_clock(s);
    if !playing {
        s.viewer.audio_only = false;
    }
    if !playing || waits {
        s.live.stopped();
    }
    if s.viewer.audio_only && s.picture.is_some() {
        return;
    }
    // A picture let go of: what is under way or up is no longer it.
    if s.drawn.is_none() && s.picture.is_some() && !s.live.stale {
        s.live.generation += 1;
        s.live.stale = true;
    }
    let stamp = s.live.stamp(s.changes, s.viewer.side.stamp(), &s.group, s.draft);
    // The playhead taken from frame to frame by a key held down is as good as dragged
    // (scrub.rs).
    let now = std::time::Instant::now();
    let dragged = ui.ctx().dragged_id();
    let by_key = if playing || dragged.is_some() {
        s.live.key.forget();
        None
    } else {
        let down = ui.ctx().input(|i| !i.keys_down.is_empty());
        s.live.key.is_at(s.scene.frame, stamp, down, now)
    };
    if by_key.is_some() {
        // (To see it rest.)
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(20));
    }
    let dragged = dragged.or_else(|| by_key.map(|_| egui::Id::unique("the playhead by a key")));
    // Something dragged, as when playing: no more pixels than the viewer shows
    // (`play_size`). Let go, the frame has all of those chosen.
    let full = if playing || dragged.is_some() { context.size } else { still };
    let enough = |had: [usize; 2], size: [usize; 2]| had == size || had == full || (!playing && had == still);
    // Asked for: a drag too slow to follow the pointer is drawn coarser until
    // let go (After Effects' Adaptive Resolution).
    let drag = dragged.filter(|_| !playing && s.viewer.shows.adaptive_drag);
    s.live.drag.follow(drag, s.live.quick_ms);
    let (drag_scale, drag_cap) = crate::previewwork::DRAG[s.live.drag.level];
    let size = if playing { scaled(full, s.live.adaptive.scale()) } else { scaled(full, drag_scale) };
    // Zoomed in, while playing or dragging, only the part the viewer shows,
    // and a margin, is drawn (Preview::paintEvent's region, renderRegion).
    // Still, the whole frame: a part drawn alone can round an edge pixel or a
    // particle a hair otherwise than the whole frame does, and the frame at
    // rest is the frame as it will be rendered.
    let interacting = playing || dragged.is_some();
    let seen = s.viewer.seen;
    let part = seen.filter(|_| interacting).and_then(|share| crate::previewwork::part_to_draw(size, share));
    let fps = f64::from(s.scene.fps.max(1));
    let first = f64::from(s.scene.play_first());
    let length = f64::from((s.scene.play_last() - s.scene.play_first() + 1).max(1));
    // Something dragged over the Main itself -- a layer in the viewer, a number
    // in a panel, keys or bars in the timeline: the layers as they stood then,
    // so that what the drag leaves alone is drawn once (renderOverPlate).
    match dragged.filter(|_| !playing && s.group.is_empty() && s.viewer.side.view == 0) {
        Some(id) => {
            if s.live.gesture.as_ref().is_none_or(|g| g.id != id) {
                (s.live.came, s.live.steps) = Default::default();
                s.live.gesture = Some(Gesture { id, since: std::sync::Arc::new(s.scene.layers.clone()), plate: Default::default() });
            }
        }
        None => {
            s.live.gesture = None;
            (s.live.came, s.live.steps) = Default::default();
        }
    }

    // The playhead dragged over frames that are not drawn at once: the
    // pre-render's lanes draw those it comes to (scrub.rs).
    if s.live.gesture.is_some() {
        s.live.hand.is_at(s.scene.frame, now);
    } else {
        s.live.hand = Default::default();
    }
    let by_lanes = s.live.steps.of.is_some() && s.viewer.side.view == 0;
    s.prerender.hand = by_key.or_else(|| s.live.hand.speed(now)).filter(|_| by_lanes);

    let wanted = (s.scene.frame, size, stamp, arrived);
    let done = s.live.worker.as_mut().map(Worker::collect).unwrap_or_default();
    take_in(ui.ctx(), s, done, wanted, [still, context.size]);
    // The kept frames just ahead unpacked before the playhead reaches them.
    if playing || dragged.is_some() {
        s.prerender.prefetch(s.scene.frame.floor() as i32, s.scene.frames);
    }
    // A frame that comes out as the one on screen is on screen already
    // (sameCompositionPixels): the playhead goes on, the picture stays.
    let packs = s.renderer.as_ref().map(|r| r.packs().clone()).filter(|_| s.viewer.side.view == 0 && s.group.is_empty());
    let alike = |scene: &Scene, from: f64, to: f64| packs.as_ref().is_some_and(|p| wavy_render::same::same_pixels(scene, p, from, to));
    if let Some(k) = s.drawn {
        if k.0 != s.scene.frame && k.2 == stamp && k.3 == arrived && enough(k.1, size) && (playing || drag_cap > 0 || s.live.shown_blur_cap == 0) && alike(&s.scene, k.0, s.scene.frame) {
            s.drawn = Some((s.scene.frame, k.1, k.2, k.3));
        }
    }
    // Drawn ahead by the pre-render and kept: shown whole.
    let kept = if s.viewer.side.view == 0 { s.prerender.frame(context, s.scene.frame) } else { None };
    if s.prerender.hand.is_some() && kept.is_none() {
        // Nor is it there yet: the nearest there is, nearer than the one up.
        let off = s.drawn.filter(|k| (k.2, k.3) == (stamp, arrived)).map_or(f64::INFINITY, |k| (k.0 - s.scene.frame).abs());
        if let Some((f, nearest)) = s.prerender.nearest(context, s.scene.frame, off) {
            s.live.shown_blur_cap = 0;
            upload(ui.ctx(), s, nearest, (f, context.size, stamp, arrived));
        }
    }
    if playing && !waits {
        // The latest of the held frames the playhead has reached goes up,
        // unless the one on screen is later still.
        let at = s.scene.frame;
        if let Some(due) = s.live.due(at, first, length).filter(|_| kept.is_none()) {
            // Further ahead than playback can have drawn, the picture on
            // screen is not one of this playback's.
            let reachable = (s.live.per_frame() * fps / 1000.0 * JOBS as f64 + 2.0).max(2.0);
            let later = s.drawn.is_none_or(|k| {
                let shown = ahead_of(k.0, at, length);
                k.2 != stamp || shown > reachable || ahead_of(due.key.0, at, length) >= shown
            });
            if later {
                put_up(ui.ctx(), s, due);
            }
        }
        s.live.adaptive.tick(s.drawn.map(|k| k.0), s.scene.fps, s.live.playing_ms, std::time::Instant::now());
    }
    if let Some(kept) = kept {
        let key = (s.scene.frame, context.size, stamp, arrived);
        // Drawn for playing, with fewer pixels than the frame at rest has: up at
        // once, until that one is drawn -- once nothing is dragged.
        let fewer = !playing && context.size != still;
        let better = fewer && s.drawn == Some((s.scene.frame, still, stamp, arrived)) && !s.live.shown_lacked && s.live.shown_region.is_none();
        // (What is up for it may not be all of it: laid from what the layers had
        // last, a part, a drag's step. It gives way.)
        let whole = !s.live.shown_lacked && !s.live.shown_dragged && s.live.shown_region.is_none() && s.live.shown_blur_cap == 0;
        if (s.drawn != Some(key) || !whole) && !better {
            s.live.shown_blur_cap = 0;
            // The very picture on screen (kept frames that look alike share
            // one) is not sent to the card again.
            if whole && s.drawn.is_some_and(|k| k.2 == stamp) && s.shown_frame.as_ref().is_some_and(|p| std::sync::Arc::ptr_eq(p, &kept)) {
                s.drawn = Some(key);
            } else {
                upload(ui.ctx(), s, kept, key);
            }
        }
        if !fewer || interacting {
            if !playing {
                if let Some(w) = s.live.worker.as_ref() {
                    w.stop(|u| matches!(u.want, Want::Play | Want::Exact));
                }
                make_ready(ui.ctx(), s, key, !fewer);
            }
            return;
        }
    }
    if waits {
        // On its way: the picture up stays, and the playhead with it.
        if let Some(w) = s.live.worker.as_ref() {
            w.stop(|_| true);
        }
        return;
    }

    // Whether the frame on screen is the one wanted (one drawn while playing,
    // with fewer samples, is not once stopped; nor one drawn as a drag's step,
    // its dragged layers at the sizes kept, once let go).
    let current = s.drawn.is_some_and(|k| k.0 == s.scene.frame && enough(k.1, size) && k.2 == stamp && k.3 == arrived)
        && (playing || drag_cap > 0 || s.live.shown_blur_cap == 0)
        && (s.live.gesture.is_some() || !s.live.shown_dragged)
        && !s.live.shown_lacked
        && s.drawn.is_some_and(|k| crate::previewwork::holds_what_shows(k.1, s.live.shown_region, seen))
        && (interacting || s.live.shown_region.is_none());
    if !playing {
        let until = std::time::Instant::now() + std::time::Duration::from_secs_f64(QUICK_HERE / 1000.0);
        settle(ui, s, Settle { key: wanted, full, drags: context.size, part, current, cap: drag_cap });
        // A step of a drag that is as good as done is up in this pass, where the
        // one wanted is not.
        let lags = s.live.gesture.is_some() && s.drawn != Some(wanted);
        if let Some(w) = s.live.worker.as_mut().filter(|_| lags) {
            let (steps, quick) = (s.live.steps.pace.takes(), s.live.quick.takes());
            let done = w.collect_by(until, |want| if want == Want::Quick { quick } else { steps });
            take_in(ui.ctx(), s, done, wanted, [still, context.size]);
        }
        return;
    }
    s.live.tried = None;
    let worker = s.live.worker.is_some() && s.picture.is_some();
    if let Some(w) = s.live.worker.as_ref() {
        w.stop(|u| u.want != Want::Play);
    }
    // Playing, the frame the playhead will have reached when it is done.
    let mut at = s.scene.frame;
    if worker && s.scene.frames > 1 {
        let by = lead(s.live.per_frame(), s.scene.fps);
        if by > 0.0 {
            at = wrap(s.scene.frame.floor() + by, first, length);
        }
    }
    if current && (at == s.scene.frame || alike(&s.scene, s.scene.frame, at)) {
        return;
    }
    let mut job = 0;
    if worker {
        let Some(w) = s.live.worker.as_ref() else { return };
        // Two at once only as it takes: a Main slower than real time.
        let per = s.live.per_frame() * fps / 1000.0;
        let jobs = if at != s.scene.frame { (per.ceil() as usize).clamp(1, JOBS) } else { 1 };
        let Some(free) = w.free(jobs, true) else { return };
        job = free;
        // A step past the furthest frame already drawn or being drawn, and
        // no further: past that it would only be held longer.
        let playhead = s.scene.frame;
        let ahead = |f: f64| ahead_of(f, playhead, length);
        let wanted = at;
        if let Some(furthest) = w.under_way().chain(s.live.held.iter().map(|h| h.key.0)).max_by(|&a, &b| ahead(a).total_cmp(&ahead(b))) {
            let step = (per / jobs as f64).round().max(1.0);
            if ahead(at) < ahead(furthest) + step {
                at = wrap(furthest + step, first, length);
            }
            if ahead(at) > ahead(wanted) + per.max(1.0) {
                return;
            }
        }
    } else if current {
        return;
    }
    let cap = s.live.adaptive.blur();
    ask_for(ui.ctx(), s, Asked { want: Want::Play, key: (at, size, stamp, arrived), part, cap, job: worker.then_some(job), behind: false, ready: Vec::new() });
}

/// The frames the workers have done, `wanted` being the one asked for now: put
/// up, or -- playing -- held until the playhead reaches them. `sizes`: the frame
/// at rest's, and a drag's steps'.
fn take_in(ctx: &egui::Context, s: &mut State, done: Vec<crate::previewwork::Drawn>, wanted: crate::previewwork::Key, sizes: [[usize; 2]; 2]) {
    use crate::previewwork::{Came, Want};
    let playing = s.playing.is_some();
    for drawn in done {
        match drawn.want {
            Want::Play if drawn.gave_up => {}
            Want::Play => s.live.took(drawn.ms),
            Want::Quick => {
                s.live.quick_ms = drawn.ms;
                s.live.drag.took(drawn.ms);
                s.live.quick.took(drawn.ms);
                s.live.came = Some(Came::of(drawn.gave_up, drawn.lacked));
                if let Some(tried) = s.live.tried.as_mut().filter(|t| t.key == drawn.key && t.came == Came::Asked) {
                    tried.came = Came::of(drawn.gave_up, drawn.lacked);
                }
            }
            // More is kept than there was: the frame wanted, if this is not
            // it, is worth drawing at once again.
            Want::Exact | Want::Ready => {
                if drawn.want == Want::Exact && !drawn.gave_up {
                    s.live.took(drawn.ms);
                    if drawn.dragged {
                        s.live.steps.pace.took(drawn.ms);
                    }
                }
                s.live.tried = None;
            }
        }
        // Made for a size no longer wanted, or given up: let go. (The last step
        // of a drag just let go of is up until the frame at rest is drawn.)
        let fits = drawn.key.1 == wanted.1 || (!playing && sizes.contains(&drawn.key.1));
        if !fits || drawn.gave_up || drawn.want == Want::Ready {
            continue;
        }
        // Nor is a frame the playhead has left put over a nearer one.
        let off = |frame: f64| (frame - wanted.0).abs();
        if s.prerender.hand.is_some() && s.drawn.is_some_and(|k| (k.2, k.3) == (wanted.2, wanted.3) && off(k.0) < off(drawn.key.0)) {
            continue;
        }
        if playing {
            if drawn.want == Want::Play {
                s.live.held.push(drawn);
            }
        } else if drawn.seq > s.live.shown_seq || (drawn.want == Want::Exact && drawn.key == wanted) {
            // Older than the latest edit or not, it is newer than what is up:
            // waiting for the latest would leave a drag without a picture.
            put_up(ctx, s, drawn);
        }
    }
}

/// What `settle` is told of the frame wanted.
struct Settle {
    key: crate::previewwork::Key,
    full: [usize; 2],
    /// The size a drag's steps are drawn at.
    drags: [usize; 2],
    part: Option<[u32; 4]>,
    /// Whether it is on screen.
    current: bool,
    cap: usize,
}

/// Standing still, or answering a drag: the frame wanted drawn at once, what
/// would take long laid from the pictures the layers had last, and where
/// anything was, drawn as it is beside it -- one at a time, by a worker behind
/// the others, each showing what it made in the next step drawn at once. What
/// nobody waits for any longer is given up; and with nothing to do, the
/// pictures a drag of the layers picked would want are made.
fn settle(ui: &mut egui::Ui, s: &mut State, now: Settle) {
    use crate::previewwork::{Came, Tried, Want, JOBS, QUICK_HERE};
    let ctx = ui.ctx().clone();
    let dragging = s.live.gesture.is_some() || ctx.dragged_id().is_some();
    let key = now.key;
    let ask = |want: Want, job: Option<usize>, behind: bool, ready: Vec<wavy_core::project::Wtf8>| Asked { want, key, part: now.part, cap: now.cap, job, behind, ready };
    let Some(w) = s.live.worker.as_ref() else {
        // No workers (a test, a picture taken of the window): the frame drawn here.
        if !now.current {
            ask_for(&ctx, s, ask(Want::Exact, None, false, Vec::new()));
        }
        return;
    };
    // A frame of another edit, or another moment, is no longer wanted -- but a
    // drag's step is let finish while the drag goes on: the next ones are laid
    // with what it makes.
    let step = (key.0, now.drags, key.2, key.3);
    w.stop(|u| match u.want {
        Want::Play => true,
        Want::Quick => false,
        Want::Exact => u.key != key && u.key != step && !(dragging && u.dragged),
        Want::Ready => !dragging && s.live.readied.as_ref().is_none_or(|r| r.0 != u.key),
    });
    w.put_behind(dragging);
    if now.current {
        make_ready(&ctx, s, step, !dragging && key.1 == now.full);
        return;
    }
    s.live.still = None;
    // A drag that shows nothing by what is drawn at once: its steps as they are.
    let drag = s.live.gesture.as_ref().filter(|_| dragging).map(|g| (g.id, g.since.clone()));
    if let Some((id, since)) = drag.filter(|_| s.live.came.is_some_and(|c| c != Came::Whole)) {
        if s.live.steps.of != Some(id) && crate::previewwork::only_looks(&s.scene.layers, &since) {
            s.live.steps.of = Some(id);
        }
        if s.live.steps.of == Some(id) {
            if s.prerender.hand.is_some() {
                s.live.steps.anew();
                return;
            }
            let under_way = w.drawing(|u| u.want == Want::Exact);
            let beside = w.beside();
            if beside.is_some() && s.live.steps.due(key, under_way, crate::previewwork::WORKERS - 1) {
                ask_for(&ctx, s, ask(Want::Exact, beside, false, Vec::new()));
            }
            return;
        }
    }
    let Some(w) = s.live.worker.as_ref() else { return };
    // Let go of, the drag's last step is the frame but for its pixels: it is up,
    // or is about to be, until the one with all of them is drawn -- not one laid
    // from what the layers had last.
    let stepped = step != key && !dragging && ((s.drawn == Some(step) && !s.live.shown_lacked) || w.drawing(|u| u.want == Want::Exact && u.key == step) > 0);
    // At once: here while that is quick, else by a worker.
    let this = |t: &Tried| t.key == key && t.part == now.part && t.dragging == dragging;
    if !stepped && s.live.tried.as_ref().is_none_or(|t| !this(t)) {
        let here = s.picture.is_none() || (dragging && s.live.quick_ms <= QUICK_HERE);
        // (One by a worker takes longer than a pass: the next is begun beside it.)
        let jobs = if dragging { JOBS } else { 1 };
        let job = if here { None } else { w.free(jobs, false) };
        if !here && (job.is_none() || !s.live.quick.due(w.drawing(|u| u.want == Want::Quick), jobs)) {
            return;
        }
        s.live.tried = Some(Tried { key, part: now.part, dragging, came: Came::Asked });
        ask_for(&ctx, s, ask(Want::Quick, job, false, Vec::new()));
    }
    let came = match (s.live.tried, s.live.came) {
        _ if stepped => Came::Lacking,
        (Some(t), _) if t.came != Came::Asked => t.came,
        // The one before lacked something, and so will this one: what it lacks
        // is made beside it, not once the pointer rests.
        (_, Some(came)) if dragging && came != Came::Whole => came,
        _ => return,
    };
    // (Drawn at once and nothing lacking, it is on screen: the next look at it
    // says so -- but for a frame on its way to being let go of by a drag.)
    if came == Came::Whole && !s.live.shown_lacked && s.drawn == Some(key) && (dragging || !s.live.shown_dragged) && s.live.shown_blur_cap == now.cap {
        return;
    }
    // As it is, beside that: one at a time, two where there is nothing to show
    // meanwhile.
    let Some(w) = s.live.worker.as_ref() else { return };
    let same = w.drawing(|u| u.want == Want::Exact && u.key == key);
    let others = w.drawing(|u| matches!(u.want, Want::Exact | Want::Ready) && !(stepped && u.key == step));
    let most = if came == Came::Nothing { JOBS } else { 1 };
    if same > 0 || others >= most {
        return;
    }
    if let Some(job) = w.beside() {
        ask_for(&ctx, s, ask(Want::Exact, Some(job), dragging, Vec::new()));
    }
}

/// With the frame up and nothing done for a moment (`at_rest`), what a drag of the
/// layers picked would want is made: all of the picture of each, where the frame
/// shows a part, and what the drag will leave as it is (records.rs), which its
/// first step would have to make else, while the pointer goes on.
fn make_ready(ctx: &egui::Context, s: &mut State, key: crate::previewwork::Key, at_rest: bool) {
    use crate::previewwork::{Want, READY_AFTER};
    let since = match s.live.still {
        Some((k, since)) if k == key => since,
        _ => {
            let since = std::time::Instant::now();
            s.live.still = Some((key, since));
            since
        }
    };
    if !at_rest || ctx.dragged_id().is_some() || s.viewer.side.view != 0 || !s.group.is_empty() {
        return;
    }
    let picked = to_be_dragged(s);
    if picked.is_empty() || s.live.readied.as_ref().is_some_and(|r| r.0 == key && r.1 == picked) {
        return;
    }
    if since.elapsed() < READY_AFTER {
        ctx.request_repaint_after(READY_AFTER);
        return;
    }
    // (The part of the frame the drag will draw.)
    let part = s.viewer.seen.and_then(|share| crate::previewwork::part_to_draw(key.1, share));
    if let Some(job) = s.live.worker.as_ref().and_then(|w| w.beside()) {
        s.live.readied = Some((key, picked.clone()));
        ask_for(ctx, s, Asked { want: Want::Ready, key, part, cap: 0, job: Some(job), behind: true, ready: picked });
    }
}

/// The layers picked, as far as a drag may change them.
fn to_be_dragged(s: &State) -> Vec<wavy_core::project::Wtf8> {
    let layers = &s.scene.layers;
    let mut ids: Vec<wavy_core::project::Wtf8> = Vec::new();
    for l in s.picked.iter().copied().chain(s.chosen).filter_map(|i| layers.get(i)).filter(|l| !l.locked) {
        if !ids.contains(&l.id) {
            ids.push(l.id.clone());
        }
    }
    ids
}

/// A frame to be drawn: by the worker `job`, or here.
struct Asked {
    want: crate::previewwork::Want,
    key: crate::previewwork::Key,
    part: Option<[u32; 4]>,
    /// Motion-blur samples at most.
    cap: usize,
    job: Option<usize>,
    behind: bool,
    ready: Vec<wavy_core::project::Wtf8>,
}

fn ask_for(ctx: &egui::Context, s: &mut State, asked: Asked) {
    use crate::previewwork::{Ask, Came, Drawn, Over, Want};
    let Asked { want, key, part, cap, job, behind, ready } = asked;
    let (at, size, _, arrived) = key;
    let viewed = viewed(s);
    // (One to be made ready for: of the layers as they are.)
    let still = (want == Want::Ready).then(|| (std::sync::Arc::new(s.scene.layers.clone()), Default::default()));
    let picked = to_be_dragged(s);
    let over = s.live.gesture.as_ref().map(|g| (g.since.clone(), g.plate.clone())).or(still).map(|(since, plate)| {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (s.live.files, s.live.generation, arrived, s.renderer.as_ref().map(|r| std::sync::Arc::as_ptr(r.packs()) as usize)).hash(&mut hasher);
        Over { since, plate, picked, records: s.live.records.clone(), tag: hasher.finish() }
    });
    s.live.seq += 1;
    let seq = s.live.seq;
    let renderer = s.renderer.as_mut().expect("made above");
    renderer.set_files_read(s.live.files);
    // Each video layer's footage at the frame, from the frame server.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    {
        let view = size[0] as f64 / f64::from(s.scene.width.max(1));
        s.media.footage_for(ctx, viewed.as_ref().unwrap_or(&s.scene), at, view, want == Want::Play, renderer);
    }
    if let Some(job) = job {
        let mut scene = viewed.unwrap_or_else(|| s.scene.clone());
        scene.frame = at;
        let ask = Ask {
            want,
            behind,
            stop: Default::default(),
            ready,
            key,
            scene: std::sync::Arc::new(scene),
            packs: renderer.packs().clone(),
            footage: renderer.footage.clone(),
            blur_cap: cap,
            files: s.live.files,
            seq,
            over,
            region: part,
        };
        if let Some(w) = s.live.worker.as_mut() {
            w.ask(job, ask);
        }
        return;
    }
    renderer.set_interactive(want != Want::Play);
    renderer.set_quick(want == Want::Quick);
    renderer.set_blur_cap(cap);
    let began = std::time::Instant::now();
    let runs = wavy_render::card::runs();
    let (picture, dragged) = Over::render(over.as_ref(), renderer, viewed.as_ref().unwrap_or(&s.scene), at, size, part, &ready);
    let (gave_up, lacked) = (renderer.gave_up(), renderer.lacked());
    renderer.set_blur_cap(0);
    renderer.set_quick(false);
    renderer.set_interactive(false);
    let ms = began.elapsed().as_secs_f64() * 1000.0;
    let on_card = wavy_render::card::runs() != runs;
    if want == Want::Quick {
        s.live.quick_ms = ms;
        s.live.drag.took(ms);
        s.live.came = Some(Came::of(gave_up, lacked));
        if let Some(tried) = s.live.tried.as_mut() {
            tried.came = Came::of(gave_up, lacked);
        }
    } else {
        s.live.took(ms);
    }
    if gave_up {
        return;
    }
    put_up(ctx, s, Drawn { want, gave_up, lacked, key, picture: std::sync::Arc::new(picture), ms, on_card, seq, blur_cap: cap, job: 0, dragged, region: part });
    s.live.from_worker = false;
}

/// Whether a layer's outline in the Main holds the whole frame of `main`'s
/// size, or all but its edge: each corner, two hundredths of the frame in,
/// inside it (even-odd).
fn holds_the_frame(outline: &[(f64, f64)], main: (f64, f64)) -> bool {
    let (w, h) = main;
    let (dx, dy) = (w * 0.02, h * 0.02);
    let inside = |(px, py): (f64, f64)| {
        let mut odd = false;
        let mut j = outline.len() - 1;
        for (i, &(xi, yi)) in outline.iter().enumerate() {
            let (xj, yj) = outline[j];
            if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
                odd = !odd;
            }
            j = i;
        }
        odd
    };
    !outline.is_empty() && [(dx, dy), (w - dx, dy), (w - dx, h - dy), (dx, h - dy)].into_iter().all(inside)
}

/// Where the Main's picture lies in a viewer `rect`: fitted in it with sixteen
/// points to spare all round, then zoomed and panned about the middle.
pub(crate) fn plate_in(rect: egui::Rect, main: (f64, f64), zoom: f32, pan: Vec2) -> egui::Rect {
    let aspect = main.0 / main.1.max(1.0);
    // (A phone's screen has no room round it.)
    let margin = crate::touch::small::pick(8.0, 32.0);
    let mut size = Vec2::new(rect.width() - margin, rect.height() - margin);
    if f64::from(size.x) / f64::from(size.y) > aspect {
        size.x = (f64::from(size.y) * aspect) as f32;
    } else {
        size.y = (f64::from(size.x) / aspect) as f32;
    }
    let size = (size * zoom).max(Vec2::splat(1.0));
    egui::Rect::from_center_size(rect.center() + pan, size)
}

/// The share of the Main (left, top, right, bottom, 0 to 1) a viewer `room`
/// shows of the Main laid on `plate`, within the Region of Interest `roi` (its
/// corners in the Main, sized `main`) where there is one. None where all of it
/// shows, or nothing.
pub(crate) fn seen_share(plate: egui::Rect, room: egui::Rect, roi: Option<[f64; 4]>, main: (f64, f64)) -> Option<[f32; 4]> {
    let visible = plate.intersect(room);
    if !(visible.width() > 0.0 && visible.height() > 0.0) {
        return None;
    }
    let mut share = [
        (visible.left() - plate.left()) / plate.width(),
        (visible.top() - plate.top()) / plate.height(),
        (visible.right() - plate.left()) / plate.width(),
        (visible.bottom() - plate.top()) / plate.height(),
    ];
    if let Some([x0, y0, x1, y1]) = roi {
        let r = [(x0.min(x1) / main.0) as f32, (y0.min(y1) / main.1) as f32, (x0.max(x1) / main.0) as f32, (y0.max(y1) / main.1) as f32];
        let both = [share[0].max(r[0]), share[1].max(r[1]), share[2].min(r[2]), share[3].min(r[3])];
        if both[2] > both[0] && both[3] > both[1] {
            share = both;
        }
    }
    (share[0] > 0.0 || share[1] > 0.0 || share[2] < 1.0 || share[3] < 1.0).then_some(share)
}

/// The wheel's notches this frame, and where the pointer is.
pub(crate) fn wheel_notches(ui: &egui::Ui) -> (f32, Option<Pos2>) {
    ui.input(|i| {
        let notches: f32 = i
            .events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel { unit, delta, .. } => match unit {
                    egui::MouseWheelUnit::Line => delta.y,
                    egui::MouseWheelUnit::Page => delta.y * 3.0,
                    egui::MouseWheelUnit::Point => delta.y / 120.0,
                },
                _ => 0.0,
            })
            .sum();
        (notches, i.pointer.hover_pos())
    })
}

/// Zoomed 1.2 times a notch of the wheel (10% to 800%), about the pointer.
pub(crate) fn zoom_about(zoom: &mut f32, pan: &mut Vec2, rect: egui::Rect, pointer: Option<Pos2>, notches: f32) {
    let old = *zoom;
    *zoom = (old * 1.2f32.powf(notches)).clamp(0.1, 8.0);
    if let Some(p) = pointer {
        let at = p.to_vec2() - rect.center().to_vec2();
        *pan = at - (at - *pan) * (*zoom / old);
    }
}

/// Two fingers apart bring a viewer near, and moved they move it: what is between them stays
/// between them.
pub(crate) fn held_by_two(zoom: &mut f32, pan: &mut Vec2, rect: egui::Rect, two: &egui::MultiTouchInfo) {
    let old = *zoom;
    *zoom = (old * two.zoom_delta).clamp(0.1, 8.0);
    let at = two.center_pos - rect.center();
    *pan = at - (at - two.translation_delta - *pan) * (*zoom / old);
}

/// The Main's picture at the playhead made for a viewer that has the Main `shown` points
/// large, and the frames after it drawn ahead. What shows the Main asks for it at each
/// pass: the Preview, and the player for a finger (touch). How large the frame is at rest.
pub(crate) fn picture_for(ui: &mut egui::Ui, s: &mut State, shown: Vec2) -> [usize; 2] {
    let pixels_per_point = ui.ctx().pixels_per_point();
    let wanted = [
        ((shown.x * pixels_per_point) as usize).clamp(1, s.scene.width.max(1) as usize),
        ((shown.y * pixels_per_point) as usize).clamp(1, s.scene.height.max(1) as usize),
    ];
    let full = render_size(s, wanted);
    let playing = play_size(s, wanted);
    picture_ready(s);
    // What frames kept ahead of the playhead were drawn for.
    let packs = s.renderer.as_ref().expect("made above").packs().clone();
    let context = crate::prerender::Context { changes: s.changes, size: playing, group: s.group.clone(), packs: std::sync::Arc::as_ptr(&packs) as usize, files: s.live.files };
    present(ui, s, &context, full);
    // The frames ahead drawn on the worker, from the Main as it is shown.
    if s.viewer.side.view == 0 {
        let (first, last) = (s.scene.play_first(), s.scene.play_last());
        let group = s.group.clone();
        let scene = &s.scene;
        let draft = s.draft;
        let mut shown = || {
            let mut shown = if group.is_empty() { scene.clone() } else { wavy_core::edit::composition_scene(scene, &group) };
            shown.motion_blur &= !draft;
            shown
        };
        s.pace.draws_ahead();
        s.prerender.awaited = s.playing.is_some() && !crate::playback::by_the_clock(s);
        s.prerender.in_time = s.prerender.awaited && !s.pace.behind;
        s.prerender.exact = shown_as_it_is(s);
        s.prerender.tick(ui.ctx(), context, &mut shown, &packs, s.scene.frame, s.playing.is_some(), i32::from(s.viewer.shows.play_every), first, last);
    }
    full
}

/// The picture there is laid on the Main's `plate`.
pub(crate) fn lay_picture(painter: &egui::Painter, s: &State, plate: egui::Rect) {
    let Some(texture) = &s.picture else { return };
    // A picture of a part of the frame, laid where that part lies.
    let at = match (s.live.shown_region, s.drawn) {
        (Some([x, y, w, h]), Some(k)) => {
            let (fw, fh) = (k.1[0].max(1) as f32, k.1[1].max(1) as f32);
            let min = plate.min + Vec2::new(x as f32 / fw * plate.width(), y as f32 / fh * plate.height());
            egui::Rect::from_min_size(min, Vec2::new(w as f32 / fw * plate.width(), h as f32 / fh * plate.height()))
        }
        _ => plate,
    };
    painter.image(texture.id(), at, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// The viewer itself: the Main's picture, what is drawn over it, and the
/// pointer on it.
pub(crate) fn plate(ui: &mut egui::Ui, s: &mut State) {
    let room = ui.available_size();
    let (rect, response) = ui.allocate_exact_size(room, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme::hex(0x121212));
    if s.viewer.zoom <= 0.0 {
        s.viewer.zoom = 1.0;
    }
    let plate = plate_in(rect, (f64::from(s.scene.width), f64::from(s.scene.height.max(1))), s.viewer.zoom, s.viewer.pan);
    // What of the Main shows: the Main itself only, not a side of it or a
    // group seen alone; narrowed to a Region of Interest that is on and not
    // being drawn.
    let main = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    let roi = s.viewer.shows.roi.filter(|_| s.viewer.shows.roi_on && !s.viewer.shows.drawing_roi && !s.viewer.shows.dragging_roi);
    s.viewer.seen = seen_share(plate, rect, roi, main).filter(|_| s.viewer.side.view == 0 && s.group.is_empty());
    let size = plate.size();
    if std::mem::take(&mut s.viewer.full_size) {
        // The Main's pixels one to a screen pixel.
        let fitted = size.x / s.viewer.zoom;
        let want = s.scene.width as f32 / ui.ctx().pixels_per_point();
        s.viewer.zoom = (want / fitted.max(1.0)).clamp(0.1, 8.0);
        s.viewer.pan = Vec2::ZERO;
        ui.ctx().request_repaint();
    }
    if std::mem::take(&mut s.viewer.frame_selected) {
        frame_selected(s, room);
        ui.ctx().request_repaint();
    }
    let (w, h) = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    let to_main = |p: Pos2| (f64::from((p.x - plate.left()) / plate.width()) * w, f64::from((p.y - plate.top()) / plate.height()) * h);
    let to_screen = |x: f64, y: f64| Pos2::new(plate.left() + (x / w) as f32 * plate.width(), plate.top() + (y / h) as f32 * plate.height());

    // The wheel zooms about the pointer, 1.2 times a notch, whatever keys are
    // held.
    if let Some(two) = crate::touch::two_fingers(ui, rect) {
        held_by_two(&mut s.viewer.zoom, &mut s.viewer.pan, rect, &two);
    } else if response.hovered() {
        let (wheel, pointer) = wheel_notches(ui);
        if wheel != 0.0 {
            zoom_about(&mut s.viewer.zoom, &mut s.viewer.pan, rect, pointer, wheel);
        }
    }

    let full = picture_for(ui, s, size);
    // Behind the picture: the checkerboard where it is clear, or the Main's
    // background.
    if s.viewer.shows.transparency {
        let tile = checker(ui.ctx(), s);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(plate.width() / 20.0, plate.height() / 20.0));
        painter.image(tile, plate, uv, Color32::WHITE);
    } else {
        let [r, g, b, _] = s.scene.background.rgba_f();
        painter.rect_filled(plate, 0.0, Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8));
    }
    let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    let region = s.viewer.shows.roi.filter(|_| s.viewer.shows.roi_on).map(|r| crate::viewbar::region_on_screen(r, plate, w, h));
    // While one is drawn or its edges dragged the whole picture shows through.
    let live = s.viewer.shows.drawing_roi || s.viewer.shows.dragging_roi;
    let inside = region.filter(|_| !live).map_or_else(|| painter.clone(), |r| painter.with_clip_rect(r.intersect(rect)));
    lay_picture(&inside, s, plate);
    if let Some(ghosts) = crate::viewbar::onion(ui, s, full) {
        painter.image(ghosts, plate, whole, Color32::WHITE);
    }
    painter.rect_stroke(plate, 0.0, Stroke::new(1.0, theme::RULE()), egui::StrokeKind::Outside);
    if let Some(r) = region.filter(|r| r.is_positive()) {
        crate::viewbar::paint_region(&painter, plate, r, live, s.viewer.tool == Tool::Select);
    }
    painter.text(plate.left_top() + Vec2::new(8.0, 9.0), egui::Align2::LEFT_CENTER, format!("{}\u{00d7}{} \u{00b7} {}fps", s.scene.width, s.scene.height, s.scene.fps), egui::FontId::proportional(11.0), theme::hex(0x707070));
    // Layer > Record Motion: armed, or drawing.
    if s.record_motion || s.recording.is_some() {
        let drawing = s.recording.is_some();
        let label = if drawing { "Recording motion" } else { "Record Motion: drag a layer" };
        let shown = plate.intersect(rect);
        let text = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(12.0), theme::hex(0xF0F0F0));
        let size = Vec2::new(text.size().x + 30.0, text.size().y + 8.0);
        let area = egui::Rect::from_min_size(egui::pos2(shown.right() - size.x - 8.0, shown.top() + 6.0), size);
        painter.rect_filled(area, 5.0, Color32::from_black_alpha(160));
        painter.circle_filled(egui::pos2(area.left() + 12.0, area.center().y), 4.5, Color32::from_rgba_unmultiplied(235, 45, 45, if drawing { 255 } else { 150 }));
        painter.galley(egui::pos2(area.left() + 22.0, area.center().y - text.size().y / 2.0), text, theme::hex(0xF0F0F0));
    }
    // The snapshot held up over the frame (F5), as After Effects shows one.
    if let Some(shot) = s.viewer.shows.snapshot.as_ref().filter(|_| s.viewer.shows.showing_snapshot) {
        painter.image(shot.id(), plate, whole, Color32::WHITE);
    }
    // Compare with Snapshot: the snapshot left of a line dragged across.
    if let Some(shot) = s.viewer.shows.snapshot.as_ref().filter(|_| s.viewer.shows.comparing) {
        let x = plate.left() + plate.width() * s.viewer.shows.compare_at;
        let left = egui::Rect::from_min_max(plate.min, egui::pos2(x, plate.bottom()));
        painter.with_clip_rect(left.intersect(rect)).image(shot.id(), plate, whole, Color32::WHITE);
        painter.line_segment([egui::pos2(x, plate.top()), egui::pos2(x, plate.bottom())], Stroke::new(1.0, Color32::WHITE));
        painter.circle_filled(egui::pos2(x, plate.center().y), 4.0, Color32::WHITE);
    }
    // The grids, as Grid Settings has them.
    crate::guides::draw_grids(&painter, s, plate, s.viewer.shows.grid);
    if s.viewer.shows.safe {
        safe_guides(&painter.with_clip_rect(rect), plate);
    }

    // Rulers and guides, over everything but the tools' marks.
    crate::guides::draw(&painter.with_clip_rect(rect), s, rect, plate);
    // Key Every Change, framed in red and said, so it is never left on unseen.
    if wavy_core::edit::key_every_change() {
        let red = Color32::from_rgb(226, 58, 58);
        painter.rect_stroke(rect.shrink(1.5), 0.0, Stroke::new(3.0, red), egui::StrokeKind::Middle);
        let label = painter.layout_no_wrap("Keying every change".into(), egui::FontId::proportional(11.0), Color32::from_rgb(240, 240, 240));
        let at = egui::Rect::from_min_size(rect.left_bottom() + Vec2::new(10.0, -30.0), Vec2::new(label.size().x + 28.0, 20.0));
        painter.rect_filled(at, 4.0, Color32::from_black_alpha(190));
        painter.circle_filled(at.left_center() + Vec2::new(12.0, 0.0), 4.5, Color32::from_rgb(250, 200, 60));
        painter.galley(egui::pos2(at.left() + 22.0, at.center().y - label.size().y / 2.0), label, Color32::WHITE);
    }
    // A guide held, or the pointer on a ruler: the tools wait, the marks stay.
    let guiding = crate::guides::interact(ui, s, &response, rect, plate, s.viewer.tool == Tool::Select);
    // The viewer's own menu, on a right click (the Subject Brush and the Pin
    // tool have theirs; a side view's Camera tool none).
    let menu_tool = s.viewer.tool;
    if !guiding && !matches!(menu_tool, Tool::Subject | Tool::Pin) && !(menu_tool == Tool::Camera && s.viewer.side.view != 0) {
        if response.secondary_clicked() {
            if let Some(p) = response.interact_pointer_pos() {
                let reach = 4.0 * w / f64::from(plate.width().max(1.0));
                let alt = ui.input(|i| i.modifiers.alt);
                crate::viewermenu::pressed(s, to_main(p), reach, alt);
            }
        }
        response.held_menu(|ui| crate::viewermenu::menu(ui, s));
    }
    // Looking from a side: 3D layers moved across it, the Custom View turned;
    // the other tools wait for the camera's own view.
    if s.viewer.side.view != 0 {
        if let Some(shown) = s.viewer.side_shown.take() {
            crate::viewmarks::side(&painter.with_clip_rect(rect), s, &shown, plate, &to_screen);
            if !guiding {
                crate::sideview::pointing(ui, s, &response, &shown, rect, plate, &to_screen);
                crate::cursors::show(ui, s, &response, false);
            }
            s.viewer.side_shown = Some(shown);
        }
        return;
    }
    if !guiding {
        pointing(ui, s, &response, rect, plate);
    }
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));

    // The outlines: the picked layers' (with the layer controls shown), and
    // the one under the pointer.
    let boxes = s.viewer.shows.layer_box;
    let picked: Vec<usize> = s.picked.iter().copied().chain(s.chosen).filter(|&i| boxes && i < s.scene.layers.len()).collect();
    // Not the chosen layer nor one picked with it, its box shown or not
    // (paintHoverOutline).
    let hover = s.viewer.hover.filter(|i| Some(*i) != s.chosen && !s.picked.contains(i));
    let path_editing = crate::pathedit::editing(s);
    if let Some(renderer) = s.renderer.as_mut() {
        let frame = s.scene.frame;
        let clip = painter.with_clip_rect(rect);
        let main = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
        for (i, colour) in picked.iter().map(|&i| (i, theme::HIGHLIGHT())).chain(hover.map(|i| (i, Color32::from_rgb(0x7F, 0xD8, 0xFF)))) {
            let outline = renderer.outline_in_main(&s.scene, i, frame);
            if outline.len() < 3 {
                continue;
            }
            // A layer under the pointer that holds the whole frame (a
            // background, footage filling it) is not outlined: its outline
            // would be the frame's own edge, the viewer seeming to turn blue
            // as the pointer comes in. (The C++ outlined it; changed at the
            // owner's word.)
            if Some(i) == hover && holds_the_frame(&outline, main) {
                continue;
            }
            let points: Vec<Pos2> = outline.iter().map(|&(x, y)| to_screen(x, y)).collect();
            clip.add(Shape::closed_line(points.clone(), Stroke::new(3.0, Color32::from_black_alpha(120))));
            clip.add(Shape::closed_line(points, Stroke::new(1.2, colour)));
        }
        // The chosen layer's box handles, to scale it with the Select tool.
        if s.viewer.tool == Tool::Select && s.viewer.path.is_none() && !path_editing {
            let chosen = s.chosen.filter(|&i| {
                boxes && i < s.scene.layers.len() && scales_by_handles(&s.scene.layers[i]) && s.scene.layers[i].group_id == s.group && {
                    let t = frame - s.scene.layers[i].start;
                    t >= 0.0 && t < s.scene.layers[i].duration
                }
            });
            if let Some(li) = chosen {
                let b = renderer.selection_bounds(&s.scene, li, frame);
                if !b.is_null() && b.w > 0.0 && b.h > 0.0 {
                    let world = Frames::new(&s.scene).world_transform(li, frame);
                    for (x, y) in handle_places((b.x, b.y, b.w, b.h)) {
                        let (mx, my) = world.map(x, y);
                        let square = egui::Rect::from_center_size(to_screen(mx, my), egui::vec2(5.0, 5.0));
                        clip.rect_filled(square, 0.0, theme::HIGHLIGHT());
                        clip.rect_stroke(square, 0.0, Stroke::new(1.0, Color32::from_black_alpha(170)), egui::StrokeKind::Outside);
                    }
                }
            }
        }
        // A path being drawn, and a shape tool's mask to be.
        if let Some(draft) = &s.viewer.path {
            crate::pen::draw(&clip, draft, &to_screen, pointer);
        }
        if let Some((_, kind, a, b)) = &s.viewer.shape_mask {
            let nodes = crate::pen::shape_nodes(kind, *a, *b);
            let draft = crate::pen::Draft { nodes, target: crate::pen::Target::Mask(Default::default()), dragging: true, base: 0, broken: None };
            crate::pen::draw(&clip, &draft, &to_screen, None);
            if let (Some(first), Some(last)) = (draft.nodes.first(), draft.nodes.last()) {
                clip.line_segment([to_screen(last.p.0, last.p.1), to_screen(first.p.0, first.p.1)], Stroke::new(1.5, Color32::from_rgb(0x2D, 0x8C, 0xFF)));
            }
        }
        // The Tracker's points.
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        crate::tracker::draw(&clip, s, &to_screen);
        // The chosen layer's masks.
        if s.viewer.side.view == 0 {
            crate::maskedit::draw(&clip, s, &to_screen);
            crate::maskbox::draw(&clip, s, &to_screen);
            crate::pathedit::draw(&clip, s, &to_screen);
        }
        // Sway's pins, with the Pin tool in hand.
        crate::sway::draw(&clip, s, &to_screen, rect);
        // The Subject Brush's strokes and ring.
        crate::subjectcmds::draw(&clip, s, &to_screen);
        // A solved camera's points, with the camera chosen and the Select tool.
        crate::camerasolve::draw(&clip, s, &to_screen, plate);
        // A lamp where each light is.
        crate::viewmarks::lamps(&clip, s, &to_screen);
        // The stroke being drawn, and the Clone Stamp's source.
        if matches!(s.viewer.tool, Tool::Brush | Tool::Clone | Tool::Eraser) {
            let draft = match &s.viewer.drag {
                Some(Drag::Paint { points, .. }) => points.as_slice(),
                _ => &[],
            };
            crate::brush::draw(&clip, s, s.viewer.tool, draft, &to_screen);
        }
        // The Warp Brush's ring.
        if s.viewer.tool == Tool::Warp {
            crate::warp::draw(&clip, s, &to_screen);
        }
        // The chosen layer's motion path.
        if let Some(i) = s.chosen.filter(|&i| boxes && i < s.scene.layers.len() && crate::motionpath::shown(&s.scene.layers[i]) && s.viewer.tool != Tool::Pin) {
            crate::motionpath::draw(&clip, &s.scene, i, &to_screen);
        }
        // The points the chosen layer's OpenFX effects work with.
        if s.viewer.tool == Tool::Select && s.viewer.typing.is_none() {
            let held = match &s.viewer.drag {
                Some(Drag::OfxPoint { handle, .. }) => Some(handle.clone()),
                _ => None,
            };
            crate::ofxhost::draw_points(&clip, s, held.as_ref(), &to_screen);
        }
        // A box drawn round layers: its edge and a faint fill, as the
        // Timeline draws one round keys.
        if let Some(Drag::Marquee { from, to, .. }) = &s.viewer.drag {
            clip.rect(egui::Rect::from_two_pos(*from, *to), 0.0, Color32::from_rgba_unmultiplied(45, 140, 255, 30), Stroke::new(1.0, Color32::from_rgb(0x2D, 0x8C, 0xFF)), egui::StrokeKind::Inside);
        }
        // The guides a moved layer is caught on.
        let guide = Stroke::new(1.0, Color32::from_rgb(0xFF, 0x4F, 0xA3));
        let held = s.viewer.drag.is_some() || s.viewer.shape_mask.is_some();
        if let Some(x) = s.viewer.snap.0.filter(|_| held) {
            clip.line_segment([Pos2::new(to_screen(x, 0.0).x, plate.top()), Pos2::new(to_screen(x, 0.0).x, plate.bottom())], guide);
        }
        if let Some(y) = s.viewer.snap.1.filter(|_| held) {
            clip.line_segment([Pos2::new(plate.left(), to_screen(0.0, y).y), Pos2::new(plate.right(), to_screen(0.0, y).y)], guide);
        }
        // The text typed into: its caret and the letters chosen.
        crate::typing::show(ui, s, rect, &clip, &to_screen);
        // The chosen layer's anchor point.
        if let Some(i) = s.chosen.filter(|&i| boxes && i < s.scene.layers.len()) {
            let l = &s.scene.layers[i];
            if l.kind != "audio" && l.kind != "camera" {
                let frames = Frames::new(&s.scene);
                let t = frame - l.start;
                let world = frames.world_transform(i, frame);
                let (ax, ay) = (frames.value(i, slot::ANCHOR_X as i32, t), frames.value(i, slot::ANCHOR_Y as i32, t));
                let (x, y) = world.map(ax, ay);
                let c = to_screen(x, y);
                clip.circle_stroke(c, 5.0, Stroke::new(1.0, theme::TEXT()));
                clip.line_segment([c - Vec2::new(8.0, 0.0), c + Vec2::new(8.0, 0.0)], Stroke::new(1.0, theme::TEXT()));
                clip.line_segment([c - Vec2::new(0.0, 8.0), c + Vec2::new(0.0, 8.0)], Stroke::new(1.0, theme::TEXT()));
            }
        }
    }
}

/// The viewer's tools under the pointer.
fn pointing(ui: &mut egui::Ui, s: &mut State, response: &egui::Response, rect: egui::Rect, plate: egui::Rect) {
    let (w, h) = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    let to_main = |p: Pos2| (f64::from((p.x - plate.left()) / plate.width()) * w, f64::from((p.y - plate.top()) / plate.height()) * h);
    let to_screen = |x: f64, y: f64| Pos2::new(plate.left() + (x / w) as f32 * plate.width(), plate.top() + (y / h) as f32 * plate.height());
    // Pointing.
    let (pointer, modifiers) = ui.input(|i| (i.pointer.interact_pos().or(i.pointer.hover_pos()), i.modifiers));
    s.pointer_info = pointer.filter(|p| plate.contains(*p) && response.hovered()).map(|p| {
        let (x, y) = to_main(p);
        let colour = s.shown_frame.as_ref().and_then(|f| {
            let px = (x / w * f64::from(f.width())) as u32;
            let py = (y / h * f64::from(f.height())) as u32;
            f.pixel(px.min(f.width() - 1), py.min(f.height() - 1))
        });
        (x as i32, y as i32, colour.map(|c| {
            let c = c.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        }))
    });
    // The compare line, and a Region of Interest being drawn, take the press
    // before any tool.
    let (down, pressed) = ui.input(|i| (i.pointer.primary_down(), i.pointer.primary_pressed()));
    if crate::viewbar::region_pointing(ui, s, response, pointer.map(|p| (p, to_main(p))), (w, h), plate, down, pressed) {
        return;
    }
    if s.viewer.shows.comparing && s.viewer.shows.snapshot.is_some() {
        let x = plate.left() + plate.width() * s.viewer.shows.compare_at;
        let near = pointer.is_some_and(|p| (p.x - x).abs() < 6.0 && plate.contains(p));
        if near && response.double_clicked() {
            s.viewer.shows.compare_at = 0.5;
        }
        if pressed && near && response.hovered() {
            s.viewer.shows.dragging_compare = true;
        }
        if s.viewer.shows.dragging_compare {
            s.viewer.shows.dragging_compare = down;
            if let Some(p) = pointer {
                s.viewer.shows.compare_at = ((p.x - plate.left()) / plate.width()).clamp(0.0, 1.0);
            }
            return;
        }
        if near {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }
    // A point picked for an effect (its + button): the press sets it there,
    // in the Main; Esc lets the picking go. While picking -- and until the
    // press that picked is let go -- the viewer's tools are left alone.
    if s.picking.is_some() || s.viewer.held {
        let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
        if s.viewer.held {
            s.viewer.held = down;
        } else {
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                s.picking = None;
                s.status = "Point picking cancelled.".into();
            } else if pressed && response.hovered() {
                if let Some(p) = pointer.filter(|p| plate.contains(*p)) {
                    if let Some((_, pick)) = s.picking.take() {
                        pick(s, to_main(p));
                        s.viewer.held = down;
                    }
                }
            }
        }
        return;
    }
    // Four pixels of the viewer, in the Main's.
    let reach = 4.0 * w / f64::from(plate.width().max(1.0));
    // The layer a click would take, outlined: the Selection tool's, on the
    // picture, with nothing held.
    s.viewer.hover = pointer
        .filter(|&p| response.hovered() && s.viewer.tool == Tool::Select && s.viewer.typing.is_none() && !down && plate.contains(p))
        .and_then(|p| layer_under(s, to_main(p), reach));
    let space = ui.input(|i| i.key_down(egui::Key::Space));
    // Typing on the canvas: its presses on the text are not the tools'.
    if !down && !ui.input(|i| i.pointer.primary_released()) {
        s.viewer.typing_press = false;
    }
    if crate::typing::pointer(ui, s, response, &to_screen) {
        s.viewer.typing_press = true;
    }
    let typing_press = s.viewer.typing_press;
    // The viewer is the panel worked in while the last press was on it.
    if let Some(at) = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
        s.viewer.focused = rect.contains(at);
    }
    let tool = s.viewer.tool;
    // The Pen and the Mask tool: a point at the press, its handles by the drag.
    let screen_scale = f64::from(plate.width()) / w;
    if matches!(tool, Tool::Pen | Tool::Mask) && !space {
        let (pressed, released) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
        if pressed && response.hovered() {
            if let Some(p) = pointer {
                // The Pen on the chosen layer's masks, when no path is being drawn.
                let taken = tool == Tool::Pen && s.viewer.path.is_none() && s.viewer.side.view == 0 && crate::maskedit::pen_press(s, p, modifiers, &to_screen);
                if !taken {
                    crate::pen::press(s, to_main(p), tool == Tool::Mask, screen_scale, modifiers);
                }
            }
        }
        if response.dragged_by(PointerButton::Primary) {
            if let Some(p) = pointer {
                crate::pen::drag(s, to_main(p), modifiers);
            }
        }
        if released {
            crate::pen::release(s);
        }
    }
    // The Feather Point tool: feather points on the chosen layer's masks.
    if tool == Tool::FeatherPoint && !space && s.viewer.side.view == 0 {
        let (pressed, released, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down()));
        if pressed && response.hovered() {
            if let Some(p) = pointer {
                crate::featherpt::press(s, p, modifiers, &to_screen);
            }
        } else if down && s.feather_tool.is_held() {
            if let Some(p) = pointer {
                crate::featherpt::drag(s, to_main(p));
            }
        }
        if released || !down {
            crate::featherpt::release(s);
        }
    }
    // The Subject Brush: a stroke over the subject (Alt: over what is not it).
    if tool == Tool::Subject && !space && s.viewer.side.view == 0 {
        let (pressed, released, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down()));
        s.subject.pointer = pointer.filter(|p| plate.contains(*p) && response.hovered());
        if pressed && response.hovered() {
            if let Some(p) = pointer.filter(|p| plate.contains(*p)) {
                crate::subjectcmds::press(s, to_main(p), modifiers.alt);
            }
        } else if down && s.subject.painting {
            if let Some(p) = pointer {
                crate::subjectcmds::drag(s, to_main(p), screen_scale);
            }
        }
        // Let go where the release never reached: the stroke is over.
        if released || (!down && s.subject.painting) {
            if let Some(p) = pointer.filter(|_| released) {
                crate::subjectcmds::drag(s, to_main(p), screen_scale);
            }
            crate::subjectcmds::finish(s);
        }
        response.clone().held_menu(|ui| crate::subjectcmds::menu(ui, s, true));
    } else if s.subject.pointer.is_some() {
        s.subject.pointer = None;
    }
    // The Warp Brush: the picture under it warped where it is held and goes.
    if tool == Tool::Warp && !space && s.viewer.side.view == 0 {
        let (pressed, released, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down()));
        s.warp.pointer = pointer.filter(|p| plate.contains(*p) && (response.hovered() || s.warp.warping()));
        if pressed && response.hovered() {
            if let Some(p) = pointer.filter(|p| plate.contains(*p)) {
                crate::warp::press(s, to_main(p), modifiers.alt);
            }
        } else if down && s.warp.warping() {
            if let Some(p) = pointer {
                crate::warp::moved(s, to_main(p));
            }
            crate::warp::held(s);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
        }
        // Let go where the release never reached: the stroke is over.
        if released || !down {
            crate::warp::release(s);
        }
    } else if s.warp.pointer.is_some() {
        s.warp.pointer = None;
    }
    // The Pin tool: Sway's pins on the chosen layer.
    if tool == Tool::Pin && !space {
        let (pressed, released, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down()));
        if pressed && response.hovered() {
            if let Some(p) = pointer {
                crate::sway::press(s, p, to_main(p), modifiers, &to_screen);
            }
        } else if down {
            if let Some(p) = pointer {
                crate::sway::drag(s, p, &to_main);
            }
        }
        if released {
            crate::sway::release(s, &to_main, &to_screen);
        }
        // A double-click chooses a pin's strand; a right-click opens its menu.
        if let Some(p) = pointer {
            if response.double_clicked() {
                crate::sway::double_click(s, p, &to_screen);
            }
            if response.secondary_clicked() {
                crate::sway::right_press(s, p, &to_screen);
            }
        }
        if crate::sway::pin_layer(s).is_some() {
            response.held_menu(|ui| crate::sway::menu(ui, s));
        }
        if !down && response.hovered() {
            if let Some(what) = crate::sway::hover(s, pointer, &to_screen) {
                response.clone().on_hover_text_at_pointer(what);
            }
        }
    }
    // The Select tool on the chosen layer's masks: before anything under them.
    {
        let (pressed, released, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down()));
        if pressed {
            s.masks.took = false;
            if response.hovered() && tool == Tool::Select && !space && s.viewer.typing.is_none() && s.viewer.side.view == 0 {
                if let Some(p) = pointer.filter(|&p| crate::ofxhost::point_under(s, p, &to_screen).is_none()) {
                    // A solved camera's points first, with the camera chosen.
                    if crate::camerasolve::press(s, p, modifiers, &to_screen) {
                        s.masks.took = true;
                    } else if crate::maskbox::press(s, p, to_main(p), &to_screen) {
                        // The Mask Transform Box, when it stands.

                        s.masks.took = true;
                    } else {
                        let over_layer = layer_under(s, to_main(p), reach).is_some();
                        // A path shape's points, once shown, before the masks.
                        if crate::pathedit::press(s, p, to_main(p), modifiers, over_layer, &to_screen) {
                            s.masks.took = true;
                        } else {
                            crate::maskedit::press(s, p, to_main(p), modifiers, over_layer, &to_screen);
                        }
                    }
                }
            }
        }
        if down && !pressed && crate::maskedit::dragging(s) && response.dragged_by(PointerButton::Primary) {
            if let Some(p) = pointer {
                crate::maskedit::drag(s, to_main(p), p, modifiers.shift);
            }
        }
        if down && !pressed && crate::pathedit::dragging(s) && response.dragged_by(PointerButton::Primary) {
            if let Some(p) = pointer {
                crate::pathedit::drag(s, to_main(p), p, modifiers.shift);
            }
        }
        if down && !pressed && crate::camerasolve::dragging(s) {
            if let Some(p) = pointer {
                crate::camerasolve::drag(s, p);
            }
        }
        if down && !pressed && crate::maskbox::dragging(s) {
            if let Some(p) = pointer {
                crate::maskbox::drag(s, to_main(p), modifiers);
            }
        }
        if released || !down {
            // A click in an empty place, no mask point chosen: the layers' click.
            if let Some(p) = crate::maskedit::release(s, &to_screen) {
                press_layer(s, to_main(p), reach, modifiers.alt);
            }
            if let Some(p) = crate::pathedit::release(s, &to_screen) {
                press_layer(s, to_main(p), reach, modifiers.alt);
            }
            crate::maskbox::release(s);
            // A click beside a solved camera's points, none chosen: the layer under it.
            if let Some(p) = crate::camerasolve::release(s, &to_screen) {
                if let Some(i) = layer_under(s, to_main(p), reach) {
                    if s.chosen != Some(i) {
                        s.pick(i, modifiers);
                    }
                }
            }
        }
        // The pointer over the box with no button down: a cursor for what a press there would do.
        if !down && response.hovered() && tool == Tool::Select && !space {
            if let Some(icon) = crate::maskbox::hover(s, pointer, &to_screen) {
                ui.ctx().set_cursor_icon(icon);
            } else if let Some((_, which, _)) = pointer.and_then(|p| scale_handle_under(s, p, &to_screen)) {
                ui.ctx().set_cursor_icon(match which {
                    0 | 2 => egui::CursorIcon::ResizeNwSe,
                    1 | 3 => egui::CursorIcon::ResizeNeSw,
                    4 | 6 => egui::CursorIcon::ResizeVertical,
                    _ => egui::CursorIcon::ResizeHorizontal,
                });
            }
        }
        crate::camerasolve::hover(s, pointer.filter(|_| !down && response.hovered()), &to_screen);
    }
    // The shape tools begin at the press.
    if tool.shape().is_some() && !space && !typing_press && response.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
        if let Some(p) = pointer.filter(|p| plate.contains(*p)) {
            shape_press(s, tool, to_main(p), modifiers);
        }
    }
    let taken_up = [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary].into_iter().find(|&b| response.drag_started_by(b));
    if let Some(button) = taken_up.filter(|_| tool == Tool::Camera && !space) {
        if let Some(from) = ui.input(|i| i.pointer.press_origin()) {
            camera_press(s, button, modifiers.shift, modifiers.command, from);
        }
    } else if response.drag_started_by(PointerButton::Middle) || (response.drag_started_by(PointerButton::Primary) && (tool == Tool::Hand || space)) {
        s.viewer.drag = Some(Drag::Pan);
    } else if tool == Tool::Warp && !space {
        // Its stroke is followed above, from the press.
    } else if matches!(tool, Tool::Brush | Tool::Clone | Tool::Eraser) && !space {
        // Alt+click says where the Clone Stamp clones from; a drag draws.
        if tool == Tool::Clone && modifiers.alt {
            if ui.input(|i| i.pointer.primary_pressed()) && response.hovered() {
                if let Some(p) = pointer {
                    crate::brush::set_clone_source(s, to_main(p));
                }
            }
        } else if response.drag_started_by(PointerButton::Primary) {
            if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                s.viewer.drag = Some(Drag::Paint { points: vec![to_main(p)], began: std::time::Instant::now() });
            }
        } else if response.clicked() {
            // A click alone is a dot.
            if let Some(p) = pointer {
                paint(s, tool, &[to_main(p)], 0.0);
            }
        }
    } else if response.drag_started_by(PointerButton::Primary) && !s.masks.took && !typing_press {
        if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let at = to_main(p);
            if tool.shape().is_some() {
                // Drawn from the press.
            } else if matches!(tool, Tool::Rotate | Tool::Anchor) {
                if let Some(i) = press_layer(s, at, reach, modifiers.alt).filter(|&i| !s.scene.layers[i].locked) {
                    s.viewer.drag = Some(if tool == Tool::Rotate {
                        Drag::Rotate { base: s.scene.clone(), layer: i, from_x: p.x, moved: false }
                    } else {
                        Drag::Anchor { base: s.scene.clone(), layer: i, moved: false }
                    });
                }
            } else if let Some((li, handle)) = (tool == Tool::Select && s.viewer.typing.is_none()).then(|| crate::ofxhost::point_under(s, p, &to_screen)).flatten() {
                // An OpenFX point's handle, grabbed before anything under it.
                s.history.checkpoint(&s.scene);
                let grab = (handle.at.0 - at.0, handle.at.1 - at.1);
                s.viewer.drag = Some(Drag::OfxPoint { layer: li, handle, grab });
            } else if let Some((li, point, grab)) = track_box_under(s, p, &to_screen).filter(|_| tool == Tool::Select) {
                // The Tracker's point: its box dragged to place it.
                s.history.checkpoint(&s.scene);
                #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
                {
                    s.tracker.active = point;
                }
                s.viewer.drag = Some(Drag::Track { layer: li, point, grab });
            } else if let Some((li, which, bounds)) = (tool == Tool::Select && s.viewer.typing.is_none()).then(|| scale_handle_under(s, p, &to_screen)).flatten() {
                // A handle of the chosen layer's box: scaled about its anchor point.
                let frames = Frames::new(&s.scene);
                let t = s.scene.frame - s.scene.layers[li].start;
                let anchor = (frames.value(li, slot::ANCHOR_X as i32, t), frames.value(li, slot::ANCHOR_Y as i32, t));
                let was = (frames.value(li, slot::SCALE_X as i32, t), frames.value(li, slot::SCALE_Y as i32, t));
                s.viewer.drag = Some(Drag::Scale { base: s.scene.clone(), layer: li, which, bounds, anchor, was, moved: false });
            } else if let Some((i, part)) = (tool == Tool::Select)
                .then(|| s.chosen.filter(|&i| i < s.scene.layers.len() && !s.scene.layers[i].locked && crate::motionpath::shown(&s.scene.layers[i])))
                .flatten()
                .and_then(|i| crate::motionpath::hit(&s.scene, i, p, &to_screen).map(|part| (i, part)))
            {
                // The chosen layer's motion path: a key or a handle of it.
                let mut base = s.scene.clone();
                crate::motionpath::pair_keys(std::sync::Arc::make_mut(&mut base.layers[i]));
                let (was, other) = crate::motionpath::initial(&base.layers[i], part);
                s.viewer.drag = Some(Drag::Path { base, layer: i, part, from: at, was, other, moved: false });
            } else if tool == Tool::Select && layer_under_pointer(s, at, reach, modifiers.alt).is_none() {
                // From where no layer is: a box round layers, adding to those
                // picked with Shift held.
                let kept: Vec<usize> = if modifiers.shift { s.picked.iter().copied().chain(s.chosen).collect() } else { Vec::new() };
                if !modifiers.shift {
                    s.deselect();
                }
                s.viewer.drag = Some(Drag::Marquee { from: p, to: p, kept });
            } else if tool == Tool::Select {
                if let Some(i) = press_layer(s, at, reach, modifiers.alt) {
                    if s.record_motion {
                        if crate::record::start(s, i, at) {
                            s.viewer.drag = Some(Drag::Record);
                        }
                    } else {
                        s.viewer.drag = Some(Drag::Move { base: s.scene.clone(), from: at, moved: false });
                    }
                }
            }
        }
    }
    if response.dragged() {
        let delta = response.drag_delta();
        let moving = s.targets();
        // A layer moved: Shift keeps it to one axis; else its box is caught by
        // the guides near it (eight pixels of the viewer), Ctrl letting go of them.
        let travel = match (&s.viewer.drag, pointer) {
            (Some(Drag::Move { base, from, .. }), Some(p)) => {
                let at = to_main(p);
                let (mut dx, mut dy) = (at.0 - from.0, at.1 - from.1);
                s.viewer.snap = (None, None);
                if modifiers.shift {
                    if dx.abs() > dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                } else if !modifiers.command && (s.viewer.shows.snapping || s.viewer.shows.rulers.snap_grid) {
                    let base = base.clone();
                    if let Some((cx, cy, gx, gy)) = snap_move(s, &base, &moving, (dx, dy), reach * 2.0) {
                        dx += cx;
                        dy += cy;
                        s.viewer.snap = (gx, gy);
                    }
                }
                Some((dx, dy))
            }
            _ => None,
        };
        let drawn = match (&s.viewer.drag, &s.viewer.shape_mask) {
            (Some(Drag::Shape { layer, origin, .. }), _) => Some((*origin, Some(*layer))),
            (None, Some((_, _, origin, _))) => Some((*origin, s.chosen)),
            _ => None,
        };
        let corner = drawn.zip(pointer).map(|((origin, own), p)| {
            let mut at = to_main(p);
            s.viewer.snap = (None, None);
            if !modifiers.command && (s.viewer.shows.snapping || s.viewer.shows.rulers.snap_grid) {
                (at, s.viewer.snap) = snap_point(s, at, own, reach * 2.0);
            }
            // Shift: as wide as high -- a square, a circle.
            if modifiers.shift {
                let side = (at.0 - origin.0).abs().max((at.1 - origin.1).abs());
                at = (origin.0 + side.copysign(at.0 - origin.0), origin.1 + side.copysign(at.1 - origin.1));
                s.viewer.snap = (None, None);
            }
            at
        });
        match &mut s.viewer.drag {
            Some(Drag::Pan) => s.viewer.pan += delta,
            Some(Drag::Record) => {
                if let Some(p) = pointer {
                    crate::record::drag_to(s, to_main(p));
                }
            }
            #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
            Some(Drag::Track { .. }) => {}
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            Some(Drag::Track { layer, point, grab }) => {
                if let Some(p) = pointer {
                    let (li, index) = (*layer, *point);
                    let at = to_main(p + *grab);
                    let world = crate::tracker::plane(&s.scene, li);
                    if let Some(back) = edit::inverse_affine(&world) {
                        crate::tracker::move_point(s, li, index, back.map(at.0, at.1));
                    }
                }
            }
            Some(Drag::OfxPoint { layer, handle, grab }) => {
                if let Some(p) = pointer {
                    let at = to_main(p);
                    let (li, h, to) = (*layer, handle.clone(), (at.0 + grab.0, at.1 + grab.1));
                    crate::ofxhost::move_point(s, li, &h, to);
                }
            }
            Some(Drag::Path { base, layer, part, from, was, other, moved }) => {
                if let Some(p) = pointer {
                    let at = to_main(p);
                    let (mut dx, mut dy) = (at.0 - from.0, at.1 - from.1);
                    if modifiers.shift {
                        if dx.abs() > dy.abs() {
                            dy = 0.0;
                        } else {
                            dx = 0.0;
                        }
                    }
                    let frames = Frames::new(base);
                    let by = in_parent(&frames, base, *layer, dx, dy);
                    s.scene = crate::motionpath::moved(base, *layer, *part, *was, by, *other, modifiers.alt);
                    *moved = true;
                    s.changes += 1;
                }
            }
            Some(Drag::Move { base, moved, .. }) => {
                if let Some((dx, dy)) = travel {
                    let frames = Frames::new(base);
                    let mut scene = base.clone();
                    let held = s.chosen;
                    for i in moving.into_iter().filter(|&i| Some(i) == held || base.layers.get(i).is_some_and(|l| !l.is_structure() && l.kind != "camera" && l.kind != "light")) {
                        let l = &base.layers[i];
                        let t = scene.frame - l.start;
                        // The move in the space its Position is in: its parent's,
                        // or a 3D layer's plane seen through the camera.
                        let (lx, ly) = in_parent(&frames, base, i, dx, dy);
                        let x = frames.value(i, slot::POSITION_X as i32, t) + lx;
                        let y = frames.value(i, slot::POSITION_Y as i32, t) + ly;
                        edit::set_property(&mut scene, i, slot::POSITION_X, t, x);
                        edit::set_property(&mut scene, i, slot::POSITION_Y, t, y);
                    }
                    *moved = *moved || dx.abs() + dy.abs() > 0.0;
                    s.scene = scene;
                    s.changes += 1;
                }
            }
            Some(Drag::Paint { points, .. }) => {
                if let Some(p) = pointer {
                    let far = points.last().is_none_or(|&(x, y)| (to_screen(x, y) - p).length() >= 1.5);
                    if far {
                        points.push(to_main(p));
                    }
                }
            }
            Some(Drag::Camera { base, camera, how, from, distance, moved }) => {
                if let Some(p) = pointer {
                    let across = p - *from;
                    let (a, b) = match how {
                        // 0.3 of a degree a pixel: across a 1200-pixel viewer,
                        // a whole turn.
                        CameraMove::Orbit => (f64::from(across.x) * 0.3, f64::from(across.y) * 0.3),
                        // In the Main's own pixels, so the picture keeps up
                        // with the pointer.
                        CameraMove::Slide => {
                            let (to, was) = (to_main(p), to_main(*from));
                            (to.0 - was.0, to.1 - was.1)
                        }
                        // Up or to the right goes in: 140 pixels, half as far.
                        CameraMove::Push => ((f64::from(across.y - across.x) * 0.005).exp(), 0.0),
                    };
                    let frame = base.frame.round();
                    let place = wavy_core::cameratool::moved_camera(base, *camera, frame, *how, a, b, *distance);
                    let mut scene = base.clone();
                    wavy_core::cameratool::place_camera(&mut scene, *camera, &place);
                    *moved = true;
                    s.scene = scene;
                    s.changes += 1;
                }
            }
            Some(Drag::Rotate { base, layer, from_x, moved }) => {
                if let Some(p) = pointer {
                    let l = &base.layers[*layer];
                    let t = base.frame - l.start;
                    let was = l.p[slot::ROTATION].keyed_at(t);
                    let mut scene = base.clone();
                    let mut to = was + f64::from(p.x - *from_x);
                    // Shift: in steps of 45 degrees, as After Effects turns.
                    if modifiers.shift {
                        to = (to / 45.0).round() * 45.0;
                    }
                    edit::set_property(&mut scene, *layer, slot::ROTATION, t, to);
                    *moved = *moved || (p.x - *from_x).abs() > 0.0;
                    s.scene = scene;
                    s.changes += 1;
                }
            }
            Some(Drag::Scale { base, layer, which, bounds, anchor, was, moved }) => {
                if let Some(p) = pointer {
                    let li = *layer;
                    let frames = Frames::new(base);
                    if let Some(back) = wavy_core::edit::inverse_affine(&frames.world_transform(li, base.frame)) {
                        let at = to_main(p);
                        // Its proportions kept: Shift, or Scale's padlock.
                        let keep = modifiers.shift || base.layers[li].lock_scale;
                        let (fx, fy) = handle_scale(*which, *bounds, *anchor, back.map(at.0, at.1), keep);
                        let t = base.frame - base.layers[li].start;
                        let mut scene = base.clone();
                        edit::set_property(&mut scene, li, slot::SCALE_X, t, was.0 * fx);
                        edit::set_property(&mut scene, li, slot::SCALE_Y, t, was.1 * fy);
                        *moved = true;
                        s.scene = scene;
                        s.changes += 1;
                    }
                }
            }
            Some(Drag::Anchor { base, layer, moved }) => {
                if let Some(p) = pointer {
                    let li = *layer;
                    let at = to_main(p);
                    let frames = Frames::new(base);
                    let l = &base.layers[li];
                    let t = base.frame - l.start;
                    let world = frames.world_transform(li, base.frame);
                    if let Some(back) = wavy_core::edit::inverse_affine(&world) {
                        let anchor = (frames.value(li, slot::ANCHOR_X as i32, t), frames.value(li, slot::ANCHOR_Y as i32, t));
                        let (sx, sy) = world.map(anchor.0, anchor.1);
                        // The layer dragged with its anchor, taken back by Position:
                        // only the pivot moves.
                        let (dx, dy) = (at.0 - sx, at.1 - sy);
                        let (lx, ly) = in_parent(&frames, base, li, dx, dy);
                        let target = back.map(at.0, at.1);
                        let position = (frames.value(li, slot::POSITION_X as i32, t), frames.value(li, slot::POSITION_Y as i32, t));
                        let mut scene = base.clone();
                        edit::set_property(&mut scene, li, slot::ANCHOR_X, t, target.0);
                        edit::set_property(&mut scene, li, slot::ANCHOR_Y, t, target.1);
                        edit::set_property(&mut scene, li, slot::POSITION_X, t, position.0 + lx);
                        edit::set_property(&mut scene, li, slot::POSITION_Y, t, position.1 + ly);
                        *moved = true;
                        s.scene = scene;
                        s.changes += 1;
                    }
                }
            }
            None if s.viewer.shape_mask.is_some() => {
                if let (Some(at), Some((_, _, _, to))) = (corner, s.viewer.shape_mask.as_mut()) {
                    *to = at;
                }
            }
            Some(Drag::Shape { layer, origin, size, .. }) => {
                if let Some(at) = corner {
                    let li = *layer;
                    let (w, h) = ((at.0 - origin.0).abs().max(0.01), (at.1 - origin.1).abs().max(0.01));
                    let natural = *size;
                    let rect_like = matches!(s.scene.layers[li].shape_kind.as_bytes(), b"rect" | b"circle") || matches!(s.scene.layers[li].kind.as_bytes(), b"rect" | b"circle");
                    let l = std::sync::Arc::make_mut(&mut s.scene.layers[li]);
                    l.p[slot::POSITION_X].base = (at.0 + origin.0) / 2.0;
                    l.p[slot::POSITION_Y].base = (at.1 + origin.1) / 2.0;
                    if rect_like {
                        l.p[slot::SHAPE_WIDTH].base = w;
                        l.p[slot::SHAPE_HEIGHT].base = h;
                        l.p[slot::SCALE_X].base = 1.0;
                        l.p[slot::SCALE_Y].base = 1.0;
                    } else {
                        l.p[slot::SCALE_X].base = (w / natural.0).max(0.01);
                        l.p[slot::SCALE_Y].base = (h / natural.1).max(0.01);
                    }
                    s.changes += 1;
                }
            }
            Some(Drag::Marquee { to, .. }) => {
                if let Some(p) = pointer {
                    *to = p;
                }
            }
            None => {}
        }
        // The box grown: what it touches picked as it goes.
        if let Some(Drag::Marquee { from, to, kept }) = &s.viewer.drag {
            let (from, to, kept) = (to_main(*from), to_main(*to), kept.clone());
            pick_boxed(s, from, to, &kept);
        }
    }
    if response.drag_stopped() {
        match s.viewer.drag.take() {
            Some(Drag::Move { base, moved, .. } | Drag::Rotate { base, moved, .. } | Drag::Scale { base, moved, .. } | Drag::Anchor { base, moved, .. } | Drag::Path { base, moved, .. } | Drag::Camera { base, moved, .. }) => {
                if moved {
                    s.history.checkpoint(&base);
                    s.dirty = true;
                } else {
                    s.scene = base;
                }
            }
            Some(Drag::Track { .. } | Drag::OfxPoint { .. }) => s.drop_unchanged_step(),
            Some(Drag::Record) => crate::record::finish(s),
            Some(Drag::Paint { points, began }) => paint(s, tool, &points, began.elapsed().as_secs_f64()),
            Some(Drag::Shape { base, .. }) => {
                s.history.checkpoint(&base);
                s.dirty = true;
            }
            _ => {
                if let Some((id, kind, a, b)) = s.viewer.shape_mask.take() {
                    crate::pen::commit_shape_mask(s, &id, kind, a, b);
                }
            }
        }
    }
    // A shape pressed and let go without a drag.
    if !ui.input(|i| i.pointer.primary_down()) && (matches!(s.viewer.drag, Some(Drag::Shape { .. })) || s.viewer.shape_mask.is_some()) {
        if let Some(Drag::Shape { base, .. }) = s.viewer.drag.take_if(|d| matches!(d, Drag::Shape { .. })) {
            s.history.checkpoint(&base);
            s.dirty = true;
        }
        if let Some((id, kind, a, b)) = s.viewer.shape_mask.take() {
            crate::pen::commit_shape_mask(s, &id, kind, a, b);
        }
    }
    if typing_press {
        // The press was the typing's.
    } else if matches!(tool, Tool::Text | Tool::VText) && !space {
        // The Type tools: a new text layer where pressed, typed into.
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if let Some(p) = pointer.filter(|&p| pressed && response.hovered() && plate.contains(p)) {
            crate::typing::start_new(s, to_main(p));
            // The Vertical Type tool's text runs down in columns from the start.
            if let Some(li) = s.chosen.filter(|_| tool == Tool::VText && s.viewer.typing.is_some()) {
                std::sync::Arc::make_mut(&mut s.scene.layers[li]).extra.insert("vertical", wavy_core::project::Json::Bool(true));
            }
        }
    } else if response.clicked() && tool == Tool::Zoom {
        // About the picture's middle.
        if pointer.is_some_and(|p| plate.contains(p)) {
            s.viewer.zoom = (s.viewer.zoom * if modifiers.alt { 0.8 } else { 1.25 }).clamp(0.1, 8.0);
        }
    } else if response.double_clicked() && tool == Tool::Select {
        // A double-click with the Mask Transform Box standing ends it; on a
        // mask's point or outline, one begins round that mask.
        if s.mask_box.is_standing() {
            crate::maskbox::end(s);
        } else if let Some((li, m)) = pointer.and_then(|p| s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| !l.masks.is_empty() && l.group_id == s.group)).and_then(|i| crate::maskbox::mask_at(s, i, p, &to_screen).map(|m| (i, m)))) {
            s.masks.selected = Some((s.scene.layers[li].id.clone(), m));
            crate::maskbox::open(s, true, vec![m]);
        } else if let Some(p) = pointer {
            // The chosen layer twice: a text typed into, a group opened.
            let at = to_main(p);
            match s.chosen.filter(|&i| i < s.scene.layers.len()) {
                Some(i) if s.scene.layers[i].kind == "text" && on_layer(s, i, at) => crate::typing::start(s, i),
                Some(i) if s.scene.layers[i].kind == "group" => s.open_group(i),
                // A path shape twice: its points shown, to be edited.
                Some(i) if crate::pathedit::editable(&s.scene.layers[i]) && on_layer(s, i, at) => crate::pathedit::begin(s, i),
                _ => {}
            }
        }
    } else if response.clicked() && matches!(tool, Tool::Select | Tool::Rotate | Tool::Anchor) && !s.masks.took {
        // A click on an OpenFX point's handle leaves the layers as they are.
        if let Some(p) = pointer.filter(|&p| s.viewer.typing.is_some() || crate::ofxhost::point_under(s, p, &to_screen).is_none()) {
            press_layer(s, to_main(p), reach, modifiers.alt);
        }
    }
    // The tool's cursor, where nothing nearer has its own.
    let closing = s.viewer.path.as_ref().filter(|d| d.nodes.len() >= 2).zip(ui.input(|i| i.pointer.hover_pos())).is_some_and(|(d, p)| {
        let first = d.nodes[0].p;
        to_screen(first.0, first.1).distance(p) <= 14.0
    });
    crate::cursors::show(ui, s, response, closing);
}

// ---- The bar under the viewer --------------------------------------------------------

/// What the viewer shows besides the picture, as the bar under it sets it.
pub struct Shows {
    /// The checkerboard behind the picture where it is clear, rather than
    /// the Main's background.
    pub transparency: bool,
    /// The grid over the picture, as Grid Settings has it.
    pub grid: bool,
    /// A moved layer caught on the edges and middles of the Main and others.
    pub snapping: bool,
    /// The chosen layer's outline, handles, anchor point and motion path.
    pub layer_box: bool,
    /// Title/Action Safe.
    pub safe: bool,
    /// 0: Auto; 1 Full, 2 Half, 3 Third, 4 Quarter.
    pub resolution: u8,
    /// View > Resolution > Adaptive While Dragging.
    pub adaptive_drag: bool,
    /// View > Playback Frames: playing shows every frame (1) or only every 2nd to 5th.
    pub play_every: u8,
    /// The play range played once, not over and over (playback.rs).
    pub play_once: bool,
    /// Playing by the clock, frames too slow for it left out (playback.rs).
    pub skip_frames: bool,
    /// Playing draws the resolution chosen, however small it is shown
    /// (`play_size`).
    pub play_whole: bool,
    /// Zoomed in, the Timeline goes along with the playhead.
    pub follow_playhead: bool,
    /// The snapshot taken (Shift+F5), and whether it is held up (F5).
    pub snapshot: Option<egui::TextureHandle>,
    pub showing_snapshot: bool,
    /// View > Show Channel: 0 every one, 1 to 4 red, green, blue, alpha.
    pub channel: u8,
    /// View > Viewer Exposure, in stops, and the stops used last.
    pub exposure: f64,
    pub last_exposure: f64,
    /// Compare with Snapshot, and the line's place across the Main.
    pub comparing: bool,
    pub compare_at: f32,
    pub dragging_compare: bool,
    /// Region of Interest, in the Main: on, its corners, being drawn.
    pub roi_on: bool,
    pub roi: Option<[f64; 4]>,
    pub drawing_roi: bool,
    pub dragging_roi: bool,
    /// The edges a drag holds (1 left, 2 right, 4 top, 8 bottom; 0 drawing)
    /// and the region as it was when the drag began.
    pub roi_edges: u8,
    pub roi_before: Option<[f64; 4]>,
    /// The grids, rulers and guides.
    pub rulers: crate::guides::Rulers,
    /// Onion Skin, how it ghosts, and the picture of the ghosts kept.
    pub onion: bool,
    pub onion_count: u8,
    pub onion_step: u8,
    pub onion_tinted: bool,
    pub onion_picture: Option<(crate::viewbar::OnionKey, Option<egui::TextureHandle>)>,
    checker: Option<egui::TextureHandle>,
}

fn kept(key: &str, default: bool) -> bool {
    match wavy_script::settings::app_get("preview", key) {
        wavy_script::V::Bool(b) => b,
        wavy_script::V::Str(t) => t.to_string() == "true",
        wavy_script::V::Int(i) => i != 0,
        _ => default,
    }
}

fn kept_number(key: &str, default: u8) -> u8 {
    match wavy_script::settings::app_get("preview", key) {
        wavy_script::V::Int(i) => i.clamp(0, 255) as u8,
        wavy_script::V::Num(n) => n.clamp(0.0, 255.0) as u8,
        wavy_script::V::Str(t) => t.to_string().trim().parse().unwrap_or(default),
        _ => default,
    }
}

impl Default for Shows {
    fn default() -> Self {
        let divisor = match wavy_script::settings::app_get("preview", "resolutionDivisor") {
            wavy_script::V::Int(i) => i.clamp(1, 4) as u8,
            wavy_script::V::Num(n) => (n as i32).clamp(1, 4) as u8,
            wavy_script::V::Str(t) => t.to_string().trim().parse::<i32>().unwrap_or(1).clamp(1, 4) as u8,
            _ => 1,
        };
        Shows {
            transparency: true,
            grid: crate::guides::grid_kept(),
            snapping: kept("snapping", true),
            layer_box: kept("layerBox", true),
            safe: false,
            resolution: if kept("resolutionAuto", true) { 0 } else { divisor },
            adaptive_drag: kept("adaptiveDrag", false),
            play_every: kept_number("playEvery", 1).clamp(1, 5),
            play_once: kept("playOnce", false),
            skip_frames: kept("skipFrames", false),
            play_whole: kept("playEveryPixel", false),
            follow_playhead: kept("followPlayhead", true),
            snapshot: None,
            showing_snapshot: false,
            channel: 0,
            exposure: 0.0,
            last_exposure: 1.0,
            comparing: false,
            compare_at: 0.5,
            dragging_compare: false,
            roi_on: false,
            roi: None,
            drawing_roi: false,
            dragging_roi: false,
            roi_edges: 0,
            roi_before: None,
            rulers: Default::default(),
            onion: kept("onionSkin", false),
            onion_count: kept_number("onionCount", 2).clamp(1, 10),
            onion_step: kept_number("onionStep", 1).clamp(0, 100),
            onion_tinted: kept("onionTint", true),
            onion_picture: None,
            checker: None,
        }
    }
}

/// The picture's size for the viewer: as many pixels as it shows the Main
/// at (Auto), or the Main's own divided by the resolution chosen.
pub(crate) fn render_size(s: &State, shown: [usize; 2]) -> [usize; 2] {
    size_for(s, shown, s.viewer.shows.resolution)
}

/// The same for the frames playing shows, and those drawn ahead for it: no
/// more pixels than the viewer shows the Main at, whatever is chosen for the
/// frame at rest. More would only be made fewer again on screen, and take that
/// much longer.
pub(crate) fn play_size(s: &State, shown: [usize; 2]) -> [usize; 2] {
    let chosen = render_size(s, shown);
    if s.viewer.shows.play_whole {
        return chosen;
    }
    let seen = size_for(s, shown, 0);
    if seen[0] < chosen[0] { seen } else { chosen }
}

fn size_for(s: &State, shown: [usize; 2], resolution: u8) -> [usize; 2] {
    let (w, h) = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    // Auto: what the viewer shows, in sixteenths rounded up, so resizing the
    // panel a little keeps the frames made; else the Main's over the divisor.
    let scale = match resolution {
        0 => ((shown[0] as f64 / w).max(1.0 / 16.0) * 16.0 - 1e-9).ceil() / 16.0,
        d => 1.0 / f64::from(d),
    }
    .min(1.0);
    [(w * scale - 1e-9).ceil().max(1.0) as usize, (h * scale - 1e-9).ceil().max(1.0) as usize]
}

/// Frame Selected: the viewer zoomed in on the picked layers, in its middle.
pub(crate) fn frame_selected(s: &mut State, room: Vec2) {
    let mut picked: Vec<usize> = s.picked.iter().copied().collect();
    picked.extend(s.chosen);
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let mut area: Option<(f64, f64, f64, f64)> = None;
    {
        let renderer = s.renderer_ready();
        for i in picked {
            let Some(l) = scene.layers.get(i) else { continue };
            if matches!(l.kind.to_str().as_ref(), "camera" | "light" | "audio") || l.is_structure() {
                continue;
            }
            let outline = renderer.outline_in_main(&scene, i, frame);
            for (x, y) in outline {
                area = Some(match area {
                    None => (x, y, x, y),
                    Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x), d.max(y)),
                });
            }
        }
    }
    let Some((left, top, right, bottom)) = area.filter(|a| a.2 > a.0 && a.3 > a.1) else {
        s.status = "Select a layer to frame it in the viewer.".into();
        return;
    };
    if room.x < 40.0 || room.y < 40.0 {
        return;
    }
    let (mw, mh) = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    let aspect = mw / mh;
    let mut fitted = (f64::from(room.x) - 32.0, f64::from(room.y) - 32.0);
    if fitted.0 / fitted.1 > aspect {
        fitted.0 = fitted.1 * aspect;
    } else {
        fitted.1 = fitted.0 / aspect;
    }
    let whole = fitted.0 / mw;
    let wanted = (f64::from(room.x) * 0.8 / (right - left).max(1.0)).min(f64::from(room.y) * 0.8 / (bottom - top).max(1.0));
    let zoom = (wanted / whole.max(1e-9)).clamp(0.1, 8.0);
    let per_pixel = fitted.0 * zoom / mw;
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    s.viewer.zoom = zoom as f32;
    s.viewer.pan = Vec2::new((fitted.0 * zoom / 2.0 - cx * per_pixel) as f32, (fitted.1 * zoom / 2.0 - cy * per_pixel) as f32);
}

/// The time as the viewer shows it: 00:MM:SS:FF / frame.
pub fn viewer_time(s: &State) -> String {
    let fps = s.scene.fps.max(1);
    let f = s.scene.frame as i64;
    let fps = i64::from(fps);
    format!("00:{:02}:{:02}:{:02} / {}f", f / fps / 60, f / fps % 60, f % fps, f)
}

/// The checkerboard's tile: 20 pixels, two shades, repeated across.
pub(crate) fn checker(ctx: &egui::Context, s: &mut State) -> egui::TextureId {
    if let Some(t) = &s.viewer.shows.checker {
        return t.id();
    }
    let (a, b) = (theme::hex(0x222222), theme::hex(0x2C2C2C));
    let mut pixels = Vec::with_capacity(400);
    for y in 0..20 {
        for x in 0..20 {
            pixels.push(if (x < 10) == (y < 10) { b } else { a });
        }
    }
    let image = egui::ColorImage { size: [20, 20], source_size: Vec2::new(20.0, 20.0), pixels };
    let options = egui::TextureOptions { magnification: egui::TextureFilter::Nearest, minification: egui::TextureFilter::Nearest, wrap_mode: egui::TextureWrapMode::Repeat, ..Default::default() };
    let t = ctx.load_texture("checker", image, options);
    let id = t.id();
    s.viewer.shows.checker = Some(t);
    id
}

/// Title/Action Safe: the frame's inner nine tenths, where a picture is
/// sure to be seen, and its inner eight tenths, where words are sure to be
/// read, with its centre marked -- dark under light, to be seen on any picture.
fn safe_guides(painter: &egui::Painter, plate: egui::Rect) {
    let inset = |part: f32| egui::Rect::from_min_max(plate.min + plate.size() * part, plate.max - plate.size() * part);
    let c = plate.center();
    for stroke in [Stroke::new(3.0, Color32::from_black_alpha(100)), Stroke::new(1.0, Color32::from_white_alpha(170))] {
        painter.rect_stroke(inset(0.05), 0.0, stroke, egui::StrokeKind::Middle);
        painter.rect_stroke(inset(0.10), 0.0, stroke, egui::StrokeKind::Middle);
        painter.line_segment([c - Vec2::new(9.0, 0.0), c + Vec2::new(9.0, 0.0)], stroke);
        painter.line_segment([c - Vec2::new(0.0, 9.0), c + Vec2::new(0.0, 9.0)], stroke);
    }
}

/// The viewer run on its own in a 1000 by 700 window, events by frames.
#[cfg(test)]
pub(crate) struct Window(pub egui::Context, pub f64);

#[cfg(test)]
impl Window {
    pub fn frame(&mut self, s: &mut State, events: Vec<egui::Event>) {
        self.1 += 1.0 / 30.0;
        let screen = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.1), events, ..Default::default() };
        let mut out = self.0.run_ui(input, |ui| show(ui, s));
        out.textures_delta.clear();
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    pub fn click(&mut self, s: &mut State, pos: Pos2) {
        self.drag(s, pos, pos);
    }

    /// Pressed at `from`, let go at `to`.
    pub fn drag(&mut self, s: &mut State, from: Pos2, to: Pos2) {
        self.frame(s, vec![egui::Event::PointerMoved(from)]);
        self.frame(s, vec![Self::button(from, true)]);
        for k in 1..=4 {
            self.frame(s, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
        }
        self.frame(s, vec![Self::button(to, false)]);
        self.frame(s, Vec::new());
    }

    pub fn text(&mut self, s: &mut State, text: &str) {
        self.frame(s, vec![egui::Event::Text(text.to_string())]);
        self.frame(s, Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Wtf8;

    /// What two fingers have between them stays there, however they move; no layer under the
    /// first of them does.
    #[test]
    fn two_fingers_bring_the_picture_near() {
        use egui::{Event, TouchPhase};
        let mut s = State::for_tests();
        let mut w = Window(egui::Context::default(), 0.0);
        for _ in 0..3 {
            w.frame(&mut s, Vec::new());
        }
        let touch = |id: u64, phase: TouchPhase, pos: Pos2| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos, force: None };
        let (mut a, mut b) = (Pos2::new(420.0, 300.0), Pos2::new(560.0, 360.0));
        let before = (s.scene.clone(), s.chosen);
        w.frame(&mut s, vec![Event::PointerMoved(a)]);
        w.frame(&mut s, vec![touch(1, TouchPhase::Start, a), touch(2, TouchPhase::Start, b), Event::PointerMoved(a.lerp(b, 0.5))]);
        // (Where the Main's own points are goes by the zoom and the pan alone.)
        let under = |s: &State, p: Pos2| (p.to_vec2() - s.viewer.pan) / s.viewer.zoom;
        let held = under(&s, a) - under(&s, b);
        for _ in 0..12 {
            (a, b) = (a + Vec2::new(-9.0, -2.0), b + Vec2::new(15.0, 8.0));
            w.frame(&mut s, vec![touch(1, TouchPhase::Move, a), touch(2, TouchPhase::Move, b), Event::PointerMoved(a.lerp(b, 0.5))]);
        }
        w.frame(&mut s, vec![touch(1, TouchPhase::End, a), touch(2, TouchPhase::End, b), Event::PointerGone]);
        w.frame(&mut s, Vec::new());
        assert!(s.viewer.zoom > 2.0, "{}", s.viewer.zoom);
        let now = under(&s, a) - under(&s, b);
        assert!((now.length() - held.length()).abs() < 0.5, "{held:?} was between them, {now:?} is");
        assert!(s.scene.layers.iter().zip(&before.0.layers).all(|(a, b)| std::sync::Arc::ptr_eq(a, b)) && s.chosen == before.1);
    }

    /// The viewer's frames come from its worker once there is a picture to
    /// hold up, and follow the playhead, moved and playing.
    /// The window has every colour of the picture as egui itself would take it.
    #[test]
    fn a_picture_is_copied_as_it_is() {
        for (w, h) in [(1, 1), (7, 3), (256, 9)] {
            let mut picture = tiny_skia::Pixmap::new(w, h).unwrap();
            for (i, p) in picture.pixels_mut().iter_mut().enumerate() {
                let i = i as u32;
                *p = tiny_skia::ColorU8::from_rgba((i * 7) as u8, (i * 31) as u8, (i * 113) as u8, (i * 3 % 256) as u8).premultiply();
            }
            let own = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], picture.data());
            assert_eq!(as_colours(&picture), own);
        }
    }

    #[test]
    fn frames_come_from_the_preview_worker() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        // Turning, so that every frame is a picture of its own.
        let end = f64::from(s.scene.frames);
        std::sync::Arc::make_mut(&mut s.scene.layers[0]).p[slot::ROTATION].keys.edit(|list| {
            wavy_core::keys::set(list, 0.0, 0.0);
            wavy_core::keys::set(list, end, 360.0);
        });
        let mut window = Window(egui::Context::default(), 0.0);
        s.live.worker = crate::previewwork::Worker::start(window.0.clone(), &s.live.pictures, crate::previewwork::WORKERS);
        // The first drawn at once: there is nothing yet to hold up.
        window.frame(&mut s, Vec::new());
        assert!(s.picture.is_some() && !s.live.from_worker);
        let wait = |window: &mut Window, s: &mut State, until: &dyn Fn(&State) -> bool| {
            let began = std::time::Instant::now();
            while !until(s) {
                assert!(began.elapsed().as_secs() < 30, "not drawn: {:?}", s.drawn);
                std::thread::sleep(std::time::Duration::from_millis(5));
                window.frame(s, Vec::new());
            }
        };
        s.scene.frame = 12.0;
        wait(&mut window, &mut s, &|s| s.live.from_worker && s.drawn.is_some_and(|k| k.0 == 12.0));
        // A change: drawn again.
        let before = s.live.shown_seq;
        s.changes += 1;
        wait(&mut window, &mut s, &|s| s.live.shown_seq > before);
        // Playing: the frames shown go on with the playhead.
        s.playing = Some((std::time::Instant::now(), 12.0));
        let began = std::time::Instant::now();
        let mut shown = std::collections::BTreeSet::new();
        // Six of them, however busy the machine is with the other tests.
        while shown.len() <= 5 && began.elapsed().as_secs_f64() < 30.0 {
            s.scene.frame = (12.0 + began.elapsed().as_secs_f64() * f64::from(s.scene.fps)).floor() % f64::from(s.scene.frames);
            window.frame(&mut s, Vec::new());
            if let Some(k) = s.drawn {
                shown.insert(k.0 as i64);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(shown.len() > 5, "{shown:?}");
        // Stopped: the frame it stopped at.
        s.playing = None;
        let at = s.scene.frame;
        wait(&mut window, &mut s, &|s| s.drawn.is_some_and(|k| k.0 == at));
    }

    /// A layer dragged is drawn over a kept picture of what lies beneath it,
    /// and each step is the frame drawn whole.
    #[test]
    fn a_dragged_layer_is_drawn_over_a_kept_picture() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        edit::add_layer(&mut s.scene, "circle", &Wtf8::new()).expect("a circle");
        let mut window = Window(egui::Context::default(), 0.0);
        set_tool(&mut s, Tool::Select);
        s.viewer.shows.snapping = false;
        window.frame(&mut s, Vec::new());
        let from = Pos2::new(500.0, 336.0);
        window.frame(&mut s, vec![egui::Event::PointerMoved(from)]);
        window.frame(&mut s, vec![Window::button(from, true)]);
        let start = s.scene.layers.clone();
        let mut kept = false;
        for k in 1..=6 {
            window.frame(&mut s, vec![egui::Event::PointerMoved(from + Vec2::new(12.0, 4.0) * k as f32)]);
            // The viewer draws before it takes the pointer: shown a pass later.
            window.frame(&mut s, Vec::new());
            let key = s.drawn.expect("a frame");
            let mut whole = wavy_render::Renderer::new();
            whole.set_packs(s.renderer.as_ref().expect("made").packs().clone());
            let whole = whole.render(&s.scene, s.scene.frame, key.1[0] as u32, key.1[1] as u32);
            let shown = s.shown_frame.as_ref().expect("shown");
            let differ = shown.data().iter().zip(whole.data()).filter(|(a, b)| a != b).count();
            assert_eq!((shown.data().len(), differ), (whole.data().len(), 0), "step {k}");
            kept |= s.live.gesture.as_ref().is_some_and(|g| g.plate.made());
        }
        assert!(s.scene.layers.iter().zip(&start).any(|(a, b)| !std::sync::Arc::ptr_eq(a, b)), "nothing moved");
        assert!(kept, "no kept picture");
        window.frame(&mut s, vec![Window::button(from + Vec2::new(72.0, 24.0), false)]);
        window.frame(&mut s, Vec::new());
        assert!(s.live.gesture.is_none());
    }

    /// A drag's step that wants a large picture made does not wait for it: the
    /// picture the layer had is laid where the layer is now, in the same pass,
    /// while a worker makes the step as it is; the next step finds what the
    /// worker made in the pictures they keep together. Let go, the frame shown
    /// is the frame drawn whole.
    #[test]
    fn a_drags_heavy_step_is_shown_at_once_and_lets_go_exactly() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        {
            // Ten times the Main's size, more than is made whole of a layer at
            // rest, its left side in view.
            let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
            let l = std::sync::Arc::make_mut(&mut s.scene.layers[0]);
            l.blur = 12.0;
            l.p[slot::SHAPE_WIDTH].base = w * 3.0;
            l.p[slot::SHAPE_HEIGHT].base = h * 3.0;
            l.p[slot::SCALE_X].base = 1.1;
            l.p[slot::SCALE_Y].base = 1.1;
            l.p[slot::POSITION_X].base = w * 0.2 + w * 1.65;
            l.p[slot::POSITION_Y].base = h * 0.5;
        }
        let mut window = Window(egui::Context::default(), 0.0);
        s.live.worker = crate::previewwork::Worker::start(window.0.clone(), &s.live.pictures, crate::previewwork::WORKERS);
        set_tool(&mut s, Tool::Select);
        s.viewer.shows.snapping = false;
        let wait = |window: &mut Window, s: &mut State, events: &dyn Fn() -> Vec<egui::Event>, until: &dyn Fn(&State) -> bool, what: &str| {
            let began = std::time::Instant::now();
            while !until(s) {
                assert!(began.elapsed().as_secs() < 30, "{what}: {:?}", s.drawn);
                std::thread::sleep(std::time::Duration::from_millis(5));
                window.frame(s, events());
            }
        };
        let none = || Vec::new();
        wait(&mut window, &mut s, &none, &|s| s.drawn.is_some_and(|k| k.0 == s.scene.frame) && !s.live.shown_dragged, "the first frame");
        let from = Pos2::new(500.0, 336.0);
        window.frame(&mut s, vec![egui::Event::PointerMoved(from)]);
        window.frame(&mut s, vec![Window::button(from, true)]);
        // Quick so far: the window answers the step itself.
        s.live.quick_ms = 1.0;
        let made = s.renderer.as_ref().map_or(0, |r| r.picture_counts().1);
        let to = from + Vec2::new(12.0, 4.0);
        window.frame(&mut s, vec![egui::Event::PointerMoved(to)]);
        window.frame(&mut s, Vec::new());
        assert!(s.live.tried.is_some_and(|t| s.drawn == Some(t.key)), "the step is up in the pass after it");
        assert!(s.live.shown_lacked && s.live.shown_dragged && !s.live.from_worker, "with the picture the layer had");
        wait(&mut window, &mut s, &none, &|s| !s.live.shown_lacked && s.live.shown_dragged, "the step as it is");
        // The next steps, quick again: drawn by the window from the picture the
        // worker made, none made by the window. (A frame of the worker's still
        // under way may come in first, on a busy machine.)
        let mut at = to;
        let began = std::time::Instant::now();
        let mut steps = 0;
        while steps < 3 {
            steps += u32::from(!s.live.from_worker && !s.live.shown_lacked && s.live.shown_dragged);
            assert!(began.elapsed().as_secs() < 30, "the window never drew a step");
            at += Vec2::new(1.0, 0.0);
            s.live.quick_ms = 1.0;
            window.frame(&mut s, vec![egui::Event::PointerMoved(at)]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(s.renderer.as_ref().map_or(0, |r| r.picture_counts().1), made, "the window made no picture");
        // Let go: the frame drawn whole, exactly.
        window.frame(&mut s, vec![Window::button(at, false)]);
        wait(&mut window, &mut s, &none, &|s| s.drawn.is_some_and(|k| k.0 == s.scene.frame) && !s.live.shown_dragged && !s.live.shown_lacked && s.live.gesture.is_none(), "the frame let go");
        let key = s.drawn.expect("a frame");
        let mut whole = wavy_render::Renderer::new();
        whole.set_packs(s.renderer.as_ref().expect("made").packs().clone());
        let whole = whole.render(&s.scene, s.scene.frame, key.1[0] as u32, key.1[1] as u32);
        let shown = s.shown_frame.as_ref().expect("shown");
        assert!(shown.data() == whole.data(), "let go, the frame drawn whole");
    }

    /// The resolution chosen has more pixels than the viewer shows: a drag draws no
    /// more than those, and let go, the frame has all of them.
    #[test]
    fn a_drag_draws_what_shows_and_lets_go_at_the_resolution_chosen() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        s.viewer.shows.resolution = 1;
        s.viewer.shows.snapping = false;
        let all = [s.scene.width as usize, s.scene.height as usize];
        let mut window = Window(egui::Context::default(), 0.0);
        s.live.worker = crate::previewwork::Worker::start(window.0.clone(), &s.live.pictures, crate::previewwork::WORKERS);
        set_tool(&mut s, Tool::Select);
        let at_rest = |s: &State| s.drawn.is_some_and(|k| k.1 == all) && !s.live.shown_lacked && !s.live.shown_dragged;
        let wait = |window: &mut Window, s: &mut State, until: &dyn Fn(&State) -> bool, what: &str| {
            let began = std::time::Instant::now();
            while !until(s) {
                assert!(began.elapsed().as_secs() < 30, "{what}: {:?}", s.drawn);
                std::thread::sleep(std::time::Duration::from_millis(5));
                window.frame(s, Vec::new());
            }
        };
        wait(&mut window, &mut s, &at_rest, "the first frame");
        // Pressed alone, nothing is changed yet: the frame stays as it is.
        let from = Pos2::new(500.0, 336.0);
        window.frame(&mut s, vec![egui::Event::PointerMoved(from)]);
        window.frame(&mut s, vec![Window::button(from, true)]);
        let before = s.drawn;
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            window.frame(&mut s, Vec::new());
            assert!(s.drawn == before, "{:?}", s.drawn);
        }
        let to = from + Vec2::new(40.0, 14.0);
        window.frame(&mut s, vec![egui::Event::PointerMoved(to)]);
        window.frame(&mut s, Vec::new());
        wait(&mut window, &mut s, &|s| s.drawn.is_some_and(|k| k.2 != before.expect("a frame").2) && !s.live.shown_lacked, "the drag's step");
        let step = s.drawn.expect("a step");
        assert!(step.1[0] < all[0] && step.1[1] < all[1], "{:?}", step.1);
        // Let go: the step stays up until the frame is there with all its pixels.
        window.frame(&mut s, vec![Window::button(to, false)]);
        let began = std::time::Instant::now();
        while !at_rest(&s) {
            assert!(began.elapsed().as_secs() < 30, "the frame let go: {:?}", s.drawn);
            assert!(!s.live.shown_lacked, "one laid from what there was is not shown meanwhile");
            std::thread::sleep(std::time::Duration::from_millis(1));
            window.frame(&mut s, Vec::new());
        }
        let mut whole = wavy_render::Renderer::new();
        whole.set_packs(s.renderer.as_ref().expect("made").packs().clone());
        let whole = whole.render(&s.scene, s.scene.frame, all[0] as u32, all[1] as u32);
        assert!(s.shown_frame.as_ref().expect("shown").data() == whole.data(), "let go, the frame drawn whole");
    }

    /// What is up for a frame may not be all of it. The frame as it was drawn ahead
    /// and kept takes its place, though what is up goes by the same name.
    #[test]
    fn a_frame_kept_takes_the_place_of_one_that_is_not_whole() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        let mut window = Window(egui::Context::default(), 0.0);
        let began = std::time::Instant::now();
        let kept = |s: &mut State| {
            let at = s.scene.frame.floor() as i32;
            s.prerender.holds(at) && s.drawn.is_some_and(|k| k.0 == s.scene.frame)
        };
        while !kept(&mut s) {
            assert!(began.elapsed().as_secs() < 30, "none kept: {:?}", s.drawn);
            std::thread::sleep(std::time::Duration::from_millis(5));
            window.frame(&mut s, Vec::new());
        }
        window.frame(&mut s, Vec::new());
        let spoils: [fn(&mut crate::previewwork::Live); 4] = [|l| l.shown_lacked = true, |l| l.shown_dragged = true, |l| l.shown_region = Some([0, 0, 8, 8]), |l| l.shown_blur_cap = 4];
        for (n, spoil) in spoils.into_iter().enumerate() {
            spoil(&mut s.live);
            window.frame(&mut s, Vec::new());
            let l = &s.live;
            assert!(!l.shown_lacked && !l.shown_dragged && l.shown_region.is_none() && l.shown_blur_cap == 0, "left up: {n}");
        }
    }

    /// A layer far larger than the frame picked, and nothing done for a moment: the
    /// picture a drag of it wants is made before the drag begins.
    #[test]
    fn a_layer_picked_has_its_picture_ready_for_a_drag() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        {
            let l = std::sync::Arc::make_mut(&mut s.scene.layers[0]);
            l.blur = 12.0;
            // (More than is made whole of a layer at rest.)
            l.p[slot::SHAPE_WIDTH].base = w * 3.2;
            l.p[slot::SHAPE_HEIGHT].base = h * 3.2;
        }
        let mut window = Window(egui::Context::default(), 0.0);
        s.live.worker = crate::previewwork::Worker::start(window.0.clone(), &s.live.pictures, crate::previewwork::WORKERS);
        s.viewer.shows.snapping = false;
        let id = s.scene.layers[0].id.clone();
        let in_part = |s: &State| s.renderer.as_ref().is_some_and(|r| r.drawn_in_part(&id));
        let began = std::time::Instant::now();
        let mut seen_in_part = false;
        // At rest with nothing picked it stays a part; picked, all of it.
        while !(seen_in_part && !in_part(&s)) {
            assert!(began.elapsed().as_secs() < 30, "in part: {}, {:?}", in_part(&s), s.live.readied);
            if s.drawn.is_some() && !s.live.shown_lacked && in_part(&s) && !seen_in_part {
                seen_in_part = true;
                s.chosen = Some(0);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            window.frame(&mut s, Vec::new());
        }
        assert!(s.live.readied.as_ref().is_some_and(|r| r.1 == [id.clone()]));
    }

    /// Not a check: what a drag of a heavy layer takes of the window, pass by
    /// pass, and how old what it shows is. WAVY_DRAG_PICTURE names a picture,
    /// WAVY_FLO_EFFECTS the packs, WAVY_DRAG_ONLY effects (commas between).
    /// `cargo test --release -p wavy_app what_a_drag_takes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn what_a_drag_takes() {
        let picture = std::env::var("WAVY_DRAG_PICTURE").expect("a picture");
        let names = std::env::var("WAVY_DRAG_ONLY").unwrap_or_else(|_| "Gaussian Blur,Advanced Glow,timeDisplace,steadyFootage".into());
        println!("effect\tkind\tworst pass ms\tmedian pass ms\tsteps\tshown late (passes)\tlacking\tuntil exact ms");
        for name in names.split(',') {
            for kind in ["move", "slider"] {
                let mut s = State::for_tests();
                let mut l = wavy_core::project::Layer::new();
                l.id = "heavy".into();
                l.kind = "image".into();
                l.path = picture.as_str().into();
                l.duration = f64::from(s.scene.frames);
                l.p[slot::POSITION_X].base = f64::from(s.scene.width) / 2.0;
                l.p[slot::POSITION_Y].base = f64::from(s.scene.height) / 2.0;
                l.applied_effects.insert(name, wavy_core::project::Json::Bool(true));
                l.surface_effects.insert(name, wavy_core::project::Json::Object(Default::default()));
                s.scene.layers = vec![std::sync::Arc::new(l)];
                let mut window = Window(egui::Context::default(), 0.0);
                s.live.worker = crate::previewwork::Worker::start(window.0.clone(), &s.live.pictures, crate::previewwork::WORKERS);
                set_tool(&mut s, Tool::Select);
                s.viewer.shows.snapping = false;
                s.chosen = Some(0);
                let until = |window: &mut Window, s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
                    let began = std::time::Instant::now();
                    while !done(s) {
                        assert!(began.elapsed().as_secs() < 60, "{name}: {what}");
                        std::thread::sleep(std::time::Duration::from_millis(4));
                        window.frame(s, Vec::new());
                    }
                    began.elapsed().as_secs_f64() * 1000.0
                };
                let at_rest = |s: &State| s.drawn.is_some_and(|k| k.0 == s.scene.frame) && !s.live.shown_lacked && !s.live.shown_dragged && s.live.gesture.is_none() && s.live.still.is_some();
                until(&mut window, &mut s, "the first frame", &at_rest);
                until(&mut window, &mut s, "its picture made ready", &|s| s.live.worker.as_ref().is_some_and(|w| w.drawing(|_| true) == 0) && s.live.still.is_some_and(|x| x.1.elapsed().as_millis() > 500));
                let from = Pos2::new(500.0, 336.0);
                window.frame(&mut s, vec![egui::Event::PointerMoved(from)]);
                window.frame(&mut s, vec![Window::button(from, true)]);
                let (mut passes, mut late, mut lacking) = (Vec::new(), 0u32, 0u32);
                let effect = wavy_render::packs::program_packs(None).effect(name).map(|e| e.id.clone());
                for k in 1..=120 {
                    if kind == "slider" {
                        // The pointer still, the effect's first slider moved.
                        let packs = wavy_render::packs::program_packs(None);
                        let id = effect.as_ref().and_then(|e| packs.effect(e)).and_then(|e| {
                            wavy_render::packs::parameters(&e.api).iter().find(|p| p.kind == wavy_sdk::WFX_FLOAT).map(|p| {
                                // SAFETY: an effect's own name for a parameter.
                                (unsafe { std::ffi::CStr::from_ptr(p.id) }.to_string_lossy().into_owned(), f64::from(p.minimum), f64::from(p.maximum))
                            })
                        });
                        if let Some((id, lo, hi)) = id {
                            let mut settings = wavy_core::project::Object::default();
                            settings.insert(id.as_str(), wavy_core::project::Json::Double(lo + (hi - lo) * (0.2 + 0.002 * f64::from(k))));
                            std::sync::Arc::make_mut(&mut s.scene.layers[0]).surface_effects.insert(name, wavy_core::project::Json::Object(settings));
                            s.changes += 1;
                        }
                    }
                    let by = if kind == "move" { Vec2::new(k as f32 * 1.5 + 8.0, (k as f32 * 0.1).sin() * 40.0) } else { Vec2::new(0.0, 0.0) };
                    let began = std::time::Instant::now();
                    window.frame(&mut s, vec![egui::Event::PointerMoved(from + by)]);
                    let took = began.elapsed();
                    passes.push(took.as_secs_f64() * 1000.0);
                    late += u32::from(s.live.tried.is_some_and(|t| s.drawn != Some(t.key)));
                    lacking += u32::from(s.live.shown_lacked);
                    std::thread::sleep(std::time::Duration::from_millis(16).saturating_sub(took));
                }
                window.frame(&mut s, vec![Window::button(from, false)]);
                let exact = until(&mut window, &mut s, "the frame let go", &at_rest);
                passes.sort_by(f64::total_cmp);
                let n = passes.len();
                println!("{name}\t{kind}\t{:.1} {:.1} {:.1}\t{:.1}\t{n}\t{late}\t{lacking}\t{exact:.0}", passes[n - 1], passes[n - 2], passes[n - 3], passes[n / 2]);
            }
        }
    }

    /// Zoomed in, a drag's steps draw only the part of the frame the viewer
    /// shows, and a margin, laid where that part lies; let go, the whole
    /// frame is drawn, exactly.
    #[test]
    fn zoomed_in_a_drag_draws_what_shows_and_lets_go_whole() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        std::sync::Arc::make_mut(&mut s.scene.layers[0]).glow = 8.0;
        let mut window = Window(egui::Context::default(), 0.0);
        s.live.worker = crate::previewwork::Worker::start(window.0.clone(), &s.live.pictures, crate::previewwork::WORKERS);
        set_tool(&mut s, Tool::Select);
        s.viewer.shows.snapping = false;
        // A quarter of the Main each way showing.
        s.viewer.zoom = 4.0;
        let wait = |window: &mut Window, s: &mut State, events: &dyn Fn() -> Vec<egui::Event>, until: &dyn Fn(&State) -> bool, what: &str| {
            let began = std::time::Instant::now();
            while !until(s) {
                assert!(began.elapsed().as_secs() < 30, "{what}: {:?} {:?}", s.drawn, s.live.shown_region);
                std::thread::sleep(std::time::Duration::from_millis(5));
                window.frame(s, events());
            }
        };
        let none = || Vec::new();
        wait(&mut window, &mut s, &none, &|s| s.drawn.is_some_and(|k| k.0 == s.scene.frame) && s.viewer.seen.is_some(), "the first frame");
        assert!(s.live.shown_region.is_none(), "at rest, the whole frame");
        let seen = s.viewer.seen.expect("zoomed in");
        assert!(seen[2] - seen[0] < 0.5 && seen[3] - seen[1] < 0.5, "a part of the Main shows: {seen:?}");
        // Pressed on the rectangle in the middle, and dragged a little.
        let from = Pos2::new(500.0, 336.0);
        window.frame(&mut s, vec![egui::Event::PointerMoved(from)]);
        window.frame(&mut s, vec![Window::button(from, true)]);
        let mut at = from;
        let began = std::time::Instant::now();
        while s.live.shown_region.is_none() {
            assert!(began.elapsed().as_secs() < 30, "no part drawn while dragging");
            at += Vec2::new(1.0, 0.0);
            window.frame(&mut s, vec![egui::Event::PointerMoved(at)]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let part = s.live.shown_region.expect("a part");
        let size = s.drawn.expect("a frame").1;
        assert!((part[2] as usize) < size[0] && (part[3] as usize) < size[1], "a part, not the whole: {part:?} of {size:?}");
        // Let go: the whole frame, as a renderer draws it whole.
        window.frame(&mut s, vec![Window::button(at, false)]);
        wait(&mut window, &mut s, &none, &|s| s.live.shown_region.is_none() && s.live.gesture.is_none() && s.drawn.is_some_and(|k| k.0 == s.scene.frame) && !s.live.shown_dragged && !s.live.shown_lacked, "the whole frame let go");
        let key = s.drawn.expect("a frame");
        let mut whole = wavy_render::Renderer::new();
        whole.set_packs(s.renderer.as_ref().expect("made").packs().clone());
        let whole = whole.render(&s.scene, s.scene.frame, key.1[0] as u32, key.1[1] as u32);
        assert!(s.shown_frame.as_ref().expect("shown").data() == whole.data(), "let go, the whole frame exactly");
    }

    /// The outline the pointer shows is left off a layer that holds the whole
    /// frame -- the frame's own edge would light up -- and kept on one that
    /// does not.
    #[test]
    fn a_layer_holding_the_frame_is_not_outlined_under_the_pointer() {
        let main = (1920.0, 1080.0);
        let square = |x0: f64, y0: f64, x1: f64, y1: f64| vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        assert!(holds_the_frame(&square(0.0, 0.0, 1920.0, 1080.0), main), "the frame itself");
        assert!(holds_the_frame(&square(-200.0, -100.0, 2400.0, 1300.0), main), "footage larger than the frame");
        assert!(holds_the_frame(&square(10.0, 8.0, 1910.0, 1072.0), main), "all but its edge");
        assert!(!holds_the_frame(&square(400.0, 300.0, 1500.0, 800.0), main), "a title in it");
        assert!(!holds_the_frame(&square(-100.0, -100.0, 1000.0, 1200.0), main), "the frame's left half");
        // Turned a quarter round about the middle: its corners leave the frame's out.
        let turned = [(960.0, -400.0), (2400.0, 540.0), (960.0, 1480.0), (-480.0, 540.0)];
        assert!(!holds_the_frame(&turned, main));
        assert!(!holds_the_frame(&[], main));
    }

    /// A handle of a layer's box scales it about its anchor as After Effects'
    /// Selection tool does: a side's middle one way, a corner both, Shift (or
    /// the padlock) keeping the proportions; through the anchor, a flip.
    #[test]
    fn a_box_handle_scales_about_the_anchor() {
        let b = (-100.0, -50.0, 200.0, 100.0);
        let o = (0.0, 0.0);
        assert_eq!(handle_scale(5, b, o, (200.0, 30.0), false), (2.0, 1.0), "the right side's middle, across only");
        assert_eq!(handle_scale(4, b, o, (70.0, -25.0), false), (1.0, 0.5), "the top's, down only");
        assert_eq!(handle_scale(2, b, o, (150.0, 100.0), false), (1.5, 2.0), "a corner, both ways");
        assert_eq!(handle_scale(2, b, o, (150.0, 100.0), true), (1.6, 1.6), "kept, along the corner's line");
        assert_eq!(handle_scale(4, b, o, (0.0, -25.0), true), (0.5, 0.5));
        assert_eq!(handle_scale(7, b, o, (100.0, 0.0), false), (-1.0, 1.0), "past the anchor: flipped");
        // The anchor on the handle's own line: that way is left as it is.
        assert_eq!(handle_scale(5, b, (100.0, 0.0), (300.0, 0.0), false), (1.0, 1.0));
        // A layer drawn with the anchor at its corner scales away from it.
        assert_eq!(handle_scale(2, (0.0, 0.0, 100.0, 100.0), (0.0, 0.0), (300.0, 200.0), false), (3.0, 2.0));
    }

    /// A frame that comes out as the one on screen is not drawn again.
    #[test]
    fn a_still_main_is_not_drawn_again() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        let mut window = Window(egui::Context::default(), 0.0);
        window.frame(&mut s, Vec::new());
        let asked = s.live.seq;
        s.scene.frame = 12.0;
        window.frame(&mut s, Vec::new());
        assert_eq!((s.live.seq, s.drawn.map(|k| k.0)), (asked, Some(12.0)));
    }

    /// The Camera tool takes up the camera by the button: turned, slid or
    /// pushed; without one it says how to add it.
    #[test]
    fn the_camera_tool_takes_up_the_camera_by_the_button() {
        let mut s = State::for_tests();
        camera_press(&mut s, PointerButton::Primary, false, false, Pos2::ZERO);
        assert!(s.viewer.drag.is_none() && s.status.starts_with("No camera"));
        s.add("camera");
        for (button, shift, control, how) in [
            (PointerButton::Primary, false, false, CameraMove::Orbit),
            (PointerButton::Primary, true, false, CameraMove::Slide),
            (PointerButton::Middle, false, false, CameraMove::Slide),
            (PointerButton::Primary, false, true, CameraMove::Push),
            (PointerButton::Secondary, false, false, CameraMove::Push),
        ] {
            s.viewer.drag = None;
            camera_press(&mut s, button, shift, control, Pos2::ZERO);
            assert!(matches!(&s.viewer.drag, Some(Drag::Camera { how: h, distance, .. }) if *h == how && *distance > 1.0), "{how:?}");
        }
    }

    /// A box moved five pixels off the Main's middle is caught back on it;
    /// moved forty, it is left where it is put.
    #[test]
    fn a_moved_box_caught_by_the_main_middle() {
        let mut s = State::for_tests();
        // Whatever the person turned off, this checks snapping.
        s.viewer.shows.snapping = true;
        let li = edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        s.chosen = Some(li);
        s.picked.insert(li);
        let base = s.scene.clone();
        let (cx, _, gx, _) = snap_move(&mut s, &base, &[li], (5.0, 0.0), 8.0).expect("measured");
        assert!((cx + 5.0).abs() < 1e-6, "{cx}");
        assert_eq!(gx, Some(f64::from(s.scene.width) / 2.0));
        let (far, _, caught, _) = snap_move(&mut s, &base, &[li], (40.0, 0.0), 8.0).expect("measured");
        assert!(far == 0.0 && caught.is_none(), "{far} {caught:?}");
    }

    /// The Selection tool dragged from where no layer is draws a box round
    /// layers (After Effects): while it is drawn it is there to see and picks
    /// what it touches; let go, it is gone and they stay picked.
    #[test]
    fn a_box_drawn_in_the_viewer_picks_the_layers_it_touches() {
        let mut s = State::for_tests();
        let mut window = Window(egui::Context::default(), 0.0);
        set_tool(&mut s, Tool::Select);
        // One box in the Main's middle.
        let li = edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        s.deselect();
        window.frame(&mut s, Vec::new());
        let middle = Pos2::new(500.0, 350.0);
        window.click(&mut s, middle);
        assert_eq!(s.chosen, Some(li), "the box is at the middle of the viewer");
        // A place where nothing is: a click there lets the layer go.
        let empty = [Pos2::new(200.0, 200.0), Pos2::new(800.0, 200.0), Pos2::new(200.0, 480.0), Pos2::new(800.0, 480.0)]
            .into_iter()
            .find(|&p| {
                window.click(&mut s, middle);
                window.click(&mut s, p);
                s.chosen.is_none()
            })
            .expect("somewhere empty");
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        window.frame(&mut s, vec![egui::Event::PointerMoved(empty)]);
        window.frame(&mut s, vec![button(empty, true)]);
        for k in 1..=4 {
            window.frame(&mut s, vec![egui::Event::PointerMoved(empty + (middle - empty) * (k as f32 / 4.0))]);
        }
        assert!(matches!(s.viewer.drag, Some(Drag::Marquee { .. })), "a box being drawn");
        assert_eq!(s.chosen, Some(li), "picked as the box reaches it");
        window.frame(&mut s, vec![button(middle, false)]);
        window.frame(&mut s, Vec::new());
        assert!(s.viewer.drag.is_none() && s.chosen == Some(li));
    }

    /// What a box touches is picked: several together, the first chosen; with
    /// those kept (Shift); none, nothing picked. Hidden and locked layers are
    /// left.
    #[test]
    fn a_box_picks_what_it_touches() {
        let mut s = State::for_tests();
        for _ in 0..4 {
            edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        }
        // Placed once all four are in (each goes in at the top).
        let (a, b, c, hidden) = (0, 1, 2, 3);
        for (li, (x, y)) in [(a, (300.0, 300.0)), (b, (1500.0, 300.0)), (c, (900.0, 800.0)), (hidden, (320.0, 320.0))] {
            let l = std::sync::Arc::make_mut(&mut s.scene.layers[li]);
            l.p[slot::POSITION_X].base = x;
            l.p[slot::POSITION_Y].base = y;
        }
        std::sync::Arc::make_mut(&mut s.scene.layers[hidden]).visible = false;
        pick_boxed(&mut s, (0.0, 0.0), (1920.0, 500.0), &[]);
        let mut picked: Vec<usize> = s.picked.iter().copied().collect();
        picked.sort_unstable();
        assert_eq!((picked, s.chosen), (vec![a.min(b), a.max(b)], Some(a.min(b))), "the two up top, not the hidden one");
        pick_boxed(&mut s, (850.0, 750.0), (950.0, 850.0), &[]);
        assert!(s.picked.is_empty() && s.chosen == Some(c), "one alone");
        pick_boxed(&mut s, (250.0, 250.0), (350.0, 350.0), &[c]);
        assert_eq!(s.picked.len(), 2, "with the one kept");
        pick_boxed(&mut s, (1700.0, 1000.0), (1800.0, 1050.0), &[]);
        assert!(s.picked.is_empty() && s.chosen.is_none(), "nothing there");
    }

    /// A shape tool dragged: the shape as big as the drag, one step, the tool
    /// kept; a click alone leaves a tiny one, as in the Qt viewer.
    #[test]
    fn a_shape_drawn_from_the_press() {
        let mut s = State::for_tests();
        let mut window = Window(egui::Context::default(), 0.0);
        set_tool(&mut s, Tool::Rect);
        s.viewer.shows.snapping = false;
        window.frame(&mut s, Vec::new());
        window.drag(&mut s, Pos2::new(300.0, 250.0), Pos2::new(600.0, 400.0));
        assert_eq!((s.scene.layers.len(), s.viewer.tool, s.history.steps().0), (1, Tool::Rect, 1));
        let l = &s.scene.layers[0];
        let (w, h) = (l.p[slot::SHAPE_WIDTH].base, l.p[slot::SHAPE_HEIGHT].base);
        assert!(w > 100.0 && (w / h - 2.0).abs() < 0.05, "{w} x {h}");
        assert!(s.viewer.drag.is_none());
        s.deselect();
        window.click(&mut s, Pos2::new(500.0, 300.0));
        assert_eq!((s.scene.layers.len(), s.history.steps().0), (2, 2));
        let tiny = s.chosen.map(|i| s.scene.layers[i].p[slot::SHAPE_WIDTH].base);
        assert_eq!(tiny, Some(0.01));
    }
}
