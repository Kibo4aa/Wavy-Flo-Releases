//! A layer's 2D transform as Qt's QTransform keeps and works it out (Qt 6.8,
//! a release build): a 3x3 matrix of doubles, and what kind of transform it
//! is -- worked out from the matrix when asked, with Qt's 1e-12 fuzz, and
//! remembered -- which picks the shortcut each operation takes. The
//! shortcuts are not the general sum with zeros left out: a matrix Qt calls a
//! plain scale has its rotation's tiny terms ignored. So the kind is kept as
//! Qt keeps it, step for step, and every operation takes the same path, and
//! `--precision-self-test` holds the results to QTransform's bit for bit.

/// TransformationType.
pub const TX_NONE: u8 = 0x00;
pub const TX_TRANSLATE: u8 = 0x01;
pub const TX_SCALE: u8 = 0x02;
pub const TX_ROTATE: u8 = 0x04;
pub const TX_SHEAR: u8 = 0x08;
pub const TX_PROJECT: u8 = 0x10;

/// qFuzzyIsNull(double).
fn fuzzy_null(d: f64) -> bool {
    d.abs() <= 0.000000000001
}

/// A QTransform. `m[0]` is m11 m12 m13, `m[1]` m21 m22 m23, `m[2]` dx dy m33.
#[derive(Clone, Debug)]
pub struct Transform {
    pub m: [[f64; 3]; 3],
    known: Known,
}

/// What kind the matrix was found to be, and from which kind up that is to be
/// looked at again: both in one number, for a transform more than one thread
/// reads at once.
struct Known(std::sync::atomic::AtomicU16);

impl Known {
    fn new(kind: u8, dirty: u8) -> Known {
        Known(std::sync::atomic::AtomicU16::new(u16::from(kind) << 8 | u16::from(dirty)))
    }

    /// (kind, dirty)
    fn get(&self) -> (u8, u8) {
        let [kind, dirty] = self.0.load(std::sync::atomic::Ordering::Relaxed).to_be_bytes();
        (kind, dirty)
    }

    fn set(&self, kind: u8, dirty: u8) {
        self.0.store(u16::from_be_bytes([kind, dirty]), std::sync::atomic::Ordering::Relaxed);
    }
}

impl Clone for Known {
    fn clone(&self) -> Known {
        let (kind, dirty) = self.get();
        Known::new(kind, dirty)
    }
}

impl std::fmt::Debug for Known {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.get().fmt(f)
    }
}

impl Default for Transform {
    fn default() -> Transform {
        Transform::identity()
    }
}

impl PartialEq for Transform {
    /// `QTransform::operator==`: the nine numbers.
    fn eq(&self, o: &Transform) -> bool {
        self.m == o.m
    }
}

impl Transform {
    pub fn identity() -> Transform {
        Transform { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], known: Known::new(TX_NONE, TX_NONE) }
    }

    /// `QTransform(m11, m12, m21, m22, dx, dy)`.
    pub fn affine(m11: f64, m12: f64, m21: f64, m22: f64, dx: f64, dy: f64) -> Transform {
        Transform { m: [[m11, m12, 0.0], [m21, m22, 0.0], [dx, dy, 1.0]], known: Known::new(TX_NONE, TX_SHEAR) }
    }

    /// `QTransform(h11, h12, h13, h21, h22, h23, h31, h32, h33)`.
    #[allow(clippy::too_many_arguments)]
    pub fn projective(h11: f64, h12: f64, h13: f64, h21: f64, h22: f64, h23: f64, h31: f64, h32: f64, h33: f64) -> Transform {
        Transform { m: [[h11, h12, h13], [h21, h22, h23], [h31, h32, h33]], known: Known::new(TX_NONE, TX_PROJECT) }
    }

    /// `QTransform::fromTranslate`.
    pub fn from_translate(dx: f64, dy: f64) -> Transform {
        let t = Transform::projective(1.0, 0.0, 0.0, 0.0, 1.0, 0.0, dx, dy, 1.0);
        t.known.set(if dx == 0.0 && dy == 0.0 { TX_NONE } else { TX_TRANSLATE }, TX_NONE);
        t
    }

    /// `QTransform::fromScale`.
    pub fn from_scale(sx: f64, sy: f64) -> Transform {
        let t = Transform::projective(sx, 0.0, 0.0, 0.0, sy, 0.0, 0.0, 0.0, 1.0);
        t.known.set(if sx == 1.0 && sy == 1.0 { TX_NONE } else { TX_SCALE }, TX_NONE);
        t
    }

    pub fn m11(&self) -> f64 {
        self.m[0][0]
    }
    pub fn m12(&self) -> f64 {
        self.m[0][1]
    }
    pub fn m13(&self) -> f64 {
        self.m[0][2]
    }
    pub fn m21(&self) -> f64 {
        self.m[1][0]
    }
    pub fn m22(&self) -> f64 {
        self.m[1][1]
    }
    pub fn m23(&self) -> f64 {
        self.m[1][2]
    }
    pub fn dx(&self) -> f64 {
        self.m[2][0]
    }
    pub fn dy(&self) -> f64 {
        self.m[2][1]
    }
    pub fn m33(&self) -> f64 {
        self.m[2][2]
    }

    /// `QTransform::type()`: what it is, worked out when it may have changed,
    /// remembered otherwise.
    pub fn kind(&self) -> u8 {
        let (kind, dirty) = self.known.get();
        if dirty == TX_NONE || dirty < kind {
            return kind;
        }
        let m = &self.m;
        let mut level = dirty;
        let made = loop {
            match level {
                TX_PROJECT => {
                    if !fuzzy_null(m[0][2]) || !fuzzy_null(m[1][2]) || !fuzzy_null(m[2][2] - 1.0) {
                        break TX_PROJECT;
                    }
                    level = TX_SHEAR;
                }
                TX_SHEAR | TX_ROTATE => {
                    if !fuzzy_null(m[0][1]) || !fuzzy_null(m[1][0]) {
                        let dot = m[0][0] * m[1][0] + m[0][1] * m[1][1];
                        break if fuzzy_null(dot) { TX_ROTATE } else { TX_SHEAR };
                    }
                    level = TX_SCALE;
                }
                TX_SCALE => {
                    if !fuzzy_null(m[0][0] - 1.0) || !fuzzy_null(m[1][1] - 1.0) {
                        break TX_SCALE;
                    }
                    level = TX_TRANSLATE;
                }
                TX_TRANSLATE => {
                    if !fuzzy_null(m[2][0]) || !fuzzy_null(m[2][1]) {
                        break TX_TRANSLATE;
                    }
                    level = TX_NONE;
                }
                _ => break TX_NONE,
            }
        };
        self.known.set(made, TX_NONE);
        made
    }

    /// `inline_type()`.
    fn inline_kind(&self) -> u8 {
        match self.known.get() {
            (kind, TX_NONE) => kind,
            _ => self.kind(),
        }
    }

    fn touched(&mut self, at_least: u8) {
        let (kind, dirty) = self.known.get();
        if dirty < at_least {
            self.known.set(kind, at_least);
        }
    }

    /// `QTransform::translate(dx, dy)`.
    pub fn translate(&mut self, dx: f64, dy: f64) -> &mut Transform {
        if dx == 0.0 && dy == 0.0 {
            return self;
        }
        let kind = self.inline_kind_now();
        let m = &mut self.m;
        match kind {
            TX_NONE => {
                m[2][0] = dx;
                m[2][1] = dy;
            }
            TX_TRANSLATE => {
                m[2][0] += dx;
                m[2][1] += dy;
            }
            TX_SCALE => {
                m[2][0] += dx * m[0][0];
                m[2][1] += dy * m[1][1];
            }
            kind => {
                if kind == TX_PROJECT {
                    m[2][2] += dx * m[0][2] + dy * m[1][2];
                }
                m[2][0] += dx * m[0][0] + dy * m[1][0];
                m[2][1] += dy * m[1][1] + dx * m[0][1];
            }
        }
        self.touched(TX_TRANSLATE);
        self
    }

    /// The kind before an operation changes the matrix (inline_type, taken
    /// once: Qt reads it before the switch).
    fn inline_kind_now(&self) -> u8 {
        self.inline_kind()
    }

    /// `QTransform::scale(sx, sy)`.
    pub fn scale(&mut self, sx: f64, sy: f64) -> &mut Transform {
        if sx == 1.0 && sy == 1.0 {
            return self;
        }
        let kind = self.inline_kind_now();
        let m = &mut self.m;
        match kind {
            TX_NONE | TX_TRANSLATE => {
                m[0][0] = sx;
                m[1][1] = sy;
            }
            _ => {
                if kind == TX_PROJECT {
                    m[0][2] *= sx;
                    m[1][2] *= sy;
                }
                if kind == TX_PROJECT || kind == TX_ROTATE || kind == TX_SHEAR {
                    m[0][1] *= sx;
                    m[1][0] *= sy;
                }
                m[0][0] *= sx;
                m[1][1] *= sy;
            }
        }
        self.touched(TX_SCALE);
        self
    }

    /// `QTransform::rotate(a)` about the Z axis, in degrees.
    pub fn rotate(&mut self, a: f64) -> &mut Transform {
        if a == 0.0 {
            return self;
        }
        let (mut sina, mut cosa) = (0.0f64, 0.0f64);
        if a == 90.0 || a == -270.0 {
            sina = 1.0;
        } else if a == 270.0 || a == -90.0 {
            sina = -1.0;
        } else if a == 180.0 {
            cosa = -1.0;
        } else {
            let b = 0.017453292519943295769 * a;
            sina = b.sin();
            cosa = b.cos();
        }
        let kind = self.inline_kind_now();
        let m = &mut self.m;
        match kind {
            TX_NONE | TX_TRANSLATE => {
                m[0][0] = cosa;
                m[0][1] = sina;
                m[1][0] = -sina;
                m[1][1] = cosa;
            }
            TX_SCALE => {
                let tm11 = cosa * m[0][0];
                let tm12 = sina * m[1][1];
                let tm21 = -sina * m[0][0];
                let tm22 = cosa * m[1][1];
                m[0][0] = tm11;
                m[0][1] = tm12;
                m[1][0] = tm21;
                m[1][1] = tm22;
            }
            _ => {
                if kind == TX_PROJECT {
                    let tm13 = cosa * m[0][2] + sina * m[1][2];
                    let tm23 = -sina * m[0][2] + cosa * m[1][2];
                    m[0][2] = tm13;
                    m[1][2] = tm23;
                }
                let tm11 = cosa * m[0][0] + sina * m[1][0];
                let tm12 = cosa * m[0][1] + sina * m[1][1];
                let tm21 = -sina * m[0][0] + cosa * m[1][0];
                let tm22 = -sina * m[0][1] + cosa * m[1][1];
                m[0][0] = tm11;
                m[0][1] = tm12;
                m[1][0] = tm21;
                m[1][1] = tm22;
            }
        }
        self.touched(TX_ROTATE);
        self
    }

    /// `self * o`: this transform, then `o` (QTransform::operator*).
    pub fn then(&self, o: &Transform) -> Transform {
        let other = o.inline_kind();
        if other == TX_NONE {
            return self.clone();
        }
        let this = self.inline_kind();
        if this == TX_NONE {
            return o.clone();
        }
        let mut t = Transform::identity();
        let kind = this.max(other);
        let (a, b) = (&self.m, &o.m);
        match kind {
            TX_TRANSLATE => {
                t.m[2][0] = a[2][0] + b[2][0];
                t.m[2][1] = a[2][1] + b[2][1];
            }
            TX_SCALE => {
                t.m[0][0] = a[0][0] * b[0][0];
                t.m[1][1] = a[1][1] * b[1][1];
                t.m[2][0] = a[2][0] * b[0][0] + b[2][0];
                t.m[2][1] = a[2][1] * b[1][1] + b[2][1];
            }
            TX_ROTATE | TX_SHEAR => {
                t.m[0][0] = a[0][0] * b[0][0] + a[0][1] * b[1][0];
                t.m[0][1] = a[0][0] * b[0][1] + a[0][1] * b[1][1];
                t.m[1][0] = a[1][0] * b[0][0] + a[1][1] * b[1][0];
                t.m[1][1] = a[1][0] * b[0][1] + a[1][1] * b[1][1];
                t.m[2][0] = a[2][0] * b[0][0] + a[2][1] * b[1][0] + b[2][0];
                t.m[2][1] = a[2][0] * b[0][1] + a[2][1] * b[1][1] + b[2][1];
            }
            _ => {
                for r in 0..3 {
                    for c in 0..3 {
                        t.m[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
                    }
                }
            }
        }
        t.known.set(kind, kind);
        t
    }

    /// `QTransform::map(QPointF)`.
    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.m;
        match self.inline_kind() {
            TX_NONE => (x, y),
            TX_TRANSLATE => (x + m[2][0], y + m[2][1]),
            TX_SCALE => (m[0][0] * x + m[2][0], m[1][1] * y + m[2][1]),
            TX_ROTATE | TX_SHEAR => (m[0][0] * x + m[1][0] * y + m[2][0], m[0][1] * x + m[1][1] * y + m[2][1]),
            _ => {
                let fx = m[0][0] * x + m[1][0] * y + m[2][0];
                let fy = m[0][1] * x + m[1][1] * y + m[2][1];
                let w = m[0][2] * x + m[1][2] * y + m[2][2];
                let w = 1.0 / w;
                (fx * w, fy * w)
            }
        }
    }

    pub fn is_affine(&self) -> bool {
        self.inline_kind() < TX_PROJECT
    }

    /// `QTransform::inverted`, a projection's too (a 3D layer's plane seen
    /// through the camera): None where it has no inverse.
    pub fn inverted(&self) -> Option<Transform> {
        let m = &self.m;
        let mut inverse = match self.inline_kind() {
            TX_NONE => Transform::identity(),
            TX_TRANSLATE => Transform::projective(1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -m[2][0], -m[2][1], 1.0),
            TX_SCALE => {
                if fuzzy_null(m[0][0]) || fuzzy_null(m[1][1]) {
                    return None;
                }
                let (a, d) = (1.0 / m[0][0], 1.0 / m[1][1]);
                Transform::projective(a, 0.0, 0.0, 0.0, d, 0.0, -m[2][0] * a, -m[2][1] * d, 1.0)
            }
            _ => {
                let det = m[0][0] * (m[2][2] * m[1][1] - m[2][1] * m[1][2]) - m[1][0] * (m[2][2] * m[0][1] - m[2][1] * m[0][2]) + m[2][0] * (m[1][2] * m[0][1] - m[1][1] * m[0][2]);
                if fuzzy_null(det) {
                    return None;
                }
                // The adjoint over the determinant.
                let k = 1.0 / det;
                Transform::projective(
                    (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * k,
                    (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * k,
                    (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * k,
                    (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * k,
                    (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * k,
                    (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * k,
                    (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * k,
                    (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * k,
                    (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * k,
                )
            }
        };
        // Inverting does not change what kind it is.
        inverse.known = self.known.clone();
        Some(inverse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Undone, each kind: a point taken there and back lands where it was;
    /// a flattened one has no way back.
    #[test]
    fn inverted_as_qt_inverts() {
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
        let tilted = Transform::projective(0.9, 0.1, 0.0004, -0.2, 1.1, -0.0002, 30.0, -12.0, 1.0);
        for t in [Transform::identity(), Transform::from_translate(5.0, -3.0), Transform::from_scale(2.0, 0.5), Transform::affine(0.0, 1.0, -1.0, 0.0, 320.0, 180.0), tilted] {
            let back = t.inverted().expect("an inverse");
            let (x, y) = t.map(37.0, -21.0);
            assert!(near(back.map(x, y), (37.0, -21.0)), "{t:?}");
        }
        assert!(Transform::from_scale(0.0, 1.0).inverted().is_none());
        assert!(Transform::affine(1.0, 2.0, 2.0, 4.0, 0.0, 0.0).inverted().is_none());
    }
}
