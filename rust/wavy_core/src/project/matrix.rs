//! A layer's place in the scene as Qt's QMatrix4x4 keeps and works it out
//! (Qt 6.8): sixteen floats, column by column, and flags saying what kind
//! of matrix it is, which pick the shortcut each operation takes. The
//! product and the mapping of a point are qmatrix4x4.h's own; translating,
//! turning, scaling and inverting are qmatrix4x4.cpp's, and
//! `--precision-self-test` holds all of them to QMatrix4x4 bit for bit.

use super::transform::Transform;

pub const IDENTITY: u8 = 0x00;
pub const TRANSLATION: u8 = 0x01;
pub const SCALE: u8 = 0x02;
pub const ROTATION_2D: u8 = 0x04;
pub const ROTATION: u8 = 0x08;
pub const PERSPECTIVE: u8 = 0x10;
pub const GENERAL: u8 = 0x1f;

/// A QMatrix4x4: `m[column][row]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix4 {
    pub m: [[f32; 4]; 4],
    pub flags: u8,
}

impl Default for Matrix4 {
    fn default() -> Matrix4 {
        Matrix4::identity()
    }
}

/// qDegreesToRadians(float).
fn radians(degrees: f32) -> f32 {
    degrees * (std::f64::consts::PI / 180.0) as f32
}

fn det2(m: &[[f64; 4]; 4], c0: usize, c1: usize, r0: usize, r1: usize) -> f64 {
    m[c0][r0] * m[c1][r1] - m[c0][r1] * m[c1][r0]
}

fn det3(m: &[[f64; 4]; 4], c0: usize, c1: usize, c2: usize, r0: usize, r1: usize, r2: usize) -> f64 {
    m[c0][r0] * det2(m, c1, c2, r1, r2) - m[c1][r0] * det2(m, c0, c2, r1, r2) + m[c2][r0] * det2(m, c0, c1, r1, r2)
}

fn det4(m: &[[f64; 4]; 4]) -> f64 {
    let mut det = m[0][0] * det3(m, 1, 2, 3, 1, 2, 3);
    det -= m[1][0] * det3(m, 0, 2, 3, 1, 2, 3);
    det += m[2][0] * det3(m, 0, 1, 3, 1, 2, 3);
    det -= m[3][0] * det3(m, 0, 1, 2, 1, 2, 3);
    det
}

impl Matrix4 {
    pub const fn identity() -> Matrix4 {
        Matrix4 { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]], flags: IDENTITY }
    }

    /// Sixteen values row by row, written in as `m(row, column) = v` writes
    /// them: the flags say nothing of what the matrix is any more.
    pub fn from_rows(v: &[f32; 16]) -> Matrix4 {
        let mut m = [[0f32; 4]; 4];
        for row in 0..4 {
            for col in 0..4 {
                m[col][row] = v[row * 4 + col];
            }
        }
        Matrix4 { m, flags: GENERAL }
    }

    /// `QMatrix4x4(const QTransform &)`.
    pub fn from_transform(t: &Transform) -> Matrix4 {
        let f = |v: f64| v as f32;
        Matrix4 {
            m: [
                [f(t.m11()), f(t.m12()), 0.0, f(t.m13())],
                [f(t.m21()), f(t.m22()), 0.0, f(t.m23())],
                [0.0, 0.0, 1.0, 0.0],
                [f(t.dx()), f(t.dy()), 0.0, f(t.m33())],
            ],
            flags: GENERAL,
        }
    }

    /// `m(row, column)`.
    pub fn at(&self, row: usize, column: usize) -> f32 {
        self.m[column][row]
    }

    /// `QMatrix4x4::translate(x, y, z)`.
    pub fn translate(&mut self, x: f32, y: f32, z: f32) {
        let m = &mut self.m;
        let flags = self.flags;
        if flags == IDENTITY {
            m[3][0] = x;
            m[3][1] = y;
            m[3][2] = z;
        } else if flags == TRANSLATION {
            m[3][0] += x;
            m[3][1] += y;
            m[3][2] += z;
        } else if flags == SCALE {
            m[3][0] = m[0][0] * x;
            m[3][1] = m[1][1] * y;
            m[3][2] = m[2][2] * z;
        } else if flags == TRANSLATION | SCALE {
            m[3][0] += m[0][0] * x;
            m[3][1] += m[1][1] * y;
            m[3][2] += m[2][2] * z;
        } else if flags < ROTATION {
            m[3][0] += m[0][0] * x + m[1][0] * y;
            m[3][1] += m[0][1] * x + m[1][1] * y;
            m[3][2] += m[2][2] * z;
        } else {
            m[3][0] += m[0][0] * x + m[1][0] * y + m[2][0] * z;
            m[3][1] += m[0][1] * x + m[1][1] * y + m[2][1] * z;
            m[3][2] += m[0][2] * x + m[1][2] * y + m[2][2] * z;
            m[3][3] += m[0][3] * x + m[1][3] * y + m[2][3] * z;
        }
        self.flags |= TRANSLATION;
    }

    /// `QMatrix4x4::scale(x, y, z)`.
    pub fn scale(&mut self, x: f32, y: f32, z: f32) {
        let m = &mut self.m;
        let flags = self.flags;
        if flags < SCALE {
            m[0][0] = x;
            m[1][1] = y;
            m[2][2] = z;
        } else if flags < ROTATION_2D {
            m[0][0] *= x;
            m[1][1] *= y;
            m[2][2] *= z;
        } else if flags < ROTATION {
            m[0][0] *= x;
            m[0][1] *= x;
            m[1][0] *= y;
            m[1][1] *= y;
            m[2][2] *= z;
        } else {
            for r in 0..4 {
                m[0][r] *= x;
                m[1][r] *= y;
                m[2][r] *= z;
            }
        }
        self.flags |= SCALE;
    }

    /// `QMatrix4x4::rotate(angle, x, y, z)` about one of the axes (the
    /// only ones a layer turns about).
    pub fn rotate(&mut self, angle: f32, x: f32, y: f32, z: f32) {
        if angle == 0.0 {
            return;
        }
        let (c, mut s);
        if angle == 90.0 || angle == -270.0 {
            s = 1.0f32;
            c = 0.0f32;
        } else if angle == -90.0 || angle == 270.0 {
            s = -1.0;
            c = 0.0;
        } else if angle == 180.0 || angle == -180.0 {
            s = 0.0;
            c = -1.0;
        } else {
            let a = radians(angle);
            c = a.cos();
            s = a.sin();
        }
        let m = &mut self.m;
        // Each pair of columns turned: (p, q) <- (p c + q s, q c - p s).
        let mut turn = |p: usize, q: usize, s: f32, c: f32| {
            for r in 0..4 {
                let tmp = m[p][r];
                m[p][r] = tmp * c + m[q][r] * s;
                m[q][r] = m[q][r] * c - tmp * s;
            }
        };
        if x == 0.0 {
            if y == 0.0 {
                if z != 0.0 {
                    if z < 0.0 {
                        s = -s;
                    }
                    turn(0, 1, s, c);
                    self.flags |= ROTATION_2D;
                    return;
                }
            } else if z == 0.0 {
                if y < 0.0 {
                    s = -s;
                }
                turn(2, 0, s, c);
                self.flags |= ROTATION;
                return;
            }
        } else if y == 0.0 && z == 0.0 {
            if x < 0.0 {
                s = -s;
            }
            turn(1, 2, s, c);
            self.flags |= ROTATION;
            return;
        }
        // Any other axis: not one a layer turns about.
        let _ = c;
        self.flags = GENERAL;
    }

    /// `self * o` (qmatrix4x4.h's operator*).
    pub fn mul(&self, o: &Matrix4) -> Matrix4 {
        let flags = self.flags | o.flags;
        let (a, b) = (&self.m, &o.m);
        if flags < ROTATION_2D {
            let mut m = *self;
            m.m[3][0] += m.m[0][0] * b[3][0];
            m.m[3][1] += m.m[1][1] * b[3][1];
            m.m[3][2] += m.m[2][2] * b[3][2];
            m.m[0][0] *= b[0][0];
            m.m[1][1] *= b[1][1];
            m.m[2][2] *= b[2][2];
            m.flags = flags;
            return m;
        }
        let mut m = [[0f32; 4]; 4];
        for col in 0..4 {
            for row in 0..4 {
                m[col][row] = a[0][row] * b[col][0] + a[1][row] * b[col][1] + a[2][row] * b[col][2] + a[3][row] * b[col][3];
            }
        }
        Matrix4 { m, flags }
    }

    /// `QMatrix4x4::inverted`: the inverse, or None when there is none.
    pub fn inverted(&self) -> Option<Matrix4> {
        let m = &self.m;
        let flags = self.flags;
        if flags == IDENTITY {
            return Some(Matrix4::identity());
        }
        if flags == TRANSLATION {
            let mut inv = Matrix4::identity();
            inv.m[3][0] = -m[3][0];
            inv.m[3][1] = -m[3][1];
            inv.m[3][2] = -m[3][2];
            inv.flags = TRANSLATION;
            return Some(inv);
        }
        if flags < ROTATION_2D {
            if m[0][0] == 0.0 || m[1][1] == 0.0 || m[2][2] == 0.0 {
                return None;
            }
            let mut inv = Matrix4::identity();
            inv.m[0][0] = 1.0 / m[0][0];
            inv.m[1][1] = 1.0 / m[1][1];
            inv.m[2][2] = 1.0 / m[2][2];
            inv.m[3][0] = -m[3][0] * inv.m[0][0];
            inv.m[3][1] = -m[3][1] * inv.m[1][1];
            inv.m[3][2] = -m[3][2] * inv.m[2][2];
            inv.flags = flags;
            return Some(inv);
        }
        if flags & !(TRANSLATION | ROTATION_2D | ROTATION) == IDENTITY {
            // Orthonormal: the transpose, and the translation turned back.
            let mut r = Matrix4::identity();
            for i in 0..3 {
                for j in 0..3 {
                    r.m[i][j] = m[j][i];
                }
            }
            r.m[0][3] = 0.0;
            r.m[1][3] = 0.0;
            r.m[2][3] = 0.0;
            for j in 0..3 {
                r.m[3][j] = -(r.m[0][j] * m[3][0] + r.m[1][j] * m[3][1] + r.m[2][j] * m[3][2]);
            }
            r.m[3][3] = 1.0;
            r.flags = flags;
            return Some(r);
        }
        let mut mm = [[0f64; 4]; 4];
        for (i, col) in m.iter().enumerate() {
            for (j, &v) in col.iter().enumerate() {
                mm[i][j] = f64::from(v);
            }
        }
        if flags < PERSPECTIVE {
            let det = det3(&mm, 0, 1, 2, 0, 1, 2);
            if det == 0.0 {
                return None;
            }
            let det = 1.0 / det;
            let mut inv = Matrix4 { m: [[0.0; 4]; 4], flags };
            inv.m[0][0] = (det2(&mm, 1, 2, 1, 2) * det) as f32;
            inv.m[0][1] = (-det2(&mm, 0, 2, 1, 2) * det) as f32;
            inv.m[0][2] = (det2(&mm, 0, 1, 1, 2) * det) as f32;
            inv.m[0][3] = 0.0;
            inv.m[1][0] = (-det2(&mm, 1, 2, 0, 2) * det) as f32;
            inv.m[1][1] = (det2(&mm, 0, 2, 0, 2) * det) as f32;
            inv.m[1][2] = (-det2(&mm, 0, 1, 0, 2) * det) as f32;
            inv.m[1][3] = 0.0;
            inv.m[2][0] = (det2(&mm, 1, 2, 0, 1) * det) as f32;
            inv.m[2][1] = (-det2(&mm, 0, 2, 0, 1) * det) as f32;
            inv.m[2][2] = (det2(&mm, 0, 1, 0, 1) * det) as f32;
            inv.m[2][3] = 0.0;
            for j in 0..3 {
                inv.m[3][j] = -inv.m[0][j] * m[3][0] - inv.m[1][j] * m[3][1] - inv.m[2][j] * m[3][2];
            }
            inv.m[3][3] = 1.0;
            return Some(inv);
        }
        let det = det4(&mm);
        if det == 0.0 {
            return None;
        }
        let det = 1.0 / det;
        let mut inv = Matrix4 { m: [[0.0; 4]; 4], flags };
        let cof = |sign: f64, c: [usize; 3], r: [usize; 3]| (sign * det3(&mm, c[0], c[1], c[2], r[0], r[1], r[2]) * det) as f32;
        inv.m[0][0] = cof(1.0, [1, 2, 3], [1, 2, 3]);
        inv.m[0][1] = cof(-1.0, [0, 2, 3], [1, 2, 3]);
        inv.m[0][2] = cof(1.0, [0, 1, 3], [1, 2, 3]);
        inv.m[0][3] = cof(-1.0, [0, 1, 2], [1, 2, 3]);
        inv.m[1][0] = cof(-1.0, [1, 2, 3], [0, 2, 3]);
        inv.m[1][1] = cof(1.0, [0, 2, 3], [0, 2, 3]);
        inv.m[1][2] = cof(-1.0, [0, 1, 3], [0, 2, 3]);
        inv.m[1][3] = cof(1.0, [0, 1, 2], [0, 2, 3]);
        inv.m[2][0] = cof(1.0, [1, 2, 3], [0, 1, 3]);
        inv.m[2][1] = cof(-1.0, [0, 2, 3], [0, 1, 3]);
        inv.m[2][2] = cof(1.0, [0, 1, 3], [0, 1, 3]);
        inv.m[2][3] = cof(-1.0, [0, 1, 2], [0, 1, 3]);
        inv.m[3][0] = cof(-1.0, [1, 2, 3], [0, 1, 2]);
        inv.m[3][1] = cof(1.0, [0, 2, 3], [0, 1, 2]);
        inv.m[3][2] = cof(-1.0, [0, 1, 3], [0, 1, 2]);
        inv.m[3][3] = cof(1.0, [0, 1, 2], [0, 1, 2]);
        Some(inv)
    }

    /// `QMatrix4x4::mapVector(QVector3D)`: a direction, the place of the
    /// matrix not added.
    pub fn map_vector(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        let [x, y, z] = p;
        [
            x * m[0][0] + y * m[1][0] + z * m[2][0],
            x * m[0][1] + y * m[1][1] + z * m[2][1],
            x * m[0][2] + y * m[1][2] + z * m[2][2],
        ]
    }

    /// `QMatrix4x4::map(QVector3D)` (qmatrix4x4.h).
    pub fn map(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        let [x, y, z] = p;
        if self.flags == IDENTITY {
            p
        } else if self.flags < ROTATION_2D {
            [x * m[0][0] + m[3][0], y * m[1][1] + m[3][1], z * m[2][2] + m[3][2]]
        } else if self.flags < ROTATION {
            [x * m[0][0] + y * m[1][0] + m[3][0], x * m[0][1] + y * m[1][1] + m[3][1], z * m[2][2] + m[3][2]]
        } else {
            let rx = x * m[0][0] + y * m[1][0] + z * m[2][0] + m[3][0];
            let ry = x * m[0][1] + y * m[1][1] + z * m[2][1] + m[3][1];
            let rz = x * m[0][2] + y * m[1][2] + z * m[2][2] + m[3][2];
            let w = x * m[0][3] + y * m[1][3] + z * m[2][3] + m[3][3];
            if w == 1.0 {
                [rx, ry, rz]
            } else {
                [rx / w, ry / w, rz / w]
            }
        }
    }
}
