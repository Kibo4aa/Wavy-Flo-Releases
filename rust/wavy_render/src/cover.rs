//! Layers that cannot be seen (engine.cpp's topmostCover): where a plain
//! opaque shape in Normal fills the whole picture, or a picture or a video that
//! lets nothing through, nothing drawn before it counts, and the pass begins
//! there. The pixels are the same to the byte; where that is not certain,
//! everything is drawn.
//!
//! A video that lies under another so need not be decoded either: whoever
//! reads the videos for a frame goes through them from the top, asks of each
//! it has whether it `hides_all`, and `read_by_none` of those beneath.

use tiny_skia::Transform as Sk;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer, Scene};

use crate::{blend, packs::Packs, raster, shapegradient};

/// Whether `l` could hide what lies beneath it, from its settings alone: its
/// own fill, opaque -- every stop of a gradient --, or its picture, in Normal,
/// nothing on it.
pub(crate) fn candidate(l: &Layer, packs: &Packs) -> bool {
    l.visible
        && !l.casts_only()
        && !l.three_d
        && l.group_id.is_empty()
        && !l.is_structure()
        && (footage(l) || solid(l))
        && l.blur == 0.0
        && l.glow == 0.0
        && l.shadow == 0.0
        && !l.repeater_enabled
        && !l.particles_on
        && l.masks.is_empty()
        && l.projection().picture.is_empty()
        && blend::of(l.blend_mode.as_bytes()) == blend::NORMAL
        && !l.applied_effects.members().iter().any(|m| m.value.to_bool(false) && !l.hidden_effects.bool_or(&m.key.to_str(), false))
        && !crate::raster::needs_raster(l, true, packs)
        && !crate::host::host_effects().is_some_and(|h| crate::host::hosted(h.as_ref(), l).next().is_some())
}

fn solid(l: &Layer) -> bool {
    (l.kind == "shape" || crate::shapes::parametric(l))
        && l.shape_closed
        && l.shape_fill
        && l.color.rgba_f()[3] >= 1.0
        && shapegradient::gradient_of(l, false).is_none_or(|fill| fill.stops.iter().all(|stop| stop.rgba[3] >= 1.0))
}

/// One whose picture says whether it lets anything through.
pub(crate) fn footage(l: &Layer) -> bool {
    matches!(l.kind.as_bytes(), b"image" | b"video")
}

/// Past the end of its footage a video layer shows nothing -- unless its time
/// is remapped, which holds the last picture. `t`: its own time, in frames.
pub(crate) fn ended(l: &Layer, fps: i32, t: f64) -> bool {
    l.kind == "video" && !l.time_remap && l.source_duration_ms > 0.0 && l.source_offset_ms + t * 1000.0 / f64::from(fps) >= l.source_duration_ms
}

/// Whether layer `li` could hide all beneath it, but for where it lies and
/// what its picture lets through: its own time then. `frame` is when it is
/// drawn, for the frame `center`; `blurs`: a shutter is open meanwhile.
pub(crate) fn stands(s: &Scene, frames: &Frames, packs: &Packs, li: usize, (frame, center): (f64, f64), blurs: bool) -> Option<f64> {
    let l = &s.layers[li];
    if center < l.start || center >= l.start + l.duration || crate::matte_source(s, li).is_some() || !candidate(l, packs) {
        return None;
    }
    if blurs && s.motion_blur && l.motion_blur && !still(l) {
        return None;
    }
    let t = (if l.motion_blur { frame } else { center }) - l.start;
    let t = crate::posterized(packs, l, s, frames, li, t.clamp(0.0, (l.duration - 1e-6).max(0.0)));
    (!ended(l, s.fps, t) && frames.value(li, slot::OPACITY as i32, t) >= 1.0 && frames.value(li, slot::EXTRUDE_DEPTH as i32, t) <= 0.0).then_some(t)
}

/// A video whose picture is opaque all over, and which may hide what lies
/// beneath it.
pub struct Over {
    li: usize,
    /// How large its footage is shown.
    own: (f64, f64),
}

impl Over {
    /// The video `li`, a picture of it there; None where it hides nothing,
    /// whatever the moment.
    pub fn of(s: &Scene, packs: &Packs, li: usize, picture: &crate::Footage) -> Option<Over> {
        Over::sized(s, packs, li, (picture.width, picture.height), || picture.picture.opaque())
    }

    /// The same of one read and not made a picture yet: of one that has an alpha it is
    /// not known what it hides, and what lies beneath it is read as well.
    pub fn of_film(s: &Scene, packs: &Packs, li: usize, film: &crate::film::Film) -> Option<Over> {
        Over::sized(s, packs, li, film.size(), || film.known_opaque())
    }

    fn sized(s: &Scene, packs: &Packs, li: usize, own: (f64, f64), opaque: impl FnOnce() -> bool) -> Option<Over> {
        let l = &s.layers[li];
        // (While others are isolated it is not drawn.)
        let drawn = l.isolated || !crate::isolates(s);
        let may = l.kind == "video" && drawn && candidate(l, packs) && opaque() && !(0..s.layers.len()).any(|k| crate::matte_source(s, k) == Some(li));
        may.then_some(Over { li, own })
    }

    /// Whether at `frame` it hides all of the Main, however large that is drawn.
    pub fn hides_all(&self, s: &Scene, packs: &Packs, frames: &Frames, frame: f64) -> bool {
        let l = &s.layers[self.li];
        let Some(t) = stands(s, frames, packs, self.li, (frame, frame), true) else { return false };
        let place = crate::main_transform(l).then(&frames.world_transform(self.li, l.start + t));
        let Some(back) = raster::inverted(&place).filter(|_| place.is_affine()) else { return false };
        // (A hair beyond its edges is no pixel's middle.)
        let (across, down) = (self.own.0 / 2.0 + 1e-3, self.own.1 / 2.0 + 1e-3);
        let (w, h) = (f64::from(s.width), f64::from(s.height));
        [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].into_iter().all(|(x, y)| {
            let (u, v) = (back.m11() * x + back.m21() * y + back.dx(), back.m12() * x + back.m22() * y + back.dy());
            u.abs() <= across && v.abs() <= down
        })
    }
}

/// Whether no other layer asks for anything of layer `li`: hidden, its
/// picture is not wanted at all.
pub fn read_by_none(s: &Scene, packs: &Packs, li: usize) -> bool {
    s.layers[li].group_id.is_empty() && crate::reads::touched(s, &[li], &[li], packs).iter().enumerate().all(|(k, touched)| !touched || k == li)
}

/// Whether the layer stands still through a shutter: nothing of it, or of
/// what it hangs on, changes.
pub(crate) fn still(l: &Layer) -> bool {
    l.parent_id.is_empty() && l.p.iter().all(|p| !p.varies()) && l.extra_curves.iter().all(|p| !p.varies())
}

/// How far a generated shape can reach from its middle, generously for its
/// modifiers; none for one drawn from points. Only to pass over a layer that
/// could not fill the picture, without working out where it lands.
fn reach_bound(l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<f64> {
    if !l.shape_points.is_empty() {
        return None;
    }
    let v = |at: usize| frames.value(li, at as i32, t);
    let reach = match crate::shapes::generator_kind(l) {
        b"rect" | b"circle" => v(slot::SHAPE_WIDTH).hypot(v(slot::SHAPE_HEIGHT)) / 2.0,
        b"polygon" | b"star" => v(slot::OUTER_RADIUS).abs().max(v(slot::INNER_RADIUS).abs()),
        _ => return None,
    };
    let reach = reach + v(slot::SHAPE_OFFSET_PATH).abs() + 2.0 * v(slot::SHAPE_ZIG_ZAG_SIZE).abs() + 2.0 * v(slot::SHAPE_WIGGLE_SIZE).abs();
    Some(2.0 * reach * (1.0 + 2.0 * v(slot::SHAPE_PUCKER_BLOAT).abs() / 100.0) + 8.0)
}

/// Whether layer `li`, drawn at its time `t`, fills a canvas of `width` by
/// `height` solidly, `view` taking the Main's pixels into it.
pub(crate) fn covers(s: &Scene, frames: &Frames, li: usize, t: f64, view: Sk, width: u32, height: u32) -> bool {
    let l = &s.layers[li];
    let world = frames.world_transform(li, l.start + t);
    let place = if crate::raster::has_main_transform(l) { crate::main_transform(l).then(&world) } else { world };
    if !place.is_affine() {
        return false;
    }
    let to_canvas = crate::affine(&place).post_concat(view);
    let (w, h) = (f64::from(width), f64::from(height));
    if let Some(bound) = reach_bound(l, frames, li, t) {
        let [a, b, c, d, tx, ty] = [to_canvas.sx, to_canvas.ky, to_canvas.kx, to_canvas.sy, to_canvas.tx, to_canvas.ty].map(f64::from);
        // The furthest the transform stretches anything.
        let sum = a * a + b * b + c * c + d * d;
        let det = a * d - b * c;
        let stretch = ((sum + (sum * sum - 4.0 * det * det).max(0.0).sqrt()) / 2.0).max(0.0).sqrt();
        if [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().any(|&(x, y)| (x - tx).hypot(y - ty) > bound * stretch) {
            return false;
        }
    }
    let Some(device) = crate::shapes::outline(l, frames, li, t).and_then(|p| p.transform(to_canvas)) else { return false };
    holds(&crate::booleans::flatten_fine(&device), w, h)
}

/// Whether the filled inside of the contours (non-zero winding, as shapes are
/// filled) holds the whole canvas and a pixel round it: no edge comes into it
/// and its middle is inside -- going from point to point without crossing an
/// edge never changes whether one is inside.
fn holds(contours: &[Vec<[f64; 2]>], w: f64, h: f64) -> bool {
    let (left, top, right, bottom) = (-1.0, -1.0, w + 1.0, h + 1.0);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut winding = 0;
    for contour in contours {
        for k in 0..contour.len() {
            let (a, b) = (contour[k], contour[(k + 1) % contour.len()]);
            if meets(a, b, [left, top, right, bottom]) {
                return false;
            }
            let side = (b[0] - a[0]) * (cy - a[1]) - (cx - a[0]) * (b[1] - a[1]);
            if a[1] <= cy && b[1] > cy && side > 0.0 {
                winding += 1;
            } else if a[1] > cy && b[1] <= cy && side < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

/// Whether the straight piece from `a` to `b` comes into the rectangle
/// (Liang-Barsky: what is left of it after cutting it to each side).
fn meets(a: [f64; 2], b: [f64; 2], [left, top, right, bottom]: [f64; 4]) -> bool {
    let (mut from, mut to) = (0.0, 1.0);
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    // Each keeps the part where p * t <= q.
    for (p, q) in [(-dx, a[0] - left), (dx, right - a[0]), (-dy, a[1] - top), (dy, bottom - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
            continue;
        }
        let t = q / p;
        if p < 0.0 {
            if t > to {
                return false;
            }
            from = f64::max(from, t);
        } else {
            if t < from {
                return false;
            }
            to = f64::min(to, t);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Renderer;
    use std::sync::Arc;
    use wavy_core::project::Color;

    fn shape(kind: &str, w: f64, h: f64, colour: Color) -> Layer {
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = kind.into();
        l.duration = 30.0;
        l.color = colour;
        l.p[slot::POSITION_X].base = 160.0;
        l.p[slot::POSITION_Y].base = 90.0;
        l.p[slot::SHAPE_WIDTH].base = w;
        l.p[slot::SHAPE_HEIGHT].base = h;
        l
    }

    /// A red square turning beneath a full blue rectangle: nothing of it shows,
    /// and leaving it out changes no byte. Smaller, or turned so a corner is
    /// bare, or faded, the cover hides nothing.
    #[test]
    fn what_a_full_opaque_shape_hides_is_not_drawn() {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 30, ..Scene::default() };
        s.layers.push(Arc::new(shape("rect", 340.0, 200.0, Color::rgba8(20, 40, 200, 255))));
        s.layers.push(Arc::new(shape("rect", 100.0, 100.0, Color::rgba8(200, 30, 30, 255))));
        let packs = Packs::default();
        let frames = Frames::new(&s);
        let view = Sk::identity();
        assert!(candidate(&s.layers[0], &packs));
        assert!(covers(&s, &frames, 0, 0.0, view, 320, 180));
        assert!(!covers(&s, &frames, 1, 0.0, view, 320, 180), "too small");
        let mut r = Renderer::new();
        let culled = r.render(&s, 5.0, 320, 180);
        r.cover_culling = false;
        assert_eq!(culled.data(), r.render(&s, 5.0, 320, 180).data());
        let mut turned = s.clone();
        Arc::make_mut(&mut turned.layers[0]).p[slot::ROTATION].base = 20.0;
        assert!(!covers(&turned, &Frames::new(&turned), 0, 0.0, view, 320, 180), "a corner bare");
        // An edge that just reaches the picture's border is not enough.
        let mut tight = s.clone();
        Arc::make_mut(&mut tight.layers[0]).p[slot::SHAPE_WIDTH].base = 320.0;
        assert!(!covers(&tight, &Frames::new(&tight), 0, 0.0, view, 320, 180));
    }

    /// A gradient hides what lies beneath it where all of its stops are opaque; one
    /// that lets it through anywhere hides nothing.
    #[test]
    fn a_gradient_that_lets_through_hides_nothing() {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 30, ..Scene::default() };
        s.layers.push(Arc::new(shape("rect", 340.0, 200.0, Color::rgba8(20, 40, 200, 255))));
        s.layers.push(Arc::new(shape("rect", 100.0, 100.0, Color::rgba8(200, 30, 30, 255))));
        let mut r = Renderer::new();
        for (alphas, hides) in [([1.0, 1.0, 1.0], true), ([0.6, 0.0, 0.0], false), ([1.0, 0.5, 1.0], false)] {
            for kind in [shapegradient::LINEAR, shapegradient::RADIAL] {
                let stops = [0, 1, 2].map(|k| wavy_sdk::GradientStop::new(k as f32 / 2.0, [0.1, 0.4, 0.9, alphas[k]])).to_vec();
                shapegradient::set_gradient(Arc::make_mut(&mut s.layers[0]), false, Some(&shapegradient::ShapeGradient { kind, stops }));
                assert_eq!(candidate(&s.layers[0], &Packs::default()), hides, "{alphas:?}");
                r.cover_culling = true;
                let culled = r.render(&s, 5.0, 320, 180);
                r.cover_culling = false;
                assert!(culled.data() == r.render(&s, 5.0, 320, 180).data(), "{alphas:?}");
                let reddest = culled.pixels().iter().map(|p| p.red()).max();
                assert_eq!(reddest > Some(60), !hides, "{alphas:?}: {reddest:?}");
            }
        }
    }

    /// Speckles, opaque but for one pixel where `hole` says.
    fn speckled(w: u32, h: u32, seed: u32, hole: bool) -> tiny_skia::Pixmap {
        let mut p = tiny_skia::Pixmap::new(w, h).expect("a picture");
        let mut state = seed;
        for (k, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            px.copy_from_slice(&[(state >> 24) as u8, (state >> 16) as u8, (state >> 8) as u8, 255]);
            if hole && k == (w * h / 2) as usize {
                px.fill(0);
            }
        }
        p
    }
    fn video(x: f64, y: f64) -> Layer {
        let mut l = Layer::new();
        l.kind = "video".into();
        l.path = "speckles.mp4".into();
        l.duration = 30.0;
        l.p[slot::POSITION_X].base = x;
        l.p[slot::POSITION_Y].base = y;
        l
    }

    /// Two videos, one over the other: where the upper fills the picture and lets
    /// nothing through, the lower is passed over, whatever size is drawn, and
    /// not a byte is otherwise -- nor where nobody has read it at all.
    #[test]
    fn what_a_full_opaque_video_hides_is_not_drawn() {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 30, ..Scene::default() };
        s.layers.push(Arc::new(video(160.0, 90.0)));
        s.layers.push(Arc::new(video(150.0, 95.0)));
        let packs = Packs::default();
        let mut r = Renderer::new();
        // What is changed of the upper, how large its picture is, whether it has
        // a hole; and whether it hides the lower.
        type Change = fn(&mut Layer);
        let cases: [(&str, Change, (u32, u32), bool, bool); 12] = [
            ("as large as the Main", |_| {}, (320, 180), false, true),
            ("made smaller for a viewer", |_| {}, (160, 90), false, true),
            ("larger, turned", |l| (l.p[slot::ROTATION].base, l.p[slot::SCALE_X].base, l.p[slot::SCALE_Y].base) = (4.0, 1.2, 1.2), (320, 180), false, true),
            ("upside down", |l| l.p[slot::ROTATION].base = 180.0, (320, 180), false, true),
            ("turned, its corners bare", |l| l.p[slot::ROTATION].base = 4.0, (320, 180), false, false),
            ("aside by a pixel", |l| l.p[slot::POSITION_X].base += 1.0, (320, 180), false, false),
            ("with a hole", |_| {}, (320, 180), true, false),
            ("faded a little", |l| l.p[slot::OPACITY].base = 0.99, (320, 180), false, false),
            ("multiplied", |l| l.blend_mode = "multiply".into(), (320, 180), false, false),
            ("blurred", |l| l.blur = 3.0, (320, 180), false, false),
            ("over at its end", |l| l.source_duration_ms = 100.0, (320, 180), false, false),
            ("unseen", |l| l.visible = false, (320, 180), false, false),
        ];
        for (what, change, size, hole, hides) in cases {
            let mut s = s.clone();
            change(Arc::make_mut(&mut s.layers[0]));
            let over = crate::Footage { width: 320.0, height: 180.0, ..crate::Footage::whole(speckled(size.0, size.1, 5, hole)) };
            let under = crate::Footage::whole(speckled(320, 180, 77, false));
            let all = Over::of(&s, &packs, 0, &over).is_some_and(|over| over.hides_all(&s, &packs, &Frames::new(&s), 5.0));
            assert_eq!(all, hides, "{what}");
            for (w, h) in [(320, 180), (640, 360), (210, 119), (77, 43)] {
                let mut draw = |culled: bool, lower: bool| {
                    r.footage.clear();
                    r.footage.insert(s.layers[0].id.clone(), over.clone());
                    if lower {
                        r.footage.insert(s.layers[1].id.clone(), under.clone());
                    }
                    r.cover_culling = culled;
                    r.render(&s, 5.0, w, h).data().to_vec()
                };
                let whole = draw(false, true);
                assert!(draw(true, true) == whole, "{what}, {w} x {h}");
                // (Drawn smaller, a bare edge may be no pixel's.)
                if hides || w >= 320 {
                    assert_eq!(draw(true, false) == whole, hides, "{what}, {w} x {h}, the lower never read");
                }
            }
        }
    }

    /// Wherever it is put: the same bytes whether what it hides is drawn or not,
    /// and whoever does not read the lower for it need not.
    #[test]
    fn a_video_put_anywhere_hides_only_what_it_covers() {
        let mut s = Scene { width: 160, height: 90, fps: 30, frames: 30, ..Scene::default() };
        s.layers.push(Arc::new(video(80.0, 45.0)));
        s.layers.push(Arc::new(video(80.0, 45.0)));
        let packs = Packs::default();
        let mut r = Renderer::new();
        let (over, under) = (crate::Footage::whole(speckled(160, 90, 5, false)), crate::Footage::whole(speckled(160, 90, 77, false)));
        let mut state = 20_261_226u64;
        let mut dice = |least: f64, most: f64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            least + (most - least) * (state >> 40) as f64 / (1u64 << 24) as f64
        };
        let mut hidden = 0;
        for n in 0..600 {
            let l = Arc::make_mut(&mut s.layers[0]);
            let scale = dice(1.0, 1.15);
            (l.p[slot::SCALE_X].base, l.p[slot::SCALE_Y].base) = (scale, if n % 3 == 0 { scale } else { dice(1.0, 1.15) });
            l.p[slot::ROTATION].base = if n % 2 == 0 { 0.0 } else { dice(-3.0, 3.0) };
            l.p[slot::POSITION_X].base = 80.0 + dice(-4.0, 4.0);
            l.p[slot::POSITION_Y].base = 45.0 + dice(-3.0, 3.0);
            let (w, h) = [(160, 90), (320, 180), (111, 63), (70, 39)][n % 4];
            let all = Over::of(&s, &packs, 0, &over).is_some_and(|over| over.hides_all(&s, &packs, &Frames::new(&s), 5.0));
            hidden += usize::from(all);
            r.footage.insert(s.layers[0].id.clone(), over.clone());
            r.footage.insert(s.layers[1].id.clone(), under.clone());
            r.cover_culling = false;
            let whole = r.render(&s, 5.0, w, h).data().to_vec();
            r.cover_culling = true;
            assert!(r.render(&s, 5.0, w, h).data() == whole, "{n}");
            if all {
                r.footage.remove(&s.layers[1].id);
                assert!(r.render(&s, 5.0, w, h).data() == whole, "{n}, the lower never read");
            }
        }
        assert!((100..500).contains(&hidden), "{hidden} of 600");
    }

    /// One another layer asks for has to be read, hidden or not.
    #[test]
    fn a_hidden_video_another_layer_asks_for_is_read() {
        let mut s = Scene { width: 160, height: 90, fps: 30, frames: 30, ..Scene::default() };
        s.layers.push(Arc::new(shape("rect", 40.0, 40.0, Color::rgba8(20, 40, 200, 255))));
        s.layers.push(Arc::new(video(80.0, 45.0)));
        s.layers.push(Arc::new(video(80.0, 45.0)));
        let packs = Packs::default();
        assert!(read_by_none(&s, &packs, 2));
        let matte = s.layers[2].id.clone();
        Arc::make_mut(&mut s.layers[0]).track_matte_id = matte;
        assert!(!read_by_none(&s, &packs, 2));
        assert!(read_by_none(&s, &packs, 1));
        // And one that is a matte itself hides nothing.
        let film = crate::Footage::whole(speckled(160, 90, 5, false));
        let hides = |s: &Scene, li: usize| Over::of(s, &packs, li, &film).is_some_and(|over| over.hides_all(s, &packs, &Frames::new(s), 5.0));
        let matte = s.layers[1].id.clone();
        Arc::make_mut(&mut s.layers[0]).track_matte_id = matte;
        assert!(!hides(&s, 1));
        Arc::make_mut(&mut s.layers[0]).track_matte_id = "".into();
        assert!(hides(&s, 1));
        // Nor does one that is not drawn, since another is isolated.
        Arc::make_mut(&mut s.layers[2]).isolated = true;
        assert!(!hides(&s, 1) && hides(&s, 2));
        Arc::make_mut(&mut s.layers[1]).isolated = true;
        assert!(hides(&s, 1));
    }
}
