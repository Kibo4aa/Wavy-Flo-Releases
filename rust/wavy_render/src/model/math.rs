//! The bits of QVector3D, QQuaternion and QMatrix4x4 the 3D models use,
//! worked in single precision as Qt works them.

use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    pub const ZERO: V3 = v3(0.0, 0.0, 0.0);
    pub const ONE: V3 = v3(1.0, 1.0, 1.0);
    pub const X: V3 = v3(1.0, 0.0, 0.0);
    pub const Y: V3 = v3(0.0, 1.0, 0.0);
    pub const Z: V3 = v3(0.0, 0.0, 1.0);

    pub fn splat(v: f32) -> V3 {
        v3(v, v, v)
    }
    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }
    pub fn length(self) -> f32 {
        let l = f64::from(self.x) * f64::from(self.x) + f64::from(self.y) * f64::from(self.y) + f64::from(self.z) * f64::from(self.z);
        l.sqrt() as f32
    }
    /// QVector3D::normalized: nothing stays nothing.
    pub fn normalized(self) -> V3 {
        let l = f64::from(self.x) * f64::from(self.x) + f64::from(self.y) * f64::from(self.y) + f64::from(self.z) * f64::from(self.z);
        if (l - 1.0).abs() <= 1e-12 {
            self
        } else if l > 1e-12 {
            let n = l.sqrt();
            v3((f64::from(self.x) / n) as f32, (f64::from(self.y) / n) as f32, (f64::from(self.z) / n) as f32)
        } else {
            V3::ZERO
        }
    }
    pub fn distance(self, o: V3) -> f32 {
        (self - o).length()
    }
    /// Each part the smaller (or larger) of the two.
    pub fn min(self, o: V3) -> V3 {
        v3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    pub fn max(self, o: V3) -> V3 {
        v3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
    pub fn scaled(self, o: V3) -> V3 {
        v3(self.x * o.x, self.y * o.y, self.z * o.z)
    }
    pub fn lerp(self, o: V3, t: f32) -> V3 {
        self + (o - self) * t
    }
    pub fn finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
    pub fn array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
    pub fn from_array(a: [f32; 3]) -> V3 {
        v3(a[0], a[1], a[2])
    }
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for V3 {
    type Output = V3;
    fn mul(self, s: f32) -> V3 {
        v3(self.x * s, self.y * s, self.z * s)
    }
}
impl Mul<V3> for f32 {
    type Output = V3;
    fn mul(self, v: V3) -> V3 {
        v * self
    }
}
impl Div<f32> for V3 {
    type Output = V3;
    fn div(self, s: f32) -> V3 {
        v3(self.x / s, self.y / s, self.z / s)
    }
}
impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}
impl AddAssign for V3 {
    fn add_assign(&mut self, o: V3) {
        *self = *self + o;
    }
}
impl SubAssign for V3 {
    fn sub_assign(&mut self, o: V3) {
        *self = *self - o;
    }
}
impl MulAssign<f32> for V3 {
    fn mul_assign(&mut self, s: f32) {
        *self = *self * s;
    }
}
impl DivAssign<f32> for V3 {
    fn div_assign(&mut self, s: f32) {
        *self = *self / s;
    }
}

/// QQuaternion: the scalar first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub w: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Default for Quat {
    fn default() -> Quat {
        Quat::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Quat = Quat { w: 1.0, x: 0.0, y: 0.0, z: 0.0 };

    pub fn new(w: f32, x: f32, y: f32, z: f32) -> Quat {
        Quat { w, x, y, z }
    }
    pub fn vector(self) -> V3 {
        v3(self.x, self.y, self.z)
    }
    pub fn is_identity(self) -> bool {
        self == Quat::IDENTITY
    }
    pub fn conjugated(self) -> Quat {
        Quat::new(self.w, -self.x, -self.y, -self.z)
    }
    pub fn dot(self, o: Quat) -> f32 {
        self.w * o.w + self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn normalized(self) -> Quat {
        let l = f64::from(self.w) * f64::from(self.w)
            + f64::from(self.x) * f64::from(self.x)
            + f64::from(self.y) * f64::from(self.y)
            + f64::from(self.z) * f64::from(self.z);
        if (l - 1.0).abs() <= 1e-12 {
            self
        } else if l > 1e-12 {
            let n = l.sqrt();
            Quat::new(
                (f64::from(self.w) / n) as f32,
                (f64::from(self.x) / n) as f32,
                (f64::from(self.y) / n) as f32,
                (f64::from(self.z) / n) as f32,
            )
        } else {
            Quat::new(0.0, 0.0, 0.0, 0.0)
        }
    }
    pub fn from_axis_angle(axis: V3, degrees: f32) -> Quat {
        let a = axis.normalized();
        let half = (degrees / 2.0).to_radians();
        let (s, c) = half.sin_cos();
        Quat::new(c, a.x * s, a.y * s, a.z * s).normalized()
    }
    /// rotatedVector: q v q*.
    pub fn rotate(self, v: V3) -> V3 {
        (self * Quat::new(0.0, v.x, v.y, v.z) * self.conjugated()).vector()
    }
    /// QQuaternion::rotationTo: the shortest turn from one direction to another.
    pub fn rotation_to(from: V3, to: V3) -> Quat {
        let (v0, v1) = (from.normalized(), to.normalized());
        let d = v0.dot(v1) + 1.0;
        if d.abs() <= 1e-5 {
            let mut axis = V3::X.cross(v0);
            if axis.length_squared().abs() <= 1e-5 {
                axis = V3::Y.cross(v0);
            }
            let axis = axis.normalized();
            return Quat::new(0.0, axis.x, axis.y, axis.z);
        }
        let d = (2.0 * d).sqrt();
        let axis = v0.cross(v1) / d;
        Quat::new(d * 0.5, axis.x, axis.y, axis.z).normalized()
    }
    /// QQuaternion::slerp.
    pub fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
        if t <= 0.0 {
            return a;
        }
        if t >= 1.0 {
            return b;
        }
        let mut to = b;
        let mut dot = a.dot(b);
        if dot < 0.0 {
            to = -to;
            dot = -dot;
        }
        let (mut f1, mut f2) = (1.0 - t, t);
        if 1.0 - dot > 1e-7 {
            let angle = dot.acos();
            let s = angle.sin();
            if s > 1e-7 {
                f1 = ((1.0 - t) * angle).sin() / s;
                f2 = (t * angle).sin() / s;
            }
        }
        a * f1 + to * f2
    }
    /// The rotation matrix, row by row.
    pub fn to_rotation(self) -> [[f32; 3]; 3] {
        let q = self;
        let (xx, yy, zz) = (2.0 * q.x * q.x, 2.0 * q.y * q.y, 2.0 * q.z * q.z);
        let (xy, xz, yz) = (2.0 * q.x * q.y, 2.0 * q.x * q.z, 2.0 * q.y * q.z);
        let (xw, yw, zw) = (2.0 * q.x * q.w, 2.0 * q.y * q.w, 2.0 * q.z * q.w);
        [[1.0 - (yy + zz), xy - zw, xz + yw], [xy + zw, 1.0 - (xx + zz), yz - xw], [xz - yw, yz + xw, 1.0 - (xx + yy)]]
    }
    /// QQuaternion::fromRotationMatrix, the matrix row by row.
    pub fn from_rotation(m: [[f32; 3]; 3]) -> Quat {
        let trace = m[0][0] + m[1][1] + m[2][2];
        let mut axis = [0.0f32; 3];
        let scalar;
        if trace > 0.00000001 {
            let s = 2.0 * (trace + 1.0).sqrt();
            scalar = 0.25 * s;
            axis[0] = (m[2][1] - m[1][2]) / s;
            axis[1] = (m[0][2] - m[2][0]) / s;
            axis[2] = (m[1][0] - m[0][1]) / s;
        } else {
            let next = [1, 2, 0];
            let mut i = 0;
            if m[1][1] > m[0][0] {
                i = 1;
            }
            if m[2][2] > m[i][i] {
                i = 2;
            }
            let (j, k) = (next[i], next[next[i]]);
            let s = 2.0 * (m[i][i] - m[j][j] - m[k][k] + 1.0).max(0.0).sqrt();
            if s == 0.0 {
                return Quat::IDENTITY;
            }
            axis[i] = 0.25 * s;
            scalar = (m[k][j] - m[j][k]) / s;
            axis[j] = (m[j][i] + m[i][j]) / s;
            axis[k] = (m[k][i] + m[i][k]) / s;
        }
        Quat::new(scalar, axis[0], axis[1], axis[2])
    }
}

impl Mul for Quat {
    type Output = Quat;
    fn mul(self, o: Quat) -> Quat {
        Quat::new(
            self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
            self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
        )
    }
}
impl Mul<f32> for Quat {
    type Output = Quat;
    fn mul(self, s: f32) -> Quat {
        Quat::new(self.w * s, self.x * s, self.y * s, self.z * s)
    }
}
impl Add for Quat {
    type Output = Quat;
    fn add(self, o: Quat) -> Quat {
        Quat::new(self.w + o.w, self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Neg for Quat {
    type Output = Quat;
    fn neg(self) -> Quat {
        self * -1.0
    }
}

/// QMatrix4x4, `m[row][column]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    pub m: [[f32; 4]; 4],
}

impl Default for Mat4 {
    fn default() -> Mat4 {
        Mat4::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4 { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] };

    /// Sixteen values column by column, as glTF keeps a matrix.
    pub fn from_columns(v: &[f32; 16]) -> Mat4 {
        let mut m = [[0.0; 4]; 4];
        for c in 0..4 {
            for r in 0..4 {
                m[r][c] = v[c * 4 + r];
            }
        }
        Mat4 { m }
    }
    pub fn translation(t: V3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (t.x, t.y, t.z);
        m
    }
    pub fn scaling(s: V3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        (m.m[0][0], m.m[1][1], m.m[2][2]) = (s.x, s.y, s.z);
        m
    }
    pub fn rotation(q: Quat) -> Mat4 {
        let r = q.to_rotation();
        let mut m = Mat4::IDENTITY;
        for i in 0..3 {
            m.m[i][..3].copy_from_slice(&r[i]);
        }
        m
    }
    /// Translated, turned, then scaled, as translate(), rotate() and scale()
    /// one after another build it.
    pub fn trs(t: V3, q: Quat, s: V3) -> Mat4 {
        let r = q.to_rotation();
        let mut m = Mat4::IDENTITY;
        let s = [s.x, s.y, s.z];
        for i in 0..3 {
            for j in 0..3 {
                m.m[i][j] = r[i][j] * s[j];
            }
        }
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (t.x, t.y, t.z);
        m
    }
    /// The point moved.
    pub fn map(&self, p: V3) -> V3 {
        let m = &self.m;
        let x = m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + m[0][3];
        let y = m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + m[1][3];
        let z = m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z + m[2][3];
        let w = m[3][0] * p.x + m[3][1] * p.y + m[3][2] * p.z + m[3][3];
        if w == 1.0 {
            v3(x, y, z)
        } else {
            v3(x / w, y / w, z / w)
        }
    }
    /// A direction moved, the place not added.
    pub fn map_vector(&self, p: V3) -> V3 {
        let m = &self.m;
        v3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z,
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z,
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z,
        )
    }
    /// Where its origin lands.
    pub fn at(&self) -> V3 {
        v3(self.m[0][3], self.m[1][3], self.m[2][3])
    }
    pub fn mul(&self, o: &Mat4) -> Mat4 {
        let mut m = [[0.0; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                m[r][c] = self.m[r][0] * o.m[0][c] + self.m[r][1] * o.m[1][c] + self.m[r][2] * o.m[2][c] + self.m[r][3] * o.m[3][c];
            }
        }
        Mat4 { m }
    }
    /// The inverse of one whose last row is (0, 0, 0, 1); the identity when
    /// there is none, as QMatrix4x4::inverted gives.
    pub fn inverted(&self) -> Mat4 {
        let a = |r: usize, c: usize| f64::from(self.m[r][c]);
        let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
            + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
        if det == 0.0 || !det.is_finite() {
            return Mat4::IDENTITY;
        }
        let inv = 1.0 / det;
        let mut m = Mat4::IDENTITY;
        for r in 0..3 {
            for c in 0..3 {
                // The cofactor of (c, r).
                let (i, j) = ((c + 1) % 3, (c + 2) % 3);
                let (k, l) = ((r + 1) % 3, (r + 2) % 3);
                m.m[r][c] = ((a(i, k) * a(j, l) - a(i, l) * a(j, k)) * inv) as f32;
            }
        }
        for r in 0..3 {
            m.m[r][3] = -(m.m[r][0] * self.m[0][3] + m.m[r][1] * self.m[1][3] + m.m[r][2] * self.m[2][3]);
        }
        m
    }
    /// normalMatrix: how it turns a normal -- the inverse of its upper left,
    /// transposed.
    pub fn normal_matrix(&self) -> [[f32; 3]; 3] {
        let inv = self.inverted();
        let mut out = [[0.0; 3]; 3];
        for r in 0..3 {
            for c in 0..3 {
                out[r][c] = inv.m[c][r];
            }
        }
        out
    }
    /// Every value times `f` (QMatrix4x4 * float).
    pub fn times(&self, f: f32) -> Mat4 {
        Mat4 { m: self.m.map(|row| row.map(|v| v * f)) }
    }
    /// The two added, value by value.
    pub fn plus(&self, o: &Mat4) -> Mat4 {
        let mut m = self.m;
        for r in 0..4 {
            for c in 0..4 {
                m[r][c] += o.m[r][c];
            }
        }
        Mat4 { m }
    }
    /// Its determinant's sign (the upper left 3x3's: the last row is
    /// (0, 0, 0, w) with w > 0).
    pub fn determinant(&self) -> f64 {
        let a = |r: usize, c: usize| f64::from(self.m[r][c]);
        a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
            + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0))
    }
}

/// A 3x3 (row by row) applied to a vector.
pub fn map3(m: &[[f32; 3]; 3], v: V3) -> V3 {
    v3(m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z, m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z, m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_and_matrices_agree() {
        let q = Quat::from_axis_angle(v3(1.0, 2.0, 3.0), 70.0);
        let p = v3(0.3, -1.0, 2.0);
        let m = Mat4::trs(v3(1.0, 0.0, -2.0), q, v3(2.0, 2.0, 2.0));
        assert!((m.map(p) - (q.rotate(p * 2.0) + v3(1.0, 0.0, -2.0))).length() < 1e-5);
        assert!((m.inverted().map(m.map(p)) - p).length() < 1e-5);
        let turned = Quat::from_rotation(Mat4::rotation(q).normal_matrix());
        assert!((turned.rotate(p) - q.rotate(p)).length() < 1e-5);
        let r = Quat::rotation_to(V3::X, V3::Y);
        assert!((r.rotate(V3::X) - V3::Y).length() < 1e-6);
        let half = Quat::slerp(Quat::IDENTITY, Quat::from_axis_angle(V3::Z, 90.0), 0.5);
        assert!((half.rotate(V3::X) - Quat::from_axis_angle(V3::Z, 45.0).rotate(V3::X)).length() < 1e-6);
    }
}
