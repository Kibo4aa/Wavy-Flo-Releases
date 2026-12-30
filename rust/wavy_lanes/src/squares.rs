//! Which parts of a picture are asked for, told in squares.
//!
//! A floor that lies in depth is a picture of two and a half million pixels of which a
//! sixth is seen: the rest lies beside the frame, or behind the camera. What works on
//! such a picture is told the squares of it that are looked at afterwards, and passes
//! over the others. The picture stays as large as it is, and so every pixel that is
//! seen is worked out from the same numbers as in all of it.

/// A square's side in pixels: as many as the loops of the effects take at a time, so
/// that a run of squares begins where one of theirs does.
pub const SQUARE: usize = 16;

/// The squares of a picture that are asked for: a byte each, row by row, nought for one
/// that nobody looks at.
#[derive(Clone, Copy, Debug)]
pub struct Squares<'a> {
    on: &'a [u8],
    across: usize,
}

impl<'a> Squares<'a> {
    /// `across` of them to a row.
    pub fn new(on: &'a [u8], across: usize) -> Squares<'a> {
        assert!(across > 0 && on.len().is_multiple_of(across), "whole rows of squares");
        Squares { on, across }
    }

    /// Those that row `y` of the picture goes through.
    #[inline(always)]
    pub fn row(&self, y: usize) -> &'a [u8] {
        &self.on[y / SQUARE * self.across..][..self.across]
    }

    /// The columns asked for of row `y` of a picture `width` across, run by run: the
    /// first of each, and the one after its last.
    #[inline(always)]
    pub fn runs(&self, y: usize, width: usize) -> Runs<'a> {
        Runs { row: self.row(y), at: 0, width }
    }
}

/// The same where nothing may be said of it, and all of the row is then asked for.
#[inline(always)]
pub fn runs(asked: Option<Squares>, y: usize, width: usize) -> Runs {
    match asked {
        Some(squares) => squares.runs(y, width),
        None => Runs { row: &[], at: 0, width },
    }
}

/// See `Squares::runs`.
#[derive(Clone, Debug)]
pub struct Runs<'a> {
    /// None at all: the whole row, once.
    row: &'a [u8],
    at: usize,
    width: usize,
}

impl Iterator for Runs<'_> {
    type Item = (usize, usize);

    #[inline(always)]
    fn next(&mut self) -> Option<(usize, usize)> {
        if self.row.is_empty() {
            let all = (self.at == 0 && self.width > 0).then_some((0, self.width));
            self.at = 1;
            return all;
        }
        while *self.row.get(self.at)? == 0 {
            self.at += 1;
        }
        let from = self.at;
        while self.row.get(self.at).is_some_and(|&on| on != 0) {
            self.at += 1;
        }
        let from = from * SQUARE;
        (from < self.width).then(|| (from, (self.at * SQUARE).min(self.width)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runs_of_a_row_are_its_squares() {
        let on = [0u8, 1, 1, 0, 1, /* the next row */ 0, 0, 0, 0, 0, /* and the last */ 1, 1, 1, 1, 1];
        let squares = Squares::new(&on, 5);
        let of = |y: usize| squares.runs(y, 70).collect::<Vec<_>>();
        assert_eq!(of(0), [(16, 48), (64, 70)], "the last square cut by the edge");
        assert_eq!(of(15), of(0), "the same all the way down a square");
        assert_eq!(of(16), []);
        assert_eq!(of(47), [(0, 70)]);
        assert_eq!(runs(None, 3, 70).collect::<Vec<_>>(), [(0, 70)]);
        assert_eq!(runs(None, 3, 0).count(), 0);
    }
}
