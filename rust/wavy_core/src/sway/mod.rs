//! Sway: pins put on a picture make it move by itself -- a lock of hair, a
//! ribbon, a tail. The picture's mesh, the pins' strands and how they swing,
//! and the solve that carries every triangle along as near to its own shape
//! as it can.
//!
//! Moved from plugins/sway (`mesh.cpp`, `sparse.cpp`, `deform.cpp`,
//! `strands.cpp`, `autopin.cpp`, `sway.cpp`, and the maths of `vec.h` and
//! `noise.h`) term for term; `--precision-self-test` keeps the C++ it replaced
//! (src/rust_reference_sway.inl) and holds this to it, vertex for vertex. The
//! C++ headers stay, the plain data and thin calls into this.
//!
//! What is new, on purpose: what crosses from C++ is checked -- a triangle's
//! corner that is not a vertex, an island past the count -- and a rig built
//! from it is one that does not move, instead of reading outside the mesh.

pub mod autopin;
pub mod chain;
pub mod deform;
pub mod mesh;
pub mod noise;
pub mod pins;
pub mod rig;
pub mod sparse;
pub mod strands;
pub mod vec;

// std::min and std::max as C++ has them: the first unless the second is
// smaller (larger) -- which matters for which of two equal values, and NaN.
pub(crate) fn smaller(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}
pub(crate) fn larger(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}
/// std::clamp: the low end if below it, the high end if above, else itself.
pub(crate) fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}
