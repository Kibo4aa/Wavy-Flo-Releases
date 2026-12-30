//! Depth Fog (scene3d.cpp's sceneDepthFog, lights.cpp's fogLayerImage): the
//! active camera's fog -- starting so far ahead of the lens, full at another
//! distance, the fog colour at most `amount` -- laid over a 3D layer's
//! picture pixel by pixel, by how far ahead of the camera the point of the
//! layer's plane that pixel shows is.

use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Layer, Scene};

/// The camera's fog at one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct DepthFog {
    /// The third row of the camera's view: a point's distance ahead of the lens.
    depth: [f32; 4],
    start: f32,
    end: f32,
    amount: f32,
    pub(crate) colour: [f32; 3],
}

impl DepthFog {
    pub fn any(&self) -> bool {
        self.amount > 0.0
    }

    /// How far ahead the fog begins.
    pub fn start(&self) -> f32 {
        self.start
    }

    /// How much fog lies on a point that far ahead (0 to `amount`).
    pub fn thickness(&self, point_depth: f32) -> f32 {
        if !(self.amount > 0.0) {
            return 0.0;
        }
        let ramp = if self.end > self.start { ((point_depth - self.start) / (self.end - self.start)).clamp(0.0, 1.0) } else if point_depth >= self.start { 1.0 } else { 0.0 };
        self.amount * ramp
    }

    fn depth_of(&self, p: [f32; 3]) -> f32 {
        self.depth[0] * p[0] + self.depth[1] * p[1] + self.depth[2] * p[2] + self.depth[3]
    }
}

/// What Depth Fog falls on as one plane: a flat 3D layer's picture. Models and
/// particles in depth take it point by point instead (particles.rs does).
pub fn can_take(l: &Layer) -> bool {
    wavy_core::camera::can_take_depth_fog(l) && l.kind != "model" && !(l.kind == "particles" && crate::particles::volume(l))
}

/// sceneDepthFog: the fog of the first camera showing at the frame.
pub fn scene_depth_fog(s: &Scene, frames: &Frames, frame: f64) -> DepthFog {
    let none = DepthFog::default();
    if s.view_camera_on {
        return none;
    }
    let Some((ci, camera)) = frames.cameras_showing(frame).map(|ci| (ci, &s.layers[ci])).next() else { return none };
    if !camera.fog_enabled {
        return none;
    }
    let amount = camera.fog_amount.clamp(0.0, 100.0) / 100.0;
    if !(amount > 0.0) {
        return none;
    }
    let Some(view) = frames.world_matrix(ci, frame).inverted() else { return none };
    let colour = if camera.fog_color.is_valid() { camera.fog_color.rgba_f() } else { [170.0 / 255.0, 182.0 / 255.0, 200.0 / 255.0, 1.0] };
    DepthFog {
        depth: [view.at(2, 0), view.at(2, 1), view.at(2, 2), view.at(2, 3)],
        start: camera.fog_start.max(0.0) as f32,
        end: camera.fog_end.max(0.0) as f32,
        amount: amount as f32,
        colour: [colour[0], colour[1], colour[2]],
    }
}

/// fogLayerImage: a 3D layer's picture (premultiplied RGBA, the frame's
/// pixels) in the fog. `local_to_device` takes the layer's own space to the
/// picture's pixels; `world` is its plane in the scene; `within` the pixels
/// (x0, y0, x1, y1) that hold anything, when known.
pub fn fog_picture(picture: &mut Pixmap, local_to_device: &Transform, world: &Matrix4, fog: &DepthFog, within: Option<[i32; 4]>) {
    let Some(on) = OnPlane::new(local_to_device, world, fog) else { return };
    let (w, h) = (picture.width() as i32, picture.height() as i32);
    let [x0, y0, x1, y1] = within.map_or([0, 0, w, h], |b| [b[0].clamp(0, w), b[1].clamp(0, h), b[2].clamp(0, w), b[3].clamp(0, h)]);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let stride = w as usize * 4;
    let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
    crate::share::rows(&mut picture.data_mut()[y0 * stride..y1 * stride], stride, (x1 - x0) * 2, |first, part| {
        for (k, row) in part.chunks_exact_mut(stride).enumerate() {
            on.row(&mut row[x0 * 4..x1 * 4], x0, y0 + first + k);
        }
    });
}

/// The fog as it lies on one plane, where a picture shows it.
#[derive(Clone)]
pub(crate) struct OnPlane {
    fog: DepthFog,
    /// The picture's pixels to the plane's own x and y.
    back: [f64; 9],
    /// How far ahead the plane's corner is, and how that grows along its x
    /// and its y.
    base: f64,
    along: (f64, f64),
}

impl OnPlane {
    /// None where there is none on it.
    pub(crate) fn new(local_to_device: &Transform, world: &Matrix4, fog: &DepthFog) -> Option<OnPlane> {
        if !fog.any() {
            return None;
        }
        let column = |c: usize| [world.m[c][0], world.m[c][1], world.m[c][2]];
        let along = |v: [f32; 3]| f64::from(fog.depth[0] * v[0] + fog.depth[1] * v[1] + fog.depth[2] * v[2]);
        Some(OnPlane {
            fog: *fog,
            back: crate::lights::inverse(local_to_device)?,
            base: f64::from(fog.depth_of(column(3))),
            along: (along(column(0)), along(column(1))),
        })
    }

    /// The same for the card, a pixel counted from (x, y): how far ahead the
    /// plane is there is one sum over another (`wavy_gpu::Fog`).
    pub(crate) fn from(&self, (x, y): (f64, f64)) -> wavy_gpu::Fog {
        let t = &self.back;
        let ahead = [0, 3, 6].map(|k| self.base * t[k + 2] + self.along.0 * t[k] + self.along.1 * t[k + 1]);
        let under = [t[2], t[5], t[8]];
        let moved = |v: [f64; 3]| [v[0] as f32, v[1] as f32, (v[0] * x + v[1] * y + v[2]) as f32];
        wavy_gpu::Fog { ahead: moved(ahead), under: moved(under), start: self.fog.start, end: self.fog.end, amount: self.fog.amount, colour: self.fog.colour }
    }

    /// Laid on `pixels` (premultiplied RGBA), row `y` of the picture's from
    /// column `x0` on.
    pub(crate) fn row(&self, pixels: &mut [u8], x0: usize, y: usize) {
        // Passed over a stretch at a time where nothing is drawn; and how thick it is
        // over each pixel of one is worked out for all of them together.
        const STRETCH: usize = 16;
        const EACH: [f64; STRETCH] = [0., 1., 2., 3., 4., 5., 6., 7., 8., 9., 10., 11., 12., 13., 14., 15.];
        let (t, fog) = (&self.back, &self.fog);
        let (base, (along_u, along_v)) = (self.base, self.along);
        let yc = y as f64 + 0.5;
        let (wy, uy, vy) = (t[5] * yc + t[8], t[3] * yc + t[6], t[4] * yc + t[7]);
        let [red, green, blue] = fog.colour;
        wavy_lanes::at_best(#[inline(always)] || {
            for (at, stretch) in pixels.chunks_mut(STRETCH * 4).enumerate() {
                if crate::filled::nought(stretch) {
                    continue;
                }
                let from = (x0 + at * STRETCH) as f64 + 0.5;
                let ahead = EACH.map(#[inline(always)] |x| {
                    let xc = from + x;
                    let wz = t[2] * xc + wy;
                    let safe = if wz.abs() < 1e-12 { 1e-12 } else { wz };
                    let u = (t[0] * xc + uy) / safe;
                    let v = (t[1] * xc + vy) / safe;
                    (base + along_u * u + along_v * v) as f32
                });
                let thick = ahead.map(#[inline(always)] |ahead| fog.thickness(ahead));
                for (p, f) in stretch.as_chunks_mut::<4>().0.iter_mut().zip(thick) {
                    let a = f32::from(p[3]);
                    if a <= 0.0 || !(f > 0.0) {
                        continue;
                    }
                    let (keep, add) = (1.0 - f, a * f);
                    let mixed = |own: u8, colour: f32| ((f32::from(own) * keep + colour * add).clamp(0.0, a) + 0.5) as u8;
                    *p = [mixed(p[0], red), mixed(p[1], green), mixed(p[2], blue), p[3]];
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use wavy_core::project::{slot, Color};

    use super::*;
    use crate::Renderer;

    /// Worked out for sixteen pixels together, the fog on a card in depth is that of each
    /// by itself, to the last bit: however it lies, wherever a row begins.
    #[test]
    fn a_row_of_fog_is_that_of_each_of_its_pixels() {
        let mut dice = crate::cutcheck::Dice(20_261_225);
        let mut roll = |low: f64, high: f64| low + (high - low) * dice.roll();
        let mut fogged = 0;
        for n in 0..400 {
            let fog = DepthFog { start: roll(0.0, 900.0) as f32, end: roll(901.0, 3000.0) as f32, amount: roll(0.1, 1.0) as f32, colour: [roll(0.0, 1.0) as f32, roll(0.0, 1.0) as f32, 0.4], ..DepthFog::default() };
            let near = if n % 3 == 0 { 0.0 } else { roll(-0.002, 0.002) };
            let back = [roll(0.3, 2.0), roll(-0.4, 0.4), near, roll(-0.4, 0.4), roll(0.3, 2.0), roll(-0.002, 0.002), roll(-90.0, 90.0), roll(-90.0, 90.0), 1.0];
            let plane = OnPlane { fog, back, base: roll(200.0, 1800.0), along: (roll(-2.0, 2.0), roll(-2.0, 2.0)) };
            let wide = 1 + (roll(0.0, 90.0) as usize);
            let was: Vec<u8> = (0..wide).flat_map(|_| {
                let a = if roll(0.0, 1.0) < 0.3 { 0.0 } else { roll(0.0, 255.9) };
                [roll(0.0, a) as u8, roll(0.0, a) as u8, roll(0.0, a) as u8, a as u8]
            }).collect();
            let (x0, y) = (roll(0.0, 700.0) as usize, roll(0.0, 400.0) as usize);
            let mut made = was.clone();
            plane.row(&mut made, x0, y);
            let each: Vec<u8> = was.chunks_exact(4).enumerate().flat_map(|(x, p)| {
                let (t, a) = (&plane.back, f32::from(p[3]));
                let (xc, yc) = ((x0 + x) as f64 + 0.5, y as f64 + 0.5);
                let (wy, uy, vy) = (t[5] * yc + t[8], t[3] * yc + t[6], t[4] * yc + t[7]);
                let wz = t[2] * xc + wy;
                let safe = if wz.abs() < 1e-12 { 1e-12 } else { wz };
                let (u, v) = ((t[0] * xc + uy) / safe, (t[1] * xc + vy) / safe);
                let f = plane.fog.thickness((plane.base + plane.along.0 * u + plane.along.1 * v) as f32);
                let mut out = [p[0], p[1], p[2], p[3]];
                if a > 0.0 && f > 0.0 {
                    let (keep, add) = (1.0 - f, a * f);
                    for c in 0..3 {
                        out[c] = ((f32::from(p[c]) * keep + plane.fog.colour[c] * add).clamp(0.0, a) + 0.5) as u8;
                    }
                }
                out
            }).collect();
            assert_eq!(made, each, "{n}");
            fogged += usize::from(made != was);
        }
        assert!(fogged > 200, "{fogged} of 400 rows have any fog");
    }

    /// A red 3D card, `depth` px behind the picture plane, seen by a camera
    /// standing back by its zoom.
    fn scene(depth: f64, fog: Option<(f64, f64, f64)>) -> Scene {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 10, ..Scene::default() };
        let mut card = Layer::new();
        card.kind = "shape".into();
        card.shape_kind = "rect".into();
        card.duration = 10.0;
        card.three_d = true;
        card.color = Color::from_str("#ff0000");
        card.p[slot::POSITION_X].base = 160.0;
        card.p[slot::POSITION_Y].base = 90.0;
        card.p[slot::POSITION_Z].base = depth;
        card.p[slot::SHAPE_WIDTH].base = 100.0;
        card.p[slot::SHAPE_HEIGHT].base = 100.0;
        s.layers.push(Arc::new(card));
        assert_eq!(wavy_core::edit::add_layer(&mut s, "camera", &"".into()), Some(0));
        let camera = Arc::make_mut(&mut s.layers[0]);
        camera.p[slot::POSITION_X].base = 160.0;
        camera.p[slot::POSITION_Y].base = 90.0;
        if let Some((start, end, amount)) = fog {
            camera.fog_enabled = true;
            camera.fog_start = start;
            camera.fog_end = end;
            camera.fog_amount = amount;
            camera.fog_color = Color::from_str("#0000ff");
        }
        s
    }

    fn middle(s: &Scene) -> [u8; 4] {
        let picture = Renderer::new().render(s, 0.0, 320, 180);
        let p = picture.pixel(160, 90).expect("a pixel");
        [p.red(), p.green(), p.blue(), p.alpha()]
    }

    #[test]
    fn a_card_far_enough_is_lost_in_the_fog_and_a_near_one_is_not() {
        let plain = middle(&scene(0.0, None));
        assert!(plain[0] > 200 && plain[2] < 20, "{plain:?}");
        let zoom = {
            let s = scene(0.0, None);
            s.layers[0].p[slot::CAMERA_ZOOM].base
        };
        // The card is `zoom` ahead of the camera: fog starting and ending
        // before it covers it whole; starting after it leaves it alone.
        let lost = middle(&scene(0.0, Some((10.0, zoom - 100.0, 100.0))));
        assert!(lost[0] < 10 && lost[2] > 245 && lost[3] > 245, "{lost:?}");
        let clear = middle(&scene(0.0, Some((zoom + 500.0, zoom + 900.0, 100.0))));
        assert_eq!(clear, plain);
        // Halfway through the ramp: halfway between the two.
        let half = middle(&scene(0.0, Some((zoom - 100.0, zoom + 100.0, 100.0))));
        assert!((i32::from(half[0]) - 128).abs() < 6 && (i32::from(half[2]) - 127).abs() < 6, "{half:?}");
        // A card that is not 3D takes none.
        let mut flat = scene(0.0, Some((10.0, zoom - 100.0, 100.0)));
        Arc::make_mut(&mut flat.layers[1]).three_d = false;
        assert!(middle(&flat)[0] > 200);
    }

    /// Particles spread in depth take the fog each at its own depth.
    #[test]
    fn particles_in_depth_are_fogged_each_at_its_own() {
        let zoom = scene(0.0, None).layers[0].p[slot::CAMERA_ZOOM].base;
        let dots = |fog| {
            let mut s = scene(0.0, fog);
            let l = Arc::make_mut(&mut s.layers[1]);
            l.kind = "particles".into();
            for (key, value) in [("depth", 50.0), ("preroll", 2.0)] {
                l.particles.insert(key, wavy_core::project::Json::Double(value));
            }
            assert!(crate::particles::volume(l));
            let picture = Renderer::new().render(&s, 5.0, 320, 180);
            let mut most = [0u32; 3];
            for p in picture.pixels().iter().filter(|p| p.alpha() > 200) {
                most[0] += u32::from(p.red());
                most[1] += u32::from(p.green());
                most[2] += u32::from(p.blue());
            }
            most
        };
        let plain = dots(None);
        let lost = dots(Some((10.0, zoom - 200.0, 100.0)));
        assert!(plain != [0; 3] && lost[2] > lost[0].max(lost[1]) * 4, "{plain:?} {lost:?}");
    }

    #[test]
    fn less_fog_leaves_more_of_the_card() {
        let zoom = scene(0.0, None).layers[0].p[slot::CAMERA_ZOOM].base;
        let part = middle(&scene(0.0, Some((10.0, zoom - 100.0, 40.0))));
        assert!((i32::from(part[0]) - 153).abs() < 6 && (i32::from(part[2]) - 102).abs() < 6, "{part:?}");
    }
}
