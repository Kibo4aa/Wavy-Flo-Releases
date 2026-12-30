//! The numbers that are the same for every pixel of a run (or of a row),
//! four times over each, where the processor's instructions fetch them.

use super::super::special::written;
use super::super::Program;
use super::maker::Pace;
use std::collections::HashMap;

/// Where a number of the pool comes from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Number {
    Bits(u32),
    /// A register of the program's prologue.
    Register(i32),
    /// The row's own place, down the picture.
    Row,
    /// Of the source (0) or the original (1): where it begins across and
    /// down, how wide and high it is, a row in bytes, its raster's width and
    /// height, and those less one.
    Picture(u32, u32),
    /// How many of values[] may be asked for: the shader's own, held to what
    /// the host gave.
    Most(i32),
    /// One of those that hang on the column alone, the same all along a
    /// stretch of the row; and of those that hang on the row alone (`middle`).
    Stretch(u32),
    Line(u32),
}

#[derive(Clone)]
pub struct Pool {
    pub all: Vec<Number>,
    numbered: HashMap<Number, u32>,
    uniform: HashMap<i32, Number>,
}

impl Pool {
    pub fn new(p: &Program) -> Pool {
        let mut uniform = HashMap::new();
        for i in &p.prologue {
            written(p, i, |r| {
                uniform.insert(r, Number::Register(r));
            });
        }
        for &(r, bits) in &p.constants {
            uniform.insert(r, Number::Bits(bits));
        }
        Pool { all: Vec::new(), numbered: HashMap::new(), uniform }
    }
    pub fn of(&mut self, n: Number) -> u32 {
        *self.numbered.entry(n).or_insert_with(|| {
            self.all.push(n);
            self.all.len() as u32 - 1
        })
    }
    /// How fast each changes from row to row.
    pub fn paces(&self) -> Vec<Pace> {
        self.all
            .iter()
            .map(|n| match n {
                Number::Row => Pace::Fast,
                Number::Line(_) | Number::Stretch(_) => Pace::Slow,
                _ => Pace::Still,
            })
            .collect()
    }
    pub fn uniform(&self, r: i32) -> Option<Number> {
        self.uniform.get(&r).copied()
    }
    pub fn bits(&self, k: u32) -> Option<u32> {
        match self.all[k as usize] {
            Number::Bits(b) => Some(b),
            _ => None,
        }
    }
}
