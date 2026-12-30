//! The Repeater's copies: how many there are, when each of them is, and where one
//! that runs late stands. (Where the others stand is the renderer's to say.)

use std::sync::Arc;

use super::frame::Frames;
use super::{Layer, Property, Scene};

/// The most copies a Repeater draws, all its rows taken together.
pub const REPEATED_AT_MOST: i32 = 10_000;

/// The most rows there may be of so many copies, or the most copies in each of so
/// many rows.
pub fn repeated_beside(others: i32) -> i32 {
    (REPEATED_AT_MOST / others.max(1)).clamp(1, 1000)
}

/// Held to very small parts of a frame.
fn held(v: f64) -> f64 {
    (v * 65536.0).round() / 65536.0
}

impl Property {
    /// The value it has for longest while a layer lasts `duration` frames, where it
    /// stands still at all -- before its first key, between two that are the same,
    /// after its last -- else that of its first key. An expression goes about the
    /// value that was typed.
    pub fn at_rest(&self, duration: f64) -> f64 {
        let keys = self.keys.keys();
        let Some((first, last)) = keys.first().zip(keys.last()) else { return self.base };
        let mut longest = (first.frame.min(duration).max(0.0), first.value);
        let between = keys.windows(2).filter(|k| k[0].value == k[1].value).map(|k| (k[1].frame.min(duration) - k[0].frame.max(0.0), k[0].value));
        for held in between.chain([(duration - last.frame.max(0.0), last.value)]) {
            if held.0 > longest.0 {
                longest = held;
            }
        }
        longest.1
    }
}

impl Layer {
    /// How many copies its Repeater draws: so many in a row, and so many rows of
    /// them. One of each with the Repeater off.
    pub fn repeated(&self) -> (usize, usize) {
        if !self.repeater_enabled {
            return (1, 1);
        }
        let copies = self.repeater_copies.clamp(1, 1000);
        (copies as usize, self.repeater_rows.clamp(1, repeated_beside(copies)) as usize)
    }

    /// Whether the copies of its Repeater show the layer each at a moment of its
    /// own.
    pub fn repeater_runs_late(&self) -> bool {
        self.repeater_enabled && self.repeater_only.is_none() && (self.repeater_time_offset != 0.0 || self.repeater_row_time_offset != 0.0) && self.repeated() != (1, 1)
    }

    /// How many frames later than the layer itself its copy `column` of the row
    /// `row` runs, the layer being at its own frame `t`: what is seen there is
    /// the layer as it was so long before. None where that copy is not there: it
    /// has not begun yet, or is over. With a Time Loop every one is there: a
    /// moment before the layer's first is a whole loop later.
    pub fn lateness(&self, column: usize, row: usize, t: f64) -> Option<f64> {
        // (Ten times a tenth is one frame, and two copies a loop apart are at the
        // same moment.)
        let late = held(column as f64 * self.repeater_time_offset + row as f64 * self.repeater_row_time_offset);
        let turn = held(self.repeater_time_loop);
        if turn > 0.0 {
            return Some(self.brought_forward(late.rem_euclid(turn), t));
        }
        let own = held(t - late);
        (own >= 0.0 && own < self.duration).then_some(late)
    }

    /// How late a copy that runs so late is at another moment `t` of the layer: with
    /// a Time Loop, whole loops less where it would be before the layer's first.
    pub fn brought_forward(&self, late: f64, t: f64) -> f64 {
        let turn = held(self.repeater_time_loop);
        if turn > 0.0 {
            late + (held(t - late) / turn).floor().min(0.0) * turn
        } else {
            late
        }
    }

    /// Where it lies on the timeline, for an expression that asks: drawn later
    /// than that (`late`), its own see the time as it was then.
    pub fn begins(&self) -> f64 {
        self.start - self.late
    }

    /// What a step along each of the layer's own axes is in the space of what it
    /// hangs from, the layer turned and scaled as it is at rest: the copies of a
    /// Repeater that run late stand so far apart, and what each does by itself --
    /// it pops up, it turns -- it does in its own place.
    pub fn steps_at_rest(&self) -> [[f64; 3]; 3] {
        let mut still = self.clone();
        let rests = |p: &mut Property| *p = Property::with_base(p.at_rest(self.duration));
        still.p.iter_mut().chain(&mut still.extra_curves).for_each(rests);
        (still.start, still.late, still.aside, still.parent_bind_3d_general) = (0.0, 0.0, [0.0; 3], false);
        still.parent_bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        (still.parent_id, still.extra) = (Default::default(), Default::default());
        let alone = Scene { layers: vec![Arc::new(still)], ..Scene::default() };
        let frames = Frames::new(&alone);
        if self.three_d {
            let w = frames.world_matrix(0, 0.0);
            return [0, 1, 2].map(|c| [0, 1, 2].map(|r| f64::from(w.at(r, c))));
        }
        let w = frames.world_transform_2d(0, 0.0);
        [[w.m11(), w.m12(), 0.0], [w.m21(), w.m22(), 0.0], [0.0, 0.0, 1.0]]
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Layer, Scene};

    fn read(repeater: &str) -> Scene {
        let text = format!(r#"{{"format":"wavy-flo","version":1,"composition":{{"width":1920,"height":1080,"fps":30,"duration":90}},"layers":[{{"id":"a","name":"S","type":"rect","repeater":{repeater}}}]}}"#);
        super::super::read::read_project(text.as_bytes()).expect("read")
    }

    fn written(scene: &Scene) -> String {
        String::from_utf8(super::super::write::write_project(scene, true)).unwrap()
    }

    fn beside(l: &Layer) -> [f64; 7] {
        [f64::from(l.repeater_rows), l.repeater_row_x, l.repeater_row_y, l.repeater_row_z, l.repeater_time_offset, l.repeater_row_time_offset, l.repeater_time_loop]
    }

    /// Rows and time offsets are kept, held to what there may be, and written
    /// only by a layer that has some.
    #[test]
    fn rows_and_time_offsets_are_read_and_written_back() {
        let s = read(r#"{"enabled":true,"copies":50,"rows":34,"rowX":-5,"rowY":210,"rowZ":7.5,"timeOffset":-0.5,"rowTimeOffset":3,"timeLoop":24}"#);
        assert_eq!(beside(&s.layers[0]), [34.0, -5.0, 210.0, 7.5, -0.5, 3.0, 24.0]);
        assert_eq!(s.layers[0].repeated(), (50, 34));
        let text = written(&s);
        for part in ["\"rows\":34", "\"rowX\":-5", "\"rowY\":210", "\"rowZ\":7.5", "\"timeOffset\":-0.5", "\"rowTimeOffset\":3", "\"timeLoop\":24"] {
            assert!(text.contains(part), "{part} missing from {text}");
        }
        let again = super::super::read::read_project(text.as_bytes()).expect("read again");
        assert_eq!(beside(&again.layers[0]), beside(&s.layers[0]));
        assert_eq!(written(&again), text);
        // A Repeater that has neither is read and saved as it was.
        let s = read(r#"{"enabled":true,"copies":5}"#);
        assert_eq!(beside(&s.layers[0]), [1.0, 0.0, 100.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(beside(&Layer::new()), beside(&s.layers[0]));
        let text = written(&s);
        for part in ["\"rows\"", "\"rowY\"", "\"timeOffset\"", "\"timeLoop\""] {
            assert!(!text.contains(part), "{part} written by a layer that never used it");
        }
        // One of them set, all of them are written.
        let text = written(&read(r#"{"timeOffset":2}"#));
        assert!(text.contains("\"rows\":1") && text.contains("\"timeOffset\":2") && text.contains("\"timeLoop\":0"), "{text}");
    }

    #[test]
    fn rows_and_time_offsets_are_held_to_what_there_may_be() {
        let s = read(r#"{"enabled":true,"copies":1000,"rows":5000,"rowX":1e9,"rowY":-1e9,"rowZ":1e9,"timeOffset":1e9,"rowTimeOffset":-1e9,"timeLoop":-4}"#);
        assert_eq!(beside(&s.layers[0]), [10.0, 1e5, -1e5, 1e5, 1e5, -1e5, 0.0]);
        assert_eq!(read(r#"{"enabled":true,"copies":3,"rows":5000}"#).layers[0].repeated(), (3, 1000));
        assert_eq!(read(r#"{"enabled":true,"copies":3,"rows":0}"#).layers[0].repeated(), (3, 1));
        // Set otherwise, no more than ten thousand are drawn; off, the layer alone.
        let mut l = Layer::new();
        (l.repeater_enabled, l.repeater_copies, l.repeater_rows) = (true, 300, 1000);
        assert_eq!(l.repeated(), (300, 33));
        l.repeater_enabled = false;
        assert_eq!(l.repeated(), (1, 1));
    }

    #[test]
    fn each_copy_is_as_late_as_its_place_says() {
        let mut l = Layer::new();
        (l.repeater_enabled, l.repeater_copies, l.repeater_rows, l.duration) = (true, 5, 4, 40.0);
        assert!(!l.repeater_runs_late());
        (l.repeater_time_offset, l.repeater_row_time_offset) = (2.0, 5.0);
        assert!(l.repeater_runs_late());
        assert_eq!(l.lateness(3, 2, 100.0), None, "over");
        assert_eq!((l.lateness(3, 2, 15.0), l.lateness(3, 2, 16.0), l.lateness(3, 2, 55.0), l.lateness(3, 2, 56.0)), (None, Some(16.0), Some(16.0), None));
        // Ahead of the layer: there from the first frame, and over so much sooner.
        l.repeater_time_offset = -2.0;
        assert_eq!((l.lateness(4, 0, 0.0), l.lateness(4, 0, 31.0), l.lateness(4, 0, 32.0)), (Some(-8.0), Some(-8.0), None));
        // Broken steps add up to whole frames.
        l.repeater_time_offset = 0.1;
        assert_eq!((l.lateness(10, 0, 0.0), l.lateness(10, 0, 1.0)), (None, Some(1.0)));
        l.repeater_time_offset = 1.0 / 3.0;
        assert_eq!(l.lateness(9, 0, 3.0), Some(3.0));
        // A loop: every one is there, and a loop apart is the same moment.
        (l.repeater_time_offset, l.repeater_time_loop) = (2.0, 24.0);
        for c in 0..40 {
            let (late, next) = (l.lateness(c, 1, 3.0).unwrap(), l.lateness(c + 12, 1, 3.0).unwrap());
            assert_eq!(late, next);
            let own = 3.0 - late;
            assert!((0.0..24.0).contains(&own), "copy {c} at {own}");
            assert_eq!((3.0 - (2.0 * c as f64 + 5.0)).rem_euclid(24.0), own);
        }
        l.repeater_time_offset = -7.0;
        assert_eq!(l.lateness(1, 0, 30.0), Some(17.0));
        assert_eq!(l.lateness(1, 0, 3.0), Some(-7.0));
        // A moment of the shutter ahead of the layer's first is a loop later too.
        assert_eq!((l.brought_forward(17.0, 17.5), l.brought_forward(17.0, 16.5)), (17.0, -7.0));
        l.repeater_time_loop = 0.0;
        assert_eq!(l.brought_forward(17.0, 16.5), 17.0);
    }

    fn keyed(p: &mut super::super::Property, keys: &[(f64, f64)]) {
        p.keys.edit(|k| keys.iter().for_each(|(at, value)| crate::keys::set(k, *at, *value)));
    }

    /// A layer at rest is as it is for longest without moving: what pops up at its
    /// full size, though it began at none.
    #[test]
    fn a_property_rests_where_it_stands_still_for_longest() {
        let rests = |keys: &[(f64, f64)]| {
            let mut p = super::super::Property::with_base(7.0);
            keyed(&mut p, keys);
            p.at_rest(90.0)
        };
        assert_eq!(rests(&[]), 7.0);
        assert_eq!(rests(&[(0.0, 0.0), (18.0, 1.0)]), 1.0, "pops up");
        assert_eq!(rests(&[(70.0, 1.0), (88.0, 0.0)]), 1.0, "goes away");
        assert_eq!(rests(&[(0.0, 0.0), (10.0, 3.0), (60.0, 3.0), (70.0, 0.0)]), 3.0, "comes and goes");
        assert_eq!(rests(&[(0.0, 2.0), (90.0, 5.0)]), 2.0, "never still");
        assert_eq!(rests(&[(-30.0, 2.0), (200.0, 5.0)]), 2.0, "keys beyond the layer");
    }

    /// The copies of a layer that pops up stand as far apart as those of one that is
    /// there: turned and scaled as it is at rest.
    #[test]
    fn copies_that_run_late_stand_as_the_layer_does_at_rest() {
        use super::super::slot;
        let near = |a: [[f64; 3]; 3], b: [[f64; 3]; 3]| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-4);
        let mut l = Layer::new();
        l.duration = 90.0;
        (l.start, l.p[slot::POSITION_X].base) = (12.0, 300.0);
        keyed(&mut l.p[slot::SCALE_X], &[(0.0, 0.0), (18.0, 2.0)]);
        keyed(&mut l.p[slot::SCALE_Y], &[(0.0, 0.0), (18.0, 3.0)]);
        assert!(near(l.steps_at_rest(), [[2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 1.0]]), "{:?}", l.steps_at_rest());
        l.p[slot::ROTATION].base = 90.0;
        assert!(near(l.steps_at_rest(), [[0.0, 2.0, 0.0], [-3.0, 0.0, 0.0], [0.0, 0.0, 1.0]]), "{:?}", l.steps_at_rest());
        // Lying on the ground, down its own way goes into the depth.
        l.three_d = true;
        (l.p[slot::ROTATION].base, l.p[slot::ROTATION_X].base) = (0.0, 90.0);
        assert!(near(l.steps_at_rest(), [[2.0, 0.0, 0.0], [0.0, 0.0, 3.0], [0.0, -1.0, 0.0]]), "{:?}", l.steps_at_rest());
    }
}
