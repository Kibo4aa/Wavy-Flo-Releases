//! What else a menu command is called: the names it had here before (scripts
//! and old notes use them), and After Effects' names, for Find a Command.

/// Commands since renamed, by the path they had: what it is now. (One only
/// moved to another menu needs no line: menus::moved finds it by its name.)
pub(crate) const OLD_NAMES: [(&str, &str); 21] = [
    ("File/New", "File/New Project"),
    ("File/New Main", "File/New Project"),
    ("File/Save", "File/Save Project"),
    ("File/Save As", "File/Save As/Save Project As"),
    ("File/Import", "File/Import Image / Video"),
    ("Edit/Cut Layer(s)", "Edit/Cut"),
    ("Edit/Copy Layer(s)", "Edit/Copy"),
    ("Edit/Duplicate Layer(s)", "Edit/Duplicate"),
    ("Edit/Duplicate layer", "Edit/Duplicate"),
    ("Edit/Delete selection", "Edit/Delete"),
    ("Edit/Select All Layers", "Edit/Select All"),
    ("Edit/Reverse Keyframes", "Animation/Keyframe Assistant/Time-Reverse Keyframes"),
    ("Edit/Keyframes/Reverse Keyframes", "Animation/Keyframe Assistant/Time-Reverse Keyframes"),
    ("Main/Settings", "Main/Main Settings"),
    ("View/Onion Skin Options", "View/Onion Skin"),
    ("Main/Show Layer Controls", "View/Layer Outline and Handles"),
    ("Main/Title/Action Safe", "View/Title / Action Safe"),
    ("Layer/New/Text Layer", "Layer/New/Add Text Layer"),
    ("Layer/New/Fill Layer", "Layer/New/Add Fill Layer"),
    ("Layer/New/Effect Layer", "Layer/New/Add Effect Layer"),
    ("Layer/New/Adjustment Layer", "Layer/New/Add Effect Layer"),
];

/// After Effects' names for what is called otherwise here, by the command's
/// own name, without its dots.
pub(crate) const AFTER_EFFECTS: &[(&str, &str)] = &[
    ("Add Effect Layer", "Adjustment Layer"),
    ("Add Fill Layer", "Solid"),
    ("Add Empty", "Null Object"),
    ("Parent to New Empty", "Parent to New Null"),
    ("Main Settings", "Composition Settings"),
    ("Pre-compose / Group Layers", "Precomp, Nest"),
    ("Play Range Start", "Work Area Start"),
    ("Play Range End", "Work Area End"),
    ("Play Range to Selected Layers", "Work Area to Selected Layers"),
    ("Lift Play Range", "Lift Work Area"),
    ("Extract Play Range", "Extract Work Area"),
    ("Trim Main to Play Range", "Trim Comp to Work Area"),
    ("Crop Main to Region of Interest", "Crop Comp to Region of Interest"),
    ("Fit to Main", "Fit to Comp"),
    ("Fit to Main Width", "Fit to Comp Width"),
    ("Fit to Main Height", "Fit to Comp Height"),
    ("Clear Cache", "Purge All Memory & Disk Cache"),
    ("Pack Project", "Collect Files"),
    ("Footage Settings", "Interpret Footage"),
    ("Merge Duplicate Items", "Consolidate All Footage"),
    ("Remove Unused Items", "Remove Unused Footage"),
    ("Tuck Layer", "Shy Layer"),
    ("Hide Tucked Layers", "Hide Shy Layers"),
    ("Reference Layer", "Guide Layer"),
    ("Hide Other Layers", "Solo"),
    ("Layer Outline and Handles", "Show Layer Controls"),
    ("Speed Ramp", "Time Warp, Time Remap"),
    ("Pixel Art", "Quality, Nearest Neighbor, Draft"),
    ("Smooth", "Quality, Bilinear, Best"),
    ("Frame Mix", "Frame Blending"),
    ("Trace Outline", "Auto-trace"),
    ("Audio to Keyframes", "Convert Audio to Keyframes"),
    ("Reveal Modified Properties", "Reveal Properties with Animation"),
    ("Source Text Expression", "Source Text"),
    ("Add Counter", "Numbers, Timecode"),
    ("Effect Setting", "Effect Controls"),
    ("Quick Effects", "Quick Apply, FX Console"),
    ("Solve Camera", "3D Camera Tracker"),
    ("Track Surface Forward", "Mocha, Planar Tracker"),
    ("Cut Subject at Playhead", "Roto Brush, Rotoscope"),
    ("Drop with Physics", "Newton"),
    ("Record Motion", "Motion Sketch"),
    ("Create Instance", "Master Properties, Essential Properties"),
    ("Follow a Path", "Motion Path from Mask"),
    ("Repeat Layers", "Repeater, Duplicate Layers"),
    ("Graph Editor Speed Graph", "Speed Graph"),
    ("Take Snapshot", "Snapshot"),
    ("Snapshot Gallery", "Compare Snapshots, Show Snapshots"),
    ("Script Console", "Expression Console, ExtendScript"),
];

/// After Effects' name for a command, "" where it is the same.
pub(crate) fn also_called(name: &str) -> &'static str {
    let plain = name.trim_end_matches(['\u{2026}', '.']);
    AFTER_EFFECTS.iter().find(|(ours, _)| *ours == plain).map_or("", |(_, theirs)| theirs)
}
