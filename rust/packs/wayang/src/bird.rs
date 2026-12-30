// ---- Bird ------------------------------------------------------------------------------
// The shadow of a bird, feather by feather: seen from above with its wings out, from the
// side as it flies past, or perched. Its wings are thirty feathers on bones that bend: the
// arm goes first and the hand follows, half folded on the way up, which is what makes a
// beat of them a bird's and not a hinge's. Slits let the light through where a wayang
// puppet's are cut.
use super::*;
use cover::{look_room, Look, LOOK_VALUES};
use outline::{blade, corner, feather, radians, round, smooth, Outline, Shape, Stand};

const BD_VIEW: usize = 0;
const BD_PLACE: usize = 1;
const BD_SIZE: usize = 3;
const BD_TURN: usize = 4;
const BD_MIRROR: usize = 5;
// Wings
const BD_BEAT: usize = 6;
const BD_SPEED: usize = 7;
const BD_PHASE: usize = 8;
const BD_STROKE: usize = 9;
const BD_LIFT: usize = 10;
const BD_OPEN: usize = 11;
const BD_FOLD: usize = 12;
const BD_LAG: usize = 13;
const BD_SWEEP: usize = 14;
const BD_GAPS: usize = 15;
// Body
const BD_ROLL: usize = 16;
const BD_TAIL: usize = 17;
const BD_HEAD: usize = 18;
const BD_TILT: usize = 19;
const BD_SLITS: usize = 20;
const BD_BLINK: usize = 21;
const BD_BREATH: usize = 22;
const BD_LOOK: usize = 23;
const FROM_ABOVE: i32 = 0;
const FROM_THE_SIDE: i32 = 1;
const PERCHED: i32 = 2;

/// A bird at one moment: what its values say, and where its wings are in their beat.
struct Pose {
    view: i32,
    /// The arm's and the hand's angle over the level, in radians.
    arm: f64,
    hand: f64,
    /// 0 folded, 1 spread; the hand's first feather is a moment ahead of its last.
    open: f64,
    opening: f64,
    sweep: f64,
    gaps: f64,
    roll: f64,
    tail: f64,
    head: f64,
    tilt: f64,
    slits: f64,
    blink: f64,
    breath: f64,
    /// A perched bird's wings: 0 folded on its back, 1 held up.
    raised: f64,
}
impl Pose {
    fn of(v: &[f32], beats: f64, seconds: f64) -> Pose {
        let part = |i: usize, fallback: f32, least: f64, most: f64| clamp(f64::from(value(v, i, fallback)), least, most) / 100.0;
        let turn = |i: usize, most: f64| radians(clamp(f64::from(value(v, i, 0.0)), -most, most));
        let view = clamp(whole(v, BD_VIEW, FROM_ABOVE), 0, 2);
        let lift = turn(BD_LIFT, 90.0);
        let lag = part(BD_LAG, 100.0, 0.0, 200.0);
        let open = part(BD_OPEN, 100.0, 0.0, 130.0);
        let (mut arm, mut hand, mut spread, mut opening) = (lift, lift * (1.0 - 0.35 * lag), open, 0.0);
        if clamp(whole(v, BD_BEAT, 0), 0, 1) == 1 {
            let stroke = radians(clamp(f64::from(value(v, BD_STROKE, 48.0)), 0.0, 90.0));
            let fold = part(BD_FOLD, 60.0, 0.0, 100.0);
            // The way down is the longer, and the harder.
            let beat = |late: f64| {
                let p = beats - late;
                (2.0 * PI * p + 0.30 * (2.0 * PI * p).sin()).cos()
            };
            arm = lift + stroke * beat(0.0);
            hand = lift + stroke * 1.12 * beat(0.11 * lag);
            let rise = |late: f64| max(0.0, -(2.0 * PI * (beats - late)).sin()).powf(1.4);
            spread = open * (1.0 - fold * rise(0.05 * lag));
            opening = open * (1.0 - fold * rise(0.12 * lag)) - spread;
        }
        Pose {
            view,
            raised: clamp(arm / radians(75.0), 0.0, 1.25),
            arm,
            hand,
            open: spread,
            opening,
            sweep: turn(BD_SWEEP, 80.0),
            gaps: part(BD_GAPS, 100.0, 0.0, 250.0),
            roll: turn(BD_ROLL, 90.0),
            tail: part(BD_TAIL, 100.0, 0.0, 300.0),
            head: turn(BD_HEAD, 180.0),
            tilt: turn(BD_TILT, 60.0),
            slits: part(BD_SLITS, 100.0, 0.0, 200.0),
            blink: part(BD_BLINK, 0.0, 0.0, 100.0),
            breath: part(BD_BREATH, 0.0, 0.0, 200.0) * (2.0 * PI * seconds / 2.6).sin(),
        }
    }
}
fn beats_at(v: &[f32], seconds: f64) -> f64 {
    clamp(f64::from(value(v, BD_SPEED, 1.0)), 0.0, 30.0) * seconds + f64::from(value(v, BD_PHASE, 0.0)) / 100.0
}

/// A wing seen from the side it is flat on, from the shoulder to the tip (u) and towards
/// the head (v): ten feathers of the hand, ten of the arm, six by the body, and the arm.
fn wing(pose: &Pose, open: f64, gaps: f64) -> Vec<Outline> {
    const SHOULDER: [f64; 2] = [0.04, 0.13];
    const ELBOW: [f64; 2] = [0.28, 0.27];
    const WRIST: [f64; 2] = [0.52, 0.345];
    const TIP: [f64; 2] = [0.74, 0.335];
    const LONG: [f64; 10] = [0.60, 0.66, 0.67, 0.645, 0.60, 0.55, 0.505, 0.465, 0.435, 0.415];
    const POINTS: [f64; 10] = [-9.0, -15.0, -22.0, -30.0, -39.0, -48.0, -57.0, -66.0, -74.0, -81.0];
    // Folding, the hand turns back about the wrist.
    let back = -radians(46.0) * (1.0 - clamp(open, 0.0, 1.0)) - pose.sweep * 0.6;
    let bent = |p: [f64; 2]| {
        let t = back * smooth01(((p[0] - 0.47) / 0.17) as f32) as f64;
        let (c, s) = (t.cos(), t.sin());
        let (x, y) = (p[0] - WRIST[0], p[1] - WRIST[1]);
        [WRIST[0] + x * c - y * s, WRIST[1] + x * s + y * c]
    };
    let mut out = Vec::with_capacity(28);
    for i in 0..10 {
        let t = i as f64 / 9.0;
        let at = bent([TIP[0] + (WRIST[0] - TIP[0]) * t, TIP[1] + (WRIST[1] - TIP[1]) * t - 0.010 * (1.0 - t)]);
        let own = clamp(open + pose.opening * t, 0.0, 1.3);
        let angle = radians(POINTS[i] * (0.42 + 0.58 * own) - 62.0 * (1.0 - min(own, 1.0)) * (1.0 - 0.45 * t)) + back * 0.35 * (1.0 - t);
        out.push(feather(at[0], at[1], angle, LONG[i], 0.080 + 0.016 * t, 0.42 / max(0.4, gaps), -0.085));
    }
    for i in 0..10 {
        let t = i as f64 / 9.0;
        let (x, y) = (WRIST[0] + (ELBOW[0] - WRIST[0]) * t, WRIST[1] + (ELBOW[1] - WRIST[1]) * t - 0.012);
        out.push(feather(x, y, radians(-82.0 - 11.0 * t), 0.400 - 0.045 * t, 0.078, 0.75, -0.05));
    }
    for i in 0..6 {
        let t = i as f64 / 5.0;
        let (x, y) = (ELBOW[0] + (SHOULDER[0] + 0.02 - ELBOW[0]) * t, ELBOW[1] + (SHOULDER[1] - ELBOW[1]) * t - 0.01);
        out.push(feather(x, y, radians(-93.0 - 12.0 * t), 0.345 - 0.07 * t, 0.085, 0.85, 0.0));
    }
    const ARM: [[f64; 2]; 13] = [
        [-0.03, 0.155], [0.10, 0.215], [0.24, 0.305], [0.40, 0.385], [0.54, 0.412], [0.68, 0.395], [0.86, 0.335], [1.02, 0.262],
        [0.86, 0.285], [0.70, 0.300], [0.52, 0.260], [0.28, 0.180], [0.03, 0.03],
    ];
    out.push(smooth(&ARM.map(bent), &[7], 0.34));
    out
}

/// A wing's bones from the shoulder out: how far along the level and how far over it a
/// place on the wing comes to be. It bends as a branch does, not as a door.
struct Arch {
    level: [f64; Arch::PARTS + 1],
    over: [f64; Arch::PARTS + 1],
}
impl Arch {
    const PARTS: usize = 64;
    const LONG: f64 = 1.6;
    fn of(arm: f64, hand: f64) -> Arch {
        let step = Arch::LONG / Arch::PARTS as f64;
        let mut a = Arch { level: [0.0; Arch::PARTS + 1], over: [0.0; Arch::PARTS + 1] };
        for k in 0..Arch::PARTS {
            let u = (k as f64 + 0.5) * step;
            let angle = arm + (hand - arm) * f64::from(smooth01(((u - 0.28) / 0.46) as f32));
            a.level[k + 1] = a.level[k] + angle.cos() * step;
            a.over[k + 1] = a.over[k] + angle.sin() * step;
        }
        a
    }
    fn at(&self, u: f64) -> (f64, f64) {
        if u <= 0.0 {
            return (u, 0.0);
        }
        let k = u / Arch::LONG * Arch::PARTS as f64;
        let i = min(k as usize, Arch::PARTS - 1);
        let t = k - i as f64;
        (self.level[i] + (self.level[i + 1] - self.level[i]) * t, self.over[i] + (self.over[i + 1] - self.over[i]) * t)
    }
}

fn from_above(pose: &Pose, stand: &Stand, shape: &mut Shape) {
    let wing = wing(pose, pose.open, pose.gaps);
    let bones = Arch::of(pose.arm, pose.hand);
    let (cr, sr) = (pose.roll.cos(), pose.roll.sin());
    let (cs, ss) = ((pose.sweep * 0.4).cos(), (-pose.sweep * 0.4).sin());
    for side in [1.0, -1.0] {
        let bent = |u: f64, v: f64| {
            let (x, y) = (u - 0.04, v - 0.13);
            let (u, v) = (0.04 + x * cs - y * ss, 0.13 + x * ss + y * cs);
            let (level, over) = bones.at(u);
            [side * level * cr + over * sr, v]
        };
        for f in &wing {
            shape.add(f, stand, bent);
        }
    }
    let narrow = 0.35 + 0.65 * cr.abs();
    let tail = |u: f64, v: f64| [u * narrow, v];
    for i in 0..9 {
        let t = i as f64 / 4.0 - 1.0;
        shape.add(&feather(0.022 * t, -0.18, radians(-90.0 + 19.0 * t * pose.tail), 0.50 + 0.030 * t.abs(), 0.070, 0.55, 0.0), stand, tail);
    }
    const BODY: [[f64; 2]; 10] =
        [[0.0, 0.33], [0.066, 0.27], [0.104, 0.14], [0.098, -0.02], [0.058, -0.20], [0.0, -0.28], [-0.058, -0.20], [-0.098, -0.02], [-0.104, 0.14], [-0.066, 0.27]];
    let chest = 1.0 + 0.05 * pose.breath;
    shape.add(&smooth(&BODY, &[], 0.34), stand, |u, v| [u * chest, v]);
    let (c, s) = (pose.head.cos(), pose.head.sin());
    let turned = |u: f64, v: f64| [u * c + (v - 0.24) * s, 0.24 - u * s + (v - 0.24) * c];
    shape.add(&round(0.0, 0.325, 0.080, 0.090), stand, turned);
    shape.add(&[corner(-0.026, 0.392), corner(0.0, 0.470), corner(0.026, 0.392)], stand, turned);
}

fn from_the_side(pose: &Pose, stand: &Stand, shape: &mut Shape) {
    let wing = wing(pose, pose.open, pose.gaps);
    // Seen a little from above: the near wing hangs lower than the far one.
    let above = radians(30.0) * pose.roll.cos();
    let turned = pose.roll;
    for (side, ahead) in [(-1.0, -0.03), (1.0, 0.03)] {
        let bones = Arch::of(pose.arm + side * above + turned, pose.hand + side * above + turned);
        let level = pose.arm.cos();
        for f in &wing {
            shape.add(f, stand, |u, v| {
                let (a, b) = (min(u, 0.50), max(0.0, u - 0.50));
                let (_, over) = bones.at(u);
                let forward = a * 0.06 * level - b * (0.34 + pose.sweep * 0.8) - a * pose.sweep * 0.25;
                [0.10 + ahead + (v - 0.15) * 0.92 + forward, 0.06 + over]
            });
        }
    }
    for i in 0..7 {
        let t = i as f64 / 3.0 - 1.0;
        shape.add(&feather(-0.34, 0.012, PI + radians(9.0 * t * pose.tail - 2.0), 0.46 + 0.03 * t.abs(), 0.060, 0.55, 0.0), stand, |u, v| [u, v]);
    }
    const BODY: [[f64; 2]; 16] = [
        [0.60, 0.060], [0.475, 0.110], [0.395, 0.165], [0.29, 0.175], [0.18, 0.140], [0.02, 0.135], [-0.16, 0.110], [-0.36, 0.055],
        [-0.44, 0.030], [-0.44, -0.035], [-0.30, -0.060], [-0.12, -0.120], [0.08, -0.140], [0.26, -0.095], [0.39, -0.030], [0.46, 0.030],
    ];
    let (tilt, breath) = (pose.tilt, 1.0 + 0.04 * pose.breath);
    shape.add(&smooth(&BODY, &[0], 0.36), stand, |u, v| {
        let t = tilt * f64::from(smooth01(((u - 0.12) / 0.20) as f32));
        let (x, y) = (u - 0.20, v * breath - 0.03);
        [0.20 + x * t.cos() - y * t.sin(), 0.03 + x * t.sin() + y * t.cos()]
    });
}

/// Perched, looking right, its feet at (0, 0) and its crown a unit above them.
fn perched(pose: &Pose, stand: &Stand, shape: &mut Shape, holes: &mut Shape) {
    // Its neck, about which the head tilts, and what a breath swells.
    let live = |u: f64, v: f64| {
        let t = pose.tilt * f64::from(smooth01(((v - 0.58) / 0.22) as f32));
        let swell = 0.018 * pose.breath * (-((u - 0.22) / 0.30).powi(2) - ((v - 0.40) / 0.24).powi(2)).exp();
        let (x, y) = (u - 0.28 + swell * (u - 0.05).signum(), v - 0.70 + 0.35 * swell);
        [0.28 + x * t.cos() - y * t.sin(), 0.70 + x * t.sin() + y * t.cos()]
    };
    const BODY: [[f64; 2]; 22] = [
        [0.522, 0.830], [0.496, 0.905], [0.425, 0.978], [0.325, 1.005], [0.220, 0.968], [0.128, 0.865], [0.020, 0.740], [-0.13, 0.610],
        [-0.30, 0.495], [-0.45, 0.405], [-0.58, 0.330], [-0.62, 0.255], [-0.50, 0.225], [-0.34, 0.215], [-0.18, 0.195], [0.00, 0.172],
        [0.19, 0.195], [0.35, 0.305], [0.452, 0.455], [0.492, 0.600], [0.498, 0.700], [0.514, 0.768],
    ];
    shape.add(&smooth(&BODY, &[], 0.36), stand, live);
    // The beak, on the far side of the head when it looks behind it.
    let look = pose.head.cos();
    const BEAK: [[f64; 2]; 7] = [[0.36, 0.985], [0.478, 0.918], [0.560, 0.850], [0.672, 0.802], [0.565, 0.782], [0.500, 0.742], [0.40, 0.66]];
    shape.add(&smooth(&BEAK, &[0, 3, 6], 0.36), stand, |u, v| live(0.325 + (u - 0.325) * look, v));
    // The tail: long feathers one upon another, each a little shorter than the last.
    for i in 0..5 {
        let i = f64::from(i);
        shape.add(&feather(-0.44, 0.318 - 0.012 * i, radians(204.5 - 3.4 * i * pose.tail), 0.545 - 0.030 * i, 0.060, 0.55, 0.0), stand, live);
    }
    let leg = |points: &[[f64; 2]], shape: &mut Shape| {
        let outline: Outline = points.iter().map(|p| corner(p[0], p[1])).collect();
        shape.add(&outline, stand, |u, v| [u, v]);
    };
    for (x, m) in [(0.02, 0.02), (0.13, 0.03)] {
        leg(&[[x - 0.013, 0.22], [x + 0.013, 0.22], [x + m + 0.011, 0.0], [x + m - 0.011, 0.0]], shape);
        for toe in [0.085, 0.055, -0.055] {
            leg(&[[x + m - 0.009, 0.016], [x + m + toe, 0.006], [x + m + toe, -0.008], [x + m - 0.009, -0.012]], shape);
        }
    }
    let raised = pose.raised;
    // The wing folded on its back ends in a point over the root of the tail.
    let folded = 1.0 - f64::from(smooth01((raised / 0.22) as f32));
    if folded > 0.01 {
        const LINE: [[f64; 2]; 9] = [[0.20, 0.60], [0.10, 0.655], [-0.02, 0.655], [-0.16, 0.590], [-0.30, 0.510], [-0.44, 0.430], [-0.565, 0.372], [-0.655, 0.338], [-0.720, 0.322]];
        let hold = |u: f64, v: f64| live(-0.10 + (u + 0.10) * (0.8 + 0.2 * folded), v);
        shape.add(&blade(&LINE, |t| 0.135 * folded * (1.0 - t).powf(0.62)), stand, hold);
    }
    if raised > 0.0 {
        // They come up off the back, turning about the shoulder and fanning out as they
        // rise: one before the body and one behind it, apart from each other the more the
        // higher they are, as the two are that a bird holds open.
        let up = min(raised, 1.0);
        let wing = wing(pose, clamp(0.1 + 0.9 * raised, 0.0, 1.15) * pose.open, pose.gaps);
        let back = radians(100.0) * (1.0 - up);
        let apart = f64::from(smooth01(((raised - 0.25) / 0.75) as f32));
        let size = 0.35 + 0.65 * raised;
        for (at, long, sweep, lean) in [(-0.02, 1.00, 0.42, 9.0), (0.13, 0.88, 0.16, -21.0)] {
            let back = back + radians(lean) * apart;
            let (c, s) = (back.cos() * size, back.sin() * size);
            for f in &wing {
                shape.add(f, stand, |u, v| {
                    let (a, b) = (min(u, 0.50), max(0.0, u - 0.50));
                    let (ahead, high) = ((v - 0.15) * 0.98 - a * 0.10 - b * sweep, (a + b * 0.96) * long);
                    live(at + ahead * c - high * s, 0.62 + ahead * s + high * c)
                });
            }
        }
    }
    let slits = pose.slits;
    if slits <= 0.0 {
        return;
    }
    let lid = 1.0 - pose.blink;
    if lid > 0.02 {
        let size = 0.020 * slits.min(1.4);
        holes.add(&round(0.325 + 0.050 * look, 0.885, size, size * lid), stand, live);
    }
    let shut = max(0.0, 1.0 - 3.0 * raised) * slits;
    if shut > 0.02 {
        for (i, (x, y, long, wide)) in [(0.150, 0.628, 0.60, 0.044), (0.115, 0.548, 0.58, 0.041), (0.085, 0.470, 0.50, 0.037), (0.060, 0.396, 0.38, 0.031)].into_iter().enumerate() {
            let (away, long) = (radians(207.0 - 2.5 * i as f64), long * shut.min(1.0));
            let line: Vec<[f64; 2]> = (0..9)
                .map(|k| {
                    let t = f64::from(k) / 8.0;
                    let sag = 0.10 * long * (t - t * t) * 4.0 * 0.62;
                    [x + away.cos() * long * t + away.sin() * sag, y + away.sin() * long * t - away.cos() * sag]
                })
                .collect();
            // Cut as a knife cuts: a point at either end, widest early on.
            holes.add(&blade(&line, |t| wide * shut * (PI * t.powf(0.72)).sin().max(0.0).powf(0.85)), stand, live);
        }
    }
}

/// The bird and the slits in it, on a picture whose box is `area`.
pub(crate) fn drawn(v: &[f32], area: &Rect, scale: f64, beats: f64, seconds: f64) -> (Shape, Shape) {
    let (mut shape, mut holes) = (Shape::default(), Shape::default());
    draw(v, area, scale, beats, seconds, (&mut shape, &mut holes));
    (shape, holes)
}
fn draw(v: &[f32], area: &Rect, scale: f64, beats: f64, seconds: f64, (shape, holes): (&mut Shape, &mut Shape)) {
    let stand = Stand {
        x: area.x + f64::from(value(v, BD_PLACE, 50.0)) / 100.0 * area.w,
        y: area.y + f64::from(value(v, BD_PLACE + 1, 50.0)) / 100.0 * area.h,
        size: clamp(f64::from(value(v, BD_SIZE, 300.0)), 0.0, 20000.0) * scale,
        turn: radians(f64::from(value(v, BD_TURN, 0.0))),
        mirrored: value(v, BD_MIRROR, 0.0) > 0.5,
    };
    let pose = Pose::of(v, beats, seconds);
    match pose.view {
        FROM_ABOVE => from_above(&pose, &stand, shape),
        FROM_THE_SIDE => from_the_side(&pose, &stand, shape),
        _ => perched(&pose, &stand, shape, holes),
    }
}

pub(crate) unsafe extern "C" fn bird_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(Look::nothing(v, BD_LOOK))
}
pub(crate) unsafe extern "C" fn bird_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let beats = clamp(whole(v, BD_BEAT, 0), 0, 1) == 1 && value(v, BD_SPEED, 1.0) > 0.0;
    i32::from(beats || value(v, BD_BREATH, 0.0) > 0.0)
}
pub(crate) unsafe extern "C" fn bird_reach(v: *const f32, n: i32, _: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(c) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) else { return 0.0 };
    let area = Rect { x: c.box_x, y: c.box_y, w: c.box_width, h: c.box_height };
    // Wherever in their beat the wings may be.
    let moments = if clamp(whole(v, BD_BEAT, 0), 0, 1) == 1 { 8 } else { 1 };
    let far = (0..moments).fold(0.0, |far, k| {
        let beats = f64::from(value(v, BD_PHASE, 0.0)) / 100.0 + f64::from(k) / f64::from(moments);
        past(&drawn(v, &area, 1.0, beats, 0.0).0, &area, far)
    });
    reach_with(far, look_room(v, BD_LOOK))
}
/// The wings' own controls only where there are wings that beat, and the slits' where
/// there are slits.
pub(crate) unsafe extern "C" fn bird_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let view = clamp(whole(v, BD_VIEW, FROM_ABOVE), 0, 2);
    let beating = clamp(whole(v, BD_BEAT, 0), 0, 1) == 1;
    let id = named(&BIRD_PARAMETERS.0, parameter);
    let off = match id.to_bytes() {
        b"speed" | b"phase" | b"stroke" => !beating,
        b"fold" => !beating || view == PERCHED,
        b"roll" => view == PERCHED,
        b"tilt" => view == FROM_ABOVE,
        b"headTurn" => view == FROM_THE_SIDE,
        b"slits" | b"blink" => view != PERCHED,
        _ => false,
    };
    if off { WFX_CONTROL_HIDDEN } else { 0 }
}
pub(crate) unsafe extern "C" fn bird_process(pixels: *mut c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    let scale = scale_of(&context);
    let (shape, holes) = drawn(v, &area, scale, beats_at(v, context.seconds), context.seconds);
    Look::of(v, BD_LOOK, &area, scale).paint(Pixels::new(pixels, stride), (width, height), &shape, Some(&holes), &context);
    0
}

pub(crate) unsafe extern "C" fn bird_lies(v: *const f32, n: i32, context: *const Context, out: *mut f64) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return LIES_ANYWHERE };
    let (area, scale) = (box_of(&context, 0, 0), scale_of(&context));
    let (shape, _) = drawn(v, &area, scale, beats_at(v, context.seconds), context.seconds);
    lies_in(Look::of(v, BD_LOOK, &area, scale).lies(&shape), out)
}

pub(crate) unsafe extern "C" fn bird_draws(v: *const f32, n: i32, context: *const Context, drawing: *mut Drawing) -> i32 {
    let Some(((v, context), drawing)) = begin(v, n, context).zip(drawing.as_mut()) else { return 0 };
    let (area, scale) = (box_of(&context, 0, 0), scale_of(&context));
    let Some((mut shape, mut holes)) = Shape::telling(drawing, false).zip(Shape::telling(drawing, true)) else { return 0 };
    if !Look::of(v, BD_LOOK, &area, scale).told(drawing) {
        return 0;
    }
    draw(v, &area, scale, beats_at(v, context.seconds), context.seconds, (&mut shape, &mut holes));
    1
}

pub(crate) unsafe extern "C" fn bird_ready(v: *const f32, n: i32, context: *const Context) -> *mut c_void {
    let Some((v, context)) = begin(v, n, context) else { return std::ptr::null_mut() };
    let area = box_of(&context, 0, 0);
    let scale = scale_of(&context);
    let (shape, holes) = drawn(v, &area, scale, beats_at(v, context.seconds), context.seconds);
    cover::Ready::held(shape, Some(holes), Look::of(v, BD_LOOK, &area, scale))
}

const _: () = assert!(BD_LOOK + LOOK_VALUES == 41);
pub(crate) static BIRD_PARAMETERS: Shared<[Parameter; 38]> = Shared([
    choice(c"view", c"Seen", c"From Above\nFrom the Side\nPerched", 3, 0),
    point(c"place", c"Place", 50.0, 50.0, None),
    number(c"size", c"Size", 0.0, 20000.0, 300.0, 1.0, Some(c" px"), None),
    angle(c"turn", c"Turn", 0.0, None),
    toggle(c"mirror", c"Mirrored", false, None),
    group(c"Wings", false),
    choice(c"beat", c"Wings Move", c"By Hand\nBeating", 2, 0),
    number(c"speed", c"Beats", 0.0, 30.0, 1.0, 0.05, Some(c" /s"), None),
    number(c"phase", c"Beat Offset", -100000.0, 100000.0, 0.0, 1.0, Some(c" %"), None),
    number(c"stroke", c"Stroke", 0.0, 90.0, 48.0, 1.0, Some(c"°"), None),
    number(c"lift", c"Raised", -90.0, 90.0, 0.0, 1.0, Some(c"°"), None),
    number(c"open", c"Open", 0.0, 130.0, 100.0, 1.0, Some(c" %"), None),
    number(c"fold", c"Fold Going Up", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"lag", c"Hand Follows", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"sweep", c"Swept Back", -80.0, 80.0, 0.0, 1.0, Some(c"°"), None),
    number(c"gaps", c"Feather Gaps", 0.0, 250.0, 100.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Body", false),
    number(c"roll", c"Roll", -90.0, 90.0, 0.0, 1.0, Some(c"°"), None),
    number(c"tail", c"Tail Spread", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"headTurn", c"Head Turn", -180.0, 180.0, 0.0, 1.0, Some(c"°"), None),
    number(c"tilt", c"Head Tilt", -60.0, 60.0, 0.0, 1.0, Some(c"°"), None),
    number(c"slits", c"Wayang Slits", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"blink", c"Blink", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"breath", c"Breath", 0.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    LOOK[0],
    LOOK[1],
    LOOK[2],
    LOOK[3],
    LOOK[4],
    LOOK[5],
    LOOK[6],
    LOOK[7],
    LOOK[8],
    LOOK[9],
    LOOK[10],
    LOOK[11],
]);
pub(crate) static BIRD_HELP: Shared<[*const c_char; 38]> = Shared([
    c"How the bird is seen: from above with its wings out, from the side as it flies past, or perched".as_ptr(),
    c"Where the bird is: the middle of its body, or its feet where it perches".as_ptr(),
    c"How big the bird is, in layer pixels: as tall as it perches, and a third of what its wings span".as_ptr(),
    c"Turns the bird: 90 is a quarter turn to the right".as_ptr(),
    c"Makes it look the other way".as_ptr(),
    std::ptr::null(),
    c"By Hand: the wings stay where Raised and Open put them. Beating: they beat by themselves".as_ptr(),
    c"How many times a second the wings beat".as_ptr(),
    c"Where in their beat the wings are at the start: 100 is a whole beat, 50 has them down where they were up".as_ptr(),
    c"How far up and down the wings go".as_ptr(),
    c"How high the wings are held; beating, they beat about this. On a perched bird 0 folds them on its back and 75 holds them straight up".as_ptr(),
    c"How far the wings are spread".as_ptr(),
    c"How far the wings fold on their way up".as_ptr(),
    c"How far the hand of the wing lags behind its arm".as_ptr(),
    c"Turns the wings back towards the tail, as a bird does that dives".as_ptr(),
    c"How far apart the long feathers' ends stand".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"Rolls the bird about its length".as_ptr(),
    c"How far the tail is fanned out".as_ptr(),
    c"Turns the head: 180 has a perched bird look behind it".as_ptr(),
    c"Tilts the head up or down".as_ptr(),
    c"The eye and the gaps between the wing's feathers that let the light through, as a wayang puppet's do; 0 for none".as_ptr(),
    c"Closes the eye".as_ptr(),
    c"How deeply the bird breathes".as_ptr(),
    std::ptr::null(),
    LOOK_HELP[0],
    LOOK_HELP[1],
    LOOK_HELP[2],
    LOOK_HELP[3],
    LOOK_HELP[4],
    LOOK_HELP[5],
    LOOK_HELP[6],
    LOOK_HELP[7],
    LOOK_HELP[8],
    LOOK_HELP[9],
    LOOK_HELP[10],
    LOOK_HELP[11],
]);
