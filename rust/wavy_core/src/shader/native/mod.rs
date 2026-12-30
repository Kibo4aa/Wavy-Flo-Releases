//! A shader as the processor's own instructions.
//!
//! `special` makes the program anew for what a run's inputs decide; here its
//! straight pieces become instructions (`values`, `plan`, `emit`, and by the
//! processor `arm`, four pixels at a time, or `x86`, eight), and what is left
//! between them -- the ifs, loops and calls some pixels take and others not --
//! is gone through as the machine does, with a mask of the pixels running. A
//! run that decides otherwise gets a program of its own; a few are held. Where
//! a program reads its neighbours, the middles of the rows are drawn by one
//! that knows they are there (`middle`, `stretch`).
//!
//! The picture is the machine's to the bit (but for which NaN a NaN is): the
//! tests hold every shipped effect to it, and shaders thrown together besides.
//!
//! Instructions are made for the processors of a Mac, a phone or a tablet with Android
//! (any of 64 bits), and for those of Intel and AMD with AVX2. Elsewhere -- an iPad lets no
//! program make any -- the same pieces become lists of `steps`, which are functions of the
//! program's own.

#![cfg_attr(not(any(all(target_arch = "aarch64", any(target_os = "macos", target_os = "android")), all(target_arch = "x86_64", any(windows, target_os = "macos")))), allow(dead_code))]

#[cfg(all(target_arch = "aarch64", any(target_os = "macos", target_os = "android")))]
mod arm;
mod emit;
mod four;
mod maker;
mod memory;
mod middle;
mod plan;
mod pool;
mod run;
mod steps;
mod stretch;
#[cfg(test)]
mod tests;
mod values;
#[cfg(any(all(target_arch = "x86_64", any(windows, target_os = "macos")), test))]
mod x86;

pub use run::without_instructions;
pub(super) use run::{run, Held};
