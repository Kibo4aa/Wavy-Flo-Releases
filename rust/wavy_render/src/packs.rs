//! The effect packs (effect_packs.cpp): every `.wfx` library in the effects
//! folder and the folders inside it loaded as the Qt program loads them,
//! each of its effects' descriptions checked as it checks them (an older
//! SDK's description read as far as that SDK had it); a layer's settings
//! for an effect read as its values at a frame -- colours, curves, points
//! and sliders, keyed or still, the wipes' sliders from the layer's own
//! properties; an effect run over a layer's raster in the pixel format it
//! takes; a run of pixel-by-pixel effects a strip at a time; a run of
//! grades leading the chain over the 8-bit pixels themselves.
//!
//! Effects written as text (`.wfxs`, wfxs.rs) and effects that are a shader
//! alone (SDK 10) are kept the same way; their shader runs on the processor
//! (wavy_core::shader), a round at a time, a strip at a time when it works
//! pixel by pixel. An effect written as text can be read again while the
//! program runs (the effect editor): the program's packs are then a new set
//! sharing every effect that did not change.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr};
use std::hash::{Hash, Hasher};
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use wavy_core::project::frame::Frames;
use wavy_core::project::{Json, Layer, Object, Wtf8};
use wavy_core::shader::{Inputs, Program};
use wavy_gpu::Still;
use wavy_lanes::squares::SQUARE;
use wavy_sdk::{
    Context, Drawing, Data, Effect, Job, Parameter, Press, WFX_ABI_VERSION, WFX_BOOL, WFX_BUTTON, WFX_CHOICE, WFX_COLOR, WFX_CURVE, WFX_DATA, WFX_FLOAT, WFX_GROUP,
    WFX_GROUP_END, WFX_LAYER, WFX_MASK, WFX_PER_PIXEL, WFX_POINT, WFX_POINT_3D, WFX_PREMULTIPLIED,
};
use wavy_sdk::{GradientStop, WFX_GRADIENT, WFX_GRADIENT_FLOATS};

use crate::pixels::{Format, Image, Store};
use crate::raster::Rect;
use crate::sketch::{Paint, Sketch, Told};
use crate::wanted::Wanted;

/// What an older SDK's description held: everything up to the fields the
/// next one added at its end.
const FIVE_SIZE: u32 = std::mem::offset_of!(Effect, reach_with_data) as u32;
const SIX_SIZE: u32 = std::mem::offset_of!(Effect, help) as u32;
const SEVEN_SIZE: u32 = std::mem::offset_of!(Effect, shader_passes) as u32;
/// The same of the SDKs 8 to 10: before an effect could say how far it reads,
/// before it could say so of what lies beneath an Effect Layer, before it could tell
/// what it covers, before it could tell where all that it leaves lies, before it could
/// tell what it draws, before it could tell from where a part of it is made, before it
/// could tell whether it looks the same at any size, and today's.
const TEN_SIZES: [u32; 8] = [
    std::mem::offset_of!(Effect, reads) as u32,
    std::mem::offset_of!(Effect, reads_beneath) as u32,
    std::mem::offset_of!(Effect, covers) as u32,
    std::mem::offset_of!(Effect, lies) as u32,
    std::mem::offset_of!(Effect, draws) as u32,
    std::mem::offset_of!(Effect, reads_where) as u32,
    std::mem::offset_of!(Effect, any_size) as u32,
    std::mem::size_of::<Effect>() as u32,
];

/// One effect of a pack, as the host keeps it.
pub struct PackEffect {
    /// Its description, as far as its SDK had it, the rest nought.
    pub api: Effect,
    pub id: String,
    pub name: String,
    pub category: String,
    pub file: PathBuf,
    /// Where each parameter's floats start among the values.
    pub offsets: Vec<usize>,
    pub value_count: usize,
    /// Its WFX_DATA parameters' ids.
    pub data_ids: Vec<String>,
    /// The shader as the host runs it, from SDK 10 with what the host puts
    /// before an effect's own body (its parameters by name, the helpers).
    /// Empty for none.
    pub shader: Arc<str>,
    /// A shader and nothing else: that shader compiled for the processor.
    pub program: Option<Arc<Program>>,
    /// The shader for the graphics card, where the card may draw the effect:
    /// it is that and nothing else, or says it draws the same (WFX_CARD).
    pub card: Option<Arc<crate::card::OnCard>>,
    /// An effect written as text: what its description is made of (`api`
    /// points into it), and its expressions.
    pub text: Option<Arc<crate::wfxs::TextEffect>>,
    /// Which version of it this is, when it was read again while running: 0
    /// for one loaded at start.
    pub revision: u64,
    /// An older single-effect plugin (SDK 1 to 4), run its own way
    /// (legacy.rs) rather than a pack's process.
    pub legacy: Option<Arc<crate::legacy::Legacy>>,
    /// Its shader may lay something out from the corner or the size of the
    /// picture it is given, and not from the layer's box in it: only in the
    /// whole of a layer's picture does it come out where it belongs.
    pub by_the_picture: bool,
    /// No other's while the program runs.
    pub serial: Serial,
    /// One of the effects drawn here, by its name, on a layer that has one of it
    /// already (own.rs): neither a pack's process nor a shader draws it.
    pub own: Option<&'static str>,
    /// The next of its kind on one layer (`nth`), once a layer has so many.
    pub next: std::sync::OnceLock<Box<PackEffect>>,
}

impl PackEffect {
    /// The `nth` of this effect on one layer, from the second on, by the name it is kept
    /// under there (`settings::another`): the same effect in all it does, and another to
    /// everything that goes by an effect's name or number -- its settings, its curves,
    /// what is kept of it. Whoever wrote it need do nothing for that.
    pub(crate) fn nth(&self, nth: u32) -> &PackEffect {
        let mut at = self;
        for n in 2..=nth {
            at = at.next.get_or_init(|| Box::new(self.once_more(n)));
        }
        at
    }

    fn once_more(&self, nth: u32) -> PackEffect {
        use wavy_core::project::settings;
        PackEffect {
            api: self.api,
            id: settings::kept_as(&self.id, nth),
            name: settings::shown_as(&self.name, nth),
            category: self.category.clone(),
            file: self.file.clone(),
            offsets: self.offsets.clone(),
            value_count: self.value_count,
            data_ids: self.data_ids.clone(),
            shader: self.shader.clone(),
            program: self.program.clone(),
            card: self.card.clone(),
            text: self.text.clone(),
            revision: self.revision,
            legacy: self.legacy.clone(),
            by_the_picture: self.by_the_picture,
            serial: Serial::default(),
            own: self.own,
            next: Default::default(),
        }
    }
}

/// Whether `e` is another of an effect drawn here (own.rs) and not a pack's.
pub fn drawn_here(e: &PackEffect) -> bool {
    e.own.is_some()
}

/// A number no other thing of its kind has, nor a copy of it.
#[derive(Debug, PartialEq, Eq)]
pub struct Serial(u64);

impl Default for Serial {
    fn default() -> Serial {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Serial(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl Clone for Serial {
    fn clone(&self) -> Serial {
        Serial::default()
    }
}

impl Serial {
    pub(crate) fn number(&self) -> u64 {
        self.0
    }
}

// SAFETY: the description and all it points at are the library's own
// statics, and the library stays loaded for the life of the program (or,
// for an effect written as text, its own strings, kept with it); the SDK has
// its functions callable from any thread.
unsafe impl Send for PackEffect {}
unsafe impl Sync for PackEffect {}

pub(crate) fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a C string of the library's.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn empty(p: *const c_char) -> bool {
    // SAFETY: as above.
    p.is_null() || unsafe { *p } == 0
}

/// wfxParameterFloats.
pub fn parameter_floats(p: &Parameter) -> usize {
    match p.kind {
        WFX_COLOR => 4,
        WFX_CURVE => 5,
        WFX_POINT => 2,
        WFX_POINT_3D => 3,
        WFX_GRADIENT => WFX_GRADIENT_FLOATS,
        WFX_DATA | WFX_BUTTON | WFX_GROUP | WFX_GROUP_END => 0,
        _ => 1,
    }
}

/// The description's parameters.
pub fn parameters(e: &Effect) -> &[Parameter] {
    if e.parameter_count <= 0 || e.parameters.is_null() {
        return &[];
    }
    // SAFETY: checked by `validate` before the effect was kept.
    unsafe { std::slice::from_raw_parts(e.parameters, e.parameter_count as usize) }
}

/// The description, read as far as it says it goes, the rest nought.
///
/// # Safety
/// `e` is a description a pack handed out, at least its first two fields.
unsafe fn read_effect(e: *const Effect) -> Effect {
    let size = (std::ptr::read_unaligned(e as *const u32) as usize).min(std::mem::size_of::<Effect>());
    let mut out = std::mem::MaybeUninit::<Effect>::zeroed();
    std::ptr::copy_nonoverlapping(e as *const u8, out.as_mut_ptr() as *mut u8, size);
    out.assume_init()
}

/// effect_packs.cpp's validate: why a description cannot be used.
pub(crate) fn validate(e: &Effect) -> Option<String> {
    let five = e.abi_version == 5 && e.struct_size == FIVE_SIZE;
    let six = e.abi_version == 6 && e.struct_size == SIX_SIZE;
    let modern = (e.abi_version == 7 && e.struct_size == SEVEN_SIZE)
        || ((8..=WFX_ABI_VERSION).contains(&e.abi_version) && TEN_SIZES.contains(&e.struct_size));
    if !five && !six && !modern {
        return Some("made for a different SDK version".into());
    }
    if empty(e.id) || empty(e.name) {
        return Some("an effect without a name".into());
    }
    if e.process.is_none() && !(e.abi_version >= 10 && !empty(e.shader)) {
        return Some("an effect with nothing to run".into());
    }
    if e.supported_depths & 7 == 0 {
        return Some("an effect that takes no pixel format".into());
    }
    if e.parameter_count < 0 || e.parameter_count > 64 || (e.parameter_count != 0 && e.parameters.is_null()) {
        return Some("a bad parameter list".into());
    }
    let mut open = 0;
    let all = parameters(e);
    for (i, p) in all.iter().enumerate() {
        let newest = if modern {
            WFX_GRADIENT
        } else if six {
            WFX_BUTTON
        } else {
            WFX_CURVE
        };
        if p.struct_size as usize != std::mem::size_of::<Parameter>() {
            return Some("a bad parameter".into());
        }
        if p.kind < WFX_FLOAT || p.kind > newest {
            let id = if p.id.is_null() { "?".to_string() } else { text(p.id) };
            return Some(format!("parameter {id} of an unknown kind"));
        }
        if p.kind == WFX_GROUP {
            if empty(p.label) {
                return Some("a group without a name".into());
            }
            open += 1;
            continue;
        }
        if p.kind == WFX_GROUP_END {
            open -= 1;
            if open < 0 {
                return Some("a group closed that was never opened".into());
            }
            continue;
        }
        if empty(p.id) || p.label.is_null() {
            return Some("a bad parameter".into());
        }
        if !p.minimum.is_finite() || !p.maximum.is_finite() || !p.initial.is_finite() || p.minimum > p.maximum {
            return Some(format!("parameter {} with an impossible range", text(p.id)));
        }
        if p.kind == WFX_CHOICE && empty(p.choices) {
            return Some(format!("choice {} without choices", text(p.id)));
        }
        let id = text(p.id);
        if all[..i].iter().any(|q| !q.id.is_null() && text(q.id) == id) {
            return Some(format!("two parameters called {id}"));
        }
    }
    if open != 0 {
        return Some("a group left open".into());
    }
    None
}

/// makePackEffect: the effect as kept, or why it cannot be.
pub(crate) fn make(api: *const Effect, path: &Path) -> Result<PackEffect, String> {
    if api.is_null() {
        return Err("no description".into());
    }
    // SAFETY: a pack's description.
    let mut api = unsafe { read_effect(api) };
    if let Some(why) = validate(&api) {
        return Err(why);
    }
    if api.abi_version < 6 {
        api.reach_with_data = None;
        api.pressed = None;
        api.describe = None;
    }
    if api.abi_version < 7 {
        api.help = std::ptr::null();
        api.control_state = None;
    }
    if api.abi_version < 8 {
        api.shader_passes = None;
    }
    let mut offsets = Vec::new();
    let mut value_count = 0;
    let mut data_ids = Vec::new();
    for p in parameters(&api) {
        offsets.push(value_count);
        value_count += parameter_floats(p);
        if p.kind == WFX_DATA {
            data_ids.push(text(p.id));
        }
    }
    let mut shader = String::new();
    let mut by_the_picture = false;
    if !empty(api.shader) {
        shader = text(api.shader);
        by_the_picture = crate::wfxs::laid_out_by_the_picture(&shader);
        if api.abi_version >= 10 {
            shader = crate::wfxs::shader_prelude(parameters(&api)) + &shader;
        }
    }
    // A shader and nothing else: compiled for the processor now, so one that
    // cannot be is refused here, with where and why, rather than drawing
    // nothing on every frame.
    let mut program = None;
    if api.process.is_none() {
        match crate::wfxs::compile_shader(&shader) {
            Ok(p) => program = Some(Arc::new(p)),
            Err(why) => return Err(format!("{}: its shader does not compile: {why}", text(api.id))),
        }
    }
    let category = if empty(api.category) { "Plugins".to_string() } else { text(api.category) };
    let shader: Arc<str> = shader.into();
    // What it asks the host for while it runs, no shader can.
    let asks = wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES | wavy_sdk::WFX_HEARS_SOUND;
    let alike = program.is_some() || (api.flags & wavy_sdk::WFX_CARD != 0 && data_ids.is_empty());
    let card = (alike && !shader.is_empty() && api.flags & asks == 0).then(|| Arc::new(crate::card::OnCard::new(shader.clone())));
    Ok(PackEffect {
        id: text(api.id),
        name: text(api.name),
        category,
        file: path.to_path_buf(),
        offsets,
        value_count,
        data_ids,
        api,
        card,
        shader,
        program,
        text: None,
        revision: 0,
        legacy: None,
        by_the_picture,
        serial: Serial::default(),
        own: None,
        next: Default::default(),
    })
}

/// The effects every pack in a folder gives.
#[derive(Default, Clone)]
pub struct Packs {
    pub effects: Vec<Arc<PackEffect>>,
    by_id: HashMap<String, usize>,
    /// The packs and effects refused, and why.
    pub problems: Vec<String>,
    /// Every file read, by its full name: one is read once.
    files: HashSet<PathBuf>,
    /// The effect each file written as text gave.
    text_ids: HashMap<PathBuf, String>,
    /// The files written as text that did not load, and why.
    pub text_problems: BTreeMap<PathBuf, String>,
    /// Another once it holds other effects.
    pub serial: Serial,
}

/// A file's full name, as Windows spells it (the case of the folders on
/// disk), without the `\\?\` the system puts before it.
pub fn full_name(path: &Path) -> PathBuf {
    let Ok(full) = std::fs::canonicalize(path) else { return std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()) };
    let shown = full.to_string_lossy();
    match shown.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => full,
    }
}

/// The files ending in `.<extension>` in `folder` and, with `inside`, the
/// folders in it (not into an OpenFX bundle): the folder's own first, then
/// each inner one's, by path (effectFilesIn).
fn effect_files(folder: &Path, extension: &str, inside: bool) -> Vec<PathBuf> {
    let ending = format!(".{extension}");
    let mut found: Vec<(usize, String, PathBuf)> = Vec::new();
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(here) = waiting.pop() {
        let Ok(entries) = std::fs::read_dir(&here) else { continue };
        let mut names: Vec<_> = entries.flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for entry in names {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if inside && !name.to_lowercase().ends_with(".ofx.bundle") {
                    waiting.push(path);
                }
            } else if name.to_lowercase().ends_with(&ending) {
                let relative = path.strip_prefix(folder).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                found.push((relative.matches('/').count(), relative.to_lowercase(), path));
            }
        }
    }
    found.sort_by(|a, b| (a.0 != 0).cmp(&(b.0 != 0)).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().map(|f| f.2).collect()
}

impl Packs {
    /// One effect and nothing else.
    pub(crate) fn of(effect: Arc<PackEffect>) -> Packs {
        let mut packs = Packs::default();
        packs.by_id.insert(effect.id.clone(), 0);
        packs.effects.push(effect);
        packs
    }

    /// Another besides.
    #[cfg(test)]
    pub(crate) fn with(mut self, effect: Arc<PackEffect>) -> Packs {
        self.by_id.insert(effect.id.clone(), self.effects.len());
        self.effects.push(effect);
        self
    }

    /// The packs that are part of the program (`build_in`), and nothing else.
    fn built_in() -> Packs {
        let mut packs = Packs::default();
        for BuiltIn { name, effects } in BUILT_IN.get().copied().unwrap_or_default() {
            for e in effects() {
                packs.add(name, make(e, Path::new(name)));
            }
        }
        packs
    }

    /// One more, of the pack `name`; or why it is none.
    fn add(&mut self, name: &str, made: Result<PackEffect, String>) {
        let effect = match made {
            Ok(effect) => effect,
            Err(why) => return self.problems.push(format!("{name}: {why}")),
        };
        if let Some(&other) = self.by_id.get(&effect.id) {
            let by = self.effects[other].file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            return self.problems.push(format!("{name}: {} is already provided by {by}", effect.id));
        }
        self.by_id.insert(effect.id.clone(), self.effects.len());
        self.effects.push(Arc::new(effect));
    }

    /// loadEffectPacks: every pack in `folder` and the folders in it, each
    /// library kept loaded, then every effect written as text there; the
    /// older single-effect plugins there as well, after the packs.
    pub fn load(folder: &Path) -> Packs {
        let mut packs = Packs::built_in();
        let older = packs.load_libraries(folder);
        packs.load_text(folder, true);
        packs.load_plugins(folder, older);
        packs
    }

    /// An extension's effects: its packs and texts (no older plugins, which
    /// the Qt program looks for in its own folder alone).
    fn load_extension(folder: &Path) -> Packs {
        let mut packs = Packs::default();
        packs.load_libraries(folder);
        packs.load_text(folder, true);
        packs
    }

    /// loadPlugins: the `.wfx` files that are no pack, then any other library
    /// at the top of the folder without a `.wfx` of its name there.
    fn load_plugins(&mut self, folder: &Path, mut libraries: Vec<PathBuf>) {
        let stem = |p: &Path| p.file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let top = effect_files(folder, "wfx", false);
        let taken: HashSet<String> = top.iter().map(|p| stem(p)).collect();
        libraries.extend(effect_files(folder, "dll", false).into_iter().filter(|p| !taken.contains(&stem(p))).map(|p| full_name(&p)));
        for path in libraries {
            let Some(effect) = crate::legacy::load(&path) else { continue };
            if !self.by_id.contains_key(&effect.id) {
                self.by_id.insert(effect.id.clone(), self.effects.len());
                self.effects.push(Arc::new(effect));
            }
        }
    }

    /// The packs in `folder` and the folders in it; the libraries there that
    /// are no pack handed back.
    fn load_libraries(&mut self, folder: &Path) -> Vec<PathBuf> {
        let packs = self;
        let mut older = Vec::new();
        for path in effect_files(folder, "wfx", true) {
            let path = full_name(&path);
            if !packs.files.insert(path.clone()) {
                continue;
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let made = match library_effects(&path) {
                Ok(made) => made,
                Err(Library::NotLoaded) => {
                    packs.problems.push(format!("{name}: cannot be loaded"));
                    continue;
                }
                // An older single-effect plugin: the plugin host's.
                Err(Library::NoPack) => {
                    older.push(path);
                    continue;
                }
            };
            made.into_iter().for_each(|made| packs.add(&name, made));
        }
        older
    }

    /// Every file written as text the set was read from.
    pub fn text_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self.files.iter().filter(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("wfxs"))).cloned().collect();
        files.sort();
        files
    }

    /// The effects written as text in `folder` -- and, with `inside`, the
    /// folders in it; the person's own folder at its top only, where the
    /// editor watches it.
    pub fn load_text(&mut self, folder: &Path, inside: bool) {
        for path in effect_files(folder, "wfxs", inside) {
            let path = full_name(&path);
            if !self.files.insert(path.clone()) {
                continue;
            }
            let problem = match std::fs::read(&path) {
                Ok(bytes) => match self.install_text(&path, &bytes, 0) {
                    Ok(_) => continue,
                    Err(why) => why,
                },
                Err(_) => "cannot be read".to_string(),
            };
            self.text_problems.insert(path, problem);
        }
    }

    /// installTextEffect: the effect written as text in `path` from `bytes`,
    /// in place of the version that file gave before, if any; its id. Why
    /// not, when it cannot be used: the version before stays.
    fn install_text(&mut self, path: &Path, bytes: &[u8], revision: u64) -> Result<String, String> {
        let mut effect = crate::wfxs::read_text_effect(bytes, path)?;
        let before = self.text_ids.get(path).cloned();
        if let Some(other) = self.effect(&effect.id) {
            if other.file != path {
                let by = other.file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                return Err(format!("{} is already provided by {by}", effect.id));
            }
        }
        effect.revision = revision;
        let id = effect.id.clone();
        self.text_ids.insert(path.to_path_buf(), id.clone());
        // Where the version before was in the list, so the browser keeps its order.
        match before.and_then(|b| self.by_id.get(&b).copied()) {
            Some(at) => self.effects[at] = Arc::new(effect),
            None => self.effects.push(Arc::new(effect)),
        }
        self.index();
        Ok(id)
    }

    /// The effects by id, again.
    fn index(&mut self) {
        self.serial = Serial::default();
        self.by_id = self.effects.iter().enumerate().map(|(i, e)| (e.id.clone(), i)).collect();
    }

    /// The effect a file written as text gave, if it loaded.
    pub fn text_effect_id(&self, file: &Path) -> Option<&str> {
        self.text_ids.get(&full_name(file)).map(String::as_str)
    }

    /// Why a file written as text did not load, if it did not.
    pub fn text_effect_problem(&self, file: &Path) -> Option<&str> {
        self.text_problems.get(&full_name(file)).map(String::as_str)
    }

    /// packEffect: the effect with this id -- or another of one, as a layer that has more
    /// than one of it keeps it ("Tint#2"); of the effects drawn here too, whose first is
    /// none of these.
    pub fn effect(&self, id: &str) -> Option<&PackEffect> {
        if let Some(&i) = self.by_id.get(id) {
            return Some(&self.effects[i]);
        }
        let (first, nth) = wavy_core::project::settings::another(id)?;
        let first = self.by_id.get(first).map(|&i| &*self.effects[i]).or_else(|| crate::own::told_of(first))?;
        Some(first.nth(nth))
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// Every applied, shown pack effect on the layer (eachApplied).
    pub fn applied<'a>(&'a self, l: &'a Layer) -> impl Iterator<Item = &'a PackEffect> + 'a {
        l.applied_effects.members().iter().filter_map(move |m| {
            if !m.value.to_bool(false) {
                return None;
            }
            let key = m.key.to_str();
            if l.hidden_effects.bool_or(&key, false) {
                return None;
            }
            self.effect(&key)
        })
    }

    /// layerCarriesPackEffect.
    pub fn carried(&self, l: &Layer) -> bool {
        self.applied(l).next().is_some()
    }

    /// One of the layer's pack effects reads more than the layer's picture at
    /// this moment -- other layers, other moments or the sound -- so the
    /// picture it makes is not to be kept by the layer's own key.
    pub fn asks_host(&self, l: &Layer) -> bool {
        self.applied(l).any(|e| e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES | wavy_sdk::WFX_HEARS_SOUND) != 0)
    }

    /// layerPackReach: the widest any of the layer's pack effects reaches
    /// past its edges, at the start and at every key of its sliders. (How far
    /// they *read* is another thing: needs.rs.)
    /// (The halos drawn here, of which this has all but a layer's first, are laid one on
    /// another, and each reaches further from where the one before it did.)
    pub fn reach(&self, l: &Layer, frames: &Frames, li: usize, bounds: Rect) -> f64 {
        let (mut widest, mut halos) = (0f64, 0.0);
        for e in self.applied(l) {
            let reach = one_reaches(l, e, frames, li, bounds);
            if e.own.is_some() {
                halos += reach;
            } else {
                widest = widest.max(reach);
            }
        }
        widest + halos
    }
}

/// How far one of the layer's effects draws past it, `bounds` its box, at the
/// start and at every key of its sliders.
pub(crate) fn one_reaches(l: &Layer, e: &PackEffect, frames: &Frames, li: usize, bounds: Rect) -> f64 {
    let says = e.text.as_ref().map_or(e.api.reach.is_some(), |t| t.says_reach());
    let mut reach = if says { dose(l, e, frames, li).reach(e, frames, li) } else { 0.0 };
    if let Some(f) = e.api.reach_with_data {
        reach = reach.max(dose(l, e, frames, li).reach_in(bounds, frames, li, |values| {
            let data = DataHold::new(l, e);
            let ask = || {
                let context = context_for(32, bounds, 1.0, 0.0, 0.0, Some(&data));
                // SAFETY: as above.
                unsafe { f(values.as_ptr(), values.len() as i32, 1.0, &context) }
            };
            if data.items.is_empty() { reach_known(e, values, bounds, ask) } else { ask() }
        }));
    }
    reach
}

/// So many of `REACHES` are remembered.
const REACHES_KEPT: usize = 4096;

/// How far an effect reaches that says it knowing the layer's box and its values, as it
/// said before to the same: it may draw all of what it draws to say so, and is asked
/// again for each copy of a layer that is drawn as one of its own.
fn reach_known(e: &PackEffect, values: &[f32], b: Rect, ask: impl FnOnce() -> f64) -> f64 {
    static REACHES: std::sync::Mutex<std::collections::BTreeMap<u64, f64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (e.serial.number(), [b.x, b.y, b.w, b.h].map(f64::to_bits)).hash(&mut h);
    values.iter().for_each(|v| v.to_bits().hash(&mut h));
    let key = h.finish();
    let known = || REACHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(&far) = known().get(&key) {
        return far;
    }
    let far = ask();
    let mut known = known();
    if known.len() >= REACHES_KEPT {
        known.clear();
    }
    known.insert(key, far);
    far
}

/// Why a library gives no effects.
pub enum Library {
    /// It cannot be loaded at all.
    NotLoaded,
    /// It exports no wfxEffectCount and wfxEffectAt: no pack (an older
    /// single-effect plugin, the plugin host's).
    NoPack,
}

/// The effects a pack library gives, each as kept or why it cannot be; the
/// library stays loaded.
pub fn library_effects(path: &Path) -> Result<Vec<Result<PackEffect, String>>, Library> {
    let library = crate::library::Library::open(path).ok_or(Library::NotLoaded)?;
    let (count, at) = (library.find(c"wfxEffectCount"), library.find(c"wfxEffectAt"));
    if count.is_null() || at.is_null() {
        return Err(Library::NoPack);
    }
    // One built with this SDK works in the program's memory (wavy_sdk's memory.rs).
    let memory = library.find(c"wfxMemory");
    if !memory.is_null() {
        // SAFETY: the SDK's entry point, by its declared type; what is lent stays as
        // long as the program, and the pack has not been asked for anything yet.
        unsafe { std::mem::transmute::<*const std::ffi::c_void, unsafe extern "C" fn(*const wavy_sdk::memory::Lender)>(memory.cast())(&wavy_sdk::memory::LENT) };
    }
    // SAFETY: the SDK's entry points, by their declared types.
    let count: unsafe extern "C" fn() -> i32 = unsafe { std::mem::transmute(count) };
    let at: unsafe extern "C" fn(i32) -> *const Effect = unsafe { std::mem::transmute(at) };
    // SAFETY: as declared.
    let n = unsafe { count() }.clamp(0, 256);
    // SAFETY: as declared.
    Ok((0..n).map(|i| make(unsafe { at(i) }, path)).collect())
}

/// A pack that is part of the program and not a file beside it, named as that file is.
pub struct BuiltIn {
    pub name: &'static str,
    /// What its `export_effects!` hands over.
    pub effects: fn() -> &'static [Effect],
}

static BUILT_IN: std::sync::OnceLock<&'static [BuiltIn]> = std::sync::OnceLock::new();

/// These packs are part of the program, ahead of any in its folder: where the system
/// lets no program open a library (an iPad). Before the packs are first asked for.
pub fn build_in(packs: &'static [BuiltIn]) {
    let _ = BUILT_IN.set(packs);
}

/// The program's packs, loaded the first time they are asked for: from
/// `explicit` (`--effects`), else the `effects` folder beside the program,
/// else the folder WAVY_FLO_EFFECTS names; then the extensions' folders, and
/// the effects written as text in the person's own folder (`set_user_folder`).
/// The set in use: an effect read again while the program runs makes a new one.
pub fn program_packs(explicit: Option<&Path>) -> Arc<Packs> {
    if let Some(packs) = PROGRAM.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return packs.clone();
    }
    let mut slot = PROGRAM.write().unwrap_or_else(|e| e.into_inner());
    if let Some(packs) = slot.as_ref() {
        return packs.clone();
    }
    let beside = wavy_core::place::folder().map(|d| d.join("effects"));
    let folder = explicit
        .map(Path::to_path_buf)
        .or_else(|| beside.filter(|d| d.is_dir()))
        .or_else(|| std::env::var_os("WAVY_FLO_EFFECTS").map(PathBuf::from));
    let mut packs = folder.map_or_else(Packs::built_in, |f| Packs::load(&f));
    // The extensions' effect folders: an effect of theirs never
    // replaces one the program already has.
    for more in EXTRA.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        packs.merge(Packs::load_extension(more));
    }
    if let Some(own) = user_folder() {
        packs.load_text(&own, false);
    }
    let packs = Arc::new(packs);
    *slot = Some(packs.clone());
    drop(slot);
    crate::card::prepare(&packs);
    packs
}

/// The program's packs, if they have been loaded.
pub fn loaded_packs() -> Option<Arc<Packs>> {
    PROGRAM.read().unwrap_or_else(|e| e.into_inner()).clone()
}

static PROGRAM: RwLock<Option<Arc<Packs>>> = RwLock::new(None);
static EXTRA: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
static USER: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The person's own folder of effects (Documents/Wavy-Flo/Effects, or where
/// WAVY_EFFECTS_FOLDER says), read with the program's (before the packs are
/// first asked for).
pub fn set_user_folder(folder: &Path) {
    *USER.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder.to_path_buf());
}

/// The person's own folder of effects, when the program named one.
pub fn user_folder() -> Option<PathBuf> {
    USER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// reloadTextEffect: the effect written as text in `file` read again --
/// from `text` when given (the editor's, not saved yet), else from the file
/// -- and the program's packs made anew with it. A file taken away takes its
/// effect with it. The ids that changed (the effect's, and the one the file
/// gave before when that was another); why not, when it cannot be used (the
/// version before stays, and the problem is kept for the file).
pub fn reload_text_effect(file: &Path, text: Option<&[u8]>) -> Result<Vec<String>, String> {
    static REVISIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let current = program_packs(None);
    let mut packs = (*current).clone();
    // The name it was loaded under; a file taken away has no full one.
    let mut path = full_name(file);
    if !path.exists() {
        if let Some(known) = packs.files.iter().find(|k| k.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())) {
            path = known.clone();
        }
    }
    let before = packs.text_ids.get(&path).cloned();
    let bytes = match text {
        Some(t) => t.to_vec(),
        None => match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) if !path.exists() => {
                // Taken away: so is its effect.
                packs.text_problems.remove(&path);
                packs.files.remove(&path);
                packs.text_ids.remove(&path);
                let Some(gone) = before else { return Ok(Vec::new()) };
                packs.effects.retain(|e| e.id != gone);
                packs.index();
                *PROGRAM.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(packs));
                return Ok(vec![gone]);
            }
            Err(_) => {
                packs.text_problems.insert(path, "cannot be read".into());
                *PROGRAM.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(packs));
                return Err("cannot be read".into());
            }
        },
    };
    packs.files.insert(path.clone());
    // A version of its own even for a file new to the set: a frame drawn
    // while its id was not found must not be taken for one drawn with it.
    let revision = REVISIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let result = match packs.install_text(&path, &bytes, revision) {
        Ok(id) => {
            packs.text_problems.remove(&path);
            let mut changed = vec![id];
            if let Some(b) = before.filter(|b| *b != changed[0]) {
                changed.push(b);
            }
            Ok(changed)
        }
        Err(why) => {
            packs.text_problems.insert(path, why.clone());
            Err(why)
        }
    };
    let packs = Arc::new(packs);
    *PROGRAM.write().unwrap_or_else(|e| e.into_inner()) = Some(packs.clone());
    crate::card::prepare(&packs);
    result
}

/// The effects written as text in `folder`, at its top (folderEffects).
pub fn text_files_in(folder: &Path) -> Vec<PathBuf> {
    effect_files(folder, "wfxs", false).iter().map(|f| full_name(f)).collect()
}

/// An effect's values with nothing set on the layer: every parameter at its
/// own default (packEffectValues of an empty layer).
pub fn default_values(e: &PackEffect) -> Vec<f32> {
    let mut v = Vec::with_capacity(e.value_count);
    for (index, p) in parameters(&e.api).iter().enumerate() {
        match p.kind {
            WFX_GRADIENT => v.extend_from_slice(&wavy_sdk::gradient_values(&default_gradient(e, index))),
            WFX_COLOR => v.extend_from_slice(&p.initial_color),
            WFX_CURVE => v.extend_from_slice(&[0.0, 0.25, 0.5, 0.75, 1.0]),
            WFX_POINT => v.extend_from_slice(&p.initial_color[..2]),
            WFX_POINT_3D => v.extend_from_slice(&p.initial_color[..3]),
            _ if parameter_floats(p) == 0 => {}
            kind => {
                let mut x = clamp(f64::from(p.initial), f64::from(p.minimum), f64::from(p.maximum));
                if matches!(kind, WFX_CHOICE | WFX_BOOL | WFX_LAYER | WFX_MASK) {
                    x = x.round();
                }
                v.push(x as f32);
            }
        }
    }
    v
}

/// Folders of effects the extensions bring, loaded with the program's own
/// (before the packs are first asked for).
pub fn add_effect_folders(folders: &[PathBuf]) {
    EXTRA.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(folders);
}

impl Packs {
    fn merge(&mut self, other: Packs) {
        for e in other.effects {
            if !self.by_id.contains_key(&e.id) {
                self.by_id.insert(e.id.clone(), self.effects.len());
                self.effects.push(e);
            }
        }
        self.problems.extend(other.problems);
        self.files.extend(other.files);
        for (file, id) in other.text_ids {
            if self.effect(&id).is_some_and(|e| e.file == file) {
                self.text_ids.insert(file, id);
            }
        }
        self.text_problems.extend(other.text_problems);
    }
}

/// "<effect>/<parameter>": the curve an effect's setting is animated in.
pub fn curve_id(effect: &str, parameter: &str) -> String {
    format!("{effect}/{parameter}")
}

pub fn point_curve_id(effect: &str, parameter: &str, axis: usize) -> String {
    curve_id(effect, &format!("{parameter}.{}", ['x', 'y', 'z'][axis.min(2)]))
}

/// packLegacyProperty: the wipes' sliders, layer properties before the
/// wipes moved into a pack.
pub fn legacy_property(effect: &str, parameter: &str) -> Option<usize> {
    wavy_core::essential::legacy_slot(effect, parameter)
}

/// `std::clamp` as MSVC has it.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// The layer's settings for the effect (its surfaceEffects entry).
fn stored<'a>(l: &'a Layer, e: &PackEffect) -> Option<&'a Object> {
    l.surface_effects.get(&e.id).and_then(Json::as_object)
}

/// Whether an effect of the layer's takes another layer by its number alone,
/// which is another one's once any is moved: not by its id, which stands in the
/// layer's file.
pub(crate) fn picks_by_number(l: &Layer, e: &PackEffect) -> bool {
    let kept = stored(l, e);
    parameters(&e.api).iter().filter(|p| p.kind == WFX_LAYER).any(|p| {
        let id = text(p.id);
        let get = |id: &str| kept.and_then(|s| s.get(id));
        if matches!(get(&format!("{id}/layer")), Some(Json::String(chosen)) if !chosen.is_empty()) {
            return false;
        }
        let keyed = legacy_property(&e.id, &id).is_some() || l.find_extra(&Wtf8::from(curve_id(&e.id, &id).as_str())).is_some();
        keyed || get(&id).map_or(f64::from(p.initial), |v| v.to_double(0.0)) >= 0.0
    })
}

/// colourOf: a colour kept as text, as its floats; the parameter's own
/// where there is none.
fn colour_of(stored: Option<&Json>, p: &Parameter) -> [f32; 4] {
    if let Some(Json::String(t)) = stored {
        let c = wavy_core::project::Color::from_name(&t.utf16());
        if c.valid {
            return c.rgba_f();
        }
    }
    p.initial_color
}

/// A gradient parameter's stops when nothing is set: the effect's own, or
/// black to white.
pub fn default_gradient(e: &PackEffect, index: usize) -> Vec<GradientStop> {
    e.text.as_ref().and_then(|t| t.gradient_default(index)).map_or_else(|| wavy_sdk::PLAIN_GRADIENT.to_vec(), <[GradientStop]>::to_vec)
}

/// A gradient as the layer keeps it -- its stops as [place, red, green, blue,
/// alpha, halfway] each -- read; None where it is not one.
pub fn gradient_from_json(v: &Json) -> Option<Vec<GradientStop>> {
    let stops: Vec<GradientStop> = v
        .as_array()?
        .iter()
        .filter_map(|s| {
            let n = s.as_array()?;
            let at = |k: usize, or: f64| n.get(k).map_or(or, |x| x.to_double(or)) as f32;
            (n.len() >= 5).then(|| GradientStop { at: at(0, 0.0), rgba: [at(1, 0.0), at(2, 0.0), at(3, 0.0), at(4, 1.0)], mid: at(5, 0.5) })
        })
        .collect();
    (!stops.is_empty()).then(|| wavy_sdk::gradient_tidied(&stops))
}

/// A gradient as the layer keeps it.
pub fn gradient_json(stops: &[GradientStop]) -> Json {
    Json::Array(
        wavy_sdk::gradient_tidied(stops)
            .iter()
            .map(|s| Json::Array([s.at, s.rgba[0], s.rgba[1], s.rgba[2], s.rgba[3], s.mid].iter().map(|&v| Json::Double(f64::from(v))).collect()))
            .collect(),
    )
}

/// packEffectValues: the effect's values for the layer at its frame `t`.
pub fn values(l: &Layer, e: &PackEffect, frames: &Frames, li: usize, t: f64) -> Vec<f32> {
    dose(l, e, frames, li).at(frames, li, t)
}

pub(crate) fn dose(l: &Layer, e: &PackEffect, frames: &Frames, li: usize) -> Rc<Dose> {
    match crate::recipe::of(l, frames, li) {
        Some(recipe) => recipe.dose(l, e),
        None => Rc::new(Dose::read(l, e, false)),
    }
}

/// What an effect is told on one layer: its values, those that are the same at
/// every moment read already, and what works out the rest.
pub(crate) struct Dose {
    /// The effect (`PackEffect::serial`).
    of: u64,
    still: Vec<f32>,
    moving: Vec<Moving>,
    /// Which layer is chosen, by its id: where it stands is the Main's.
    chosen: Vec<(usize, Wtf8)>,
    /// Those of the values that come from curves or from where a layer stands.
    beside: Vec<usize>,
    /// The start, and the frames its sliders have their keys at.
    times: Vec<f64>,
    /// Whether an expression has a say in it, which may read anything.
    expressed: bool,
    /// How far it reaches at the most, once asked.
    reach: std::cell::OnceCell<f64>,
    /// The same of one that must know the layer's box to say it.
    boxed: Furthest,
    /// How far it reads at the most on a layer with that box, once asked; and how far
    /// beneath an Effect Layer round a part so large and so much round that.
    reads: Furthest,
    beneath: Furthest,
    /// The settings kept for it and all its other values, as one number.
    pub(crate) named: u64,
}

/// How far at the most over its keys, and of what that was asked.
type Furthest = std::cell::Cell<Option<([u64; 4], f64)>>;

/// One value, and the layer's curve it is read from.
struct Moving {
    at: usize,
    curve: usize,
    worth: Worth,
}

/// What a curve's number is worth as a value.
#[derive(Clone, Copy)]
enum Worth {
    /// A colour's channel.
    Channel,
    /// A point's place, or this.
    Point(f32),
    Number { or: f64, held: Option<(f64, f64)>, whole: bool },
}

impl Worth {
    fn of(self, v: f64) -> f32 {
        match self {
            Worth::Channel => if v.is_finite() { v.clamp(0.0, 1.0) as f32 } else { 0.0 },
            Worth::Point(or) => if v.is_finite() { v as f32 } else { or },
            Worth::Number { or, held, whole } => {
                let mut v = if v.is_finite() { v } else { or };
                if let Some((least, most)) = held {
                    v = clamp(v, least, most);
                }
                (if whole { v.round() } else { v }) as f32
            }
        }
    }
}

impl Dose {
    /// Read out of the layer: a curve that never moves is read too where
    /// `folded`, the frames it is asked at being those of this very layer.
    pub(crate) fn read(l: &Layer, e: &PackEffect, folded: bool) -> Dose {
        let mut dose = Dose {
            of: e.serial.number(),
            still: Vec::with_capacity(e.value_count),
            moving: Vec::new(),
            chosen: Vec::new(),
            beside: Vec::new(),
            times: vec![0.0],
            expressed: false,
            reach: std::cell::OnceCell::new(),
            boxed: Furthest::default(),
            reads: Furthest::default(),
            beneath: Furthest::default(),
            named: 0,
        };
        let curve_of = |id: String| l.find_extra(&Wtf8::from(id.as_str()));
        let stored = stored(l, e);
        let get = |id: &str| stored.and_then(|s| s.get(id));
        for (index, p) in parameters(&e.api).iter().enumerate() {
            let id = text(p.id);
            if parameter_floats(p) == 0 {
                continue;
            }
            if p.kind == WFX_GRADIENT {
                let stops = get(&id).and_then(gradient_from_json).unwrap_or_else(|| default_gradient(e, index));
                dose.still.extend_from_slice(&wavy_sdk::gradient_values(&stops));
                continue;
            }
            if p.kind == WFX_COLOR {
                match wavy_core::project::settings::colour_curves(l, &e.id, &id) {
                    Some(curves) => curves.iter().for_each(|&c| dose.moves(l, c, Worth::Channel, folded)),
                    None => dose.still.extend_from_slice(&colour_of(get(&id), p)),
                }
                continue;
            }
            if p.kind == WFX_CURVE {
                let saved = get(&id).and_then(Json::as_array).unwrap_or(&[]);
                for k in 0..5 {
                    let straight = k as f64 * 0.25;
                    let v = saved.get(k).map_or(straight, |s| s.to_double(straight));
                    dose.still.push(clamp(if v.is_finite() { v } else { straight }, 0.0, 1.0) as f32);
                }
                continue;
            }
            if p.kind == WFX_POINT || p.kind == WFX_POINT_3D {
                let saved = get(&id).and_then(Json::as_array).unwrap_or(&[]);
                for k in 0..(if p.kind == WFX_POINT { 2 } else { 3 }) {
                    let worth = Worth::Point(p.initial_color[k]);
                    match curve_of(point_curve_id(&e.id, &id, k)) {
                        Some(c) => {
                            dose.keyed_at(l, c);
                            dose.moves(l, c, worth, folded);
                        }
                        None => {
                            let initial = f64::from(p.initial_color[k]);
                            dose.still.push(worth.of(saved.get(k).map_or(initial, |s| s.to_double(initial))));
                        }
                    }
                }
                continue;
            }
            // A layer chosen by its id as well (Effect Setting keeps both): handed
            // over where it stands now, None once it is gone.
            if p.kind == WFX_LAYER {
                if let Some(Json::String(chosen)) = get(&format!("{id}/layer")) {
                    if !chosen.is_empty() {
                        dose.chosen.push((dose.still.len(), chosen.clone()));
                        dose.beside.push(dose.still.len());
                        dose.still.push(-1.0);
                        continue;
                    }
                }
            }
            let legacy = legacy_property(&e.id, &id);
            let initial = f64::from(p.initial);
            let worth = Worth::Number {
                or: initial,
                held: legacy.is_none().then(|| (f64::from(p.minimum), f64::from(p.maximum))),
                whole: matches!(p.kind, WFX_CHOICE | WFX_BOOL | WFX_LAYER | WFX_MASK),
            };
            if let Some(c) = legacy.or_else(|| curve_of(curve_id(&e.id, &id))) {
                dose.keyed_at(l, c);
                dose.moves(l, c, worth, folded);
                continue;
            }
            dose.still.push(worth.of(match get(&id) {
                Some(Json::Bool(b)) => f64::from(u8::from(*b)),
                Some(other) => other.to_double(initial),
                None => initial,
            }));
        }
        let told = (0..dose.still.len()).filter(|at| !dose.beside.contains(at)).map(|at| dose.still[at]);
        dose.named = crate::keys::kept_for(l, &e.id, told);
        dose
    }

    pub(crate) fn is_of(&self, e: &PackEffect) -> bool {
        self.of == e.serial.number()
    }

    /// The next value: what the layer's curve `curve` is worth.
    fn moves(&mut self, l: &Layer, curve: usize, worth: Worth, folded: bool) {
        let of = l.at(curve);
        self.expressed |= of.is_some_and(wavy_core::project::Property::has_expression);
        self.beside.push(self.still.len());
        if let Some(p) = of.filter(|p| folded && p.keys.keys().is_empty() && !p.has_expression()) {
            self.still.push(worth.of(p.keyed_at(0.0)));
            return;
        }
        self.moving.push(Moving { at: self.still.len(), curve, worth });
        self.still.push(0.0);
    }

    fn keyed_at(&mut self, l: &Layer, curve: usize) {
        if let Some(p) = l.at(curve) {
            self.times.extend(p.keys.keys().iter().map(|k| k.frame));
        }
    }

    /// The values at the layer's frame `t`.
    pub(crate) fn at(&self, frames: &Frames, li: usize, t: f64) -> Vec<f32> {
        let mut values = self.still.clone();
        for m in &self.moving {
            values[m.at] = m.worth.of(frames.value(li, m.curve as i32, t));
        }
        for (at, id) in &self.chosen {
            values[*at] = frames.roster().place_of(id).map_or(-1.0, |k| k as f32);
        }
        values
    }

    /// Those of `values` that `named` does not tell.
    pub(crate) fn beside<'a>(&'a self, values: &'a [f32]) -> impl Iterator<Item = f32> + 'a {
        self.beside.iter().map(|&at| values[at])
    }

    /// The furthest the effect reaches at the start and at every key of its
    /// sliders.
    fn reach(&self, e: &PackEffect, frames: &Frames, li: usize) -> f64 {
        let furthest = || {
            self.times.iter().fold(0f64, |far, &t| {
                let values = self.at(frames, li, t);
                if inert(e, &values) {
                    return far;
                }
                reach_of(e, &values, 1.0).filter(|r| r.is_finite()).map_or(far, |r| far.max(r.min(4096.0)))
            })
        };
        if self.expressed || !self.chosen.is_empty() {
            return furthest();
        }
        *self.reach.get_or_init(furthest)
    }

    /// The same of an effect that says it knowing the layer's box (`one`): at the start, at
    /// every key of its sliders and a few times on the way from one to the next, where
    /// what turns or beats may reach further than at either.
    fn reach_in(&self, b: Rect, frames: &Frames, li: usize, one: impl Fn(&[f32]) -> f64) -> f64 {
        let of = [b.x, b.y, b.w, b.h].map(f64::to_bits);
        let still = !self.expressed && self.chosen.is_empty();
        if let Some((_, far)) = self.boxed.get().filter(|(asked, _)| still && *asked == of) {
            return far;
        }
        let mut times = self.times.clone();
        times.sort_by(f64::total_cmp);
        times.dedup();
        if (2..=65).contains(&times.len()) {
            let between = times.windows(2).flat_map(|w| [0.25, 0.5, 0.75].map(|k| w[0] + (w[1] - w[0]) * k)).collect::<Vec<_>>();
            times.extend(between);
        }
        let far = times.iter().fold(0f64, |far, &t| {
            let r = one(&self.at(frames, li, t));
            if r.is_finite() { far.max(r.min(4096.0)) } else { far }
        });
        self.boxed.set(Some((of, far)));
        far
    }

    /// The furthest from a pixel the effect reads on a layer whose box is `b`,
    /// at the start, at every key of its sliders and at the frame `now` (a
    /// slider may go past its keys on the way between them): infinite where
    /// that may be all of the layer.
    pub(crate) fn reads(&self, l: &Layer, e: &PackEffect, frames: &Frames, li: usize, b: Rect, now: f64) -> f64 {
        self.furthest(&self.reads, [b.x, b.y, b.w, b.h], e, frames, li, now, |values| reads_of(l, e, values, b))
    }

    /// The same of how far it reads what lies beneath an Effect Layer past the
    /// picture it is to make there (`reads_beneath_of`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reads_beneath(&self, l: &Layer, e: &PackEffect, frames: &Frames, li: usize, (w, h): (f64, f64), round: f64, now: f64) -> f64 {
        self.furthest(&self.beneath, [w, h, round, 0.0], e, frames, li, now, |values| reads_beneath_of(l, e, values, (w, h), round))
    }

    /// The most of `one` at all those moments, for what it is asked `of`; nothing at
    /// one where the effect does nothing.
    #[allow(clippy::too_many_arguments)]
    fn furthest(&self, kept: &Furthest, of: [f64; 4], e: &PackEffect, frames: &Frames, li: usize, now: f64, one: impl Fn(&[f32]) -> f64) -> f64 {
        let at = |far: f64, t: f64| {
            let values = self.at(frames, li, t);
            if far.is_infinite() || inert(e, &values) { far } else { far.max(one(&values)) }
        };
        let of = of.map(f64::to_bits);
        let known = kept.get().filter(|(asked, _)| *asked == of && !self.expressed && self.chosen.is_empty());
        let far = known.map_or_else(
            || {
                let far = self.times.iter().fold(0.0, |far, &t| at(far, t));
                kept.set(Some((of, far)));
                far
            },
            |(_, far)| far,
        );
        if self.moving.is_empty() && self.chosen.is_empty() { far } else { at(far, now) }
    }
}

/// packEffectInert.
pub fn inert(e: &PackEffect, values: &[f32]) -> bool {
    if let Some(t) = &e.text {
        return t.inert(values).unwrap_or(false);
    }
    // SAFETY: the effect's own function, its values.
    e.api.inert.is_some_and(|f| unsafe { f(values.as_ptr(), values.len() as i32) } != 0)
}

/// Whether at these values the effect looks the same however large the picture is that it
/// is run over (`Effect::any_size`): WFX_ALIKE, WFX_ALIKE_INSIDE, or 0 where it does not.
pub(crate) fn at_any_size(e: &PackEffect, values: &[f32]) -> i32 {
    match &e.text {
        Some(t) => t.any_size(values),
        // SAFETY: the effect's own function, its values.
        None => e.api.any_size.map_or(0, |f| unsafe { f(values.as_ptr(), values.len() as i32) }),
    }
}

/// What the effect says of its reach at these values: none when it says
/// nothing.
pub(crate) fn reach_of(e: &PackEffect, values: &[f32], scale: f64) -> Option<f64> {
    match &e.text {
        Some(t) => t.reach(values, scale),
        // SAFETY: the effect's own function, its values.
        None => e.api.reach.map(|f| unsafe { f(values.as_ptr(), values.len() as i32, scale) }),
    }
}

/// Whether the effect says how far from a pixel it reads.
pub(crate) fn says_what_it_reads(e: &PackEffect) -> bool {
    #[cfg(test)]
    if SILENT.with(std::cell::Cell::get) {
        return false;
    }
    e.text.as_ref().map_or(e.api.reads.is_some(), |t| t.says_what_it_reads())
}

/// What the effect says of itself by its flags.
pub(crate) fn flags_of(e: &PackEffect) -> u32 {
    #[cfg(test)]
    if SILENT.with(std::cell::Cell::get) {
        return e.api.flags & !(wavy_sdk::WFX_CLEAR_BEYOND | wavy_sdk::WFX_ALONG_EDGES);
    }
    e.api.flags
}

#[cfg(test)]
thread_local! {
    /// Every effect taken for one that says nothing of what it reads, as another's
    /// may.
    pub(crate) static SILENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the effect takes all of the layer, by its flags: its box, however
/// little of it shows.
pub(crate) fn takes_the_layer(e: &PackEffect) -> bool {
    takes_by(e.api.flags)
}

/// The same of an effect of such `flags`.
pub(crate) fn takes_by(flags: u32) -> bool {
    flags & (wavy_sdk::WFX_WHOLE_LAYER | wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0
}

/// How far from a pixel the effect reads at these values, on a layer whose box
/// is `b`, in the layer's units: what it says itself, or 0 where a pixel is
/// made from itself alone -- by its word (WFX_PER_PIXEL), or by its nature: a
/// span of colours is told no places. Infinite where that may be anywhere, or
/// where it cannot be told.
pub fn reads_of(l: &Layer, e: &PackEffect, values: &[f32], b: Rect) -> f64 {
    if !says_what_it_reads(e) {
        let alone = e.api.flags & WFX_PER_PIXEL != 0 && !e.by_the_picture || e.api.span.is_some();
        return if alone && !takes_the_layer(e) { 0.0 } else { f64::INFINITY };
    }
    let data = DataHold::new(l, e);
    let context = context_for(32, b, 1.0, 0.0, 0.0, Some(&data));
    let far = match &e.text {
        Some(t) => t.reads(values, &context),
        // SAFETY: the effect's own function, its values.
        None => e.api.reads.map(|f| unsafe { f(values.as_ptr(), values.len() as i32, 1.0, &context) }),
    };
    told_far(far)
}

/// Whether the effect goes by its layer's box: it takes all of the layer
/// (WFX_WHOLE_LAYER), and does not say that it reads what lies beneath an Effect
/// Layer round the part that one covers (`Effect::reads_beneath`).
pub(crate) fn goes_by_the_box(e: &PackEffect) -> bool {
    flags_of(e) & wavy_sdk::WFX_WHOLE_LAYER != 0 && !says_what_it_reads_beneath(e)
}

/// Whether what one that goes by its layer's box draws lies along the edges of what
/// it is given, within them (WFX_ALONG_EDGES).
pub(crate) fn draws_along_the_edges(e: &PackEffect) -> bool {
    flags_of(e) & wavy_sdk::WFX_ALONG_EDGES != 0
}

/// Whether the effect says how far round the picture it is to make it reads what
/// lies beneath an Effect Layer.
pub(crate) fn says_what_it_reads_beneath(e: &PackEffect) -> bool {
    #[cfg(test)]
    if SILENT.with(std::cell::Cell::get) {
        return false;
    }
    e.text.as_ref().map_or(e.api.reads_beneath.is_some(), |t| t.says_what_it_reads_beneath())
}

/// How far past the picture it is to make on an Effect Layer the effect reads what
/// lies beneath, in the layer's units: the part the layer covers, `size` large, and
/// `round` that on every side. Infinite where that may be anywhere, or where it
/// cannot be told.
pub(crate) fn reads_beneath_of(l: &Layer, e: &PackEffect, values: &[f32], (w, h): (f64, f64), round: f64) -> f64 {
    let data = DataHold::new(l, e);
    let mut context = context_for(32, Rect::new(round, round, w, h), 1.0, 0.0, 0.0, Some(&data));
    (context.raster_width, context.raster_height) = ((w + 2.0 * round).ceil() as i32, (h + 2.0 * round).ceil() as i32);
    let far = match &e.text {
        Some(t) => t.reads_beneath(values, &context),
        // SAFETY: the effect's own function, its values.
        None => e.api.reads_beneath.map(|f| unsafe { f(values.as_ptr(), values.len() as i32, 1.0, &context) }),
    };
    told_far(far)
}

/// How far an effect says it reads, where that is less than anywhere.
fn told_far(far: Option<f64>) -> f64 {
    match far {
        Some(far) if far < ALL_OF_IT => far.max(0.0),
        // (Nor is a broken answer, not a number, one to go by.)
        _ => f64::INFINITY,
    }
}

/// Further than this from a pixel is anywhere: no layer is so large.
const ALL_OF_IT: f64 = 1e9;

/// Whether the effect moves with time at these values (WFX_MOVES_ALONE and
/// its varies()).
pub fn moves_alone(e: &PackEffect, values: &[f32]) -> bool {
    if e.api.flags & wavy_sdk::WFX_MOVES_ALONE == 0 {
        return false;
    }
    match &e.text {
        Some(t) => t.varies(values).unwrap_or(true),
        // SAFETY: the effect's own function, its values.
        None => e.api.varies.is_none_or(|f| unsafe { f(values.as_ptr(), values.len() as i32) } != 0),
    }
}

/// controlState: whether parameter `index`'s control is of use at these
/// values -- 0, or WFX_CONTROL_DIMMED and/or WFX_CONTROL_HIDDEN (SDK 7).
pub fn control_state(e: &PackEffect, values: &[f32], index: usize) -> u32 {
    match &e.text {
        Some(t) => t.control_state(values, index as i32).unwrap_or(0),
        // SAFETY: the effect's own function, its values.
        None => e.api.control_state.map_or(0, |f| unsafe { f(values.as_ptr(), values.len() as i32, index as i32) }),
    }
}

/// Parameter `index`'s help, the effect's own words for it (SDK 7); empty
/// for none.
pub fn help(e: &PackEffect, index: usize) -> String {
    if e.api.help.is_null() || index >= parameters(&e.api).len() {
        return String::new();
    }
    // SAFETY: an SDK 7 description's help holds one entry a parameter.
    text(unsafe { *e.api.help.add(index) })
}

/// shaderRounds: how many rounds a shader runs at these values, for the
/// raster the context names. An effect with process() leaves a run to it by
/// asking for none (or for more than 64).
pub fn shader_rounds(e: &PackEffect, values: &[f32], context: &Context) -> i32 {
    if let Some(t) = &e.text {
        return t.passes(values, context).unwrap_or(1);
    }
    let Some(f) = e.api.shader_passes else { return 1 };
    // SAFETY: the effect's own function, its values, the context alive.
    let rounds = unsafe { f(values.as_ptr(), values.len() as i32, context) };
    if e.api.process.is_some() {
        if (1..=64).contains(&rounds) {
            rounds
        } else {
            0
        }
    } else {
        rounds.clamp(1, 64)
    }
}

/// The effect as the card would draw it at these values over a raster of this
/// size, or over a `part` of that as though there were no more of it, `through` of
/// it let through; none where it is the processor's, or the card has not made its
/// shader ready yet.
pub fn on_card(e: &PackEffect, values: &[f32], (width, height): (i32, i32), part: Option<wavy_gpu::Part>, w: When, through: f64) -> Option<crate::card::Drawing> {
    let on = e.card.as_ref()?;
    if values.len() > 256 || !crate::card::ready(on, || vec![values.to_vec(), default_values(e)]) {
        return None;
    }
    let ((width, height), w) = part.map_or(((width, height), w), |part| (part.size, w.from(part.at)));
    let mut context = context_for(32, w.b, w.scale, w.seconds, w.frame, None);
    context.raster_width = width;
    context.raster_height = height;
    let rounds = shader_rounds(e, values, &context);
    if rounds < 1 {
        return None;
    }
    let inputs = shader_inputs(values, &context);
    let uniforms = wavy_gpu::Uniforms {
        values: values.to_vec(),
        depth: inputs.depth,
        seconds: inputs.seconds,
        frame: inputs.frame,
        scale: inputs.scale,
        box_: inputs.box_,
    };
    let step = wavy_gpu::Step { work: wavy_gpu::Work::Shader { shader: on.shader().clone(), uniforms, rounds, part }, through: through as f32, expected: None, halves: e.api.flags & wavy_sdk::WFX_HALVES != 0, exact: false, seen: None };
    Some(crate::card::Drawing { serial: on.serial, step })
}

/// The rounds the effect's shader runs over such a raster (1 where it has
/// none), told with what the processor took of it.
pub fn rounds_for(e: &PackEffect, values: &[f32], width: i32, height: i32, w: When) -> i32 {
    let mut context = context_for(32, w.b, w.scale, w.seconds, w.frame, None);
    context.raster_width = width;
    context.raster_height = height;
    shader_rounds(e, values, &context).max(1)
}

/// shaderInputs: what a shader reads besides its pixels.
fn shader_inputs(values: &[f32], context: &Context) -> Inputs {
    Inputs {
        values: values.as_ptr(),
        value_count: values.len() as i32,
        seconds: context.seconds as f32,
        frame: context.frame as f32,
        scale: context.scale as f32,
        box_: [context.box_x as f32, context.box_y as f32, context.box_width as f32, context.box_height as f32],
        depth: context.depth,
        pass: 0,
        passes: 1,
        raster_width: context.raster_width,
        raster_height: context.raster_height,
    }
}

/// The bytes a WFX_DATA parameter holds for the layer (packEffectData).
pub fn data(l: &Layer, e: &PackEffect, id: &str) -> Vec<u8> {
    match stored(l, e).and_then(|s| s.get(id)) {
        Some(Json::String(t)) => crate::base64(t.as_bytes()),
        _ => Vec::new(),
    }
}

/// packEffectDescription: the effect's own line about what it holds, or
/// nothing.
pub fn description(l: &Layer, e: &PackEffect) -> String {
    let Some(f) = e.api.describe else { return String::new() };
    let data = DataHold::new(l, e);
    let context = context_for(32, Rect::NULL, 1.0, 0.0, 0.0, Some(&data));
    let mut words = [0u8; 1024];
    // SAFETY: the effect's own function, told the room it has for its words.
    let length = unsafe { f(&context, words.as_mut_ptr().cast(), words.len() as i32) };
    String::from_utf8_lossy(&words[..length.clamp(0, words.len() as i32) as usize]).into_owned()
}

/// layerSwayPinsAnimated: the Sway pins carry keys.
fn sway_pins_animated(l: &Layer, e: &PackEffect) -> bool {
    let bytes = data(l, e, "pins");
    if bytes.len() < 12 || &bytes[..4] != b"WSWY" {
        return false;
    }
    let record = u16::from_le_bytes([bytes[6], bytes[7]]);
    let count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let length = 12u64 + u64::from(count) * u64::from(record);
    if length > bytes.len() as u64 {
        return false;
    }
    let end = length as usize;
    end > 0 && bytes.len() >= end + 8 && &bytes[end..end + 4] == b"WPKY"
}

/// packEffectDataAnimates: what the effect holds moves it (Sway's keyed pins).
pub fn pins_move(l: &Layer, e: &PackEffect) -> bool {
    e.id == "Sway" && sway_pins_animated(l, e)
}

/// packEffectIdle: changes nothing, and no pin of it moves.
pub fn idle(l: &Layer, e: &PackEffect, values: &[f32]) -> bool {
    inert(e, values) && !pins_move(l, e)
}

/// A layer's data for one call: the bytes, and the list pointing at them.
pub struct DataHold {
    ids: Vec<std::ffi::CString>,
    bytes: Vec<Vec<u8>>,
    items: Vec<Data>,
    /// The Main and the moment this thread draws, kept for the call: what
    /// `Context::sound` measures, from whichever worker asks.
    moment: crate::sound::SoundMoment,
}

impl DataHold {
    pub fn new(l: &Layer, e: &PackEffect) -> DataHold {
        let mut hold = DataHold { ids: Vec::new(), bytes: Vec::new(), items: Vec::new(), moment: crate::sound::current_moment() };
        for id in &e.data_ids {
            hold.ids.push(std::ffi::CString::new(id.as_str()).unwrap_or_default());
            hold.bytes.push(data(l, e, id));
        }
        for (id, bytes) in hold.ids.iter().zip(&hold.bytes) {
            hold.items.push(Data { id: id.as_ptr(), bytes: if bytes.is_empty() { std::ptr::null() } else { bytes.as_ptr() }, size: bytes.len() as i32 });
        }
        hold
    }
}

/// hostParallelFor: the effect's rows shared out over the workers.
unsafe extern "C" fn host_parallel_for(count: i32, job: Option<Job>, user: *mut c_void) {
    let Some(job) = job else { return };
    if count <= 0 {
        return;
    }
    let parts = crate::share::row_parts(count as usize) as i64;
    let user = user as usize;
    if parts == 1 {
        // SAFETY: the effect's job, all its rows.
        unsafe { job(0, count, user as *mut c_void) };
        return;
    }
    crate::reserve::each(parts as usize, |k| {
        let begin = (i64::from(count) * k as i64 / parts) as i32;
        let end = (i64::from(count) * (k as i64 + 1) / parts) as i32;
        if begin < end {
            // SAFETY: the effect's job, its own rows.
            unsafe { job(begin, end, user as *mut c_void) };
        }
    });
}

/// contextFor.
pub fn context_for(depth: i32, b: Rect, scale: f64, seconds: f64, frame: f64, data: Option<&DataHold>) -> Context {
    let (data_count, data_items) = match data {
        Some(d) if !d.items.is_empty() => (d.items.len() as i32, d.items.as_ptr()),
        _ => (0, std::ptr::null()),
    };
    Context {
        struct_size: std::mem::size_of::<Context>() as u32,
        depth,
        seconds,
        frame,
        scale,
        box_x: b.x,
        box_y: b.y,
        box_width: b.w,
        box_height: b.h,
        parallel_for: Some(host_parallel_for),
        data_count,
        data: data_items,
        origin_x: 0,
        origin_y: 0,
        raster_width: 0,
        raster_height: 0,
        // The Main's sound at the moment this thread draws (an effect flagged
        // WFX_HEARS_SOUND asks for it); other layers and other moments are given
        // by `run_over`, to the effects that ask for them.
        sound: Some(crate::sound::host_sound),
        sound_host: data.map_or(std::ptr::null(), |d| (&d.moment as *const crate::sound::SoundMoment).cast::<c_void>()),
        layer_picture: None,
        layer_host: std::ptr::null(),
        layer_picture_at: None,
        times_host: std::ptr::null(),
        // The Main's rate: the Main this thread draws, or the time's own frames
        // over its seconds where none is being drawn (0 at time 0).
        frames_per_second: {
            // SAFETY: a moment this thread's draw set, still going on.
            let drawing = data.and_then(|d| unsafe { d.moment.scene() });
            match drawing {
                Some(s) if s.fps > 0 => f64::from(s.fps),
                _ if seconds > 0.0 => frame / seconds,
                _ => 0.0,
            }
        },
        wanted: std::ptr::null(),
        given: std::ptr::null(),
        squares_across: 0,
        squares_down: 0,
    }
}

/// What a pressed button says back (PressReply): the data it changed, by
/// id (empty bytes: taken away), and a word for the person.
#[derive(Default, Debug)]
pub struct Pressed {
    pub changed: Vec<(String, Vec<u8>)>,
    pub message: String,
}

unsafe extern "C" fn press_set_data(host: *mut c_void, id: *const c_char, bytes: *const u8, size: i32) {
    if host.is_null() || id.is_null() {
        return;
    }
    // SAFETY: `host` is the Pressed `press` handed over, alive for the call;
    // `id` a C string and `bytes` `size` bytes of the effect's.
    let reply = unsafe { &mut *(host as *mut Pressed) };
    let id = unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned();
    let bytes = if bytes.is_null() || size <= 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(bytes, size as usize) }.to_vec() };
    match reply.changed.iter_mut().find(|(k, _)| *k == id) {
        Some(kept) => kept.1 = bytes,
        None => reply.changed.push((id, bytes)),
    }
}

unsafe extern "C" fn press_message(host: *mut c_void, text: *const c_char) {
    if host.is_null() || text.is_null() {
        return;
    }
    // SAFETY: as press_set_data.
    unsafe { (*(host as *mut Pressed)).message = CStr::from_ptr(text).to_string_lossy().into_owned() };
}

/// pressPackButton: the effect told its button `button` was pressed, with
/// the layer's values at its frame `t` and the picture going into it
/// (straight float RGBA, rows top down, `width` by `height`) and what that
/// picture is (`note`). What it gives back (0: done), and what it said --
/// the data it changed only when it was done.
#[allow(clippy::too_many_arguments)]
pub fn press(e: &PackEffect, button: &str, l: &Layer, frames: &Frames, li: usize, t: f64, picture: Option<(&[f32], usize, usize)>, note: &str) -> (i32, Pressed) {
    press_with_values(e, button, l, &values(l, e, frames, li, t), t, picture, note)
}

/// The same with the effect's values at the frame worked out already: what
/// a thread of its own can run, the effect keeping its window open for as
/// long as someone works in it.
pub fn press_with_values(e: &PackEffect, button: &str, l: &Layer, values: &[f32], t: f64, picture: Option<(&[f32], usize, usize)>, note: &str) -> (i32, Pressed) {
    let Some(pressed) = e.api.pressed else { return (-1, Pressed::default()) };
    let data = DataHold::new(l, e);
    let (w, h) = picture.map_or((0, 0), |(_, w, h)| (w, h));
    let context = context_for(32, Rect::new(0.0, 0.0, w as f64, h as f64), 1.0, 0.0, t, Some(&data));
    let id = std::ffi::CString::new(button).unwrap_or_default();
    let said = std::ffi::CString::new(note).unwrap_or_default();
    let mut reply = Pressed::default();
    let (pixels, width, height, stride) = match picture {
        Some((p, w, h)) if p.len() >= w * h * 4 && w > 0 && h > 0 => (p.as_ptr(), w as i32, h as i32, (w * 16) as i32),
        _ => (std::ptr::null(), 0, 0, 0),
    };
    let press = Press {
        struct_size: std::mem::size_of::<Press>() as u32,
        context: &context,
        values: values.as_ptr(),
        value_count: values.len() as i32,
        picture: pixels,
        picture_width: width,
        picture_height: height,
        picture_stride: stride,
        picture_note: if note.is_empty() { std::ptr::null() } else { said.as_ptr() },
        host: &mut reply as *mut Pressed as *mut c_void,
        set_data: Some(press_set_data),
        message: Some(press_message),
    };
    // SAFETY: the effect's own entry point, given what its SDK describes,
    // all of it alive until it returns.
    let result = unsafe { pressed(id.as_ptr(), &press) };
    if result != 0 {
        reply.changed.clear();
    }
    (result, reply)
}

/// packEffectPerPixel.
pub fn per_pixel(e: &PackEffect) -> bool {
    e.api.flags & WFX_PER_PIXEL != 0
        && e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) == 0
        && e.api.supported_depths & 4 != 0
}

/// When the effect is run: the box its layer covers in the raster, the
/// raster's scale, and the time.
#[derive(Clone, Copy)]
pub struct When {
    pub b: Rect,
    pub scale: f64,
    pub seconds: f64,
    pub frame: f64,
}

impl When {
    /// The same where only a part of the raster is there, from (x, y) on.
    pub(crate) fn from(self, (x, y): (i32, i32)) -> When {
        When { b: Rect::new(self.b.x - f64::from(x), self.b.y - f64::from(y), self.b.w, self.b.h), ..self }
    }
}

/// The format an effect takes its pixels in.
fn format_for(e: &PackEffect) -> Option<(i32, Format)> {
    let depths = e.api.supported_depths;
    let premultiplied = e.api.flags & WFX_PREMULTIPLIED != 0;
    if depths & 4 != 0 {
        Some((32, if premultiplied { Format::F32Pm } else { Format::F32 }))
    } else if depths & 1 != 0 {
        Some((8, if premultiplied { Format::Pm8 } else { Format::Straight8 }))
    } else {
        // 16 bits a channel alone: not drawn here yet.
        None
    }
}

/// The pictures an effect may ask for while it runs: another layer's, by its
/// place in the Main (WFX_SEES_LAYERS), where it lies or stretched over this
/// layer's box; and its own layer's `frames` from the moment drawn
/// (WFX_SEES_TIMES).
pub struct Asks<'a> {
    pub layer: &'a dyn Fn(i32, bool) -> Option<tiny_skia::Pixmap>,
    pub at: &'a dyn Fn(f64) -> Option<std::sync::Arc<Still>>,
}

/// What the callbacks are told besides: who answers, and the form and size of
/// the pixels the effect was handed.
struct PictureHost<'a> {
    asks: &'a Asks<'a>,
    format: Format,
    width: i32,
    height: i32,
}

/// handOverPicture: `picture` into an effect's buffer in the form its own
/// pixels are in: 1 when there was a picture of the right size to give, else 0
/// with `out` cleared.
unsafe fn hand_over(picture: Option<&tiny_skia::Pixmap>, host: &PictureHost, out: *mut c_void, stride: i32) -> i32 {
    let pixel = match host.format {
        Format::F32 | Format::F32Pm => 16,
        _ => 4,
    };
    let bytes = host.width.max(0) as usize * pixel;
    if out.is_null() || host.width <= 0 || host.height <= 0 || stride < 0 || (stride as usize) < bytes {
        return 0;
    }
    // SAFETY: the effect's buffer, `height` rows `stride` bytes apart.
    let row = |y: usize| unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>().add(y * stride as usize), bytes) };
    let picture = picture.filter(|p| p.width() as i32 == host.width && p.height() as i32 == host.height);
    let Some(picture) = picture else {
        for y in 0..host.height as usize {
            row(y).fill(0);
        }
        return 0;
    };
    // Straight into the effect's buffer: one that gathers many moments asks
    // for a picture this size for each.
    crate::pixels::hand_out(picture, host.format, out.cast(), stride as usize);
    1
}

unsafe extern "C" fn host_layer_picture(context: *const Context, layer: i32, placed: i32, out: *mut c_void, stride: i32) -> i32 {
    if context.is_null() || (*context).layer_host.is_null() {
        return 0;
    }
    // SAFETY: the PictureHost `run_over` set, alive for the call.
    let host = &*((*context).layer_host as *const PictureHost);
    let picture = if layer >= 0 { (host.asks.layer)(layer, placed == 1) } else { None };
    hand_over(picture.as_ref(), host, out, stride)
}

unsafe extern "C" fn host_layer_picture_at(context: *const Context, frames: f64, out: *mut c_void, stride: i32) -> i32 {
    if context.is_null() || (*context).times_host.is_null() {
        return 0;
    }
    // SAFETY: as host_layer_picture.
    let host = &*((*context).times_host as *const PictureHost);
    let picture = if frames.is_finite() { (host.asks.at)(frames) } else { None };
    hand_over(picture.as_deref().map(Still::pixels), host, out, stride)
}

/// runPackEffectInPlace: the effect over the whole raster, in the format
/// it takes; one that fails leaves the raster as it was.
pub fn run_in_place(image: &mut Image, l: &Layer, e: &PackEffect, values: &[f32], w: When) {
    run_in_place_with(image, l, e, values, w, None);
}

/// The same with the pictures the effect may ask for.
pub fn run_in_place_with(image: &mut Image, l: &Layer, e: &PackEffect, values: &[f32], w: When, asks: Option<&Asks>) {
    run_over(image, None, l, e, values, w, asks);
}

/// The same over a `part` of the raster as though there were no more of it, `w` as it
/// is of that: where it lies, for an effect that can take it so
/// (`takes_a_part_in_place`), its rows then further apart than they are long; for any
/// other cut out and put back.
pub(crate) fn run_over_a_part(image: &mut Image, part: wavy_gpu::Part, l: &Layer, e: &PackEffect, values: &[f32], w: When, asks: Option<&Asks>) {
    if takes_a_part_in_place(e) {
        return run_over(image, Some(part), l, e, values, w, asks);
    }
    let mut made = image.part(part);
    run_over(&mut made, None, l, e, values, w, asks);
    image.put(&made, part.at);
}

/// Whether the effect takes a part of a raster where that lies: by its process(), told
/// how far apart the rows are. One made when no raster had them further apart than they
/// are long may have gone by that; one that says WFX_ALONG_EDGES was not.
pub(crate) fn takes_a_part_in_place(e: &PackEffect) -> bool {
    e.legacy.is_none() && e.api.process.is_some() && draws_along_the_edges(e)
}

/// The effect over the whole raster, or over a `part` of it where that lies, by its
/// process().
fn run_over(image: &mut Image, part: Option<wavy_gpu::Part>, l: &Layer, e: &PackEffect, values: &[f32], w: When, asks: Option<&Asks>) {
    if e.own.is_some() {
        return crate::own::run(image, l, e, values, w, false);
    }
    if let Some(plugin) = &e.legacy {
        crate::legacy::run(image, plugin, values);
        return;
    }
    let Some(process) = e.api.process else {
        // A shader and nothing else (SDK 10): the rounds the card would run,
        // run on every core here, on straight float as the card has them. One
        // that fails leaves the picture as it was.
        let Some(program) = e.program.as_deref() else { return };
        let taken = std::mem::replace(image, Image::new(0, 0, Format::Pm8));
        let working = taken.into_format(Format::F32);
        let (width, height) = (working.width, working.height);
        let mut context = context_for(32, w.b, w.scale, w.seconds, w.frame, None);
        context.raster_width = width;
        context.raster_height = height;
        let rounds = if values.len() > 256 { 0 } else { shader_rounds(e, values, &context) };
        let inputs = shader_inputs(values, &context);
        let done = (rounds >= 1)
            .then(|| crate::wfxs::run_rounds(program, working.floats(), width, height, &inputs, rounds, (0, 0), (width, height), crate::effects::rows()))
            .flatten();
        *image = match done {
            Some(floats) => Image { width, height, format: Format::F32, store: crate::pixels::Store::Floats(floats) },
            None => working,
        };
        return;
    };
    let Some((depth, format)) = format_for(e) else { return };
    // In another format: the effect's own picture made from this one, which
    // is kept as it was for an effect that fails (as the Qt program keeps
    // the QImage it converted from) -- no copy made first to be converted.
    let (mut working, original) = if image.format == format {
        (std::mem::replace(image, Image::new(0, 0, Format::Pm8)), None)
    } else {
        (image.converted(format), Some(std::mem::replace(image, Image::new(0, 0, Format::Pm8))))
    };
    let data = DataHold::new(l, e);
    let mut context = context_for(depth, w.b, w.scale, w.seconds, w.frame, Some(&data));
    let ((x, y), (width, height)) = part.map_or(((0, 0), (working.width, working.height)), |part| (part.at, part.size));
    context.raster_width = width;
    context.raster_height = height;
    let host = asks.map(|asks| PictureHost { asks, format, width, height });
    if let Some(host) = &host {
        let host = (host as *const PictureHost).cast::<c_void>();
        if e.api.flags & wavy_sdk::WFX_SEES_LAYERS != 0 {
            context.layer_picture = Some(host_layer_picture);
            context.layer_host = host;
        }
        if e.api.flags & wavy_sdk::WFX_SEES_TIMES != 0 {
            context.layer_picture_at = Some(host_layer_picture_at);
            context.times_host = host;
        }
    }
    let (pixels, stride) = working.raw();
    let pixel = stride as usize / working.width.max(1) as usize;
    // SAFETY: the part lies within the raster.
    let pixels = unsafe { pixels.cast::<u8>().add(y as usize * stride as usize + x as usize * pixel).cast::<c_void>() };
    // SAFETY: the picture is width x height with that stride, the values
    // the effect's own count.
    let failed = unsafe { process(pixels, width, height, stride, values.as_ptr(), values.len() as i32, &context) };
    *image = match (failed != 0, original) {
        (true, Some(original)) => original,
        _ => working,
    };
}

/// The raster's own pixels an effect may read more than it says (needs.rs has them too).
const BETWEEN: f64 = 4.0;

/// What of the picture it is given an effect of a pack makes these squares of its own from.
/// None where it is not one to be run in part (`run_in_part`), nor what comes before it.
pub(crate) fn made_from(l: &Layer, e: &PackEffect, values: &[f32], w: When, size: (i32, i32), wanted: &Wanted) -> Option<Wanted> {
    let rounds = rounds_here(e, values, size, w)?;
    if per_pixel(e) && !e.by_the_picture {
        return Some(wanted.clone());
    }
    from_where(l, e, values, w, size, wanted, rounds, 1)
}

/// The rounds of its shader that the processor runs such an effect in over a part of a
/// picture this large (0: by its process(), or pixel by pixel). None where it is not one to
/// be run in part.
pub(crate) fn rounds_here(e: &PackEffect, values: &[f32], size: (i32, i32), w: When) -> Option<i32> {
    let by_shader = e.api.process.is_none() && e.program.is_some();
    if e.own.is_some() || e.legacy.is_some() || !by_shader && !matches!(format_for(e), Some((_, Format::F32 | Format::F32Pm | Format::Pm8))) {
        return None;
    }
    if per_pixel(e) && !e.by_the_picture {
        return Some(0);
    }
    if !by_shader && e.api.flags & wavy_sdk::WFX_IN_PARTS == 0 || e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0 {
        return None;
    }
    if by_shader { rounds_in_part(e, values, size, w) } else { Some(0) }
}

/// The rounds of an effect's shader over a raster this large, where every one of them may
/// be drawn over a part of it: a single one, or as many as it says so of
/// (WFX_ROUNDS_IN_PARTS). A text effect's `reads` counts what its rounds read of one another.
fn rounds_in_part(e: &PackEffect, values: &[f32], (width, height): (i32, i32), w: When) -> Option<i32> {
    let mut context = context_for(32, w.b, w.scale, w.seconds, w.frame, None);
    (context.raster_width, context.raster_height) = (width, height);
    let rounds = shader_rounds(e, values, &context);
    (rounds <= 1 || e.text.is_some() || e.api.flags & wavy_sdk::WFX_ROUNDS_IN_PARTS != 0).then_some(rounds)
}

/// The same of one that the card draws by its shader (`on_card`), which makes no more than
/// it is asked for whatever the effect: a little more than need be, and soon told. None
/// where it, or a round of its shader, must have all of the picture.
pub(crate) fn made_from_there(l: &Layer, e: &PackEffect, values: &[f32], w: When, size: (i32, i32), wanted: &Wanted) -> Option<Wanted> {
    if e.own.is_some() || e.legacy.is_some() || e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0 {
        return None;
    }
    let rounds = rounds_in_part(e, values, size, w)?;
    if per_pixel(e) && !e.by_the_picture {
        return Some(wanted.clone());
    }
    from_where(l, e, values, w, size, wanted, rounds, 4)
}

/// By what the effect says of how far it reads, and where, in so many `rounds` of its shader
/// (0: by its process()): asked of so `many` squares a side at a time.
#[allow(clippy::too_many_arguments)]
fn from_where(l: &Layer, e: &PackEffect, values: &[f32], w: When, (width, height): (i32, i32), wanted: &Wanted, rounds: i32, many: usize) -> Option<Wanted> {
    let data = DataHold::new(l, e);
    let mut context = context_for(32, w.b, w.scale, w.seconds, w.frame, Some(&data));
    (context.raster_width, context.raster_height) = (width, height);
    let rounds = f64::from(rounds);
    if let Some(reads_where) = e.api.reads_where {
        let told = wanted.made_from(BETWEEN + rounds, many, |made| {
            let mut from = [f64::NAN; 4];
            // SAFETY: the effect's own function, its values, a box and room for one.
            let told = unsafe { reads_where(values.as_ptr(), values.len() as i32, &context, made.as_ptr(), from.as_mut_ptr()) };
            (told == 1).then_some(from)
        });
        return Some(told.unwrap_or_else(|| wanted.whole()));
    }
    // (One that takes the layer as a whole may go by more of it than it reads round a pixel.)
    if takes_the_layer(e) {
        return Some(wanted.whole());
    }
    let own = Rect::new(w.b.x / w.scale, w.b.y / w.scale, w.b.w / w.scale, w.b.h / w.scale);
    Some(wanted.grown(reads_of(l, e, values, own) * w.scale + BETWEEN + rounds.max(1.0)))
}

/// `run_in_place` where only these squares of the effect's picture are looked at after it,
/// and the picture it is given holds no more than those of `given`: for one `made_from`
/// told that of.
pub(crate) fn run_in_part(image: &mut Image, l: &Layer, e: &PackEffect, values: &[f32], w: When, given: &Wanted, wanted: &Wanted) {
    let taken = std::mem::replace(image, Image::new(0, 0, Format::Pm8));
    let (width, height) = (taken.width, taken.height);
    let Some((depth, format)) = e.api.process.map_or(Some((32, Format::F32)), |_| format_for(e)) else { return };
    let mut working = taken.part_into_format(format, given.squares());
    let data = e.api.process.map(|_| DataHold::new(l, e));
    let mut context = context_for(depth, w.b, w.scale, w.seconds, w.frame, data.as_ref());
    (context.raster_width, context.raster_height) = (width, height);
    let Some(process) = e.api.process else {
        // (As in `run_over`: one that fails leaves the picture as it was.)
        let rounds = if values.len() > 256 { 0 } else { shader_rounds(e, values, &context) };
        let inputs = shader_inputs(values, &context);
        let parts = Some((given.squares(), wanted.squares()));
        let made = e.program.as_deref().and_then(|program| crate::wfxs::run_rounds_in(program, working.floats(), width, height, &inputs, rounds, (0, 0), (width, height), parts, crate::effects::rows()));
        *image = match made {
            Some(floats) => Image { store: Store::Floats(floats), ..working },
            None => working,
        };
        return;
    };
    let (pixels, stride) = working.raw();
    if per_pixel(e) {
        // A row of squares at a time that has any, each a strip of the raster as
        // `run_per_pixel` hands them over.
        struct Rows(*mut c_void, Context);
        // SAFETY: each strip is one worker's alone; the context is only read.
        unsafe impl Sync for Rows {}
        let rows = Rows(pixels, Context { parallel_for: None, ..context });
        let rows = &rows;
        let squares = wanted.squares();
        crate::reserve::each((height.max(0) as usize).div_ceil(SQUARE), |k| {
            let top = (k * SQUARE) as i32;
            if squares.runs(top as usize, width.max(0) as usize).next().is_some() {
                let context = Context { origin_y: rows.1.origin_y + top, ..rows.1 };
                let high = (SQUARE as i32).min(height - top);
                // SAFETY: rows of the raster, this worker's alone.
                unsafe { process(rows.0.cast::<u8>().add(top as usize * stride as usize).cast(), width, high, stride, values.as_ptr(), values.len() as i32, &context) };
            }
        });
    } else {
        ((context.wanted, context.squares_across, context.squares_down), context.given) = (wanted.told(), given.told().0);
        // SAFETY: as in `run_over`, the squares as many as they are said to be.
        unsafe { process(pixels, width, height, stride, values.as_ptr(), values.len() as i32, &context) };
    }
    *image = working;
}

/// Where on a raster so large all that an effect leaves there lies at these values, as it
/// tells (`Effect::lies`): the left, top, right and bottom in pixels, and whether it
/// draws that by itself, whatever the picture it is given. None where it does not tell.
pub(crate) fn lies_of(l: &Layer, e: &PackEffect, values: &[f32], w: When, (width, height): (u32, u32)) -> Option<([f64; 4], bool)> {
    let lies = e.api.lies.filter(|_| e.legacy.is_none())?;
    let data = DataHold::new(l, e);
    let mut context = context_for(32, w.b, w.scale, w.seconds, w.frame, Some(&data));
    (context.raster_width, context.raster_height) = (width as i32, height as i32);
    let mut out = [f64::NAN; 4];
    // SAFETY: the effect's own function, its values, room for four numbers.
    let told = unsafe { lies(values.as_ptr(), values.len() as i32, &context, out.as_mut_ptr()) };
    let known = matches!(told, wavy_sdk::LIES_BY_ITSELF | wavy_sdk::LIES_AS_CUT) && out.iter().all(|v| v.is_finite());
    known.then_some((out, told == wavy_sdk::LIES_BY_ITSELF))
}

/// What an effect draws at these values, as it tells it (`Effect::draws`): asked on a
/// raster `scale` pixels of which are one of its layer's units, whose box is `own`. None
/// where it does not tell, or that is not all there is of it.
pub(crate) fn told_of(l: &Layer, e: &PackEffect, values: &[f32], (own, scale): (Rect, f64), when: (f64, f64)) -> Option<Sketch> {
    unsafe extern "C" fn take(host: *mut c_void, corners: *const f64, count: i32, cuts: i32) {
        // SAFETY: what is told below, and so many corners, by the effect's word.
        let (told, corners) = unsafe { (&mut *host.cast::<Told>(), std::slice::from_raw_parts(corners.cast::<[f64; 2]>(), count.max(0) as usize)) };
        told.take(corners, cuts != 0);
    }
    let middle = (own.w * scale / 2.0, own.h * scale / 2.0);
    let mut told = Told::new(middle, scale);
    let drawing = asked(l, e, values, (own, scale), when, (take, (&raw mut told).cast::<c_void>()))?;
    let place = |p: [f64; 2]| (own.x + p[0] / scale, own.y + p[1] / scale);
    // (As soft at one end as at the other, where they differ by no more than is seen.)
    let [from, to] = [drawing.near_softness, drawing.far_softness];
    let softness = if (from - to).abs() > 0.05 { [from, to].map(|soft| soft / scale) } else { [(from + to) / (2.0 * scale); 2] };
    let paint = Paint {
        near: place(drawing.near),
        far: place(drawing.far),
        colours: [drawing.near_colour, drawing.far_colour],
        softness,
        halo: (drawing.halo.min(1.0), drawing.halo_softness / scale),
    };
    Some(told.done(place([middle.0, middle.1]), paint))
}

/// Whether it tells that: asked the same, and what it tells let go by.
pub(crate) fn tells(l: &Layer, e: &PackEffect, values: &[f32], as_seen: (Rect, f64), when: (f64, f64)) -> bool {
    unsafe extern "C" fn let_go(_: *mut c_void, _: *const f64, _: i32, _: i32) {}
    let mut nobody = 0u64;
    asked(l, e, values, as_seen, when, (let_go, (&raw mut nobody).cast::<c_void>())).is_some()
}

/// Asked so what it draws, its outlines handed to `take`: all that it tells besides.
#[allow(clippy::type_complexity)]
fn asked(l: &Layer, e: &PackEffect, values: &[f32], (own, scale): (Rect, f64), (seconds, frame): (f64, f64), (take, host): (unsafe extern "C" fn(*mut c_void, *const f64, i32, i32), *mut c_void)) -> Option<Drawing> {
    if e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0 {
        return None;
    }
    let draws = e.api.draws.filter(|_| e.legacy.is_none())?;
    let data = DataHold::new(l, e);
    // (Its box in the raster's corner: nothing is cut off at the edges of that.)
    let b = Rect::new(0.0, 0.0, own.w * scale, own.h * scale);
    let mut context = context_for(32, b, scale, seconds, frame, Some(&data));
    (context.raster_width, context.raster_height) = (b.w.ceil().max(1.0) as i32, b.h.ceil().max(1.0) as i32);
    let black = [0.0, 0.0, 0.0, 1.0];
    let mut drawing = Drawing {
        struct_size: std::mem::size_of::<Drawing>() as u32,
        reserved: 0,
        host,
        outline: Some(take),
        near: [0.0; 2],
        far: [0.0; 2],
        near_colour: black,
        far_colour: black,
        near_softness: 0.0,
        far_softness: 0.0,
        halo: 0.0,
        halo_softness: 0.0,
    };
    // SAFETY: the effect's own function, its values, and what it is to tell.
    let all = unsafe { draws(values.as_ptr(), values.len() as i32, &context, &mut drawing) } == 1;
    let numbers = [drawing.near_softness, drawing.far_softness, drawing.halo, drawing.halo_softness];
    let known = numbers.iter().all(|v| v.is_finite() && *v >= 0.0)
        && drawing.near.iter().chain(&drawing.far).all(|v| v.is_finite())
        && drawing.near_colour.iter().chain(&drawing.far_colour).all(|v| v.is_finite());
    (all && known).then_some(drawing)
}

/// What an effect that draws by itself has made ready, to be told how much of each
/// pixel of a raster it covers there (`Effect::covers`): asked a few rows at a time,
/// on as many threads as there are.
pub(crate) struct Covering<'a> {
    e: &'a PackEffect,
    prepared: *mut c_void,
    context: Context,
    /// What the context points at.
    _data: Box<DataHold>,
}
// SAFETY: what an effect prepared is asked for on several threads at once, by its
// word (`Effect::covers`), and nobody writes to the context or what it points at.
unsafe impl Send for Covering<'_> {}
unsafe impl Sync for Covering<'_> {}

impl<'a> Covering<'a> {
    /// None for one that does not tell, or goes by its layer's picture at these values.
    pub(crate) fn new(l: &'a Layer, e: &'a PackEffect, values: &[f32], w: When, (width, height): (i32, i32)) -> Option<Covering<'a>> {
        // (Nor of one that looks at more than its own layer now.)
        if e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0 {
            return None;
        }
        let (Some(_), Some(prepare), Some(_), None) = (e.api.covers, e.api.prepare, e.api.release, &e.legacy) else { return None };
        let data = Box::new(DataHold::new(l, e));
        let mut context = context_for(32, w.b, w.scale, w.seconds, w.frame, Some(&*data));
        (context.raster_width, context.raster_height) = (width, height);
        // SAFETY: the effect's own function, its values.
        let prepared = unsafe { prepare(values.as_ptr(), values.len() as i32, &context) };
        (!prepared.is_null()).then_some(Covering { e, prepared, context, _data: data })
    }

    /// The rows of the raster from `top` on, written over `amount`.
    pub(crate) fn rows(&self, amount: &mut [f32], top: i32) -> bool {
        let width = self.context.raster_width;
        let height = (amount.len() / width.max(1) as usize) as i32;
        let part = Context { origin_y: top, parallel_for: None, ..self.context };
        // SAFETY: `height` rows of `width` floats, and what its prepare made.
        self.e.api.covers.is_some_and(|covers| unsafe { covers(amount.as_mut_ptr(), width, height, width * 4, self.prepared, &part) } == 0)
    }
}

impl Drop for Covering<'_> {
    fn drop(&mut self) {
        if let Some(release) = self.e.api.release {
            // SAFETY: what its prepare made, asked for no longer.
            unsafe { release(self.prepared) };
        }
    }
}

/// How much of each pixel is covered on the mean of `each`, all of a raster of `width`
/// by `height`: a few rows of all of them at a time, the fewer the wider it is, so that
/// what is worked on stays in the processor's own memory. None where one of them does not
/// tell after all.
pub(crate) fn covered(each: &[Covering], width: usize, height: usize) -> Option<Vec<u8>> {
    let at_once = (24_576 / width.max(1)).clamp(8, 32) / 8 * 8;
    let of = 255.0 / each.len() as f32;
    let told = std::sync::atomic::AtomicBool::new(true);
    let mut mean = vec![0u8; width * height];
    crate::share::rows(&mut mean, width, width * each.len(), |first, rows| {
        let mut sums = vec![0f32; width * at_once];
        let mut amount = sums.clone();
        for (n, rows) in rows.chunks_mut(width * at_once).enumerate() {
            let (sums, amount) = (&mut sums[..rows.len()], &mut amount[..rows.len()]);
            sums.fill(0.0);
            for one in each {
                if !one.rows(amount, (first + n * at_once) as i32) {
                    return told.store(false, std::sync::atomic::Ordering::Relaxed);
                }
                sums.iter_mut().zip(&*amount).for_each(|(sum, a)| *sum += a);
            }
            // (One that tells of more than all there is, or of no number, is held to 255.)
            rows.iter_mut().zip(&*sums).for_each(|(a, sum)| *a = (sum * of + 0.5) as u8);
        }
    });
    told.into_inner().then_some(mean)
}

/// runPerPixelPacks: effects that each work pixel by pixel, run as one a
/// strip of sixteen rows at a time, every strip widened to float, worked on
/// by all of them and narrowed to `output`. False (and the raster as it
/// was) where one of them cannot be run so or fails.
pub fn run_per_pixel(image: &mut Image, output: Format, steps: &[(&PackEffect, Vec<f32>)], l: &Layer, w: When) -> bool {
    if steps.is_empty() || steps.iter().any(|(e, _)| !per_pixel(e) || (e.api.process.is_none() && e.program.is_none())) {
        return false;
    }
    let (width, height) = (image.width, image.height);
    let data: Vec<DataHold> = steps.iter().map(|(e, _)| DataHold::new(l, e)).collect();
    let contexts: Shared<Vec<Context>> = Shared(data
        .iter()
        .map(|d| {
            let mut c = context_for(32, w.b, w.scale, w.seconds, w.frame, Some(d));
            c.parallel_for = None;
            c.raster_width = width;
            c.raster_height = height;
            c
        })
        .collect());
    // A shader works in straight colour, whatever the flag says of process().
    let formats: Vec<Format> =
        steps.iter().map(|(e, _)| if e.api.flags & WFX_PREMULTIPLIED != 0 && e.api.process.is_some() { Format::F32Pm } else { Format::F32 }).collect();
    const STRIP: i32 = 16;
    let source = &*image;
    let run_strip = |n: i32| -> Option<Image> {
        let top = n * STRIP;
        let rows = STRIP.min(height - top);
        let mut working = source.strip(top, rows, formats[0]);
        for (k, (e, values)) in steps.iter().enumerate() {
            if working.format != formats[k] {
                working = working.into_format(formats[k]);
            }
            let mut context = contexts.get()[k];
            context.origin_y += top;
            let Some(process) = e.api.process else {
                // Its shader, on this strip, told where the strip lies in
                // the raster; the strip is a worker's already.
                let rounds = shader_rounds(e, values, &context);
                let inputs = shader_inputs(values, &context);
                let origin = (context.origin_x, context.origin_y);
                let raster = (context.raster_width, context.raster_height);
                let floats = crate::wfxs::run_rounds(e.program.as_deref()?, working.floats(), width, rows, &inputs, rounds, origin, raster, crate::wfxs::here())?;
                working = Image { width, height: rows, format: Format::F32, store: Store::Floats(floats) };
                continue;
            };
            let (pixels, stride) = working.raw();
            // SAFETY: the strip is width x rows with that stride.
            if unsafe { process(pixels, width, rows, stride, values.as_ptr(), values.len() as i32, &context) } != 0 {
                return None;
            }
        }
        Some(working)
    };
    // Each strip put in its place as it is done, on the worker that made it: straight
    // out of the floats it was worked on in.
    let row = width.max(0) as usize * 4;
    let all = row * height.max(0) as usize;
    fn each<T: Copy + Send>(all: usize, strip: usize, done: impl Fn(usize, &mut [MaybeUninit<T>]) -> Option<()> + Sync) -> Option<Vec<T>> {
        let mut out = Vec::with_capacity(all);
        let failed = AtomicBool::new(false);
        crate::share::chunks(&mut out.spare_capacity_mut()[..all], strip, |n, place| {
            if done(n, place).is_none() {
                failed.store(true, Ordering::Relaxed);
            }
        });
        // SAFETY: a strip that was done was written whole.
        (!failed.into_inner()).then(|| unsafe {
            out.set_len(all);
            out
        })
    }
    let strip = STRIP as usize * row;
    let store = if output.is_float() {
        each(all, strip, |n, place| Some(run_strip(n as i32)?.into_floats(output, place))).map(Store::Floats)
    } else {
        each(all, strip, |n, place| Some(run_strip(n as i32)?.into_bytes(output, place))).map(Store::Bytes)
    };
    let Some(store) = store else { return false };
    *image = Image { width, height, format: output, store };
    true
}

/// What the strips share: the effects' contexts, whose pointers (the
/// layer's data) are only read while the strips run.
struct Shared<T>(T);
// SAFETY: read only, by every strip, while the data they point at is held.
unsafe impl<T> Sync for Shared<T> {}

impl<T> Shared<T> {
    /// Taken whole (a closure reading a field would take the field alone).
    fn get(&self) -> &T {
        &self.0
    }
}

/// gradeLeadingEightBit: the colour grades at the head of the chain run
/// straight over the 8-bit premultiplied pixels, each row widened to float
/// once for all of them. The names of the effects taken (graded, or at rest).
pub fn grade_leading_eight_bit(
    packs: &Packs,
    pixels: &mut [u8],
    width: i32,
    height: i32,
    l: &Layer,
    order: &[String],
    frames: &Frames,
    li: usize,
    w: When,
    vector: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut used = Vec::new();
    if packs.is_empty() {
        return used;
    }
    let mut chain: Vec<(&PackEffect, *mut c_void)> = Vec::new();
    for name in order {
        let halo = match name.as_str() {
            "Drop Shadow" => l.shadow,
            "Glow" => l.glow,
            "Gaussian Blur" => l.blur,
            _ => 0.0,
        };
        let applied = (halo > 0.0 || l.applied_effects.bool_or(name, false)) && !l.hidden_effects.bool_or(name, false);
        if !applied || vector(name) {
            continue;
        }
        // One let through in part is laid over what it was given: run by itself.
        if wavy_core::project::settings::opacity(l, name) < 1.0 {
            break;
        }
        let Some(e) = packs.effect(name) else { break };
        let (Some(_), Some(prepare), Some(_)) = (e.api.span, e.api.prepare, e.api.release) else { break };
        let values = values(l, e, frames, li, w.frame);
        used.push(name.clone());
        if idle(l, e, &values) {
            continue;
        }
        // (And what it keeps in the project beside them: LUT Look's table. It takes a copy.)
        let data = DataHold::new(l, e);
        let context = context_for(32, w.b, w.scale, w.seconds, w.frame, Some(&data));
        // SAFETY: the effect's own function, its values and its data, held for the call.
        let state = unsafe { prepare(values.as_ptr(), values.len() as i32, &context) };
        if !state.is_null() {
            chain.push((e, state));
        }
    }
    if chain.is_empty() {
        return used;
    }
    let spans: Vec<wavy_core::grade_rows::GradeSpan> =
        chain.iter().map(|(e, state)| wavy_core::grade_rows::GradeSpan { span: e.api.span, state: *state as *const c_void }).collect();
    // SAFETY: the pixels are width x height, four bytes a pixel.
    unsafe { wavy_core::grade_rows::eight_bit(pixels.as_mut_ptr(), width as isize * 4, width, height, false, &spans, crate::effects::rows()) };
    for (e, state) in chain {
        if let Some(release) = e.api.release {
            // SAFETY: what its prepare made.
            unsafe { release(state) };
        }
    }
    used
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use wavy_core::project::{slot, Scene};

    /// Needs the packs built (sh build.sh).
    #[test]
    #[ignore]
    fn an_effect_reads_another_layer() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(Packs::load(&folder));
        assert!(packs.effect("blendWithLayer").is_some(), "no packs at {folder:?}");
        let mut scene = Scene::default();
        scene.width = 64;
        scene.height = 64;
        scene.frames = 100;
        scene.fps = 30;
        let make = |scene: &mut Scene, colour: &str| {
            let li = wavy_core::edit::add_layer(scene, "rect", &Default::default()).expect("a layer");
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.color = wavy_core::project::Color::from_name(&colour.encode_utf16().collect::<Vec<_>>());
            li
        };
        make(&mut scene, "#ff0000");
        make(&mut scene, "#0000ff");
        let red = scene.layers.iter().position(|l| l.color.rgba_f()[0] > 0.5).expect("red");
        let blue = 1 - red;
        let l = Arc::make_mut(&mut scene.layers[red]);
        l.applied_effects.insert("blendWithLayer", Json::Bool(true));
        let mut settings = Object::new();
        settings.insert("other", Json::Integer(blue as i64));
        l.surface_effects.insert("blendWithLayer", Json::Object(settings));
        Arc::make_mut(&mut scene.layers[blue]).visible = false;
        let mut renderer = crate::Renderer::new();
        let plain = renderer.render(&scene, 0.0, 64, 64);
        renderer.set_packs(packs);
        let blended = renderer.render(&scene, 0.0, 64, 64);
        let middle = |p: &tiny_skia::Pixmap| p.pixel(32, 32).map(|c| (c.red(), c.green(), c.blue(), c.alpha()));
        println!("plain {:?} blended {:?}", middle(&plain), middle(&blended));
        assert_ne!(middle(&plain), middle(&blended));
    }

    /// A square moving across leaves Time Trails' copies (the host draws
    /// them); a square growing is mixed with its narrower earlier self by Long
    /// Exposure (the effect asks for its own layer at earlier moments, in the
    /// layer's own picture). Needs the packs.
    #[test]
    #[ignore]
    fn trails_and_long_exposure_read_earlier_moments() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(Packs::load(&folder));
        let mut scene = Scene::default();
        scene.width = 64;
        scene.height = 64;
        scene.frames = 100;
        scene.fps = 30;
        let li = wavy_core::edit::add_layer(&mut scene, "rect", &Default::default()).expect("a layer");
        let l = Arc::make_mut(&mut scene.layers[li]);
        l.p[slot::SHAPE_WIDTH].base = 10.0;
        l.p[slot::SHAPE_HEIGHT].base = 10.0;
        let seen = |scene: &Scene, x: u32| {
            let mut renderer = crate::Renderer::new();
            renderer.set_packs(packs.clone());
            renderer.render(scene, 10.0, 64, 64).pixel(x, 32).map_or(0, |c| c.alpha())
        };
        let using = |scene: &Scene, id: &str| {
            assert!(packs.effect(id).is_some(), "{id} is not in the packs");
            let mut with = scene.clone();
            Arc::make_mut(&mut with.layers[li]).applied_effects.insert(id, Json::Bool(true));
            with
        };
        let keyed = |scene: &Scene, which: usize, from: f64, to: f64| {
            let mut s = scene.clone();
            Arc::make_mut(&mut s.layers[li]).p[which].keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, from);
                wavy_core::keys::set(list, 10.0, to);
            });
            s
        };
        let moving = keyed(&scene, slot::POSITION_X, 10.0, 54.0);
        assert_eq!(seen(&moving, 31), 0, "nothing there without an effect");
        assert!(seen(&using(&moving, "Time Trails"), 31) > 0, "Time Trails left no trail");
        let growing = keyed(&scene, slot::SHAPE_WIDTH, 10.0, 40.0);
        assert_eq!(seen(&growing, 45), 255, "the grown square covers that pixel");
        let mixed = seen(&using(&growing, "longExposure"), 45);
        println!("long exposure: {mixed}");
        assert!(mixed > 0 && mixed < 255, "Long Exposure saw no earlier moment: {mixed}");
    }

    /// Text Along Path stands the letters on a ring about the layer, or along
    /// one of its masks (which then does not cut them). Needs the packs; with
    /// WAVY_SHOTS set, the pictures are saved there.
    #[test]
    #[ignore]
    fn text_stands_along_its_path() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(Packs::load(&folder));
        assert!(packs.effect("Text Along Path").is_some(), "no packs at {folder:?}");
        let mut scene = Scene::default();
        scene.width = 640;
        scene.height = 480;
        scene.frames = 100;
        scene.fps = 30;
        let li = wavy_core::edit::add_layer(&mut scene, "text", &Default::default()).expect("a layer");
        {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.text = wavy_core::project::Wtf8::from("ROUND AND ROUND IT GOES".to_string());
            l.font_size = 36.0;
            l.color = wavy_core::project::Color::from_name(&"#d04000".encode_utf16().collect::<Vec<_>>());
        }
        let render = |scene: &Scene, name: &str| {
            let mut renderer = crate::Renderer::new();
            renderer.set_packs(packs.clone());
            let picture = renderer.render(scene, 0.0, 640, 480);
            if let Ok(folder) = std::env::var("WAVY_SHOTS") {
                let _ = picture.save_png(std::path::Path::new(&folder).join(format!("{name}.png")));
            }
            picture
        };
        // The box of what is drawn.
        let ink = |p: &tiny_skia::Pixmap| {
            let mut b = [u32::MAX, u32::MAX, 0, 0];
            for y in 0..p.height() {
                for x in 0..p.width() {
                    if p.pixel(x, y).is_some_and(|c| c.alpha() > 128 && c.red() > 128) {
                        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                    }
                }
            }
            b
        };
        let straight = ink(&render(&scene, "path-none"));
        assert!(straight[3] - straight[1] < 60, "one line of text: {straight:?}");
        let along = |scene: &Scene, settings: Object| {
            let mut with = scene.clone();
            let l = Arc::make_mut(&mut with.layers[li]);
            l.applied_effects.insert("Text Along Path", Json::Bool(true));
            l.surface_effects.insert("Text Along Path", Json::Object(settings));
            with
        };
        let mut ring = Object::new();
        ring.insert("radius", Json::Integer(180));
        let round = ink(&render(&along(&scene, ring), "path-circle"));
        // Centred on the ring's top, bending down either side of it.
        assert!(round[1] < 70 && round[3] - round[1] > 100, "not round the ring: {round:?}");
        // A mask drawn open, slanting up across the frame: the letters follow
        // it, and it does not cut them away.
        let node = |x: f64, y: f64| {
            let mut o = Object::new();
            o.insert("p", crate::maskshapes::pair((x, y)));
            o.insert("in", crate::maskshapes::pair((0.0, 0.0)));
            o.insert("out", crate::maskshapes::pair((0.0, 0.0)));
            Json::Object(o)
        };
        let mut mask = Object::new();
        mask.insert("points", Json::Array(vec![node(-300.0, 150.0), node(300.0, -150.0)]));
        mask.insert("closed", Json::Bool(false));
        let mut masked = scene.clone();
        Arc::make_mut(&mut masked.layers[li]).masks.push(Json::Object(mask));
        let mut on_mask = Object::new();
        on_mask.insert("shape", Json::Integer(1));
        on_mask.insert("mask", Json::Integer(0));
        let slanted = ink(&render(&along(&masked, on_mask), "path-mask"));
        assert!(slanted[3] - slanted[1] > 150 && slanted[2] - slanted[0] > 300, "not along the mask: {slanted:?}");
    }
}
