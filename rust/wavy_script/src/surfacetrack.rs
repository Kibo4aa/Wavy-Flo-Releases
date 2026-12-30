//! Surface Track's run (main.cpp's trackSurface, its picture part): the pictures
//! of a video layer read one after the other on a thread of its own and the
//! surface of the first followed through them (wavy_core::surface), what it
//! found handed over as it goes for whoever shows the progress to merge.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use wavy_core::project::transform::Transform;
use wavy_core::surface::{Grey, Tracker};

/// One run over a video layer, forward or back from a frame.
#[derive(Clone, Debug)]
pub struct SurfaceJob {
    /// The layer frames to go through, the first the one the outline is drawn
    /// at; each with the footage time (100 ns) its picture is read at.
    pub frames: Vec<(i64, i64)>,
    /// footageSource of the layer.
    pub path: String,
    /// The layer mixes frames (Frame Blend).
    pub blend: i32,
    /// The surface's outline in the layer's own coordinates, where it is
    /// drawn at the first frame (Track Mask's offset counted).
    pub outline: Vec<(f64, f64)>,
    /// The layer's Main Transform undone, when it has one: the footage's own
    /// pixels are from before it.
    pub undo_main: Option<[[f64; 3]; 3]>,
}

/// What a run has found so far, read while it runs.
#[derive(Default)]
pub struct SurfaceRun {
    pub cancel: AtomicBool,
    pub done: AtomicBool,
    pub found: Mutex<SurfaceFound>,
}

#[derive(Clone)]
pub struct SurfaceFound {
    /// The first picture's size, once it has been read.
    pub picture: (usize, usize),
    /// Each layer frame followed and where the first picture's pixels are in
    /// it (a Transform's nine numbers, in the picture's own pixels), in the
    /// order found.
    pub moves: Vec<(i64, [[f64; 3]; 3])>,
    /// Why it could not begin, or ended early.
    pub error: String,
    /// The layer frame the surface was lost at, or -1.
    pub lost_at: i64,
}

impl Default for SurfaceFound {
    fn default() -> SurfaceFound {
        SurfaceFound { picture: (0, 0), moves: Vec::new(), error: String::new(), lost_at: -1 }
    }
}

/// From the layer's own coordinates to its picture's pixels (subjectToPicture):
/// the footage fills a box about the layer's middle, and masks are drawn where
/// the Main Transform has put the picture.
pub fn to_picture(undo_main: Option<&[[f64; 3]; 3]>, picture: (usize, usize)) -> Transform {
    let (w, h) = (picture.0 as f64, picture.1 as f64);
    if !(w > 0.0 && h > 0.0) {
        return Transform::identity();
    }
    let box_to_picture = Transform::affine(1.0, 0.0, 0.0, 1.0, w / 2.0, h / 2.0);
    match undo_main {
        Some(m) => from_matrix(m).then(&box_to_picture),
        None => box_to_picture,
    }
}

pub fn matrix_of(t: &Transform) -> [[f64; 3]; 3] {
    t.m
}

pub fn from_matrix(m: &[[f64; 3]; 3]) -> Transform {
    Transform::projective(m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2])
}

/// The run itself, whoever gives the pictures: `read` is handed a footage
/// time and gives that picture in grey.
pub fn follow_through(job: &SurfaceJob, run: &SurfaceRun, read: &mut dyn FnMut(i64) -> Option<Grey>) {
    let Some(&(_, start_time)) = job.frames.first() else { return };
    let fail = |why: &str| {
        run.found.lock().unwrap_or_else(|e| e.into_inner()).error = why.to_string();
    };
    let Some(first) = read(start_time) else {
        fail("The layer's footage could not be read at this frame.");
        return;
    };
    let size = (first.w, first.h);
    run.found.lock().unwrap_or_else(|e| e.into_inner()).picture = size;
    let into = to_picture(job.undo_main.as_ref(), size);
    let outline: Vec<(f64, f64)> = job.outline.iter().map(|&(x, y)| into.map(x, y)).collect();
    let mut tracker = Tracker::new(&first, &outline);
    if !tracker.valid() {
        fail("The mask holds too little of the picture to follow: draw it round a surface with some detail in it.");
        return;
    }
    drop(first);
    for &(frame, time) in &job.frames[1..] {
        if run.cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(next) = read(time) else { break };
        if (next.w, next.h) != size {
            break;
        }
        let followed = tracker.follow(&next);
        let mut f = run.found.lock().unwrap_or_else(|e| e.into_inner());
        if !followed.ok {
            f.lost_at = frame;
            break;
        }
        f.moves.push((frame, matrix_of(&followed.transform)));
    }
}

/// A run started on a thread of its own.
pub fn start(job: SurfaceJob) -> Arc<SurfaceRun> {
    let run = Arc::new(SurfaceRun { found: Mutex::new(SurfaceFound::default()), ..Default::default() });
    let running = run.clone();
    std::thread::spawn(move || {
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        run_surface(&job, &running);
        #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
        {
            running.found.lock().unwrap_or_else(|e| e.into_inner()).error = "Surface Track needs Windows or macOS".into();
        }
        running.done.store(true, Ordering::Release);
    });
    run
}

#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn run_surface(job: &SurfaceJob, run: &SurfaceRun) {
    let mut media = match wavy_media::native::Media::new() {
        Ok(m) => m,
        Err(e) => {
            run.found.lock().unwrap_or_else(|x| x.into_inner()).error = format!("{e:?}");
            return;
        }
    };
    follow_through(job, run, &mut |time| match wavy_media::footage::footage_frame(&mut media, &job.path, time, job.blend) {
        Ok((picture, _, _)) if !picture.is_null() => Some(Grey::from_bgra(picture.width as usize, picture.height as usize, &picture.data)),
        _ => None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(x: f64, y: f64) -> f32 {
        (128.0 + 40.0 * (x * 0.21).sin() * (y * 0.17).cos() + 30.0 * (x * 0.07 + y * 0.11).sin() + 25.0 * ((x - y) * 0.31).cos() + 20.0 * (x * 0.53).sin() * (y * 0.47).sin()).clamp(0.0, 255.0) as f32
    }

    /// The footage as a function of its time: the texture sliding right by 2 pixels a frame.
    fn picture_at(time: i64) -> Grey {
        let (w, h) = (160usize, 120usize);
        let slid = time as f64 * 2.0;
        let mut v = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                v[y * w + x] = texture(x as f64 - slid, y as f64);
            }
        }
        Grey { w, h, v }
    }

    #[test]
    fn the_surface_is_followed_through_the_frames_a_run_goes_over() {
        // The outline is in the layer's own coordinates, the middle of the picture at 0, 0.
        let outline = vec![(-40.0, -30.0), (40.0, -30.0), (40.0, 30.0), (-40.0, 30.0)];
        let job = SurfaceJob { frames: (0..5).map(|t| (t, t)).collect(), path: String::new(), blend: 0, outline, undo_main: None };
        let run = SurfaceRun::default();
        follow_through(&job, &run, &mut |time| Some(picture_at(time)));
        let found = run.found.lock().unwrap().clone();
        assert_eq!(found.error, "");
        assert_eq!(found.picture, (160, 120));
        assert_eq!(found.moves.len(), 4, "lost at {}", found.lost_at);
        assert_eq!(found.lost_at, -1);
        for (frame, m) in &found.moves {
            let (x, y) = from_matrix(m).map(80.0, 60.0);
            assert!((x - (80.0 + 2.0 * *frame as f64)).abs() < 0.3 && (y - 60.0).abs() < 0.3, "frame {frame}: ({x}, {y})");
        }
    }

    #[test]
    fn a_run_says_why_it_cannot_begin_and_where_the_surface_was_lost() {
        let outline = vec![(-40.0, -30.0), (40.0, -30.0), (40.0, 30.0), (-40.0, 30.0)];
        let job = SurfaceJob { frames: vec![(0, 0), (1, 1)], path: String::new(), blend: 0, outline: outline.clone(), undo_main: None };
        let run = SurfaceRun::default();
        follow_through(&job, &run, &mut |_| None);
        assert_eq!(run.found.lock().unwrap().error, "The layer's footage could not be read at this frame.");
        // A flat picture holds nothing to follow.
        let run = SurfaceRun::default();
        follow_through(&job, &run, &mut |_| Some(Grey { w: 160, h: 120, v: vec![90.0; 160 * 120] }));
        assert!(run.found.lock().unwrap().error.starts_with("The mask holds too little"));
        // A picture that is another one altogether: lost there.
        let job = SurfaceJob { frames: vec![(0, 0), (1, 1), (2, 2)], path: String::new(), blend: 0, outline, undo_main: None };
        let run = SurfaceRun::default();
        follow_through(&job, &run, &mut |time| {
            if time == 0 {
                return Some(picture_at(0));
            }
            let mut g = picture_at(0);
            for (i, v) in g.v.iter_mut().enumerate() {
                *v = 128.0 + 100.0 * (((i * 37 + (i / 160) * 91) % 17) as f32 / 17.0 - 0.5) * if (i % 160 / 3 + i / 160 / 5) % 2 == 0 { 1.0 } else { -1.0 };
            }
            Some(g)
        });
        let found = run.found.lock().unwrap().clone();
        assert_eq!(found.lost_at, 1);
        assert!(found.moves.is_empty());
    }

    #[test]
    fn the_footage_picture_is_the_layers_box_and_the_main_transform_is_undone_first() {
        // No Main Transform: the layer's middle is the picture's middle.
        let t = to_picture(None, (160, 120));
        assert_eq!(t.map(0.0, 0.0), (80.0, 60.0));
        assert_eq!(t.map(-80.0, -60.0), (0.0, 0.0));
        // The layer moved 10 right by its anchor: undone before the box.
        let undo = matrix_of(&Transform::from_translate(-10.0, 0.0));
        let t = to_picture(Some(&undo), (160, 120));
        assert_eq!(t.map(10.0, 0.0), (80.0, 60.0));
    }
}
