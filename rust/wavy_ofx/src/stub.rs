//! Where plug-ins cannot be hosted: OpenFX bundles are read only on 64-bit
//! Windows (the C++ host said "OpenFX is only read on Windows for now"), and
//! the suites' variadic functions are written for that platform's way of
//! passing arguments. Everything here finds nothing and draws nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{EffectEntry, Picture, RenderOptions};

pub(crate) fn load_effects(folders: &[PathBuf], problems: &mut Vec<String>) -> Vec<EffectEntry> {
    for folder in folders {
        problems.push(format!("{}: OpenFX is only read on 64-bit Windows", folder.display()));
    }
    Vec::new()
}

pub(crate) fn remember_refusals(_file: Option<&Path>, _ask_again: bool) {}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    entry: &EffectEntry,
    _key: &str,
    _image: &mut Picture,
    _time: f64,
    _fps: f64,
    _values: &[f32],
    _render_scale: f64,
    _options: &RenderOptions,
) -> Result<(), String> {
    Err(format!("{}: not loaded", entry.name))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn press_button(
    entry: &EffectEntry,
    _key: &str,
    _button: &str,
    _time: f64,
    _fps: f64,
    _values: &mut Vec<f32>,
    _texts: &mut BTreeMap<String, String>,
    _picture: Option<&Picture>,
    _progress: Option<&(dyn Fn(&str, f64) -> bool + Sync)>,
) -> Result<(), String> {
    Err(format!("{}: not loaded", entry.name))
}

pub(crate) fn region_reach(_entry: &EffectEntry, _key: &str, _content: (f64, f64), _time: f64, _fps: f64, _values: &[f32]) -> f64 {
    0.0
}

pub(crate) fn effect_message(_entry: &EffectEntry, _key: &str) -> String {
    String::new()
}

pub(crate) fn take_notices() -> Vec<String> {
    Vec::new()
}

pub(crate) fn drop_instances(_keep: &dyn Fn(&str) -> bool) {}

pub(crate) fn instance_count() -> usize {
    0
}

pub(crate) fn unload_all() {}

pub(crate) fn host_gaps() -> Vec<String> {
    crate::props::host_gaps()
}

pub(crate) fn varies_with_time(_entry: &EffectEntry) -> bool {
    true
}

pub(crate) fn use_worker(_on: bool, _program: Option<&Path>) {}

pub(crate) fn worker_in_use() -> bool {
    false
}

pub(crate) fn set_worker_timeouts(_render_ms: u32, _load_ms: u32) {}

pub(crate) fn worker_log() -> Vec<String> {
    Vec::new()
}

pub(crate) fn let_plugin_windows_forward() {}

pub(crate) fn raise_plugin_window() -> bool {
    false
}

pub(crate) fn worker_main(_args: &[String]) -> i32 {
    2
}
