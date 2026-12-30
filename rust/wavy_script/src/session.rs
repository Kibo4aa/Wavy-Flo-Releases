//! One script's world (script_host.cpp's ScriptSession and ScriptRunner):
//! its engine -- Boa -- with the bridge exposed as __wf, and the libraries
//! laid over it: wavy.js, scriptui.js, wavyui.js and ae.js, in that order.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use boa_engine::object::builtins::JsArray;
use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::value::JsVariant;
use boa_engine::{js_string, Context, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction, Source};
use wavy_core::project::Wtf8;

use crate::bridge::Bridge;
use crate::host::Host;
use crate::paths::{self, Origin};
use crate::value::V;

/// What the editor tells a script it left something behind for: a control's
/// event, a timer, an event it listens for, a menu item of its own, a window
/// closed by the person, the end.
#[derive(Clone, Debug)]
pub enum Incoming {
    Dispatch { id: i32, event: String, argument: V },
    Timer(i32),
    Notify(String, V),
    Command(i32),
    CloseRequest(i32),
    /// The Script Console: code typed in and entered.
    Console(String),
    /// ... and the names that could finish what is typed (Tab).
    Complete(String),
    End,
}

/// The Script Console's helpers (script_console.cpp's consoleHelpers): how a
/// value is shown, and the names an object has.
const CONSOLE_HELPERS: &str = r#"
var __wfConsole = {
  show: function (v) {
    if (v === undefined) return '';
    if (v === null) return 'null';
    if (typeof v === 'string') return JSON.stringify(v);
    if (typeof v === 'function') return 'function ' + (v.name || '') + '()';
    if (typeof v !== 'object') return String(v);
    try {
      var text = JSON.stringify(v, function (key, value) {
        return typeof value === 'function' ? undefined : value;
      }, 1);
      if (text !== undefined && text !== '{}') return text.length > 4000 ? text.slice(0, 4000) + ' ...' : text;
    } catch (e) {}
    var names = [];
    for (var k in v) names.push(k);
    return (v.constructor && v.constructor.name ? v.constructor.name + ' ' : '') + '{ ' + names.slice(0, 40).join(', ') + (names.length > 40 ? ', ...' : '') + ' }';
  },
  names: function (v) {
    var seen = {}, out = [];
    for (var o = v; o !== null && o !== undefined && o !== Object.prototype; o = Object.getPrototypeOf(o)) {
      var own = Object.getOwnPropertyNames(o);
      for (var i = 0; i < own.length; ++i) {
        var n = own[i];
        if (seen[n] || n === 'constructor' || n.indexOf('__') === 0) continue;
        seen[n] = true;
        out.push(n);
      }
      if (typeof o !== 'object' && typeof o !== 'function') break;
    }
    return out.sort().join('\n');
  }
};
"#;

/// The dotted name before the caret: what it is on, and what was begun.
fn completion_parts(text: &str) -> Option<(String, String)> {
    let chars: Vec<char> = text.chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut start = chars.len();
    while start > 0 && (ident(chars[start - 1]) || chars[start - 1] == '.') {
        start -= 1;
    }
    let tail: String = chars[start..].iter().collect();
    let tail = tail.trim_start_matches('.');
    if tail.is_empty() || tail.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    if let Some(base) = tail.strip_suffix('.') {
        return Some((base.to_string(), String::new()));
    }
    Some(match tail.rsplit_once('.') {
        Some((base, begun)) => (base.to_string(), begun.to_string()),
        None => ("(function () { return this; })()".to_string(), tail.to_string()),
    })
}

/// The way to the bridge: the bridge itself on this thread (a script run on
/// its own, the self-tests), or the editor's, across threads.
pub trait Link {
    fn call(&mut self, name: &str, args: &[V]) -> Result<V, String>;
    /// The next thing the person does while the script waits on a dialog
    /// of its own; None where nobody is there.
    fn wait(&mut self) -> Option<Incoming> {
        None
    }
    /// Whether someone is there to answer a dialog.
    fn attended(&self) -> bool {
        false
    }
}

/// The bridge and its host, here.
pub struct Direct<H: Host> {
    pub bridge: Bridge,
    pub host: H,
}

impl<H: Host> Direct<H> {
    pub fn new(host: H) -> Direct<H> {
        Direct { bridge: Bridge::new(), host }
    }
}

impl<H: Host> Link for Direct<H> {
    fn call(&mut self, name: &str, args: &[V]) -> Result<V, String> {
        self.bridge.call(&mut self.host, name, args)
    }
}

/// The libraries, as Wavy-Flo carries them.
const LIBRARIES: [(&str, &str); 4] = [
    (":/scripting/wavy.js", include_str!("../../../resources/scripting/wavy.js")),
    (":/scripting/scriptui.js", include_str!("../../../resources/scripting/scriptui.js")),
    (":/scripting/wavyui.js", include_str!("../../../resources/scripting/wavyui.js")),
    (":/scripting/ae.js", include_str!("../../../resources/scripting/ae.js")),
];

/// The bridge's calls, as __wf has them.
const METHODS: [&str; 163] = [
    "project", "setProject", "compositions", "openComposition", "layerIds", "selectedLayers", "selectLayers", "layerGet", "layerSet", "layerData",
    "layerPatch", "addLayer", "addStructure", "removeLayer", "moveLayer", "duplicateLayer", "shiftKeys", "layerBounds", "toComposition", "propertyNames", "curveIds",
    "curve", "value", "keyedValue", "base", "setBase", "keys", "setKey", "removeKey", "clearKeys", "setKeyData", "setHandles", "handles", "expression",
    "setExpression", "expressionError", "expressionOn", "setExpressionOn", "effectNames", "effects", "applyEffect", "effectKey", "anotherEffect", "duplicateEffect", "removeEffect", "setEffectEnabled", "effectSettings",
    "setEffectSetting", "markers", "addMarker", "removeMarker", "setMarker", "setMarkerSpan", "layerMarkers", "addLayerMarker",
    "removeLayerMarker", "setLayerMarker", "setLayerMarkerSpan", "importSequence", "renderFrame", "saveProject", "importFiles", "undo", "redo", "fsNative",
    "fsExists", "fsIsFolder", "fsRead", "fsWrite", "fsList", "fsMakeFolder", "fsRemove", "fsCopy", "fsRename", "fsStat", "fsSpecial", "fsOpenDialog",
    "fsSaveDialog", "fsFolderDialog", "fsOpen", "alert", "confirm", "prompt", "settingGet", "settingSet", "settingHave", "run", "env", "log", "sleep",
    "os", "windows", "timer", "cancelTimer", "listen", "commands", "runCommand", "addCommand", "removeCommand", "playing", "setPlaying", "newStep",
    "status", "effectInfo", "pulse", "lineUp", "reverseKeys", "transforms", "addTransform", "removeTransform", "imageRender", "imageLoad", "imageNew",
    "imageInfo", "imagePixels", "imageSetPixels", "imageAverage", "imageScaled", "imageCopy", "imageSave", "imageFree", "http", "renderVideo",
    "renderQueueItems", "renderQueueAdd", "renderQueueRemove", "renderQueueRun", "renderQueueBusy", "textAnimators", "addTextAnimator",
    "setTextAnimatorSetting", "textAnimatorCurve", "editTextAnimator", "moveTextAnimator", "duplicateTextAnimator", "removeTextAnimator", "textPresets",
    "controls", "addControl", "renameControl", "removeControl", "setControlLayer", "tracks", "addTrackPoint", "setTrackPoint", "setTrackSample",
    "removeTrackPoint", "runTracker", "applyTrack", "stabilizeTrack", "endScript", "evalFileText", "uiCreate", "uiSet", "uiGet", "uiShow", "uiHide",
    "uiClose", "uiItems", "uiRemove", "uiLayout", "uiAlive", "uiDock",
];

/// What every native call reaches.
struct Shared {
    link: Rc<RefCell<dyn Link>>,
    unattended: Cell<bool>,
    /// The lines of the text run, and where each was written.
    origins: RefCell<Vec<Origin>>,
}

fn shared(ctx: &Context) -> (Rc<RefCell<dyn Link>>, bool) {
    let s = ctx.get_data::<Shared>().expect("a script's context has its bridge");
    (s.link.clone(), s.unattended.get())
}

fn link_call(ctx: &Context, name: &str, args: &[V]) -> Result<V, String> {
    let (link, _) = shared(ctx);
    let result = link.borrow_mut().call(name, args);
    result
}

fn utf16_of(s: &JsString) -> Vec<u16> {
    s.to_vec()
}

/// A JavaScript value as plain data.
pub fn to_v(v: &JsValue, ctx: &mut Context, depth: u32) -> JsResult<V> {
    Ok(match v.variant() {
        JsVariant::Undefined => V::Undef,
        JsVariant::Null => V::Null,
        JsVariant::Boolean(b) => V::Bool(b),
        JsVariant::Integer32(i) => V::Int(i),
        JsVariant::Float64(f) => V::Num(f),
        JsVariant::String(s) => V::Str(Wtf8::from_utf16(&utf16_of(&s))),
        JsVariant::BigInt(b) => V::Num(b.to_f64()),
        JsVariant::Symbol(_) => V::Undef,
        JsVariant::Object(o) => {
            if depth > 32 || o.is_callable() {
                return Ok(V::Undef);
            }
            if o.is_array() {
                let length = o.get(js_string!("length"), ctx)?.to_length(ctx)?;
                let mut items = Vec::with_capacity(length.min(1 << 20) as usize);
                for i in 0..length {
                    let item = o.get(i, ctx)?;
                    items.push(to_v(&item, ctx, depth + 1)?);
                }
                V::List(items)
            } else {
                let keys_fn = ctx.global_object().get(js_string!("Object"), ctx)?.as_object().map(|object| object.get(js_string!("keys"), ctx)).transpose()?;
                let mut pairs = Vec::new();
                if let Some(keys_fn) = keys_fn.and_then(|k| k.as_callable()) {
                    let keys = keys_fn.call(&JsValue::undefined(), &[JsValue::from(o.clone())], ctx)?;
                    if let Some(list) = keys.as_object() {
                        let length = list.get(js_string!("length"), ctx)?.to_length(ctx)?;
                        for i in 0..length {
                            let key = list.get(i, ctx)?.to_string(ctx)?;
                            let value = o.get(key.clone(), ctx)?;
                            pairs.push((Wtf8::from_utf16(&utf16_of(&key)), to_v(&value, ctx, depth + 1)?));
                        }
                    }
                }
                V::Map(pairs)
            }
        }
    })
}

/// Plain data as a JavaScript value.
pub fn from_v(v: &V, ctx: &mut Context) -> JsResult<JsValue> {
    Ok(match v {
        V::Undef => JsValue::undefined(),
        V::Null => JsValue::null(),
        V::Bool(b) => JsValue::from(*b),
        V::Int(i) => JsValue::from(*i),
        V::Num(f) => JsValue::from(*f),
        V::Str(s) => JsValue::from(JsString::from(&s.utf16()[..])),
        V::List(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(from_v(item, ctx)?);
            }
            JsValue::from(JsArray::from_iter(values, ctx))
        }
        V::Map(pairs) => {
            let o = JsObject::with_object_proto(ctx.intrinsics());
            for (k, item) in pairs {
                let value = from_v(item, ctx)?;
                o.create_data_property_or_throw(JsString::from(&k.utf16()[..]), value, ctx)?;
            }
            JsValue::from(o)
        }
    })
}

fn thrown(message: String) -> JsError {
    JsNativeError::error().with_message(message).into()
}

/// A global function of the script's, called if it is there.
fn call_global(ctx: &mut Context, name: &str, args: &[JsValue]) -> JsResult<Option<JsValue>> {
    let f = ctx.global_object().get(JsString::from(name), ctx)?;
    match f.as_callable() {
        Some(function) => function.call(&JsValue::undefined(), args, ctx).map(Some),
        None => Ok(None),
    }
}

fn inside_library(file: &str) -> bool {
    file.starts_with(":/scripting/") || file.starts_with("qrc:/scripting/")
}

/// The frames of an error's stack: (file, line), innermost first.
fn frames(stack: &str) -> Vec<(String, i32)> {
    let mut out = Vec::new();
    for entry in stack.lines() {
        let entry = entry.trim();
        let Some(open) = entry.rfind('(') else { continue };
        let inner = entry[open + 1..].trim_end_matches(')');
        if inner.starts_with("native") {
            continue;
        }
        let mut parts = inner.rsplitn(3, ':');
        let (_column, line, file) = (parts.next(), parts.next(), parts.next());
        if let (Some(line), Some(file)) = (line.and_then(|l| l.parse::<i32>().ok()), file) {
            out.push((file.to_string(), line));
        }
    }
    out
}

/// located: where an error happened, in the file and line it was written on.
fn located(err: JsError, ctx: &mut Context) -> String {
    let value = err.into_opaque(ctx).unwrap_or_else(|_| JsValue::undefined());
    let (mut message, stack) = match value.as_object() {
        Some(o) => {
            let message = o.get(js_string!("message"), ctx).ok().filter(|m| !m.is_undefined()).and_then(|m| m.to_string(ctx).ok()).map(|m| m.to_std_string_escaped());
            let stack = o.get(js_string!("stack"), ctx).ok().filter(|s| !s.is_undefined()).and_then(|s| s.to_string(ctx).ok()).map(|s| s.to_std_string_escaped());
            (message.unwrap_or_default(), stack.unwrap_or_default())
        }
        None => (String::new(), String::new()),
    };
    if message.is_empty() {
        message = value.to_string(ctx).map(|s| s.to_std_string_escaped()).unwrap_or_default();
    }
    // Thrown inside the After Effects or Wavy-Flo layer: placed where the
    // script called it, as After Effects places its own.
    let mut line = frames(&stack).into_iter().find(|(file, _)| !inside_library(file)).map_or(0, |(_, l)| l);
    if line == 0 {
        // A script that does not read: the parser says where.
        if let Some(at) = message.rfind(" at line ") {
            let rest = &message[at + 9..];
            line = rest.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok()).unwrap_or(0);
            message.truncate(at);
        }
    }
    let origins = ctx.get_data::<Shared>().map(|s| s.origins.borrow().clone()).unwrap_or_default();
    let at = line - 1;
    if line > 0 && at >= 0 && (at as usize) < origins.len() {
        let o = &origins[at as usize];
        format!("{}, line {}: {message}", paths::file_name(&o.file), o.line)
    } else if line > 0 {
        format!("line {line}: {message}")
    } else {
        message
    }
}

/// reportCallbackError: an error in something the script left behind (a
/// click, a timer) written down, and shown when someone is there.
fn report(err: JsError, ctx: &mut Context) {
    let text = located(err, ctx);
    let _ = link_call(ctx, "__errorLog", &[V::from(text.as_str())]);
    let (_, unattended) = shared(ctx);
    if !unattended {
        crate::dialogs::alert(&text, "Script", true);
    }
}

/// An entry from outside: one step for Undo, and the editor brought up to
/// date after it.
fn entered<R>(ctx: &mut Context, f: impl FnOnce(&mut Context) -> R) -> R {
    let _ = link_call(ctx, "__enter", &[]);
    let r = f(ctx);
    let _ = link_call(ctx, "__leave", &[]);
    r
}

/// An event from a control, handed to the script (scriptui.js's __wfUi).
fn dispatch(ctx: &mut Context, id: i32, event: &str, argument: &V) {
    entered(ctx, |ctx| {
        let argument = from_v(argument, ctx).unwrap_or_default();
        if let Err(e) = call_global(ctx, "__wfUi", &[JsValue::from(id), JsValue::from(JsString::from(event)), argument]) {
            report(e, ctx);
        }
    });
}

/// A window closed by the person: the script is asked first (onClose may say no).
fn close_request(ctx: &mut Context, id: i32) {
    entered(ctx, |ctx| {
        let allowed = match call_global(ctx, "__wfUiClosing", &[JsValue::from(id)]) {
            Err(e) => {
                report(e, ctx);
                true
            }
            Ok(Some(answer)) => answer.as_boolean() != Some(false),
            Ok(None) => true,
        };
        if allowed {
            let _ = link_call(ctx, "__uiClosed", &[V::Int(id)]);
        }
    });
}

/// A global callback of the script's (__wfTimer, __wfEvent, __wfCommand),
/// entered from outside, its error reported.
fn callback(ctx: &mut Context, name: &str, args: Vec<V>) {
    entered(ctx, |ctx| {
        let mut values = Vec::with_capacity(args.len());
        for a in &args {
            values.push(from_v(a, ctx).unwrap_or_default());
        }
        if let Err(e) = call_global(ctx, name, &values) {
            report(e, ctx);
        }
    });
}

/// What the editor told the script, done.
fn handle(ctx: &mut Context, e: Incoming) {
    match e {
        Incoming::Dispatch { id, event, argument } => dispatch(ctx, id, &event, &argument),
        Incoming::Timer(id) => callback(ctx, "__wfTimer", vec![V::Int(id)]),
        Incoming::Notify(event, data) => callback(ctx, "__wfEvent", vec![V::from(event), data]),
        Incoming::Command(id) => callback(ctx, "__wfCommand", vec![V::Int(id)]),
        Incoming::CloseRequest(id) => close_request(ctx, id),
        Incoming::Console(_) | Incoming::Complete(_) => {}
        Incoming::End => {}
    }
}

/// A long piece of work watched: __wfProgress(done, total) hears how far it
/// is, and stops it by answering false.
fn watch(ctx: &mut Context, job: &V) -> JsResult<()> {
    let mut last = None;
    loop {
        let poll = link_call(ctx, "__jobPoll", std::slice::from_ref(job)).map_err(thrown)?;
        let items = poll.items();
        let (done, total, finished) = (items.first().map_or(0, V::int), items.get(1).map_or(0, V::int), items.get(2).is_some_and(V::flag));
        if last != Some((done, total)) {
            last = Some((done, total));
            match call_global(ctx, "__wfProgress", &[JsValue::from(done), JsValue::from(total)]) {
                Err(e) => {
                    report(e, ctx);
                    let _ = link_call(ctx, "__jobCancel", std::slice::from_ref(job));
                }
                Ok(Some(answer)) if answer.as_boolean() == Some(false) => {
                    let _ = link_call(ctx, "__jobCancel", std::slice::from_ref(job));
                }
                _ => {}
            }
            let _ = link_call(ctx, "__jobHeard", &[job.clone(), V::Int(done)]);
        }
        if finished {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Whether the script listens to a long piece of work's progress.
fn listens_to_progress(ctx: &mut Context) -> bool {
    ctx.global_object().get(js_string!("__wfProgress"), ctx).is_ok_and(|f| f.as_callable().is_some())
}

/// The calls the script's side makes of several, or answers itself: those
/// that wait.
fn composite(name: &str, a: &[V], ctx: &mut Context) -> JsResult<Option<V>> {
    let undef = V::Undef;
    let arg = |i: usize| a.get(i).unwrap_or(&undef);
    let (_, unattended) = shared(ctx);
    Ok(Some(match name {
        "alert" | "confirm" | "prompt" => {
            let message = arg(0).string();
            link_call(ctx, "__note", &[V::from(name), V::from(message.as_str())]).map_err(thrown)?;
            match name {
                "alert" => {
                    if !unattended {
                        crate::dialogs::alert(&message, &arg(1).string(), arg(2).flag());
                    }
                    V::Undef
                }
                "confirm" => V::Bool(unattended || crate::dialogs::confirm(&message, &arg(1).string(), arg(2).flag())),
                _ => {
                    if unattended {
                        V::from(arg(1).string())
                    } else {
                        crate::dialogs::prompt(&message, &arg(1).string(), &arg(2).string()).map_or(V::Undef, V::from)
                    }
                }
            }
        }
        "sleep" => {
            std::thread::sleep(Duration::from_millis(arg(0).int().clamp(0, 60000) as u64));
            V::Undef
        }
        "fsOpenDialog" => {
            if unattended {
                V::List(Vec::new())
            } else {
                V::from(crate::dialogs::open_files(&arg(0).string(), &arg(1).string(), arg(2).flag(), &paths::native_path(&arg(3).string())))
            }
        }
        "fsSaveDialog" => {
            if unattended {
                V::from("")
            } else {
                V::from(crate::dialogs::save_file(&arg(0).string(), &arg(1).string(), &paths::native_path(&arg(2).string())).unwrap_or_default())
            }
        }
        "fsFolderDialog" => {
            if unattended {
                V::from("")
            } else {
                V::from(crate::dialogs::folder(&arg(0).string(), &paths::native_path(&arg(1).string())).unwrap_or_default())
            }
        }
        "run" => crate::programs::run(&arg(0).string(), arg(1).int()),
        "http" => crate::net::request(&arg(0).string(), &arg(1).string(), arg(2), arg(3), arg(4).int(), &arg(5).string()),
        "renderVideo" => {
            let mut start: Vec<V> = (0..3).map(|i| arg(i).clone()).collect();
            start.push(V::Bool(listens_to_progress(ctx)));
            let job = link_call(ctx, "__renderStart", &start).map_err(thrown)?;
            watch(ctx, &job)?;
            link_call(ctx, "__renderFinish", &[job]).map_err(thrown)?
        }
        "runTracker" => {
            let job = link_call(ctx, "__trackStart", &a[..a.len().min(5)]).map_err(thrown)?;
            if job.is_undef() {
                return Ok(Some(V::Map(Vec::new())));
            }
            watch(ctx, &job)?;
            link_call(ctx, "__trackFinish", &[job]).map_err(thrown)?
        }
        "uiShow" => {
            let id = arg(0).int();
            let begin = link_call(ctx, "__uiShowBegin", &[V::Int(id)]).map_err(thrown)?;
            if begin.is_undef() || !begin.flag_or("window", false) {
                return Ok(Some(V::Int(0)));
            }
            dispatch(ctx, id, "show", &V::Undef);
            link_call(ctx, "__uiShown", &[V::Int(id)]).map_err(thrown)?;
            if !begin.flag_or("dialog", false) {
                return Ok(Some(V::Int(0)));
            }
            let attended = ctx.get_data::<Shared>().is_some_and(|s| s.link.borrow().attended());
            if unattended || !attended {
                // Shown, not waited for, where nobody is there to answer it
                // (the self-tests press its buttons themselves).
                return Ok(Some(V::Int(1)));
            }
            // Waited for, the person's clicks heard meanwhile (QDialog::exec).
            loop {
                let state = link_call(ctx, "__uiModalState", &[V::Int(id)]).map_err(thrown)?;
                if !state.is_undef() {
                    break state;
                }
                let next = {
                    let (link, _) = shared(ctx);
                    let next = link.borrow_mut().wait();
                    next
                };
                match next {
                    None | Some(Incoming::End) => break V::Int(2),
                    Some(e) => handle(ctx, e),
                }
            }
        }
        "uiClose" => {
            let id = arg(0).int();
            let window = link_call(ctx, "__uiCloseBegin", &[V::Int(id), arg(1).clone()]).map_err(thrown)?;
            if window.flag() {
                // Closing asks the script first (onClose may say no).
                let allowed = match call_global(ctx, "__wfUiClosing", &[JsValue::from(id)]) {
                    Err(e) => {
                        report(e, ctx);
                        true
                    }
                    Ok(Some(answer)) => answer.as_boolean() != Some(false),
                    Ok(None) => true,
                };
                if allowed {
                    link_call(ctx, "__uiClosed", &[V::Int(id)]).map_err(thrown)?;
                }
            }
            V::Undef
        }
        _ => return Ok(None),
    }))
}

fn native(_this: &JsValue, args: &[JsValue], index: &usize, ctx: &mut Context) -> JsResult<JsValue> {
    let name = METHODS[*index];
    let mut a = Vec::with_capacity(args.len());
    for arg in args {
        a.push(to_v(arg, ctx, 0)?);
    }
    let result = match composite(name, &a, ctx)? {
        Some(v) => v,
        None => link_call(ctx, name, &a).map_err(thrown)?,
    };
    from_v(&result, ctx)
}

/// One script (ScriptRunner). A run that leaves a palette, a timer or a
/// menu item keeps its engine alive with it (`alive`).
pub struct Runner {
    context: Context,
}

impl Runner {
    pub fn new(link: Rc<RefCell<dyn Link>>) -> Runner {
        let mut context = Context::default();
        context.runtime_limits_mut().set_recursion_limit(2000);
        context.insert_data(Shared { link, unattended: Cell::new(false), origins: RefCell::new(Vec::new()) });
        let mut bridge = ObjectInitializer::new(&mut context);
        for (i, name) in METHODS.iter().enumerate() {
            bridge.function(NativeFunction::from_copy_closure_with_captures(native, i), JsString::from(*name), 0);
        }
        let bridge = bridge.build();
        context.register_global_property(js_string!("__wf"), bridge, Attribute::all()).expect("__wf is new");
        for (path, text) in LIBRARIES {
            if let Err(e) = context.eval(Source::from_bytes(text).with_path(Path::new(path))) {
                eprintln!("Scripting: {path}: {}", located(e, &mut context));
            }
        }
        Runner { context }
    }

    /// Dialogs answered at once -- alert passed, confirm yes, prompt its
    /// preset, a modal window shown without waiting.
    pub fn set_unattended(&mut self, on: bool) {
        if let Some(s) = self.context.get_data::<Shared>() {
            s.unattended.set(on);
        }
        let _ = link_call(&self.context, "__unattended", &[V::Bool(on)]);
    }

    /// The script `code` as if read from `file_name`. Err ("main.jsx, line
    /// 12: ...") when it throws or cannot be read.
    pub fn run_text(&mut self, code: &str, file_name: &str) -> Result<(), String> {
        let ctx = &mut self.context;
        entered(ctx, |ctx| {
            let mut text = String::new();
            let mut origins = Vec::new();
            paths::preprocess(file_name, code, Vec::new(), &mut HashSet::new(), &mut text, &mut origins, 0)?;
            if let Some(s) = ctx.get_data::<Shared>() {
                *s.origins.borrow_mut() = origins;
            }
            // Who is running: $.fileName, and the folder #include looked in.
            let file = JsValue::from(JsString::from(paths::absolute(file_name).as_str()));
            if let Err(e) = call_global(ctx, "__wfBegin", &[file]) {
                return Err(located(e, ctx));
            }
            match ctx.eval(Source::from_bytes(&text).with_path(Path::new(file_name))) {
                Ok(_) => Ok(()),
                Err(e) => Err(located(e, ctx)),
            }
        })
    }

    pub fn run_file(&mut self, path: &str) -> Result<(), String> {
        let Some(code) = paths::read_text(path) else { return Err(format!("Cannot read {path}")) };
        self.run_text(&code, &paths::absolute(path))
    }

    /// For the self-tests: an expression evaluated in the script's world, as text.
    pub fn evaluate(&mut self, expression: &str) -> String {
        let ctx = &mut self.context;
        entered(ctx, |ctx| match ctx.eval(Source::from_bytes(expression).with_path(Path::new("evaluate"))) {
            Err(e) => {
                let value = e.into_opaque(ctx).unwrap_or_default();
                let message = value.as_object().and_then(|o| o.get(js_string!("message"), ctx).ok()).and_then(|m| m.to_string(ctx).ok());
                format!("Error: {}", message.map(|m| m.to_std_string_escaped()).unwrap_or_default())
            }
            Ok(v) if v.as_object().is_some_and(|o| !o.is_callable()) => {
                let json = ctx.global_object().get(js_string!("JSON"), ctx).ok().and_then(|j| j.as_object()).and_then(|j| j.get(js_string!("stringify"), ctx).ok());
                match json.and_then(|f| f.as_callable()).map(|f| f.call(&JsValue::undefined(), &[v], ctx)) {
                    Some(Ok(text)) => text.to_string(ctx).map(|s| s.to_std_string_escaped()).unwrap_or_default(),
                    _ => String::new(),
                }
            }
            Ok(v) => v.to_string(ctx).map(|s| s.to_std_string_escaped()).unwrap_or_default(),
        })
    }

    /// What it wrote with $.writeln / wavy.log.
    pub fn output(&mut self) -> Vec<String> {
        link_call(&self.context, "__output", &[]).map(|v| v.items().iter().map(V::string).collect()).unwrap_or_default()
    }

    /// Whether a window it opened, a timer, a menu item or an event it
    /// listens for is still there.
    pub fn alive(&mut self) -> bool {
        link_call(&self.context, "__alive", &[]).is_ok_and(|v| v.flag())
    }

    /// For the self-tests: the person pressed a control (by its ScriptUI name
    /// or its text) in the newest window.
    pub fn press(&mut self, control: &str) -> bool {
        let events = link_call(&self.context, "__press", &[V::from(control)]).unwrap_or(V::Bool(false));
        self.heard(events)
    }

    /// ... or set its value.
    pub fn set_control_value(&mut self, control: &str, value: V) -> bool {
        let events = link_call(&self.context, "__setControl", &[V::from(control), value]).unwrap_or(V::Bool(false));
        self.heard(events)
    }

    fn heard(&mut self, events: V) -> bool {
        let V::List(list) = events else { return false };
        for e in list {
            let items = e.items();
            if let (Some(id), Some(name)) = (items.first(), items.get(1)) {
                dispatch(&mut self.context, id.int(), &name.string(), &V::Undef);
            }
        }
        true
    }

    /// A control's event from the editor (a click, a change), with what it carries.
    pub fn dispatch(&mut self, id: i32, event: &str, argument: &V) {
        dispatch(&mut self.context, id, event, argument);
    }

    /// What the editor told the script it left something behind for: a
    /// control's event, a timer, an event, a menu item, a window closed.
    pub fn handle(&mut self, e: Incoming) {
        match e {
            Incoming::Console(code) => {
                let (ok, text) = self.console(&code);
                let _ = link_call(&self.context, "__console", &[V::Bool(ok), V::from(text)]);
            }
            Incoming::Complete(text) => {
                let names = self.completions(&text);
                let _ = link_call(&self.context, "__completions", &[V::from(names)]);
            }
            other => handle(&mut self.context, other),
        }
    }

    /// The Script Console's helpers put in this script's world.
    pub fn console_setup(&mut self) {
        self.evaluate(CONSOLE_HELPERS);
    }

    /// ScriptConsole::run: `code` run as one indirect eval -- what it declares
    /// stays for the next run, and its last statement's value is shown.
    /// Whether it ran, and what is shown for it.
    pub fn console(&mut self, code: &str) -> (bool, String) {
        if code.trim().is_empty() {
            return (true, String::new());
        }
        let quoted = String::from_utf16_lossy(&wavy_core::jsxbin::string_literal(&code.encode_utf16().collect::<Vec<_>>()));
        match self.run_text(&format!("__wfConsole.value = (0, eval)({quoted});"), "Script Console") {
            Err(e) => (false, if e.is_empty() { "It stopped.".into() } else { e }),
            Ok(()) => (true, self.evaluate("__wfConsole.show(__wfConsole.value)")),
        }
    }

    /// The names that could follow `text` (what is typed up to the caret).
    pub fn completions(&mut self, text: &str) -> Vec<String> {
        let Some((base, begun)) = completion_parts(text) else { return Vec::new() };
        let names = self.evaluate(&format!("(function(){{ try {{ return __wfConsole.names({base}); }} catch (e) {{ return ''; }} }})()"));
        names.split('\n').filter(|n| !n.is_empty() && n.starts_with(begun.as_str()) && !n.starts_with("Error:")).map(str::to_string).collect()
    }

    /// The script ended: its timers, menu items and windows go.
    pub fn end(&mut self) {
        let _ = link_call(&self.context, "endScript", &[]);
    }

    /// runPanel: a docked panel's script (an extension's, or one from the
    /// ScriptUI Panels folder), run with `this` its Panel, as After Effects
    /// runs those; the panel docked in the editor, titled.
    pub fn run_panel(&mut self, file: &str, title: &str) -> Result<(), String> {
        let Some(code) = paths::read_text(file) else { return Err(format!("Cannot read {file}")) };
        let file = paths::absolute(file);
        let name = paths::file_name(&file);
        let base = name.rsplit_once('.').map_or(name.as_str(), |(b, _)| b).to_string();
        let ctx = &mut self.context;
        entered(ctx, |ctx| {
            let mut text = String::new();
            let mut origins = Vec::new();
            paths::preprocess(&file, &code, Vec::new(), &mut HashSet::new(), &mut text, &mut origins, 0)?;
            if let Some(s) = ctx.get_data::<Shared>() {
                *s.origins.borrow_mut() = origins;
            }
            let path = JsValue::from(JsString::from(file.as_str()));
            call_global(ctx, "__wfBegin", &[path]).map_err(|e| located(e, ctx))?;
            let id = link_call(ctx, "uiDock", &[V::from(title)])?.int();
            let panel = call_global(ctx, "__wfPanel", &[JsValue::from(id), JsValue::from(JsString::from(base.as_str()))]).map_err(|e| located(e, ctx))?.unwrap_or_default();
            // The opening line goes first, so the script's lines keep their numbers.
            let wrapped = format!("(function(){{{text}\n}})");
            let function = ctx.eval(Source::from_bytes(&wrapped).with_path(Path::new(&file))).map_err(|e| located(e, ctx))?;
            match function.as_callable() {
                Some(f) => f.call(&panel, &[], ctx).map(|_| ()).map_err(|e| located(e, ctx)),
                None => Ok(()),
            }
        })
    }
}
