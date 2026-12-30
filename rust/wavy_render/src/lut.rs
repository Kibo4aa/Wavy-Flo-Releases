//! Layer > Save Look as LUT File (main.cpp's saveLookAsLut): what a layer's
//! colour effects do to each colour, as a 3D .cube lookup table.
//!
//! Every colour of a cube of `side` points is run through the layer's effects
//! as a picture of its own, and again in another order across the picture --
//! a look that changes with the place cannot be a LUT, and says so.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::Scene;

use crate::effects::{self, Chain};
use crate::{Rect, Renderer};

/// A look as a lookup table: the text of its .cube file, and whether the
/// layer's blur, glow or shadow had to be left out.
pub struct Look {
    pub cube: String,
    pub spread: bool,
    pub side: i32,
}

/// A prime step sharing no factor with any count here, to see that each colour
/// comes out the same wherever it stands.
const SHUFFLE: usize = 7919;

fn effect_on(l: &wavy_core::project::Layer, name: &str) -> bool {
    l.applied_effects.bool_or(name, false) && !l.hidden_effects.bool_or(name, false)
}

impl Renderer {
    /// saveLookAsLut: layer `li` of `s` at the playhead. `points` is clamped
    /// to 2..=65. The text of the .cube file, or why there is none.
    pub fn look_as_lut(&mut self, s: &Scene, li: usize, points: i32) -> Result<Look, String> {
        let Some(l) = s.layers.get(li) else { return Err("Select the layer whose look to save.".into()) };
        let (mut colours, mut spread) = (false, false);
        for name in effects::effect_order(l) {
            if !effect_on(l, &name) {
                continue;
            }
            if ["Drop Shadow", "Glow", "Gaussian Blur"].contains(&name.as_str()) {
                spread = true;
            } else {
                colours = true;
            }
        }
        if !colours {
            return Err(format!("{} has no effects that change its colours to save as a look.", l.name));
        }
        let side = points.clamp(2, 65) as usize;
        let count = side * side * side;
        let wide = side * side;
        // Every colour of the cube, red changing fastest, as a .cube file lists
        // them -- and the same colours shuffled.
        let (mut lattice, mut shuffled) = (Pixmap::new(wide as u32, side as u32).ok_or("The look could not be worked out.")?, Pixmap::new(wide as u32, side as u32).ok_or("The look could not be worked out.")?);
        let last = (side - 1) as f32;
        let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        for i in 0..count {
            let (r, g, b) = ((i % side) as f32 / last, ((i / side) % side) as f32 / last, (i / wide) as f32 / last);
            let colour = [byte(r), byte(g), byte(b), 255];
            lattice.data_mut()[i * 4..i * 4 + 4].copy_from_slice(&colour);
            let at = (i * SHUFFLE) % count;
            shuffled.data_mut()[at * 4..at * 4 + 4].copy_from_slice(&colour);
        }
        let t = s.frame - l.start;
        let frames = Frames::new(s);
        let chain = Chain { packs: self.packs(), host: None, frames: &frames, li, t, fps: s.fps, linear_light: s.linear_light, source_at: None, other_layer: None, follow: None, read: true, boxed: &[], soft: None };
        let b = Rect::new(0.0, 0.0, wide as f64, side as f64);
        let through = |given: &Pixmap| {
            let mut given = given.clone();
            effects::apply(&mut given, l, b, 1.0, &chain).unwrap_or(given)
        };
        let graded = through(&lattice);
        let mixed = through(&shuffled);
        if graded.width() != lattice.width() || graded.height() != lattice.height() || mixed.width() != lattice.width() || mixed.height() != lattice.height() {
            return Err("The look could not be worked out.".into());
        }
        let (graded, mixed) = (Arc::new(graded), Arc::new(mixed));
        let pixel = |p: &Pixmap, i: usize| -> [f32; 3] {
            let c = p.pixels()[i].demultiply();
            [c.red(), c.green(), c.blue()].map(|v| f32::from(v) / 255.0)
        };
        let mut apart = 0.0f32;
        for i in 0..count {
            let (one, other) = (pixel(&graded, i), pixel(&mixed, (i * SHUFFLE) % count));
            for c in 0..3 {
                apart = apart.max((one[c] - other[c]).abs());
            }
        }
        if !(apart <= 0.01) {
            return Err(format!(
                "{}'s look changes with where a pixel is -- a gradient, vignette, grain or stroke -- and a LUT holds only what happens to each colour. Hide those effects and save again.",
                l.name
            ));
        }
        let title = l.name.to_string().replace('"', "");
        let mut cube = format!("# A look saved by Wavy-Flo\nTITLE \"{title}\"\nLUT_3D_SIZE {side}\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\n");
        cube.reserve(count * 28);
        for i in 0..count {
            let v = pixel(&graded, i);
            let [r, g, b] = v.map(|x| if x.is_finite() { f64::from(x.max(0.0)) } else { 0.0 });
            cube.push_str(&format!("{r:.6} {g:.6} {b:.6}\n"));
        }
        Ok(Look { cube, spread, side: side as i32 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{Json, Layer};

    fn scene_with(effect: &str) -> Scene {
        let mut s = Scene { width: 64, height: 64, fps: 30, frames: 30, ..Scene::default() };
        let mut l = Layer::new();
        l.name = "Grade".into();
        l.kind = "effect".into();
        l.duration = 30.0;
        l.applied_effects.insert(effect, Json::Bool(true));
        s.layers.push(Arc::new(l));
        s
    }

    #[test]
    fn a_layer_with_no_colour_effect_has_no_look() {
        let mut r = Renderer::new();
        let s = scene_with("Drop Shadow");
        assert_eq!(r.look_as_lut(&s, 0, 9).err().unwrap(), "Grade has no effects that change its colours to save as a look.");
        assert_eq!(r.look_as_lut(&s, 5, 9).err().unwrap(), "Select the layer whose look to save.");
    }

    /// Needs the packs built (sh build.sh): one stop of Exposure doubles each
    /// colour -- a cube whose corners tell it.
    #[test]
    #[ignore]
    fn a_colour_effect_becomes_a_cube_that_lists_each_colour() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(crate::packs::Packs::load(&folder));
        assert!(packs.effect("Exposure").is_some(), "no packs at {folder:?}");
        let mut r = Renderer::new();
        r.set_packs(packs);
        let mut s = scene_with("Exposure");
        let mut settings = wavy_core::project::Object::new();
        settings.insert("exposure", Json::Double(-1.0));
        Arc::make_mut(&mut s.layers[0]).surface_effects.insert("Exposure", Json::Object(settings));
        let look = r.look_as_lut(&s, 0, 5).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(look.side, 5);
        let lines: Vec<&str> = look.cube.lines().collect();
        assert_eq!(lines[1], "TITLE \"Grade\"");
        assert_eq!(lines[2], "LUT_3D_SIZE 5");
        // 5 header lines then 125 colours, red changing fastest.
        assert_eq!(lines.len(), 5 + 125);
        let colour = |n: usize| -> Vec<f64> { lines[5 + n].split(' ').map(|v| v.parse().unwrap()).collect() };
        // The black corner stays black; white (the last) is halved; the second is
        // red a quarter of the way, halved.
        assert_eq!(colour(0), vec![0.0, 0.0, 0.0]);
        for (got, want) in colour(124).iter().zip([0.5, 0.5, 0.5]) {
            assert!((got - want).abs() < 0.01, "{:?}", colour(124));
        }
        assert!((colour(1)[0] - 0.125).abs() < 0.01 && colour(1)[1] == 0.0, "{:?}", colour(1));
        assert!(!look.spread);
    }
}
