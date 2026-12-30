//! Small 2-D vector maths (plugins/sway/vec.h).

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

pub const PI: f64 = 3.14159265358979323846;

/// A point or a step in the plane; laid out as wp::Vec2 and WavySwayPoint.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub const fn new(x: f64, y: f64) -> Self {
        Vec2 { x, y }
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for Vec2 {
    type Output = Vec2;
    fn mul(self, s: f64) -> Vec2 {
        Vec2::new(self.x * s, self.y * s)
    }
}
impl Div<f64> for Vec2 {
    type Output = Vec2;
    fn div(self, s: f64) -> Vec2 {
        Vec2::new(self.x / s, self.y / s)
    }
}
impl Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        Vec2::new(-self.x, -self.y)
    }
}
impl AddAssign for Vec2 {
    fn add_assign(&mut self, o: Vec2) {
        self.x += o.x;
        self.y += o.y;
    }
}
impl SubAssign for Vec2 {
    fn sub_assign(&mut self, o: Vec2) {
        self.x -= o.x;
        self.y -= o.y;
    }
}

pub fn dot(a: Vec2, b: Vec2) -> f64 {
    a.x * b.x + a.y * b.y
}
pub fn cross(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}
pub fn length(a: Vec2) -> f64 {
    (a.x * a.x + a.y * a.y).sqrt()
}
pub fn length2(a: Vec2) -> f64 {
    a.x * a.x + a.y * a.y
}
/// A quarter turn, the way `rotate` turns with a positive angle.
pub fn perp(a: Vec2) -> Vec2 {
    Vec2::new(-a.y, a.x)
}
pub fn rotate(a: Vec2, angle: f64) -> Vec2 {
    let (c, s) = (angle.cos(), angle.sin());
    Vec2::new(c * a.x - s * a.y, s * a.x + c * a.y)
}
pub fn rotate_cs(a: Vec2, c: f64, s: f64) -> Vec2 {
    Vec2::new(c * a.x - s * a.y, s * a.x + c * a.y)
}
pub fn lerp(a: Vec2, b: Vec2, t: f64) -> Vec2 {
    a + (b - a) * t
}
/// An angle brought into -PI..PI (wrapAngle).
pub fn wrap_angle(a: f64) -> f64 {
    let mut a = (a + PI) % (2.0 * PI);
    if a < 0.0 {
        a += 2.0 * PI;
    }
    a - PI
}
/// wp::clampd: below the low end the low end, above the high end the high end.
pub fn clampd(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}
