//! How long each effect took when it last ran (After Effects' Show Rendering
//! Plug-in Time): every effect a layer's chain runs -- the program's own, a
//! pack's, one written as text, a hosted plug-in -- is timed where it runs,
//! by layer and effect, so what is slow shows without anything being asked
//! of the effect itself. Effects run as one (the grades at a chain's head,
//! the pixel-by-pixel run at its tail) share their time.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

/// What an effect has cost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    /// Milliseconds, the last time it ran.
    pub last: f64,
    /// Milliseconds smoothed over the times it ran, so one slow frame does
    /// not stand for it.
    pub usual: f64,
    /// How many times it has been timed.
    pub runs: u64,
}

type Costs = HashMap<(String, String), Cost>;

static COSTS: Mutex<Option<Costs>> = Mutex::new(None);

thread_local! {
    static UNTIMED: Cell<bool> = const { Cell::new(false) };
}

/// While it lives the effects this thread runs are not timed: small pictures
/// made to be compared (shutter.rs), whose times say nothing of the layer's
/// own.
pub(crate) struct Untimed(bool);

impl Untimed {
    pub fn new() -> Untimed {
        Untimed(UNTIMED.with(|u| u.replace(true)))
    }
}

impl Drop for Untimed {
    fn drop(&mut self) {
        UNTIMED.with(|u| u.set(self.0));
    }
}

pub(crate) fn untimed() -> bool {
    UNTIMED.with(Cell::get)
}

/// The effect `effect` of the layer whose id is `layer` took `ms`.
pub fn record(layer: &str, effect: &str, ms: f64) {
    if !ms.is_finite() || ms < 0.0 || untimed() {
        return;
    }
    let mut held = COSTS.lock().unwrap_or_else(|e| e.into_inner());
    let costs = held.get_or_insert_with(HashMap::new);
    let key = (layer.to_string(), effect.to_string());
    // Kept small: every layer and effect of a long session would grow it.
    if costs.len() >= 8192 && !costs.contains_key(&key) {
        costs.clear();
    }
    let c = costs.entry(key).or_default();
    c.usual = if c.runs == 0 { ms } else { c.usual * 0.7 + ms * 0.3 };
    c.last = ms;
    c.runs += 1;
}

/// What the effect has cost, once it has run.
pub fn cost(layer: &str, effect: &str) -> Option<Cost> {
    let held = COSTS.lock().unwrap_or_else(|e| e.into_inner());
    held.as_ref()?.get(&(layer.to_string(), effect.to_string())).copied()
}

/// `run`, timed as the effects named, its time shared between them.
pub fn timed<T>(layer: &str, effects: &[&str], run: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let out = run();
    let ms = began.elapsed().as_secs_f64() * 1000.0;
    let share = ms / effects.len().max(1) as f64;
    for effect in effects {
        record(layer, effect, share);
    }
    out
}

/// How a cost is written: "0.4 ms", "12 ms", "1.2 s".
pub fn written(ms: f64) -> String {
    if ms >= 1000.0 {
        format!("{:.1} s", ms / 1000.0)
    } else if ms >= 10.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{ms:.1} ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cost recorded is found by its layer and effect, smoothed over the
    /// runs; one run shared between effects run as one.
    #[test]
    fn costs_are_kept_by_layer_and_effect() {
        record("timing test layer", "Blur", 10.0);
        record("timing test layer", "Blur", 20.0);
        let c = cost("timing test layer", "Blur").expect("kept");
        assert_eq!((c.last, c.runs), (20.0, 2));
        assert!((c.usual - 13.0).abs() < 1e-9, "{c:?}");
        assert!(cost("timing test layer", "Glow").is_none());
        let made = timed("timing test layer", &["A", "B"], || 7);
        assert_eq!(made, 7);
        let (a, b) = (cost("timing test layer", "A").unwrap(), cost("timing test layer", "B").unwrap());
        assert_eq!(a.last, b.last);
        assert_eq!((written(0.42), written(12.4), written(1500.0)), ("0.4 ms".to_string(), "12 ms".to_string(), "1.5 s".to_string()));
    }
}
