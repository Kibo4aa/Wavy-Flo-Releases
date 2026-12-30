//! The menu bar, entry for entry as the Qt program builds it (main.cpp):
//! File, Edit, Main, Layer, Animation, Tools, View, Window, Help. One table
//! drives the menus, the keyboard shortcuts, the commands scripts run by
//! name and Help > Find a Command. What this version does not do yet is in
//! its place, greyed.

use crate::modal::ShowModal as _;
use eframe::egui::{self, Color32, Key, Modifiers, RichText};
use wavy_core::keys::{KIND_EASE_IN, KIND_EASE_IN_OUT, KIND_EASE_OUT, KIND_HOLD, KIND_LINEAR};
use wavy_core::project::slot;

use crate::app::{State, Tab, WindowAsk};
use crate::{commands, edit, layermenu, theme};

type Do = fn(&mut State);
type Is = fn(&State) -> bool;

#[derive(Clone, Copy)]
pub enum Entry {
    /// A command: its name, its keys ("" for none), what it does.
    Run(&'static str, &'static str, Do),
    /// Greyed while there is nothing for it to do.
    When(&'static str, &'static str, Is, Do),
    /// Ticked while on.
    Tick(&'static str, &'static str, Is, Do),
    Line,
    Menu(&'static str, &'static [Entry]),
    /// Filled as it opens.
    Filled(&'static str, fn(&mut egui::Ui, &mut State)),
}

impl Entry {
    /// The keys a command comes with; "" for none.
    pub fn keys(&self) -> &'static str {
        match self {
            Entry::Run(_, keys, _) | Entry::When(_, keys, _, _) | Entry::Tick(_, keys, _, _) => keys,
            _ => "",
        }
    }
}

use Entry::{Filled, Line, Menu, Run, Tick, When};

fn chosen_layer(s: &State) -> Option<&wavy_core::project::Layer> {
    s.chosen.and_then(|i| s.scene.layers.get(i)).map(|l| &**l)
}

fn has_masks(s: &State) -> bool {
    chosen_layer(s).is_some_and(|l| !l.masks.is_empty())
}

fn has_layer(s: &State) -> bool {
    chosen_layer(s).is_some()
}

fn is_video(s: &State) -> bool {
    chosen_layer(s).is_some_and(|l| l.kind == "video")
}

fn is_text(s: &State) -> bool {
    chosen_layer(s).is_some_and(|l| l.kind == "text")
}

fn is_shape(s: &State) -> bool {
    chosen_layer(s).is_some_and(|l| l.kind == "shape" || wavy_render::shape_is_parametric(l))
}

fn has_keys(s: &State) -> bool {
    !s.keys.is_empty()
}

fn two_keys(s: &State) -> bool {
    s.keys.len() >= 2
}

const FILE: &[Entry] = &[
    Run("New Project", "Ctrl+N", |s| s.new_main()),
    Run("Open Project\u{2026}", "Ctrl+O", |s| s.open_dialog()),
    Filled("Open Recent", recent_menu),
    Line,
    Run("Save Project", "Ctrl+S", |s| s.save()),
    Menu("Save As", &[
        Run("Save Project As\u{2026}", "Ctrl+Shift+S", |s| s.save_as()),
        Run("Save a Copy\u{2026}", "", commands::save_copy),
        Run("Increment and Save", "Ctrl+Alt+Shift+S", commands::increment_and_save),
    ]),
    Run("Revert to Saved", "", commands::revert),
    Line,
    Run("Import Image / Video\u{2026}", "Ctrl+I", |s| s.import_dialog()),
    Run("Import Image Sequence\u{2026}", "Ctrl+Alt+I", crate::sequences::import),
    Run("Add Selected Items to Main", "Ctrl+/", crate::filetools::add_selected_items),
    Menu("Footage", &[
        Run("Reload Footage", "Ctrl+Alt+L", commands::reload_footage),
        Tick("Reload Changed Footage Automatically", "", |s| s.watch.on, commands::toggle_watch),
        Run("Footage Settings\u{2026}", "", crate::sequences::open_settings),
        Line,
        Run("Create Proxies\u{2026}", "", crate::proxies::create),
        Run("Set Proxy File\u{2026}", "", crate::proxies::set_proxy_file),
        Run("Remove Proxies", "", crate::proxies::remove),
        Run("Stop Making Proxies", "", crate::proxies::stop),
    ]),
    Menu("Dependencies", &[
        Run("Pack Project\u{2026}", "", crate::projtools::pack_project),
        Line,
        Run("Find Missing Files\u{2026}", "", crate::projtools::find_missing),
        Run("Fonts in Project\u{2026}", "", crate::projtools::open_fonts),
        Line,
        Run("Merge Duplicate Items", "", crate::projtools::merge_duplicates),
        Run("Remove Unused Items", "", crate::projtools::remove_unused),
    ]),
    Line,
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    Run("Render\u{2026}", "", |s| s.open_render()),
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    Run("Add to Render Queue", "Ctrl+M", |s| {
        crate::queue::add_current(s);
        s.queue.shown = true;
    }),
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    Run("Render Queue\u{2026}", "Ctrl+Alt+M", |s| s.queue.shown = true),
    Line,
    Run("Project Settings\u{2026}", "Ctrl+Alt+Shift+K", crate::filetools::open_project_settings),
    Filled("Autosave", autosave_menu),
    Run(if cfg!(target_os = "macos") { "Show Project in Finder" } else if cfg!(any(target_os = "ios", target_os = "android")) { "Show Project in Files" } else { "Show Project in Explorer" }, "", commands::show_project),
    Menu("Scripts", &[
        Filled("", crate::scripts::scripts_menu),
        Run("Run Python Tool\u{2026}", "", crate::filetools::run_python),
    ]),
    Line,
    Run("Exit", "Ctrl+Q", |s| s.window_asks.push(WindowAsk::Leave)),
];

const EDIT: &[Entry] = &[
    When("Undo", "Ctrl+Z", |s| s.history.steps().0 > 0, |s| s.undo()),
    When("Redo", "Ctrl+Y", |s| s.history.steps().1 > 0, |s| s.redo()),
    Line,
    Run("Cut", "Ctrl+X", |s| s.cut()),
    Run("Copy", "Ctrl+C", |s| s.copy()),
    Menu("Copy Special", &[
        Run("Copy Frame", "Ctrl+Alt+C", |s| s.copy_frame = true),
        Run("Copy Expression Only", "", |s| crate::expressions::copy_picked(s, false)),
        Run("Copy with Property Link", "", |s| crate::expressions::copy_picked(s, true)),
        When("Copy Text Style", "", has_layer, commands::copy_text_style),
    ]),
    Run("Paste", "Ctrl+V", |s| s.paste()),
    Menu("Paste Special", &[
        Run("Paste at Original Time", "Ctrl+Alt+V", |s| s.paste_at(true)),
        Run("Paste from Other Programs", "Ctrl+Shift+V", crate::pasteother::command),
        When("Paste Text Style", "", |s| s.text_style.is_some(), commands::paste_text_style),
    ]),
    Run("Delete", "Del", |s| s.delete()),
    Line,
    Run("Duplicate", "Ctrl+D", |s| s.duplicate()),
    Run("Split Layer at Playhead", "Ctrl+Shift+D", |s| s.split()),
    Menu("Trim and Move", &[
        Run("Trim Layer In to Playhead", "Alt+[", |s| s.trim(true)),
        Run("Trim Layer Out to Playhead", "Alt+]", |s| s.trim(false)),
        Run("Move Layer In to Playhead", "[", |s| s.move_to(true)),
        Run("Move Layer Out to Playhead", "]", |s| s.move_to(false)),
    ]),
    Line,
    Run("Select All", "Ctrl+A", |s| s.select_all()),
    Run("Deselect All", "Ctrl+Shift+A", |s| s.deselect()),
    Menu("Select", &[
        Run("Select Next Layer", "Ctrl+Down", |s| s.select_neighbour(1, false)),
        Run("Select Previous Layer", "Ctrl+Up", |s| s.select_neighbour(-1, false)),
        Run("Add Next Layer to Selection", "Ctrl+Shift+Down", |s| s.select_neighbour(1, true)),
        Run("Add Previous Layer to Selection", "Ctrl+Shift+Up", |s| s.select_neighbour(-1, true)),
        Line,
        Run("Invert Layer Selection", "Ctrl+Shift+I", |s| commands::select_related(s, 0)),
        Run("Select Children", "", |s| commands::select_related(s, 1)),
        Run("Select Parent", "", |s| commands::select_related(s, 2)),
        Run("Select Layers of the Same Kind", "", |s| commands::select_related(s, 3)),
        Run("Select Layers with the Same Label", "", |s| commands::select_related(s, 4)),
        Line,
        Run("Select All Keyframes", "Ctrl+Alt+A", commands::select_all_keys),
        When("Select Equal Keyframes", "", has_keys, |s| commands::select_related_keys(s, 0)),
        When("Select Previous Keyframes", "", has_keys, |s| commands::select_related_keys(s, -1)),
        When("Select Following Keyframes", "", has_keys, |s| commands::select_related_keys(s, 1)),
    ]),
    Line,
    Run("Find and Replace Text\u{2026}", "Ctrl+H", find_and_replace),
    When("Edit Original", "Ctrl+E", has_layer, commands::edit_original),
    Line,
    Menu("Cache and Performance", &[
        Filled("", crate::filetools::gpu_menu_item),
        Line,
        Run("Clear Cache", "", crate::filetools::clear_cache),
        Run("Cache Folder\u{2026}", "", crate::filetools::choose_cache_folder),
    ]),
    Run("Keyboard Shortcuts\u{2026}", "", crate::keymap::open),
];

const MAIN: &[Entry] = &[
    Run("Main Settings\u{2026}", "Ctrl+K", |s| s.dialogs.open_main_settings(&s.scene)),
    Line,
    Run("Add Marker", "*", |s| s.add_marker()),
    Menu("Markers", &[
        Run("Previous Marker", "", |s| s.jump_marker(-1)),
        Run("Next Marker", "", |s| s.jump_marker(1)),
        Line,
        Run("Remove Beat Markers", "", |s| s.remove_markers(true)),
        Run("Remove All Markers", "", |s| s.remove_markers(false)),
        Line,
        Run("Import Markers\u{2026}", "", commands::import_markers),
        Run("Export Markers\u{2026}", "", commands::export_markers),
        Menu("Numbered Markers", &[
            Run("Go to Marker 1", "1", |s| commands::go_numbered(s, 1)),
            Run("Go to Marker 2", "2", |s| commands::go_numbered(s, 2)),
            Run("Go to Marker 3", "3", |s| commands::go_numbered(s, 3)),
            Run("Go to Marker 4", "4", |s| commands::go_numbered(s, 4)),
            Run("Go to Marker 5", "5", |s| commands::go_numbered(s, 5)),
            Run("Go to Marker 6", "6", |s| commands::go_numbered(s, 6)),
            Run("Go to Marker 7", "7", |s| commands::go_numbered(s, 7)),
            Run("Go to Marker 8", "8", |s| commands::go_numbered(s, 8)),
            Run("Go to Marker 9", "9", |s| commands::go_numbered(s, 9)),
            Run("Go to Marker 0", "0", |s| commands::go_numbered(s, 0)),
            Line,
            Run("Set Marker 1 at Playhead", "Ctrl+1", |s| commands::set_numbered(s, 1)),
            Run("Set Marker 2 at Playhead", "Ctrl+2", |s| commands::set_numbered(s, 2)),
            Run("Set Marker 3 at Playhead", "Ctrl+3", |s| commands::set_numbered(s, 3)),
            Run("Set Marker 4 at Playhead", "Ctrl+4", |s| commands::set_numbered(s, 4)),
            Run("Set Marker 5 at Playhead", "Ctrl+5", |s| commands::set_numbered(s, 5)),
            Run("Set Marker 6 at Playhead", "Ctrl+6", |s| commands::set_numbered(s, 6)),
            Run("Set Marker 7 at Playhead", "Ctrl+7", |s| commands::set_numbered(s, 7)),
            Run("Set Marker 8 at Playhead", "Ctrl+8", |s| commands::set_numbered(s, 8)),
            Run("Set Marker 9 at Playhead", "Ctrl+9", |s| commands::set_numbered(s, 9)),
            Run("Set Marker 0 at Playhead", "Ctrl+0", |s| commands::set_numbered(s, 0)),
        ]),
        Line,
        Run("Split Layers at Markers", "", commands::split_at_markers),
        Run("Sequence Layers to Markers", "", commands::sequence_to_markers),
        Run("Snap Layers to Nearest Marker", "", commands::snap_layers_to_markers),
        Run("Snap Keyframes to Nearest Marker", "", commands::snap_keys_to_markers),
        Line,
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        Run("Detect Beats from Audio\u{2026}", "", crate::beats::open),
    ]),
    Line,
    Run("Go to Time\u{2026}", "Alt+Shift+J", |s| s.go_to_time_dialog()),
    Menu("Go To", &[
        Run("Previous Keyframe / Marker", "J", |s| s.jump(-1)),
        Run("Next Keyframe / Marker", "K", |s| s.jump(1)),
        Line,
        Run("Previous Edit Point", "Ctrl+Shift+Left", |s| commands::edit_point(s, -1)),
        Run("Next Edit Point", "Ctrl+Shift+Right", |s| commands::edit_point(s, 1)),
    ]),
    Line,
    Menu("Play Range", &[
        Run("Play Range Start", "B", |s| s.set_play_range(true)),
        Run("Play Range End", "N", |s| s.set_play_range(false)),
        Run("Play Range to Selected Layers", "Ctrl+Alt+B", |s| s.play_range_to_layers()),
        Line,
        Run("Go to Play Range Start", "Shift+Home", |s| s.go_to_play_range(false)),
        Run("Go to Play Range End", "Shift+End", |s| s.go_to_play_range(true)),
        Line,
        Run("Clear Play Range", "", |s| s.clear_play_range()),
        Run("Lift Play Range", "", |s| s.lift_play_range(false)),
        Run("Extract Play Range", "", |s| s.lift_play_range(true)),
        Run("Trim Main to Play Range", "Ctrl+Shift+X", |s| s.trim_main(false)),
    ]),
    Menu("Intro and Outro", &[
        Run("Mark Intro up to Playhead", "", |s| crate::layertools::mark_intro_outro(s, false)),
        Run("Mark Outro from Playhead", "", |s| crate::layertools::mark_intro_outro(s, true)),
        Run("Change Length, Keeping Intro and Outro\u{2026}", "", crate::dialogs::open_change_length),
    ]),
    Run("Trim Main to Layers", "", |s| s.trim_main(true)),
    Run("Crop Main to Region of Interest", "", crate::layertools::crop_to_region),
    Line,
    Run("Save Frame As\u{2026}", "Ctrl+Alt+S", crate::filetools::export_frame),
];

const LAYER: &[Entry] = &[
    Menu("New", &[
        Run("Add Text Layer", "Ctrl+Alt+Shift+T", |s| s.add("text")),
        Run("Add Fill Layer", "", |s| s.add("fill")),
        Run("Add Effect Layer", "Ctrl+Alt+Y", |s| s.add("effect")),
        Filled("Add Particle Layer", particle_menu),
        Menu("Add Shape Layer", &[
            Run("Rectangle", "", |s| s.add("rect")),
            Run("Ellipse", "", |s| s.add("circle")),
            Run("Polygon", "", |s| s.add("polygon")),
            Run("Star", "", |s| s.add("star")),
            Line,
            Run("Triangle", "", |s| layermenu::add_shape_preset(s, "triangle")),
            Run("Heart", "", |s| layermenu::add_shape_preset(s, "heart")),
            Run("Plus", "", |s| layermenu::add_shape_preset(s, "plus")),
            Run("Arrow", "", |s| layermenu::add_shape_preset(s, "arrow")),
            Run("Ring", "", |s| layermenu::add_shape_preset(s, "ring")),
            Run("Gear", "", |s| layermenu::add_shape_preset(s, "gear")),
            Run("Speech Bubble", "", |s| layermenu::add_shape_preset(s, "bubble")),
        ]),
        Menu("Add Light", &[
            Run("Point Light", "", |s| s.add("light/Point")),
            Run("Spot Light", "", |s| s.add("light/Spot")),
            Run("Sun Light", "", |s| s.add("light/Sun")),
            Run("Ambient Light", "", |s| s.add("light/Ambient")),
            Run("Environment Light", "", |s| s.add("light/Environment")),
        ]),
        Run("Add Camera", "Ctrl+Alt+Shift+C", |s| s.add("camera")),
        Run("Add Empty", "Ctrl+Alt+Shift+Y", |s| s.add("empty")),
        Run("Add 3D Model\u{2026}", "", crate::modelcmds::add_dialog),
        Run("Make Chart\u{2026}", "", crate::chart::open),
    ]),
    Line,
    Run("Layer Settings\u{2026}", "Ctrl+Shift+Y", crate::layermenu::layer_settings),
    Run("Rename Layers\u{2026}", "", crate::layertools::open_rename),
    When("Fill Layer Color\u{2026}", "", |s| chosen_layer(s).is_some_and(|l| l.kind == "fill"), layermenu::open_fill_colour),
    Menu("Source", &[
        Run("Replace Source With Selected Item", "Ctrl+Alt+/", crate::projtools::replace_source),
        When(if cfg!(target_os = "macos") { "Reveal Source in Finder" } else if cfg!(any(target_os = "ios", target_os = "android")) { "Reveal Source in Files" } else { "Reveal Source in Explorer" }, "", has_layer, commands::reveal_source),
        When("Reveal in Project Panel", "", has_layer, crate::projtools::reveal_in_project),
        Line,
        Run("Bake into Footage\u{2026}", "", crate::bake::open),
    ]),
    Line,
    Menu("Mask", &[
        Run("New Mask", "Ctrl+Shift+N", crate::maskcmds::new_mask_on_selection),
        Filled("Masks", layermenu::masks_menu),
        Line,
        Run("Reverse Mask Path", "", crate::maskcmds::reverse_mask_paths),
        Run("Set First Mask Point", "", crate::maskedit::set_first_point),
        Run("Remove Feather Points", "", crate::maskcmds::remove_feather_points),
        Run("RotoBezier", "", crate::maskcmds::toggle_roto_bezier),
        Run("Mask Transform Box", "", crate::maskbox::command),
        Line,
        When("Masks to Shape Layer", "", has_masks, crate::shapecmds::masks_to_shape_layer),
    ]),
    Menu("Shape", &[
        Menu("Combine Shapes", &[
            Run("Unite", "", |s| {
                layermenu::combine_shapes(s, "unite");
            }),
            Run("Subtract (Top Shape Cuts the Ones Below)", "", |s| {
                layermenu::combine_shapes(s, "subtract");
            }),
            Run("Intersect", "", |s| {
                layermenu::combine_shapes(s, "intersect");
            }),
            Run("Exclude Overlap", "", |s| {
                layermenu::combine_shapes(s, "exclude");
            }),
        ]),
        When("Break Shape Open", "", is_shape, layermenu::break_shape_open),
        When("Reverse Path Direction", "", is_shape, crate::shapecmds::reverse_path_direction),
        Line,
        Run("Shapes from SVG Layer", "", crate::svgshapes::run),
        When("Shape Appearance\u{2026}", "", is_shape, layermenu::open_appearance),
    ]),
    Menu("Text", &[
        When("Create Shapes from Text", "", is_text, |s| {
            s.create_shapes_from_text();
        }),
        Run("Create Masks from Text", "", |s| {
            s.create_masks_from_text();
        }),
        Line,
        Run("Split Text into Lines", "", |s| crate::layertools::split_text(s, 0)),
        Run("Split Text into Words", "", |s| crate::layertools::split_text(s, 1)),
        Run("Split Text into Letters", "", |s| crate::layertools::split_text(s, 2)),
        Line,
        Menu("Change Case", &[
            Run("UPPERCASE", "", |s| commands::change_case(s, 0)),
            Run("lowercase", "", |s| commands::change_case(s, 1)),
            Run("Title Case", "", |s| commands::change_case(s, 2)),
            Run("Sentence case", "", |s| commands::change_case(s, 3)),
        ]),
        Menu("Type", &[
            Run("Larger Type", "Ctrl+Shift+.", |s| commands::type_step(s, 0)),
            Run("Smaller Type", "Ctrl+Shift+,", |s| commands::type_step(s, 1)),
            Run("Much Larger Type", "Ctrl+Alt+Shift+.", |s| commands::type_step(s, 2)),
            Run("Much Smaller Type", "Ctrl+Alt+Shift+,", |s| commands::type_step(s, 3)),
            Line,
            Run("Wider Tracking", "", |s| commands::type_step(s, 4)),
            Run("Tighter Tracking", "", |s| commands::type_step(s, 5)),
            Run("Reset Tracking", "Ctrl+Shift+Q", |s| commands::type_step(s, 6)),
            Line,
            Run("Lines Further Apart", "", |s| commands::type_step(s, 7)),
            Run("Lines Closer Together", "", |s| commands::type_step(s, 8)),
            Line,
            Run("Align Type Left", "", |s| commands::type_step(s, 9)),
            Run("Centre Type", "", |s| commands::type_step(s, 10)),
            Run("Align Type Right", "", |s| commands::type_step(s, 11)),
            Run("Justify Type", "", |s| commands::type_step(s, 12)),
            Line,
            Run("All Capitals", "", |s| commands::type_step(s, 13)),
        ]),
        Run("Convert to Paragraph Text", "", |s| crate::layertools::convert_text(s, true)),
        Run("Convert to Point Text", "", |s| crate::layertools::convert_text(s, false)),
        Run("Convert to Vertical Text", "", |s| crate::layertools::convert_direction(s, true)),
        Run("Convert to Horizontal Text", "", |s| crate::layertools::convert_direction(s, false)),
        Line,
        Run("Furigana from Readings\u{2026}", "", crate::furigana::open),
        Run("Source Text Expression\u{2026}", "", crate::sourcetext::open),
        Run("Add Counter\u{2026}", "", crate::sourcetext::open_counter),
    ]),
    Line,
    Menu("Transform", &[
        Run("Center Anchor in Layer Content", "Ctrl+Alt+Home", |s| s.center_anchor()),
        Menu("Move Anchor Point", &[
            Run("Top Left", "", |s| crate::drawers::anchor_layers(s, 0, 0)),
            Run("Top", "", |s| crate::drawers::anchor_layers(s, 1, 0)),
            Run("Top Right", "", |s| crate::drawers::anchor_layers(s, 2, 0)),
            Run("Left", "", |s| crate::drawers::anchor_layers(s, 0, 1)),
            Run("Center", "", |s| crate::drawers::anchor_layers(s, 1, 1)),
            Run("Right", "", |s| crate::drawers::anchor_layers(s, 2, 1)),
            Run("Bottom Left", "", |s| crate::drawers::anchor_layers(s, 0, 2)),
            Run("Bottom", "", |s| crate::drawers::anchor_layers(s, 1, 2)),
            Run("Bottom Right", "", |s| crate::drawers::anchor_layers(s, 2, 2)),
        ]),
        Run("Center in View", "Ctrl+Home", commands::center_in_view),
        Run("Fit to Main", "Ctrl+Alt+F", |s| s.fit_to_main(0)),
        Run("Fit to Main Width", "Ctrl+Alt+Shift+H", |s| s.fit_to_main(1)),
        Run("Fit to Main Height", "", |s| s.fit_to_main(2)),
        Run("Fit to Visible Pixels", "", |s| s.fit_to_visible_pixels()),
        Line,
        Run("Flip Horizontal", "", |s| s.flip(true)),
        Run("Flip Vertical", "", |s| s.flip(false)),
        Run("Scatter Layers\u{2026}", "", crate::layertools::open_scatter),
        Run("Repeat Layers\u{2026}", "", crate::layertools::open_repeat),
        Line,
        Tick("Auto-Orient Along Path", "Ctrl+Alt+O", |s| layer_switched(s, "autoOrient"), crate::layertools::toggle_auto_orient),
        Tick("Orient Towards Camera", "Ctrl+Alt+Shift+O", |s| layer_switched(s, "faceCamera"), crate::layertools::toggle_face_camera),
        Tick("Even Speed Along Path", "Ctrl+Alt+E", |s| layer_switched(s, "evenSpeed"), crate::layertools::toggle_even_speed),
        Run("Follow a Path\u{2026}", "", crate::pathcmds::follow_path),
    ]),
    Menu("Time", &[
        Run("Time Stretch\u{2026}", "Ctrl+Alt+R", |s| s.time_stretch_dialog()),
        Line,
        When("Enable Time Remapping", "Ctrl+Alt+T", is_video, |s| {
            if let Some(i) = s.chosen {
                let on = !s.scene.layers[i].time_remap;
                s.change(|scene| edit::set_time_remap(scene, i, on));
            }
        }),
        Run("Speed Ramp\u{2026}", "", crate::dialogs::open_speed_ramp),
        When("Freeze Frame", "", is_video, |s| s.time_command("freeze")),
        When("Freeze from CTI (Hold)", "", is_video, |s| s.time_command("hold")),
        When("Freeze on Last Frame", "", is_video, |s| s.time_command("last")),
        Line,
        When("Time-Reverse Layer", "", is_video, |s| s.time_command("reverse")),
        When("Loop Footage", "", is_video, crate::timecmds::loop_footage),
        Line,
        Run("Slip Footage 1 Frame Forward", "Ctrl+Alt+PgUp", |s| crate::timecmds::slip_in_time(s, 1.0)),
        Run("Slip Footage 1 Frame Back", "Ctrl+Alt+PgDown", |s| crate::timecmds::slip_in_time(s, -1.0)),
        Run("Slip Footage 10 Frames Forward", "Ctrl+Alt+Shift+PgUp", |s| crate::timecmds::slip_in_time(s, 10.0)),
        Run("Slip Footage 10 Frames Back", "Ctrl+Alt+Shift+PgDown", |s| crate::timecmds::slip_in_time(s, -10.0)),
        Line,
        Run("Move Cut to Playhead", "Ctrl+Alt+X", crate::timecmds::move_cut_to_playhead),
        Run("Move Cut 1 Frame Earlier", "Ctrl+Alt+,", |s| crate::timecmds::move_cut_in_time(s, -1)),
        Run("Move Cut 1 Frame Later", "Ctrl+Alt+.", |s| crate::timecmds::move_cut_in_time(s, 1)),
        Menu("Frame Blending", &[
            Tick("No Frame Blending", "", |s| chosen_layer(s).is_some_and(|l| l.frame_blend == 0), |s| commands::set_frame_blend(s, 0)),
            Tick("Frame Mix", "", |s| chosen_layer(s).is_some_and(|l| l.frame_blend == 1), |s| commands::set_frame_blend(s, 1)),
            Tick("Pixel Motion", "", |s| chosen_layer(s).is_some_and(|l| l.frame_blend == 2), |s| commands::set_frame_blend(s, 2)),
        ]),
        Tick("Keep Pitch", "", crate::timecmds::pitch_kept_shown, crate::timecmds::keep_pitch),
        Run("Find Cuts in Footage\u{2026}", "", crate::findcuts::open),
    ]),
    Menu("Move in Time", &[
        Run("Go to Layer In-Point", "I", |s| s.go_to_layer_point(true)),
        Run("Go to Layer Out-Point", "O", |s| s.go_to_layer_point(false)),
        Run("Move Layer 1 Frame Later", "Alt+PgUp", |s| s.nudge_layers_in_time(1.0)),
        Run("Move Layer 1 Frame Earlier", "Alt+PgDown", |s| s.nudge_layers_in_time(-1.0)),
        Run("Move Layer 10 Frames Later", "Alt+Shift+PgUp", |s| s.nudge_layers_in_time(10.0)),
        Run("Move Layer 10 Frames Earlier", "Alt+Shift+PgDown", |s| s.nudge_layers_in_time(-10.0)),
        Line,
        Run("Sequence Layers\u{2026}", "", |s| s.dialogs.sequence = Some((false, s.scene.fps.max(1), 0, false, false))),
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        Run("Line Up in Time\u{2026}", "", crate::musicops::open_line_up),
        Run("Transition at Cut\u{2026}", "", crate::dialogs::open_cut_transition),
    ]),
    Menu("Arrange", &[
        Run("Bring to Front", "Ctrl+Shift+]", |s| s.arrange(-2)),
        Run("Bring Forward", "Ctrl+]", |s| s.arrange(-1)),
        Run("Send Backward", "Ctrl+[", |s| s.arrange(1)),
        Run("Send to Back", "Ctrl+Shift+[", |s| s.arrange(2)),
        Line,
        Run("Reverse Order", "", |s| commands::reorder(s, 0)),
        Run("Order by Start Time", "", |s| commands::reorder(s, 1)),
        Run("Order by Name", "", |s| commands::reorder(s, 2)),
        Run("Order Left to Right", "", |s| commands::reorder(s, 3)),
        Run("Order Top to Bottom", "", |s| commands::reorder(s, 4)),
        Run("Shuffle Order", "", |s| commands::reorder(s, 5)),
    ]),
    Menu("Layer Markers", &[
        Run("Add Layer Marker", "Ctrl+*", crate::layertools::add_marker),
        Run("Main Markers onto Layer", "", crate::layertools::main_markers_onto_layers),
        Run("Remove Layer Markers", "", crate::layertools::remove_markers),
    ]),
    Line,
    Tick("3D Layer", "", |s| chosen_layer(s).is_some_and(|l| l.three_d), layermenu::toggle_3d),
    Menu("Blend Mode", &[
        Run("Next Blend Mode", "Shift+=", |s| commands::step_blend(s, 1)),
        Run("Previous Blend Mode", "Shift+-", |s| commands::step_blend(s, -1)),
        Line,
        Filled("", blend_modes),
    ]),
    Menu("Switches", &[
        Run("Lock Layer", "Ctrl+L", |s| s.lock_layers()),
        Run("Unlock All Layers", "Ctrl+Shift+L", |s| s.unlock_all()),
        Line,
        Run("Hide Other Layers", "Ctrl+Alt+Shift+V", |s| s.hide_others()),
        Run("Show All Layers", "", |s| s.show_all()),
        Line,
        Tick("Tuck Layer", "", |s| layer_switched(s, "tucked"), crate::layertools::tuck_selected),
        Tick("Reference Layer", "", |s| layer_switched(s, "reference"), crate::layertools::reference_selected),
        Tick("Hide Tucked Layers", "", |s| crate::layertools::hides_tucked(&s.scene), crate::layertools::toggle_hide_tucked),
        Line,
        Run("Expand or Collapse Selected Layers", "Ctrl+`", commands::expand_collapse),
        Menu("Sampling", &[
            Tick("Smooth", "", |s| crate::timecmds::sampling_shown(s) == Some(0), |s| crate::timecmds::set_sampling(s, 0)),
            Tick("Pixel Art", "", |s| crate::timecmds::sampling_shown(s) == Some(1), |s| crate::timecmds::set_sampling(s, 1)),
        ]),
    ]),
    Menu("Group", &[
        Run("Pre-compose / Group Layers\u{2026}", "Ctrl+G", |s| s.ask_precompose()),
        Run("Ungroup", "Ctrl+Shift+G", |s| s.ungroup()),
        Tick("Group Shares the Main's Camera and Lights", "", |s| chosen_layer(s).is_some_and(|l| l.kind == "group" && l.shares_main_view), layermenu::toggle_shared_view),
        Line,
        When("Create Instance", "", |s| chosen_layer(s).is_some_and(|l| l.kind == "group"), crate::essential::create_instance_of_chosen),
        When("Release Instance", "", |s| chosen_layer(s).is_some_and(wavy_core::essential::is_instance), crate::essential::release_chosen),
        Line,
        Run("Put into New Layer Struktur", "Ctrl+Alt+G", |s| s.wrap_in_structure()),
        Run("Take out of Layer Struktur", "Ctrl+Alt+Shift+G", |s| s.take_out_of_structure()),
    ]),
    Line,
    Menu("Camera", &[
        Run("Create Orbit Empty", "", crate::cameracmds::create_orbit_empty),
        Run("Look at Selected Layer", "", crate::cameracmds::look_at),
        Run("Keep Aimed at Selected Layer", "", crate::cameracmds::keep_aimed),
        Run("Focus on Selected Layer", "", crate::cameracmds::focus_on),
        Run("Follow Focus on Selected Layer", "", crate::cameracmds::follow_focus),
        Run("Fit Depth Fog to Selected Layers", "", crate::cameracmds::fit_depth_fog),
        Run("Bake Depth Pass\u{2026}", "", crate::depthpass::open),
        Run("Project Picture onto Layers\u{2026}", "", crate::projectcmds::open),
        Run("Rack Focus to Selected Layer\u{2026}", "", crate::cameracmds::open_rack_focus),
        Run("Dolly Zoom on Selected Layer\u{2026}", "", crate::cameracmds::open_dolly_zoom),
        Run("Handheld Camera\u{2026}", "", crate::cameracmds::open_handheld),
        Run("Camera on Beats\u{2026}", "", crate::cameracmds::open_camera_on_beats),
        Menu("Camera Moves", &[
            Run("Dolly In\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Dolly In")),
            Run("Dolly Out\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Dolly Out")),
            Run("Truck Left\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Truck Left")),
            Run("Truck Right\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Truck Right")),
            Run("Crane Up\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Crane Up")),
            Run("Crane Down\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Crane Down")),
            Line,
            Run("Pan Left\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Pan Left")),
            Run("Pan Right\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Pan Right")),
            Run("Tilt Up\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Tilt Up")),
            Run("Tilt Down\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Tilt Down")),
            Run("Roll Left\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Roll Left")),
            Run("Roll Right\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Roll Right")),
            Line,
            Run("Orbit Left\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Orbit Left")),
            Run("Orbit Right\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Orbit Right")),
            Run("Spiral In\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Spiral In")),
            Line,
            Run("Crash Zoom\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Crash Zoom")),
            Run("Whip Pan Left\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Whip Pan Left")),
            Run("Whip Pan Right\u{2026}", "", |s| crate::cameracmds::open_camera_move(s, "Whip Pan Right")),
        ]),
        Line,
        Run("Import Camera Motion (.chan)\u{2026}", "", crate::cameracmds::open_import_chan),
        Run("Export Camera Motion (.chan)\u{2026}", "", crate::cameracmds::open_export_chan),
        Run("Import MMD Camera Motion (.vmd)\u{2026}", "", crate::cameracmds::open_import_vmd),
        Line,
        Run("Spread Layers in Depth\u{2026}", "", crate::dialogs::open_spread),
        Run("Make All Particles 3D", "", layermenu::make_all_particles_3d),
    ]),
    Menu("3D Model", &[
        Run("3D Model Settings\u{2026}", "", crate::modelcmds::open_settings),
        Run("Add 3D Model Sliders", "", |s| {
            crate::modelcmds::add_sliders(s);
        }),
        Run("Add 3D Model Pose Controls\u{2026}", "", crate::modelcmds::open_pose_controls),
        Run("Play VRM Animation\u{2026}", "", crate::modelcmds::play_motion_dialog),
        Run("Make Pose Pad\u{2026}", "", crate::posepad::open),
        Line,
        Run("Lip Sync from Audio\u{2026}", "", crate::facecmds::open_lip_sync),
        Run("Auto Blink\u{2026}", "", crate::facecmds::open_auto_blink),
    ]),
    Menu("Empties", &[
        When("Parent to New Empty", "", has_layer, commands::parent_to_empty),
        Menu("Reach Chain", &[Run("Make Reach Chain", "", crate::reachcmds::make_reach_chain_command), Run("Flip Reach Bend", "", crate::reachcmds::flip_reach_bend), Run("Remove Reach Chain", "", crate::reachcmds::remove_reach_chain)]),
        Run("Empties on Path Points", "", crate::pathcmds::empties_on_points),
        Run("Empty Along Path", "", crate::pathcmds::empty_along),
    ]),
    Line,
    Menu("Audio and Lyrics", &[
        Menu("Audio", &[
            Run("Fade Audio In and Out\u{2026}", "", crate::audiocmds::fades),
            Run("Normalize Audio\u{2026}", "", crate::audiocmds::normalize),
            Run("Lower Under Voice\u{2026}", "", crate::audiocmds::lower_under_voice),
            Run("Cut Out Silences\u{2026}", "", crate::audiocmds::cut_silences),
            Run("Line Up by Sound", "", crate::audiocmds::line_up),
            Run("Clean Up Voice\u{2026}", "", crate::audiocmds::clean_up),
            Run("Reset Audio Levels", "", crate::soundcmds::reset_audio_levels),
            Menu("Add Sound Effect", &[
                Run("Low and High Cut", "", |s| crate::soundcmds::add(s, "cut")),
                Run("Hum Remover", "", |s| crate::soundcmds::add(s, "hum")),
                Run("Three-Band EQ", "", |s| crate::soundcmds::add(s, "eq")),
                Run("Compressor", "", |s| crate::soundcmds::add(s, "compressor")),
                Run("Limiter", "", |s| crate::soundcmds::add(s, "limiter")),
                Run("Noise Gate", "", |s| crate::soundcmds::add(s, "gate")),
                Run("De-Esser", "", |s| crate::soundcmds::add(s, "deess")),
                Run("Echo", "", |s| crate::soundcmds::add(s, "echo")),
                Run("Room", "", |s| crate::soundcmds::add(s, "room")),
                Run("Chorus", "", |s| crate::soundcmds::add(s, "chorus")),
                Run("Phaser", "", |s| crate::soundcmds::add(s, "phaser")),
                Run("Pan and Width", "", |s| crate::soundcmds::add(s, "pan")),
                Run("Tremolo", "", |s| crate::soundcmds::add(s, "tremolo")),
                Run("Lo-Fi", "", |s| crate::soundcmds::add(s, "lofi")),
                Run("Pitch Shift", "", |s| crate::soundcmds::add(s, "pitch")),
                Run("Vibrato", "", |s| crate::soundcmds::add(s, "vibrato")),
                Run("Robot Voice", "", |s| crate::soundcmds::add(s, "robot")),
                Run("Play Backwards", "", |s| crate::soundcmds::add(s, "backwards")),
            ]),
            Run("Remove Sound Effects", "", crate::soundcmds::remove_all),
        ]),
        Line,
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        Run("Import Lyrics\u{2026}", "", crate::lyricsui::import),
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        Run("Lyric Motion\u{2026}", "", crate::lyricsui::open_motion),
        Run("Karaoke from Markers", "", crate::layertools::karaoke_from_markers),
        Line,
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        Run("Audio to Keyframes\u{2026}", "", crate::musicops::open_audio),
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        Run("Pulse on Beats\u{2026}", "", crate::musicops::open_pulse),
    ]),
    Menu("Motion and Tracking", &[
        Tick("Record Motion", "", |s| s.record_motion, crate::record::toggle),
        Run("Drop with Physics\u{2026}", "", crate::physics::open),
        Line,
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        Run("Track Motion", "", crate::tracker::open),
        Menu("Surface Track", &[
            Run("Track Surface Forward", "", crate::surfacecmds::track_forward),
            Run("Track Surface Backward", "", crate::surfacecmds::track_backward),
            Line,
            Run("Pin Layer to Surface\u{2026}", "", crate::surfacecmds::pin_command),
            Run("Move Layer with Surface\u{2026}", "", crate::surfacecmds::move_command),
            Run("Hold Surface Still", "", crate::surfacecmds::hold_command),
        ]),
        Menu("Camera Solve", &[Run("Solve Camera\u{2026}", "", crate::camerasolve::open_dialog), Line, Run("Put Empty at Points", "", crate::camerasolve::put_empty), Run("Put Fill at Points", "", crate::camerasolve::put_fill), Run("Put Text at Points", "", crate::camerasolve::put_text), Run("Put Shadow Catcher at Points", "", crate::camerasolve::put_shadow_catcher)]),
        Menu("Subject Brush", &[
            Run("Cut Subject at Playhead", "", |s| {
                crate::subjectcmds::cut_at_playhead(s);
            }),
            Run("Carry Subject Forward", "", crate::subjectcmds::carry_forward),
            Run("Carry Subject Backward", "", crate::subjectcmds::carry_backward),
            Line,
            Run("Clear Strokes at Playhead", "", |s| {
                crate::subjectcmds::clear_strokes(s);
            }),
            Run("Remove Subject", "", |s| {
                crate::subjectcmds::remove_subject(s);
            }),
        ]),
        Line,
        Run("Trace Outline", "", |s| {
            crate::trace::trace_outline(s);
        }),
        Run("Trace Masks\u{2026}", "", crate::tracemasks::open),
    ]),
];

fn layer_switched(s: &State, key: &str) -> bool {
    chosen_layer(s).is_some_and(|l| l.extra.get(key).is_some_and(|v| v.to_bool(false)))
}

const EFFECT: &[Entry] = &[
    Run("Effect Setting", "F3", |s| s.window_asks.push(WindowAsk::Show(Tab::Controls))),
    Run("Quick Effects\u{2026}", "Ctrl+Space", crate::quickeffects::open),
    When("Apply Last Effect", "Ctrl+Alt+Shift+E", |s| s.last_effect.is_some(), crate::effecteditor::apply_last_effect),
    Run("Remove All Effects", "Ctrl+Shift+E", crate::effecteditor::remove_all_effects),
    Line,
    Filled("", crate::effects::category_menus),
    Line,
    Run("Try Variations\u{2026}", "", crate::variations::open),
    Run("Save Look as LUT File\u{2026}", "", crate::filetools::save_look_as_lut),
    Menu("My Effects", &[
        Run("New Effect\u{2026}", "", |s| crate::effecteditor::create_new(s, "")),
        Filled("Edit Effect", crate::effecteditor::edit_menu),
        Run("Read Effects Again", "", |s| {
            crate::effecteditor::read_again(s);
        }),
        Run("Effects That Did Not Load\u{2026}", "", |s| s.effect_editor.problems_shown()),
        Run("Open My Effects Folder", "", crate::effecteditor::open_folder),
    ]),
];

const ANIMATION: &[Entry] = &[
    Run("Save Animation Preset\u{2026}", "", crate::presets::save_dialog),
    Filled("Apply Animation Preset", crate::presets::apply_menu),
    Filled("Recent Animation Presets", crate::presets::recent_menu),
    Line,
    Menu("Set Keyframe", &[
        Run("Position", "Alt+Shift+P", |s| commands::key_transform(s, 0)),
        Run("Scale", "Alt+Shift+S", |s| commands::key_transform(s, 2)),
        Run("Rotation", "Alt+Shift+R", |s| commands::key_transform(s, 4)),
        Run("Opacity", "Alt+Shift+T", |s| commands::key_transform(s, 5)),
        Run("Anchor Point", "Alt+Shift+A", |s| commands::key_transform(s, slot::ANCHOR_X)),
        Run("Mask Path", "Alt+Shift+M", crate::maskcmds::key_mask_paths_at_playhead),
    ]),
    Tick("Key Every Change", "Alt+Shift+K", |_| wavy_core::edit::key_every_change(), |s| {
        let on = !wavy_core::edit::key_every_change();
        wavy_core::edit::set_key_every_change(on);
        s.status = if on { "Key Every Change: a change to any value keys it at the playhead, animated or not. Alt+Shift+K turns it off." } else { "Key Every Change is off: a value with no keys changes for the whole layer again." }.into();
    }),
    Line,
    Menu("Keyframe Assistant", &[
        Run("Easy Ease", "F9", |s| s.ease(KIND_EASE_IN_OUT)),
        Run("Easy Ease In", "Shift+F9", |s| s.ease(KIND_EASE_IN)),
        Run("Easy Ease Out", "Ctrl+Shift+F9", |s| s.ease(KIND_EASE_OUT)),
        Filled("Ease Curves", crate::keyassist::ease_menu),
        Line,
        When("Time-Reverse Keyframes", "", two_keys, |s| s.reverse_keys()),
        When("Repeat Keyframes\u{2026}", "", has_keys, crate::keyassist::open_repeat),
        When("Stretch / Shrink Keyframes\u{2026}", "Alt+S", two_keys, |s| s.stretch_keys_dialog()),
        Run("Convert Expression to Keyframes", "", crate::expressions::convert_to_keys),
        Line,
        Run("Wiggler\u{2026}", "", |s| s.dialogs.wiggler = Some(crate::dialogs::wiggler_start())),
        Run("Smoother\u{2026}", "", |s| s.dialogs.smoother = Some(crate::dialogs::smoother_start())),
        Run("Follow Through\u{2026}", "", crate::followthrough::follow_through),
        When("Steady Zoom", "", has_keys, crate::keyassist::steady_zoom),
        When("Amplify Keyframes\u{2026}", "", has_keys, crate::keyassist::open_amplify),
        Line,
        Run("Stagger Keyframes\u{2026}", "", crate::keyassist::open_stagger),
        When("Space Keyframes Evenly", "", has_keys, commands::space_keys_evenly),
        When("Even Speed", "", has_keys, crate::keyassist::even_speed),
        When("Exponential Scale", "", has_keys, crate::keyassist::exponential_scale),
        Run("Morph Shapes\u{2026}", "", crate::pathcmds::morph),
    ]),
    Menu("Keyframe Interpolation", &[
        Run("Keyframe Interpolation\u{2026}", "Ctrl+Alt+K", crate::keyassist::open_interpolation),
        Line,
        Run("Linear", "", |s| s.ease(KIND_LINEAR)),
        Run("Bezier (Smooth)", "", |s| s.ease(KIND_EASE_IN_OUT)),
        Run("Hold", "", |s| s.ease(KIND_HOLD)),
        Line,
        Run("Toggle Hold Keyframe", "Ctrl+Alt+H", |s| s.toggle_hold()),
    ]),
    Run("Keyframe Speed\u{2026}", "Ctrl+Shift+K", crate::keyassist::open_speed),
    Menu("Move Keyframes", &[
        When("Keyframes 1 Frame Later", "Alt+Right", has_keys, |s| s.nudge_keys(1.0)),
        When("Keyframes 1 Frame Earlier", "Alt+Left", has_keys, |s| s.nudge_keys(-1.0)),
        When("Keyframes 10 Frames Later", "Alt+Shift+Right", has_keys, |s| s.nudge_keys(10.0)),
        When("Keyframes 10 Frames Earlier", "Alt+Shift+Left", has_keys, |s| s.nudge_keys(-10.0)),
    ]),
    Filled("Keyframe Label", commands::key_label_menu),
    Line,
    Run("Add Expression\u{2026}", "Alt+Shift+=", crate::expressions::add),
    Run("Reveal Modified Properties", "", commands::reveal_modified),
    Run("Reveal Expression Errors", "", |s| {
        crate::expressions::reveal_errors(s);
    }),
    Line,
    Tick("Graph Editor", "Shift+F3", |s| s.timeline.graph, crate::graph::toggle),
    Tick("Graph Editor Speed Graph", "", |s| s.timeline.graph_speed, |s| crate::speedgraph::set(s, !s.timeline.graph_speed)),
];

const VIEW: &[Entry] = &[
    Run("Zoom In", ".", |s| commands::zoom_by(s, 1.25)),
    Run("Zoom Out", ",", |s| commands::zoom_by(s, 1.0 / 1.25)),
    Run("Fit in Viewer", "/", commands::fit_viewer),
    Run("Zoom to 100%", "Alt+/", |s| s.viewer.full_size = true),
    Run("Frame Selected Layers", "", |s| s.viewer.frame_selected = true),
    Line,
    Menu("Resolution", &[
        Tick("Auto", "", |s| s.viewer.shows.resolution == 0, |s| commands::set_resolution(s, 0, "Auto")),
        Tick("Full", "Ctrl+J", |s| s.viewer.shows.resolution == 1, |s| commands::set_resolution(s, 1, "Full")),
        Tick("Half", "Ctrl+Shift+J", |s| s.viewer.shows.resolution == 2, |s| commands::set_resolution(s, 2, "Half")),
        Tick("Third", "", |s| s.viewer.shows.resolution == 3, |s| commands::set_resolution(s, 3, "Third")),
        Tick("Quarter", "Ctrl+Alt+Shift+J", |s| s.viewer.shows.resolution == 4, |s| commands::set_resolution(s, 4, "Quarter")),
        Tick("Adaptive While Dragging", "", |s| s.viewer.shows.adaptive_drag, |s| {
            let on = !s.viewer.shows.adaptive_drag;
            s.viewer.shows.adaptive_drag = on;
            wavy_script::settings::app_set("preview", "adaptiveDrag", &wavy_script::V::from(on));
            s.status = if on {
                "A drag too slow to follow the pointer is drawn coarser until it is let go.".into()
            } else {
                "Drags are drawn at the preview's own resolution.".into()
            };
        }),
    ]),
    Menu("Playback", &[
        Tick("Every Frame", "", |s| s.viewer.shows.play_every == 1, |s| crate::playback::set_every(s, 1)),
        Tick("Every 2nd Frame", "", |s| s.viewer.shows.play_every == 2, |s| crate::playback::set_every(s, 2)),
        Tick("Every 3rd Frame", "", |s| s.viewer.shows.play_every == 3, |s| crate::playback::set_every(s, 3)),
        Tick("Every 4th Frame", "", |s| s.viewer.shows.play_every == 4, |s| crate::playback::set_every(s, 4)),
        Tick("Every 5th Frame", "", |s| s.viewer.shows.play_every == 5, |s| crate::playback::set_every(s, 5)),
        Line,
        Tick("Loop Playback", "", |s| !s.viewer.shows.play_once, crate::playback::toggle_loop),
        Tick("Skip Frames to Stay in Time", "", |s| s.viewer.shows.skip_frames, crate::playback::toggle_skip),
        Tick("Play at the Resolution Chosen", "", |s| s.viewer.shows.play_whole, crate::playback::toggle_whole),
        Tick("Timeline Follows the Playhead", "", |s| s.viewer.shows.follow_playhead, |s| {
            let on = !s.viewer.shows.follow_playhead;
            s.viewer.shows.follow_playhead = on;
            wavy_script::settings::app_set("preview", "followPlayhead", &wavy_script::V::from(on));
            s.status = if on { "Zoomed in, the Timeline goes along with the playhead.".into() } else { "The Timeline stays where it is as the playhead moves.".into() };
        }),
        Tick("Hear Sound While Scrubbing", "", |s| s.media.scrub_sound, |s| {
            let on = !s.media.scrub_sound;
            s.media.set_scrub_sound(on);
        }),
        Run("Preview Audio Only", "", |s| s.preview_audio_only()),
        Tick("Use Proxies", "", |s| crate::proxies::use_proxies(s), crate::proxies::toggle_use),
    ]),
    Line,
    Tick("Layer Outline and Handles", "Ctrl+Shift+H", |s| s.viewer.shows.layer_box, |s| s.toggle_layer_controls()),
    Tick("Transparency Grid", "", |s| s.viewer.shows.transparency, |s| s.viewer.shows.transparency = !s.viewer.shows.transparency),
    Tick("Snapping", "", |s| s.viewer.shows.snapping, |s| {
        s.viewer.shows.snapping = !s.viewer.shows.snapping;
        wavy_script::settings::app_set("preview", "snapping", &wavy_script::V::from(s.viewer.shows.snapping));
    }),
    Menu("Grids and Guides", &[
        Tick("Title / Action Safe", "'", |s| s.viewer.shows.safe, |s| s.viewer.shows.safe = !s.viewer.shows.safe),
        Tick("Grid", "Ctrl+'", |s| s.viewer.shows.grid, crate::guides::toggle_grid),
        Tick("Proportional Grid", "Alt+'", |s| s.viewer.shows.rulers.proportional, crate::guides::toggle_proportional),
        Tick("Snap to Grid", "Ctrl+Shift+'", |s| s.viewer.shows.rulers.snap_grid, crate::guides::toggle_snap_grid),
        Run("Grid Settings\u{2026}", "", crate::guides::open_settings),
        Line,
        Tick("Show Rulers", "Ctrl+R", |s| s.viewer.shows.rulers.rulers, crate::guides::toggle_rulers),
        Tick("Show Guides", "Ctrl+;", |s| s.viewer.shows.rulers.shown, crate::guides::toggle_shown),
        Tick("Lock Guides", "Ctrl+Alt+Shift+;", |s| s.viewer.shows.rulers.locked, crate::guides::toggle_locked),
        Run("Clear Guides", "", crate::guides::clear),
        Run("Guides from Selected Layers", "", crate::guides::from_layers),
        Run("Import Guides\u{2026}", "", crate::guides::import),
        Run("Export Guides\u{2026}", "", crate::guides::export),
    ]),
    Menu("Onion Skin", &[
        Tick("Onion Skin", "Alt+Shift+O", |s| s.viewer.shows.onion, crate::viewbar::toggle_onion),
        Line,
        Filled("", crate::viewbar::onion_items),
    ]),
    Line,
    Menu("Show Channel", &[
        Tick("RGB", "", |s| s.viewer.shows.channel == 0, |s| {
            let now = s.viewer.shows.channel;
            if now != 0 {
                crate::viewbar::show_channel(s, now);
            }
        }),
        Tick("Red", "Alt+1", |s| s.viewer.shows.channel == 1, |s| crate::viewbar::show_channel(s, 1)),
        Tick("Green", "Alt+2", |s| s.viewer.shows.channel == 2, |s| crate::viewbar::show_channel(s, 2)),
        Tick("Blue", "Alt+3", |s| s.viewer.shows.channel == 3, |s| crate::viewbar::show_channel(s, 3)),
        Tick("Alpha", "Alt+4", |s| s.viewer.shows.channel == 4, |s| crate::viewbar::show_channel(s, 4)),
    ]),
    Menu("Viewer Exposure", &[
        Run("Brighter by Half a Stop", "", |s| crate::viewbar::set_exposure(s, s.viewer.shows.exposure + 0.5)),
        Run("Darker by Half a Stop", "", |s| crate::viewbar::set_exposure(s, s.viewer.shows.exposure - 0.5)),
        Run("As Rendered", "", |s| crate::viewbar::set_exposure(s, 0.0)),
    ]),
    Menu("Snapshot", &[
        Run("Take Snapshot", "Shift+F5", |s| s.take_snapshot = true),
        Run("Snapshot Gallery\u{2026}", "", crate::gallery::open),
        Tick("Compare with Snapshot", "Ctrl+F5", |s| s.viewer.shows.comparing, |s| {
            let on = !s.viewer.shows.comparing;
            crate::viewbar::set_comparing(s, on);
        }),
    ]),
    Menu("Region of Interest", &[
        Tick("Region of Interest", "", |s| s.viewer.shows.roi_on, |s| {
            let on = !s.viewer.shows.roi_on;
            crate::viewbar::set_region(s, on);
        }),
        Run("Draw a New Region of Interest", "", crate::viewbar::draw_region),
    ]),
    Line,
    Menu("3D View", &[
        Tick("Active Camera", "F12", |s| crate::cameracmds::is_three_d_view(s, 0), |s| crate::cameracmds::show_three_d_view(s, 0)),
        Line,
        Tick("Front", "F10", |s| crate::cameracmds::is_three_d_view(s, 1), |s| crate::cameracmds::show_three_d_view(s, 1)),
        Tick("Top", "F11", |s| crate::cameracmds::is_three_d_view(s, 2), |s| crate::cameracmds::show_three_d_view(s, 2)),
        Tick("Left", "", |s| crate::cameracmds::is_three_d_view(s, 4), |s| crate::cameracmds::show_three_d_view(s, 4)),
        Tick("Back", "", |s| crate::cameracmds::is_three_d_view(s, 6), |s| crate::cameracmds::show_three_d_view(s, 6)),
        Tick("Bottom", "", |s| crate::cameracmds::is_three_d_view(s, 3), |s| crate::cameracmds::show_three_d_view(s, 3)),
        Tick("Right", "", |s| crate::cameracmds::is_three_d_view(s, 5), |s| crate::cameracmds::show_three_d_view(s, 5)),
        Line,
        Tick("Custom View", "", |s| crate::cameracmds::is_three_d_view(s, 7), |s| crate::cameracmds::show_three_d_view(s, 7)),
        Line,
        Run("New Camera from This View", "", crate::cameracmds::camera_from_three_d_view),
    ]),
    Menu("Switch View Layout", &[
        Tick("1 View", "", |s| crate::panes::is_layout(s, crate::panes::Layout::One), |s| crate::panes::set_layout(s, crate::panes::Layout::One)),
        Tick("2 Views \u{2013} Horizontal", "", |s| crate::panes::is_layout(s, crate::panes::Layout::TwoSide), |s| crate::panes::set_layout(s, crate::panes::Layout::TwoSide)),
        Tick("2 Views \u{2013} Vertical", "", |s| crate::panes::is_layout(s, crate::panes::Layout::TwoStacked), |s| crate::panes::set_layout(s, crate::panes::Layout::TwoStacked)),
        Line,
        Tick("4 Views", "", |s| crate::panes::is_layout(s, crate::panes::Layout::Four), |s| crate::panes::set_layout(s, crate::panes::Layout::Four)),
        Tick("4 Views \u{2013} Left", "", |s| crate::panes::is_layout(s, crate::panes::Layout::FourLeft), |s| crate::panes::set_layout(s, crate::panes::Layout::FourLeft)),
        Tick("4 Views \u{2013} Right", "", |s| crate::panes::is_layout(s, crate::panes::Layout::FourRight), |s| crate::panes::set_layout(s, crate::panes::Layout::FourRight)),
    ]),
];

const WINDOW: &[Entry] = &[
    Menu("Workspaces", &[
        Tick("Essentials (Stacked Panels)", "", |s| !s.tabbed_panels, |s| s.window_asks.push(WindowAsk::Workspace(false))),
        Tick("Standard (Tabbed Panels)", "", |s| s.tabbed_panels, |s| s.window_asks.push(WindowAsk::Workspace(true))),
        Filled("My Workspaces", crate::workspaces::menu),
        Line,
        Run("Save Workspace As\u{2026}", "", crate::workspaces::ask_name),
        Run("Reset Panel Layout", "", |s| {
            s.drawers = Default::default();
            s.window_asks.push(WindowAsk::Reset);
        }),
    ]),
    Filled("Panels", panel_toggles),
    Run("Maximize Panel Under Pointer", "`", |s| s.window_asks.push(WindowAsk::Maximize)),
    Line,
    Filled("UI Scaling", scale_menu),
    Filled("Theme", theme_menu),
    Line,
    Run("Script Console", "Ctrl+Alt+J", |s| s.scripts.open_console()),
    Filled("Script Panels", crate::scripts::panels_menu),
    Filled("Extensions", crate::scripts::extensions_menu),
];

const HELP: &[Entry] = &[
    Run("Find a Command\u{2026}", "Ctrl+Shift+P", |s| s.palette = Some(Default::default())),
    Line,
    // (An iPad's programs are renewed by the system, Android's by whoever gave them.)
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    Run("Check for Updates\u{2026}", "", |s| crate::help::check_for_updates(s, false)),
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    Run("Update Address\u{2026}", "", crate::help::ask_address),
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    Line,
    Run("FFmpeg Licenses\u{2026}", "", crate::help::show_licences),
    Run("Report a Problem\u{2026}", "", crate::help::open_report),
    Run("About Wavy-Flo", "", crate::help::show_about),
];

/// In After Effects' order, the Main being its Composition.
pub const MENUS: [(&str, &[Entry]); 9] = [("File", FILE), ("Edit", EDIT), ("Main", MAIN), ("Layer", LAYER), ("Effect", EFFECT), ("Animation", ANIMATION), ("View", VIEW), ("Window", WINDOW), ("Help", HELP)];

/// The entry called `name` anywhere under the menu bar's `menu`.
fn entry_of(menu: &str, name: &str) -> Option<&'static Entry> {
    fn within(entries: &'static [Entry], name: &str) -> Option<&'static Entry> {
        entries.iter().find_map(|e| match e {
            Run(n, ..) | When(n, ..) | Tick(n, ..) | Filled(n, _) if *n == name => Some(e),
            Menu(n, inner) => if *n == name { Some(e) } else { within(inner, name) },
            _ => None,
        })
    }
    MENUS.iter().find(|(title, _)| *title == menu).and_then(|&(_, entries)| within(entries, name))
}

#[cfg(test)]
pub(crate) fn has_entry(menu: &str, name: &str) -> bool {
    entry_of(menu, name).is_some()
}

/// All of the menu bar's `menu`, and of a submenu of it, for where they are drawn as a list
/// (touch/phone.rs).
pub(crate) fn whole(menu: &str) -> Option<&'static [Entry]> {
    MENUS.iter().find(|(title, _)| *title == menu).map(|m| m.1)
}

pub(crate) fn inside(menu: &str, name: &str) -> Option<&'static [Entry]> {
    match entry_of(menu, name) {
        Some(Menu(_, inner)) => Some(inner),
        _ => None,
    }
}

/// The menu bar's entry `name` of `menu`, in another menu (the viewer's).
pub(crate) fn offer(ui: &mut egui::Ui, s: &mut State, menu: &str, name: &str) {
    if let Some(entry) = entry_of(menu, name) {
        draw(ui, s, std::slice::from_ref(entry));
    }
}

/// The entries of the submenu `name` of `menu`, in another submenu.
pub(crate) fn contents(ui: &mut egui::Ui, s: &mut State, menu: &str, name: &str) {
    if let Some(Menu(_, inner)) = entry_of(menu, name) {
        draw(ui, s, inner);
    }
}

// ---- The submenus filled as they open ------------------------------------------------

fn recent_menu(ui: &mut egui::Ui, s: &mut State) {
    let recent = commands::recent_list();
    for (i, path) in recent.iter().enumerate() {
        let p = std::path::Path::new(path);
        let name = p.file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        let folder = p.parent().map(|f| f.display().to_string()).unwrap_or_default();
        let n = if i < 9 { format!("{}  ", i + 1) } else { format!("{}  ", i + 1) };
        if ui.button(format!("{n}{name}   ({folder})")).on_hover_text(path).clicked() {
            commands::open_recent(s, path);
        }
    }
    if recent.is_empty() {
        ui.add_enabled(false, egui::Button::new("No recent projects"));
    }
    ui.separator();
    if ui.add_enabled(!recent.is_empty(), egui::Button::new("Clear Recent Projects")).clicked() {
        commands::clear_recent(s);
    }
}

fn autosave_menu(ui: &mut egui::Ui, s: &mut State) {
    let now = commands::autosave_minutes(s);
    for (minutes, name) in [(1, "Every minute"), (2, "Every 2 minutes"), (5, "Every 5 minutes"), (10, "Every 10 minutes"), (0, "Off")] {
        if tick_button(ui, name, "", now == minutes, true).clicked() {
            commands::set_autosave(s, minutes);
        }
    }
    ui.separator();
    if ui.button("Open Autosave Folder").clicked() {
        commands::open_autosave_folder(s);
    }
}

pub(crate) fn particle_menu(ui: &mut egui::Ui, s: &mut State) {
    if ui.button("Plain Emitter").clicked() {
        s.add("particles");
    }
    ui.separator();
    for name in edit::PARTICLE_PRESETS {
        if ui.button(name).clicked() {
            s.add(&format!("particles/{name}"));
        }
    }
}

fn blend_modes(ui: &mut egui::Ui, s: &mut State) {
    let now = chosen_layer(s).map(|l| l.blend_mode.to_string());
    for (key, name) in wavy_core::project::BLEND_MODES {
        if tick_button(ui, name, "", now.as_deref() == Some(key), now.is_some()).clicked() {
            s.set_blend(key);
        }
    }
}

fn scale_menu(ui: &mut egui::Ui, s: &mut State) {
    let _ = &s;
    let ctx = ui.ctx().clone();
    let now = (ctx.zoom_factor() / crate::touch::small::enlarged() * 100.0).round() as i32;
    for percent in crate::app::UI_SCALES {
        let label = if percent == 100 { format!("{percent}% (Default)") } else { format!("{percent}%") };
        if tick_button(ui, &label, "", now == percent, true).clicked() {
            ctx.set_zoom_factor(percent as f32 / 100.0);
            wavy_script::settings::set_app_int("ui", "scalePercent", i64::from(percent));
        }
    }
}

fn theme_menu(ui: &mut egui::Ui, s: &mut State) {
    let ctx = ui.ctx().clone();
    for look in theme::LOOKS {
        if tick_button(ui, look.name(), "", theme::look() == look, true).clicked() && theme::look() != look {
            theme::set_look(&ctx, look);
            wavy_script::settings::app_set("", "theme", &wavy_script::V::from(look.name()));
            s.status = format!("Theme: {}", look.name());
        }
    }
}

/// The panels the Window menu shows and hides, ticked while shown.
fn panel_toggles(ui: &mut egui::Ui, s: &mut State) {
    #[derive(Clone, Copy)]
    enum At {
        Drawer(&'static str),
        Dock(Tab),
    }
    const PANELS: [(&str, At); 14] = [
        ("Align", At::Drawer("align")),
        ("Audio", At::Drawer("audio")),
        ("Character", At::Drawer("character")),
        ("Effects & Presets", At::Drawer("effects")),
        ("Effect Setting", At::Dock(Tab::Controls)),
        ("Info", At::Drawer("info")),
        ("Preview", At::Dock(Tab::Preview)),
        ("Preview Controls", At::Drawer("preview_ctrl")),
        ("Project", At::Dock(Tab::Project)),
        ("Properties", At::Drawer("properties")),
        ("Sway", At::Drawer("sway")),
        ("Timeline / Graph", At::Dock(Tab::Timeline)),
        ("Tracker", At::Drawer("tracker")),
        ("Panels", At::Dock(Tab::Panels)),
    ];
    for (name, at) in PANELS {
        let shown = match at {
            At::Drawer(id) => s.drawers.is_out(id) || (s.open_tabs.contains(&Tab::Panels) && s.drawers.shown(id)),
            At::Dock(tab) => s.open_tabs.contains(&tab),
        };
        if tick_button(ui, name, "", shown, true).clicked() {
            match at {
                At::Drawer(id) if s.drawers.is_out(id) => s.window_asks.extend(crate::drawers::index(id).map(|k| WindowAsk::Close(Tab::Drawer(k as u8)))),
                At::Drawer(id) if shown => s.drawers.hide(id),
                At::Drawer(id) => crate::drawers::bring(s, id),
                At::Dock(tab) if shown => s.window_asks.push(WindowAsk::Close(tab)),
                At::Dock(tab) => s.window_asks.push(WindowAsk::Show(tab)),
            }
        }
    }
}

// ---- Drawing the menus ------------------------------------------------------------------

/// The room for ticks before the names of a menu that has any, so that every
/// name in it starts in one line.
const GUTTER: &str = "     ";

pub(crate) fn tick_button(ui: &mut egui::Ui, name: &str, keys: &str, ticked: bool, enabled: bool) -> egui::Response {
    let r = plain_button(ui, &format!("{GUTTER}{name}"), keys, enabled);
    if ticked && ui.is_rect_visible(r.rect) {
        let ink = if r.hovered() { ui.visuals().widgets.hovered.text_color() } else { ui.visuals().text_color() };
        ui.painter().text(egui::pos2(r.rect.left() + ui.spacing().button_padding.x + 1.0, r.rect.center().y), egui::Align2::LEFT_CENTER, "\u{2714}", egui::FontId::proportional(11.0), ink);
    }
    r
}

pub(crate) fn plain_button(ui: &mut egui::Ui, name: &str, keys: &str, enabled: bool) -> egui::Response {
    let mut button = egui::Button::new(name);
    // (A phone has no keys, nor the room to name them.)
    if !keys.is_empty() && !crate::touch::small::now() {
        button = button.shortcut_text(keys);
    }
    ui.add_enabled(enabled, button)
}

/// An entry of a right-click menu, "Name\tShortcut": the shortcut its command
/// has now at the right edge, as in the menus above. Whether it was picked.
pub(crate) fn item(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let text = crate::keymap::label(text);
    let (name, keys) = text.split_once('\t').unwrap_or((&text, ""));
    let picked = plain_button(ui, name, keys, enabled).clicked();
    if picked {
        ui.close();
    }
    picked
}

/// The keys as the person set them (Edit > Keyboard Shortcuts).
fn keys_of(name: &str, keys: &str) -> String {
    if keys.is_empty() {
        return crate::keymap::own_keys(name);
    }
    let labelled = crate::keymap::label(&format!("{name}\t{keys}"));
    labelled.split_once('\t').map_or_else(String::new, |(_, k)| k.to_string())
}

fn draw(ui: &mut egui::Ui, s: &mut State, entries: &[Entry]) {
    let ticks = entries.iter().any(|e| matches!(e, Entry::Tick(..)));
    let named_in = |name: &str| if ticks { format!("{GUTTER}{name}") } else { name.to_string() };
    for entry in entries {
        match *entry {
            Entry::Run(name, keys, run) => {
                if plain_button(ui, &named_in(name), &keys_of(name, keys), true).clicked() {
                    run(s);
                    ui.close();
                }
            }
            Entry::When(name, keys, on, run) => {
                let enabled = on(s);
                if plain_button(ui, &named_in(name), &keys_of(name, keys), enabled).clicked() {
                    run(s);
                    ui.close();
                }
            }
            Entry::Tick(name, keys, on, run) => {
                let ticked = on(s);
                if tick_button(ui, name, &keys_of(name, keys), ticked, true).clicked() {
                    run(s);
                    ui.close();
                }
            }
            Entry::Line => {
                ui.separator();
            }
            Entry::Menu(name, items) => {
                ui.menu_button(named_in(name), |ui| scrolled(ui, s, items));
            }
            Entry::Filled("", fill) => fill(ui, s),
            Entry::Filled(name, fill) => {
                ui.menu_button(named_in(name), |ui| {
                    menu_scroll(ui).show(ui, |ui| fill(ui, s));
                });
            }
        }
    }
}

fn screen_room(ui: &egui::Ui) -> f32 {
    (ui.ctx().content_rect().height() - 60.0).max(200.0)
}

/// A menu as long as the window has room for, scrolled past that. Its floor as
/// well as its ceiling: a new popup is offered 400 points, and a longer menu
/// stayed cut off at them.
pub(crate) fn menu_scroll(ui: &egui::Ui) -> egui::ScrollArea {
    let room = screen_room(ui);
    egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room)
}

fn scrolled(ui: &mut egui::Ui, s: &mut State, items: &[Entry]) {
    ui.set_min_width(240.0);
    menu_scroll(ui).show(ui, |ui| draw(ui, s, items));
}

/// What `--menu <path>` asks to see of the menu `name`: its entries, or a
/// submenu's.
fn shown_open(name: &str) -> Option<&'static [Entry]> {
    static ASKED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let path = ASKED.get_or_init(|| wavy_core::place::texts().into_iter().skip_while(|a| a != "--menu").nth(1)).as_ref()?;
    let mut parts = path.split('/');
    if parts.next() != Some(name) {
        return None;
    }
    let mut shown = MENUS.iter().find(|m| m.0 == name)?.1;
    for part in parts {
        shown = shown.iter().find_map(|e| match *e {
            Menu(n, inner) if n == part => Some(inner),
            _ => None,
        })?;
    }
    Some(shown)
}

/// The menu bar.
pub fn bar(ui: &mut egui::Ui, s: &mut State) {
    egui::MenuBar::new().ui(ui, |ui| {
        // Qt's menu bar spaces its names further apart.
        ui.spacing_mut().button_padding.x = 10.0;
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(5.0);
        for (name, items) in MENUS {
            let r = ui.menu_button(name, |ui| scrolled(ui, s, shown_open(name).unwrap_or(items)));
            // `--menu Layer/Time`: held open for a screenshot.
            if shown_open(name).is_some() {
                egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r.response));
            }
        }
        if crate::scripts::has_commands(s) {
            ui.menu_button("Scripts", |ui| crate::scripts::commands_menu(ui, s));
        }
    });
}

// ---- Every command by its path --------------------------------------------------------

fn walk(path: &str, entries: &'static [Entry], out: &mut Vec<(String, Entry)>) {
    for &entry in entries {
        match entry {
            Entry::Run(name, ..) | Entry::When(name, ..) | Entry::Tick(name, ..) => out.push((format!("{path}/{name}"), entry)),
            Entry::Menu(name, items) => walk(&format!("{path}/{name}"), items, out),
            _ => {}
        }
    }
}

/// "File/Save Project", "Layer/Time/Time Stretch..." and so on.
pub fn commands() -> Vec<(String, Entry)> {
    let mut out = Vec::new();
    for (name, items) in MENUS {
        walk(name, items, &mut out);
    }
    out
}

pub fn menu_paths() -> Vec<String> {
    commands().into_iter().map(|c| c.0).collect()
}

/// menuText: an item's text as a script names it -- no '&', no "...".
fn menu_text(t: &str) -> String {
    let t = t.replace('&', "");
    let t = t.trim();
    let t = t.strip_suffix("...").or_else(|| t.strip_suffix('\u{2026}')).unwrap_or(t);
    t.trim().to_lowercase()
}

fn normal(path: &str) -> String {
    // "Title / Action Safe" holds a " / " of its own: only a bare '/' parts a path.
    path.replace(" / ", " \u{2215} ").split('/').filter(|p| !p.trim().is_empty()).map(menu_text).collect::<Vec<_>>().join("/")
}

/// A menu item by its whole path, or by its own name when only one item has
/// it: None when there is none, else whether it can be done now -- and, with
/// `run`, done.
pub fn menu_command(s: &mut State, path: &str, run: bool) -> Option<bool> {
    let path = crate::menunames::OLD_NAMES.iter().find(|(old, _)| normal(old) == normal(path)).map_or(path, |(_, new)| *new);
    let wanted = normal(path);
    let all = commands();
    let found = all.iter().find(|(p, _)| normal(p) == wanted).or_else(|| moved(&all, &wanted)).or_else(|| {
        let same: Vec<&(String, Entry)> = all.iter().filter(|(p, _)| normal(p).rsplit('/').next() == Some(wanted.as_str())).collect();
        (same.len() == 1).then(|| same[0])
    })?;
    let (enabled, f): (bool, Do) = match found.1 {
        Entry::Run(_, _, f) | Entry::Tick(_, _, _, f) => (true, f),
        Entry::When(_, _, on, f) => (on(s), f),
        _ => return None,
    };
    if run && enabled {
        f(s);
    }
    Some(enabled)
}

/// An item named by a path it had before the menus were laid out anew
/// ("Layer/Add Text Layer", now "Layer/New/Add Text Layer"): the one of that
/// name in the same menu, where only one there has it, or else in any (Tools
/// went into Effect, Edit and File). `wanted` is normal().
fn moved<'a>(all: &'a [(String, Entry)], wanted: &str) -> Option<&'a (String, Entry)> {
    let (menu, name) = (wanted.split('/').next()?, wanted.rsplit('/').next()?);
    if menu == name {
        return None;
    }
    let named = |within: Option<&str>| {
        let mut same = all.iter().filter(|(p, _)| {
            let p = normal(p);
            within.is_none_or(|menu| p.split('/').next() == Some(menu)) && p.rsplit('/').next() == Some(name)
        });
        same.next().filter(|_| same.next().is_none())
    };
    named(Some(menu)).or_else(|| named(None))
}

// ---- Shortcuts --------------------------------------------------------------------------

/// The shortcuts of the menus, the most modifiers first (egui takes Ctrl+S
/// for Ctrl+Shift+S too).
fn bound() -> &'static [(Modifiers, Key, Entry)] {
    static BOUND: std::sync::OnceLock<Vec<(Modifiers, Key, Entry)>> = std::sync::OnceLock::new();
    BOUND.get_or_init(|| {
        let mut out = Vec::new();
        for (_, entry) in commands() {
            let keys = match entry {
                Entry::Run(_, k, _) | Entry::When(_, k, _, _) | Entry::Tick(_, k, _, _) => k,
                _ => "",
            };
            let Some((ctrl, alt, shift, key)) = crate::keymap::chord_of(keys) else { continue };
            let mut m = Modifiers::NONE;
            if ctrl {
                m = m | Modifiers::COMMAND;
            }
            if alt {
                m = m | Modifiers::ALT;
            }
            if shift {
                m = m | Modifiers::SHIFT;
            }
            out.push((m, key, entry));
        }
        // Keys that do a menu's command but are not its own.
        let extra = |s: &str| commands().into_iter().find(|(p, _)| p == s).map(|c| c.1);
        for (m, key, path) in [(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z, "Edit/Redo"), (Modifiers::NONE, Key::Backspace, "Edit/Delete"), (Modifiers::NONE, Key::F2, "Edit/Deselect All"), (Modifiers::COMMAND | Modifiers::SHIFT, Key::Num8, "Layer/Layer Markers/Add Layer Marker"),
            // Qt's second shortcuts; Shift with [ ] and = types { } and +.
            (Modifiers::COMMAND | Modifiers::SHIFT, Key::C, "Layer/Group/Pre-compose / Group Layers\u{2026}"),
            (Modifiers::COMMAND | Modifiers::SHIFT, Key::CloseCurlyBracket, "Layer/Arrange/Bring to Front"),
            (Modifiers::COMMAND | Modifiers::SHIFT, Key::OpenCurlyBracket, "Layer/Arrange/Send to Back"),
            (Modifiers::ALT | Modifiers::SHIFT, Key::Plus, "Animation/Add Expression\u{2026}")] {
            if let Some(entry) = extra(path) {
                out.push((m, key, entry));
            }
        }
        out.sort_by_key(|(m, _, _)| std::cmp::Reverse(u8::from(m.command) + u8::from(m.alt) + u8::from(m.shift)));
        out
    })
}

/// The menus' keys pressed this pass. While a field has the keyboard, only
/// the keys with Ctrl that no field uses.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    let typing = ctx.egui_wants_keyboard_input();
    // Ctrl+C, X and V come as clipboard events rather than keys.
    if !typing {
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Copy => s.copy(),
                egui::Event::Cut => s.cut(),
                egui::Event::Paste(_) | egui::Event::PasteImage(_) => s.paste(),
                egui::Event::Text(t) if t == "*" => s.add_marker(),
                _ => {}
            }
        }
    }
    // The commands the person gave a shortcut that had none, before the rest.
    for command in crate::keymap::own_pressed(ctx, typing) {
        if let Some(effect) = command.strip_prefix(crate::keymap::EFFECT) {
            crate::effects::put_from_list(s, effect);
        } else if let Some(preset) = command.strip_prefix(crate::keymap::PRESET) {
            crate::presets::apply_kept(s, preset);
        } else {
            menu_command(s, &command, true);
        }
    }
    let mut due = Vec::new();
    for (m, key, entry) in bound() {
        if typing {
            let field_uses = !m.command || matches!(key, Key::A | Key::Z | Key::Y | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight);
            if field_uses {
                continue;
            }
        }
        if ctx.input_mut(|i| crate::keymap::pressed(i, *m, *key)) {
            due.push(*entry);
        }
    }
    for entry in due {
        match entry {
            Entry::Run(_, _, f) | Entry::Tick(_, _, _, f) => f(s),
            Entry::When(_, _, on, f) => {
                if on(s) {
                    f(s);
                }
            }
            _ => {}
        }
    }
}

// ---- Find a Command ---------------------------------------------------------------------

/// Help > Find a Command, open: what was typed, the row picked, and every
/// command and effect as the menus held them when it opened.
#[derive(Default)]
pub struct Palette {
    pub text: String,
    pub at: usize,
    typed: String,
    listed: bool,
    all: Vec<Found>,
}

/// One thing Find a Command can run: a menu command, or an effect put on the
/// selected layer.
#[derive(Clone)]
pub(crate) struct Found {
    pub name: String,
    /// The menus it is under, or "Effect" and its category.
    pub at: String,
    /// What it is called in After Effects, where that is another name.
    also: String,
    keys: String,
    run: Option<Do>,
    effect: String,
    pub enabled: bool,
    pub checked: bool,
}

impl Found {
    fn key(&self) -> String {
        format!("{} / {}", self.at, self.name)
    }
}

const ARROW: &str = " \u{203A} ";
const ROW: f32 = 18.0;

/// Every command the menus hold, as they would show it now, and every effect
/// in the Effects panel (Editor::commandList).
pub(crate) fn command_list(s: &mut State) -> Vec<Found> {
    fn walk(s: &mut State, at: &str, entries: &[Entry], out: &mut Vec<Found>) {
        for entry in entries {
            let (name, keys, run, enabled, checked) = match *entry {
                Entry::Run(name, keys, run) => (name, keys, Some(run), true, false),
                Entry::When(name, keys, on, run) => (name, keys, Some(run), on(s), false),
                Entry::Tick(name, keys, on, run) => (name, keys, Some(run), true, on(s)),
                Entry::Menu(name, items) => {
                    walk(s, &format!("{at}{ARROW}{name}"), items, out);
                    continue;
                }
                _ => continue,
            };
            if name.starts_with("Find a Command") {
                continue;
            }
            out.push(Found { name: name.to_string(), at: at.to_string(), also: crate::menunames::also_called(name).to_string(), keys: keys_of(name, keys), run, effect: String::new(), enabled, checked });
        }
    }
    let mut out = Vec::new();
    for (name, entries) in MENUS {
        walk(s, name, entries, &mut out);
    }
    let chosen = s.chosen.is_some_and(|i| i < s.scene.layers.len());
    for (category, effects) in crate::effects::browser_categories() {
        for (label, id) in effects {
            let also = crate::effects::also_called(&label, &id).join(", ");
            out.push(Found { name: label, at: format!("Effect{ARROW}{category}"), also, keys: crate::keymap::keys_for(&format!("{}{id}", crate::keymap::EFFECT)), run: None, effect: id, enabled: chosen, checked: false });
        }
    }
    out
}

/// What was typed, word by word, each anywhere in a command's name or where it
/// is. First the commands whose name begins with all of it, then those with a
/// word beginning as it does, then those with every word in the name, then the
/// rest; among equals, the ones run lately first, and the ones that cannot be
/// used now last (Editor::findCommands). Their places in `all`.
pub(crate) fn find_commands(all: &[Found], typed: &str, recent: &[String]) -> Vec<usize> {
    let folded = |t: &str| t.replace('\u{2026}', "").replace("...", "").to_lowercase();
    let wanted = folded(typed).split_whitespace().collect::<Vec<_>>().join(" ");
    let words: Vec<&str> = wanted.split(' ').filter(|w| !w.is_empty()).collect();
    let mut ranked = Vec::new();
    for (i, c) in all.iter().enumerate() {
        let mut rank = 0;
        if !words.is_empty() {
            let (name, at) = (folded(&c.name), folded(&c.at));
            let also = folded(&c.also);
            if !words.iter().all(|w| name.contains(w) || at.contains(w) || also.contains(w)) {
                continue;
            }
            let in_name = words.iter().all(|w| name.contains(w));
            rank = if name.starts_with(&wanted) {
                0
            } else if in_name && (name.starts_with(words[0]) || name.contains(&format!(" {}", words[0]))) {
                1
            } else if in_name || also.split(", ").any(|a| a.starts_with(&wanted)) {
                2
            } else {
                3
            };
        }
        let lately = recent.iter().position(|k| *k == c.key()).unwrap_or(1000);
        ranked.push((rank * 2 + usize::from(!c.enabled), lately, i));
    }
    ranked.sort_by_key(|&(rank, lately, _)| (rank, lately));
    ranked.into_iter().map(|r| r.2).collect()
}

/// The last commands run from it, newest first.
pub(crate) fn recent_commands() -> Vec<String> {
    use wavy_script::V;
    match wavy_script::settings::app_get("commands", "recent") {
        V::List(items) => items.iter().map(V::string).filter(|p| !p.is_empty()).collect(),
        V::Str(t) => vec![t.to_string()].into_iter().filter(|p| !p.is_empty() && !p.starts_with("@Invalid")).collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn run_command(s: &mut State, c: &Found) {
    use wavy_script::V;
    let effect = !c.effect.is_empty();
    let usable = if effect { s.chosen.is_some_and(|i| i < s.scene.layers.len()) } else { c.enabled && c.run.is_some() };
    if !usable {
        s.status = if effect { format!("Select a layer to put {} on.", c.name) } else { format!("{} cannot be used now.", c.name) };
        return;
    }
    // Noted first: a command may close or make again what holds it.
    let key = c.key();
    let mut recent = recent_commands();
    recent.retain(|k| *k != key);
    recent.insert(0, key);
    recent.truncate(8);
    if !cfg!(test) {
        wavy_script::settings::app_set("commands", "recent", &V::List(recent.into_iter().map(V::from).collect()));
    }
    match c.run {
        Some(run) if !effect => run(s),
        _ => {
            crate::effects::put_from_list(s, &c.effect);
        }
    }
}

/// Help > Find a Command: the field, the commands it finds under it, and how
/// many there are. The arrows and Page keys walk the list, Enter runs the one
/// picked, Escape or a press outside closes it.
pub fn palette_window(ctx: &egui::Context, s: &mut State) {
    let Some(mut palette) = s.palette.take() else { return };
    if !palette.listed {
        palette.all = command_list(s);
        palette.listed = true;
    }
    if palette.text != palette.typed {
        palette.typed = palette.text.clone();
        palette.at = 0;
    }
    let found = find_commands(&palette.all, &palette.text, &recent_commands());
    let shown = found.len().min(400);
    let screen = ctx.content_rect();
    let wide = (screen.width() * 0.55).clamp(440.0, 760.0);
    let tall = (screen.height() * 0.5).clamp(260.0, 460.0);
    let (up, down, page_up, page_down, enter, escape) = ctx.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::PageUp), i.key_pressed(Key::PageDown), i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let moved = shown > 0 && (up || down || page_up || page_down);
    if moved {
        let page = (((tall - 60.0) / ROW) as usize).saturating_sub(1).max(1);
        palette.at = if down {
            if palette.at + 1 >= shown { 0 } else { palette.at + 1 }
        } else if up {
            if palette.at == 0 { shown - 1 } else { palette.at - 1 }
        } else if page_down {
            (palette.at + page).min(shown - 1)
        } else {
            palette.at.saturating_sub(page)
        };
    }
    palette.at = palette.at.min(shown.saturating_sub(1));
    let mut chosen = None;
    let window = egui::Window::new("Find a Command").title_bar(false).resizable(false).collapsible(false).fixed_size([wide - 14.0, tall - 14.0]).anchor(egui::Align2::CENTER_TOP, [0.0, 60.0]);
    let response = window.show_modal(ctx, |ui| {
        let field = ui.add(egui::TextEdit::singleline(&mut palette.text).hint_text("Type a command or an effect").desired_width(f32::INFINITY));
        field.request_focus();
        let font = egui::FontId::proportional(12.0);
        let width_of = |ui: &egui::Ui, text: &str| ui.painter().layout_no_wrap(text.to_string(), font.clone(), theme::TEXT()).size().x;
        let keys_of_row = |c: &Found| match (c.checked, c.keys.is_empty()) {
            (false, _) => c.keys.clone(),
            (true, true) => "\u{2713}".to_string(),
            (true, false) => format!("\u{2713}  {}", c.keys),
        };
        let words: Vec<String> = palette.text.to_lowercase().split_whitespace().map(String::from).collect();
        let rows: Vec<&Found> = found.iter().take(400).map(|&i| &palette.all[i]).collect();
        let keys_wide = rows.iter().map(|c| width_of(ui, &keys_of_row(c))).fold(0.0, f32::max);
        egui::ScrollArea::vertical().auto_shrink(false).max_height(tall - 66.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (row, c) in rows.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::click());
                if row == palette.at {
                    ui.painter().rect_filled(rect, 2.0, theme::HIGHLIGHT());
                    if moved {
                        response.scroll_to_me(None);
                    }
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 2.0, theme::ALTERNATE());
                }
                let ink = |quiet: bool| if row == palette.at { Color32::WHITE } else if quiet { theme::QUIET() } else { theme::TEXT() };
                let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                let keys_at = rect.right() - 6.0 - keys_wide;
                painter.text(egui::pos2(keys_at - 12.0, rect.center().y), egui::Align2::RIGHT_CENTER, &c.at, font.clone(), ink(true));
                painter.text(egui::pos2(keys_at, rect.center().y), egui::Align2::LEFT_CENTER, keys_of_row(c), font.clone(), ink(false));
                let room = keys_at - 24.0 - width_of(ui, &c.at) - rect.left();
                painter.with_clip_rect(egui::Rect::from_min_size(rect.min, egui::vec2(room.max(0.0), rect.height()))).text(egui::pos2(rect.left() + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, &c.name, font.clone(), ink(!c.enabled));
                // Found by its name in After Effects: that name after its own.
                if !c.also.is_empty() && !words.is_empty() && !words.iter().all(|w| c.name.to_lowercase().contains(w.as_str())) {
                    let after = rect.left() + 6.0 + width_of(ui, &c.name) + 8.0;
                    painter.with_clip_rect(egui::Rect::from_min_size(rect.min, egui::vec2(room.max(0.0), rect.height()))).text(egui::pos2(after, rect.center().y), egui::Align2::LEFT_CENTER, format!("({})", c.also), font.clone(), ink(true));
                }
                if response.clicked() {
                    chosen = Some(found[row]);
                }
            }
        });
        ui.label(RichText::new(format!("{} commands and effects. Enter runs the one picked, Esc closes.", palette.all.len())).size(11.0).color(theme::QUIET()));
    });
    if enter {
        chosen = found.get(palette.at).copied();
    }
    let outside = response.is_some_and(|r| ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.response.rect.contains(p))));
    if let Some(i) = chosen {
        let c = palette.all[i].clone();
        run_command(s, &c);
    } else if !escape && !outside {
        s.palette = Some(palette);
    }
}

// ---- Find and Replace Text --------------------------------------------------------------

/// Edit > Find and Replace Text, while open.
#[derive(Default)]
pub struct Finder {
    pub find: String,
    pub replace: String,
    pub match_case: bool,
    pub whole_words: bool,
}

/// Edit > Find and Replace Text: over the selected text layers, or with nothing
/// selected every one. Not while words are typed in the viewer.
pub fn find_and_replace(s: &mut State) {
    if s.viewer.typing.is_some() {
        return;
    }
    if crate::layertools::text_command_targets(s).is_empty() {
        let none = s.chosen.is_none() && s.picked.is_empty();
        s.status = if none { "There is no text layer to look through." } else { "None of the selected layers is a text layer." }.into();
        return;
    }
    s.finder = Some(Finder::default());
}

pub fn finder_window(ctx: &egui::Context, s: &mut State) {
    let Some(mut finder) = s.finder.take() else { return };
    let targets = crate::layertools::text_command_targets(s);
    let over = if s.chosen.is_none() && s.picked.is_empty() {
        "Every text layer of the Main: none is selected.".to_string()
    } else {
        format!("The {} selected text layer{}.", targets.len(), if targets.len() == 1 { "" } else { "s" })
    };
    let mut open = true;
    let shown = egui::Window::new("Find and Replace Text").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.label(over);
        egui::Grid::new("find text").num_columns(2).show(ui, |ui| {
            ui.label("Find");
            let find = ui.add(egui::TextEdit::singleline(&mut finder.find).hint_text("words the texts say"));
            crate::modal::first_text(ui, &find, &finder.find);
            ui.end_row();
            ui.label("Replace with");
            ui.text_edit_singleline(&mut finder.replace);
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut finder.match_case, "Match case");
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut finder.whole_words, "Whole words only");
            ui.end_row();
        });
        crate::modal::ok_cancel(ui, "Replace All")
    });
    match shown.and_then(|w| w.inner).flatten() {
        Some(true) if !finder.find.is_empty() => find_replace(s, &targets, &finder),
        Some(_) => {}
        None if open => s.finder = Some(finder),
        None => {}
    }
}

/// `find` put another way in what the text layers `targets` say, in one step to
/// undo. A locked layer, and one whose words a Source Text expression works
/// out, is passed over; a name that follows the words follows them still.
fn find_replace(s: &mut State, targets: &[usize], finder: &Finder) {
    let find: Vec<char> = finder.find.chars().collect();
    let changes: Vec<(usize, Vec<(usize, usize)>)> = targets
        .iter()
        .filter_map(|&i| {
            let l = &s.scene.layers[i];
            if l.locked || wavy_core::project::frame::text_expression(l).is_some() {
                return None;
            }
            let text: Vec<char> = l.text.to_str().chars().collect();
            let runs = found(&text, &find, finder.match_case, finder.whole_words);
            (!runs.is_empty()).then_some((i, runs))
        })
        .collect();
    if changes.is_empty() {
        s.status = format!("\"{}\" is not in {}.", finder.find, if targets.len() == 1 { "that text layer" } else { "the text layers" });
        return;
    }
    let (made, layers) = (changes.iter().map(|c| c.1.len()).sum::<usize>(), changes.len());
    s.change(|scene| {
        for (i, runs) in changes {
            let l = std::sync::Arc::make_mut(&mut scene.layers[i]);
            crate::richtext::replace_runs(l, &runs, &finder.replace);
            edit::follow_text_name(l);
        }
    });
    s.status = format!("{made} replaced in {layers} text layer{}. Undo puts the words back.", if layers == 1 { "" } else { "s" });
}

/// Where `find` is in `text`, as runs of its letters, left to right and not
/// overlapping: the case minded or not; whole words only (no letter, number or
/// underscore just outside, in any script) or anywhere.
fn found(text: &[char], find: &[char], match_case: bool, whole_words: bool) -> Vec<(usize, usize)> {
    let same = |a: char, b: char| a == b || (!match_case && (a.to_lowercase().eq(b.to_lowercase()) || a.to_uppercase().eq(b.to_uppercase())));
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let mut out = Vec::new();
    let mut at = 0;
    while !find.is_empty() && at + find.len() <= text.len() {
        let end = at + find.len();
        let hit = text[at..end].iter().zip(find).all(|(&a, &b)| same(a, b));
        if hit && !(whole_words && (text[..at].last().is_some_and(word) || text.get(end).is_some_and(word))) {
            out.push((at, end));
            at = end;
        } else {
            at += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_one_path() {
        let paths = menu_paths();
        let mut seen = std::collections::HashSet::new();
        for p in &paths {
            assert!(seen.insert(p.clone()), "{p} twice");
        }
        assert!(paths.iter().any(|p| p == "File/Save Project"));
        assert!(paths.iter().any(|p| p == "Layer/Time/Time Stretch\u{2026}"));
    }

    #[test]
    fn old_names_still_run() {
        let mut s = State::for_tests();
        assert_eq!(menu_command(&mut s, "File/Save As", false), Some(true));
        assert_eq!(menu_command(&mut s, "Layer/New/Text Layer", true), Some(true));
        assert_eq!(s.scene.layers.len(), 1);
        assert_eq!(menu_command(&mut s, "Edit/Undo", false), Some(true));
        assert_eq!(menu_command(&mut s, "View/Title / Action Safe", true), Some(true));
        assert!(s.viewer.shows.safe);
    }

    /// Every menu fits on a screen: at most 30 items at its top (the lines
    /// between them aside), the rest in submenus -- the Layer menu had 107 --
    /// each of these as well.
    #[test]
    fn menus_are_short_enough_to_read() {
        fn rows(entries: &[Entry]) -> usize {
            entries.iter().map(|e| match e {
                Entry::Line => 0,
                // (The Effects list's categories: fifteen, OpenFX, and one more.)
                Entry::Filled("", _) => 17,
                _ => 1,
            }).sum()
        }
        fn each(path: &str, entries: &[Entry], out: &mut Vec<(String, usize)>) {
            out.push((path.to_string(), rows(entries)));
            for e in entries {
                if let Entry::Menu(name, inner) = e {
                    each(&format!("{path}/{name}"), inner, out);
                }
            }
        }
        let mut all = Vec::new();
        for (name, entries) in MENUS {
            each(name, entries, &mut all);
        }
        // The menu bar's own no longer than 24.
        let long: Vec<&(String, usize)> = all.iter().filter(|(path, n)| *n > if path.contains('/') { 30 } else { 24 }).collect();
        assert!(long.is_empty(), "too long: {long:?}");
    }

    /// A command that opens a dialog ends in dots, all written alike, and a
    /// name begins every word that matters with a capital.
    #[test]
    fn names_are_written_alike() {
        for path in menu_paths() {
            let name = path.rsplit('/').next().unwrap_or_default().trim();
            assert!(!name.ends_with("..."), "{path}: \u{2026}, not three dots");
            if ["lowercase", "Sentence case"].contains(&name) {
                continue;
            }
            for word in name.split(' ') {
                let small = ["a", "an", "and", "as", "at", "by", "for", "from", "in", "into", "of", "on", "or", "out", "onto", "the", "through", "to", "up", "with", "ones"].contains(&word);
                let begins = word.chars().find(|c| c.is_alphabetic());
                assert!(small || begins.is_none_or(char::is_uppercase) || word.starts_with(|c: char| c == '(' || c.is_ascii_digit()), "{path}: {word}");
            }
        }
    }

    /// Where a text of the program says a command is ("Layer > New > Add
    /// Camera"), it is.
    #[test]
    fn what_the_texts_say_of_the_menus_is_so() {
        // (The rest of the texts name entries filled as they open.)
        fn known(entries: &[Entry], rest: &str) -> bool {
            entries.iter().any(|e| {
                let (name, inner): (&str, Option<&[Entry]>) = match *e {
                    Entry::Run(n, ..) | Entry::When(n, ..) | Entry::Tick(n, ..) => (n, None),
                    Entry::Menu(n, inner) => (n, Some(inner)),
                    Entry::Filled(n, _) if !n.is_empty() => (n, None),
                    _ => return false,
                };
                let bare = name.trim_end_matches(['\u{2026}', '.']).split(" / ").next().unwrap_or(name);
                let Some(after) = rest.strip_prefix(bare) else { return false };
                match (inner, after.strip_prefix(" > ")) {
                    (Some(inner), Some(after)) => known(inner, after),
                    _ => true,
                }
            })
        }
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut wrong = Vec::new();
        for file in std::fs::read_dir(folder).expect("the sources").flatten() {
            let Ok(text) = std::fs::read_to_string(file.path()) else { continue };
            for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                for (menu, entries) in MENUS {
                    let place = format!("{menu} > ");
                    for (at, _) in line.match_indices(&place) {
                        let word_before = line[..at].chars().next_back().is_some_and(char::is_alphanumeric) || line[..at].ends_with("> ") || line[..at].ends_with("3D ");
                        let rest = &line[at + place.len()..];
                        if !word_before && rest.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit()) && !known(entries, rest) {
                            wrong.push(format!("{}: {place}{}", file.file_name().to_string_lossy(), rest.chars().take(40).collect::<String>()));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Find a Command finds what After Effects calls otherwise, and every
    /// name in that list is a command's.
    #[test]
    fn commands_are_found_by_after_effects_names() {
        let mut s = State::for_tests();
        let all = command_list(&mut s);
        let first = |typed: &str| find_commands(&all, typed, &[]).first().map(|&i| all[i].name.clone()).unwrap_or_default();
        assert_eq!(first("adjustment layer"), "Add Effect Layer");
        assert_eq!(first("null object"), "Add Empty");
        assert_eq!(first("purge"), "Clear Cache");
        assert_eq!(first("collect files"), "Pack Project\u{2026}");
        let names: Vec<&str> = all.iter().map(|c| c.name.trim_end_matches(['\u{2026}', '.'])).collect();
        for (ours, _) in crate::menunames::AFTER_EFFECTS {
            assert!(names.contains(ours), "{ours}");
        }
    }

    /// A command named by the path it had before the menus were put in
    /// submenus is still found, and run: scripts and old notes name them so.
    #[test]
    fn commands_are_found_by_their_old_places() {
        let mut s = State::for_tests();
        for old in ["File/New", "Edit/Delete selection", "Edit/Split layer at playhead", "Edit/Keyframes/Reverse Keyframes", "Edit/Stretch / Shrink Keyframes", "Main/Settings", "Layer/Add Expression",
                    "Layer/Set Keyframe/Position", "Tools/Effects/Remove All Effects", "Tools/Run Python tool\u{2026}", "Tools/Cache folder...", "Animation/Track Motion", "File/Save Frame As", "Main/Hear Sound While Scrubbing", "Layer/Add Text Layer", "Layer/Lock Layer", "Layer/Split Text into Words", "Layer/Go to Layer In-Point", "Edit/Copy Frame", "Edit/Reverse Keyframes",
                    "Main/Play Range Start", "Main/Next Marker", "View/Show Rulers", "View/Snap to Grid"] {
            assert!(menu_command(&mut s, old, false).is_some(), "{old}");
        }
        assert_eq!(menu_command(&mut s, "Layer/Add Text Layer", true), Some(true));
        assert!(s.scene.layers.iter().any(|l| l.kind == "text"), "and run");
    }

    #[test]
    fn qts_second_shortcuts_are_bound() {
        for key in [Key::C, Key::CloseCurlyBracket, Key::OpenCurlyBracket] {
            assert!(bound().iter().any(|(m, k, _)| *k == key && m.command && m.shift), "{key:?}");
        }
        assert!(bound().iter().any(|(m, k, _)| *k == Key::Plus && m.alt && m.shift));
    }

    #[test]
    fn find_minds_case_and_whole_words() {
        let t: Vec<char> = "Love loves love_ Love".chars().collect();
        let love: Vec<char> = "love".chars().collect();
        assert_eq!(found(&t, &love, false, false), [(0, 4), (5, 9), (11, 15), (17, 21)]);
        assert_eq!(found(&t, &love, true, false), [(5, 9), (11, 15)]);
        assert_eq!(found(&t, &love, false, true), [(0, 4), (17, 21)]);
    }
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    /// Find a Command as the Qt program ranks it: a name beginning with what
    /// was typed first, a menu's words counting, effects under their kind.
    #[test]
    fn find_a_command_finds_menus_and_effects() {
        let mut s = State::for_tests();
        let all = command_list(&mut s);
        let first = |typed: &str| find_commands(&all, typed, &[]).first().map(|&i| format!("{}/{}", all[i].at, all[i].name));
        assert_eq!(first("save as"), Some("File \u{203a} Save As/Save Project As\u{2026}".to_string()));
        assert_eq!(first("show channel green"), Some("View \u{203a} Show Channel/Green".to_string()));
        assert_eq!(first("reload footage"), Some("File \u{203a} Footage/Reload Footage".to_string()));
        assert_eq!(first("zzqx nothing like it"), None);
        let glow = find_commands(&all, "glow", &[]);
        let glow = glow.iter().map(|&i| &all[i]).find(|c| c.name == "Glow").expect("an effect");
        assert_eq!((glow.at.as_str(), glow.enabled), ("Effect \u{203a} Stylize", false));
        // Among equals, one run lately comes first.
        let reload = find_commands(&all, "reload", &[]);
        let lately = all[reload[reload.len() - 1]].key();
        let again = find_commands(&all, "reload", std::slice::from_ref(&lately));
        assert!(again.iter().position(|&i| all[i].key() == lately) < reload.iter().position(|&i| all[i].key() == lately) || reload.len() < 2);
    }
}
