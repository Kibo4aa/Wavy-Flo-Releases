//! A chain of effects over one picture: up once, every round of every step
//! between the card's own float textures, down once. Carrying the picture is
//! most of what the card's way costs -- 1 to 2 milliseconds for full HD in 8
//! bits, four times that in floats -- and an effect more or less in the chain
//! next to nothing, so a chain goes in 8 bits wherever its picture does, and
//! is turned into straight floats and back here, as the processor would.
//! Better still it is not carried at all: a chain may be run over a picture
//! that is on the card, and what it makes may stay there (still.rs).

use std::sync::Arc;
use std::time::Instant;

use crate::again::{self, Again, Mark};
use crate::down::{Pack, Packs};
use crate::still::{Pictures, Still};
use crate::{Gl, Named, Program, Programs, Shader, Uniforms};

/// A picture as it lies in memory, four channels a pixel: handed over to the
/// card's thread, and what came out handed back in the same memory where it is
/// of the same kind.
#[derive(Clone, Debug)]
pub enum Picture {
    /// 8 bits a channel, premultiplied.
    Bytes(Vec<u8>),
    /// Straight floats.
    Floats(Vec<f32>),
}

impl Picture {
    pub fn len(&self) -> usize {
        match self {
            Picture::Bytes(b) => b.len(),
            Picture::Floats(f) => f.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_bytes(&self) -> bool {
        matches!(self, Picture::Bytes(_))
    }
}

/// By what the picture a chain is run over is told from any other: asked for
/// where there are steps enough for some to be spared.
/// (Not of a picture given in part: what is to be there for the next is all of it.)
pub(crate) fn mark(source: &Source, width: i32, height: i32, steps: &[Step]) -> Option<Mark> {
    let size = [width as u64, height as u64];
    let part = matches!(source, Source::Given(_)) && made_of(steps, (width, height))[0] != Part::all((width, height));
    (steps.len() > 1 && !part).then(|| match source {
        Source::Given(Picture::Bytes(pixels)) => again::mark_of(pixels, &[1, size[0], size[1]]),
        Source::Given(Picture::Floats(pixels)) => {
            // SAFETY: floats seen as the bytes they are.
            let raw = unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), std::mem::size_of_val(pixels.as_slice())) };
            again::mark_of(raw, &[2, size[0], size[1]])
        }
        Source::Still { still, at, less } => again::mark_of(&[], &[3, size[0], size[1], still.mark(), at.0 as u64, at.1 as u64, *less as u64]),
    })
}

/// What a chain is run over.
#[derive(Clone, Debug)]
pub enum Source {
    /// Pixels the processor has, handed over.
    Given(Picture),
    /// A picture that may be on the card already, its corner at `at` of the one
    /// worked on, with nothing round it -- which is made `less` times smaller,
    /// each of its pixels the mean of so many across and down, and worked on
    /// like that.
    Still { still: Arc<Still>, at: (i32, i32), less: i32 },
}

/// Where what a chain makes goes.
#[derive(Clone, Debug)]
pub(crate) enum Into {
    /// Back to the processor, in 8 bits premultiplied.
    Bytes,
    /// Or in straight floats.
    Floats,
    /// Nowhere: it stays on the card.
    Still(Arc<Still>),
}

/// An effect of a chain.
#[derive(Clone, Debug)]
pub struct Step {
    pub work: Work,
    /// How much of it is let through, laid over what it was given: 1 for all.
    pub through: f32,
    /// About how many milliseconds it takes the card, where that is known.
    pub expected: Option<f64>,
    /// Half floats do for what it reads and for what its rounds hand to one
    /// another: colours, which it mixes, moves or blurs.
    pub halves: bool,
    /// What comes out of it is read as numbers -- a map an effect moves pixels
    /// by --, not looked at: whole floats, up to its bytes.
    pub exact: bool,
    /// Where no more than a part of what it makes is looked at after it: it makes
    /// no more, of a picture that is as large to it as ever.
    pub seen: Option<Within>,
}

/// What a step makes where the rest is not looked at, and what of the picture it is
/// given that is made from, in all its rounds: of a layer far larger than the frame,
/// another at every frame, most lies beside that.
#[derive(Clone, Debug, PartialEq)]
pub struct Within {
    pub given: Part,
    pub made: Part,
    /// Which rows of either are looked at, some together, and how far across.
    pub given_rows: Rows,
    pub made_rows: Rows,
}

/// The rows of a part of a picture that are looked at, none of them twice: what lies beside
/// them in it is left clear. None at all where that is every pixel of it. (What a floor in
/// perspective shows of its picture lies askew in its box, and fills half of it at times.)
pub type Rows = Arc<[Part]>;

impl Within {
    /// The one part made of the other, all of it.
    pub fn boxes(given: Part, made: Part) -> Within {
        Within { given, made, given_rows: Rows::default(), made_rows: Rows::default() }
    }

    /// How many pixels are looked at of what is given, and of what is made.
    pub fn pixels(&self) -> (f64, f64) {
        let of = |part: Part| f64::from(part.size.0) * f64::from(part.size.1);
        let all = |part: Part, rows: &Rows| if rows.is_empty() { of(part) } else { rows.iter().map(|&row| of(row)).sum() };
        (all(self.given, &self.given_rows), all(self.made, &self.made_rows))
    }
}

/// What a step does.
#[derive(Clone, Debug)]
pub enum Work {
    /// A shader run so many rounds; over a `part` of the picture as though there
    /// were no more of it, where it has one, and what it makes put back in its
    /// place.
    Shader { shader: Shader, uniforms: Uniforms, rounds: i32, part: Option<Part> },
    /// The program's own blur, and what is made of it.
    Soft(Soft),
}

/// A part of a picture, in its pixels: from which one on, and how large.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub at: (i32, i32),
    pub size: (i32, i32),
}

impl Part {
    /// All of a picture.
    pub fn all(size: (i32, i32)) -> Part {
        Part { at: (0, 0), size }
    }

    /// The one that both lie in.
    fn with(self, other: Part) -> Part {
        let both = |a: i32, of: i32, b: i32, by: i32| {
            let from = a.min(b);
            (from, (a + of).max(b + by) - from)
        };
        let (x, w) = both(self.at.0, self.size.0, other.at.0, other.size.0);
        let (y, h) = both(self.at.1, self.size.1, other.at.1, other.size.1);
        Part { at: (x, y), size: (w, h) }
    }

    /// What of it lies in another, or next to it, a pixel of that at the least.
    fn within(self, other: Part) -> Part {
        let along = |at: i32, size: i32, first: i32, all: i32| {
            let from = at.clamp(first, first + all - 1);
            (from, (at + size).clamp(from + 1, first + all) - from)
        };
        let (x, w) = along(self.at.0, self.size.0, other.at.0, other.size.0);
        let (y, h) = along(self.at.1, self.size.1, other.at.1, other.size.1);
        Part { at: (x, y), size: (w, h) }
    }

    /// With so many pixels more on either side `across` and `down`, as far as `within` goes.
    fn wider(self, (across, down): (i32, i32), within: Part) -> Part {
        let along = |at: i32, size: i32, by: i32, first: i32, all: i32| {
            let from = (at - by).max(first);
            (from, (at + size + by).min(first + all) - from)
        };
        let (x, w) = along(self.at.0, self.size.0, across, within.at.0, within.size.0);
        let (y, h) = along(self.at.1, self.size.1, down, within.at.1, within.size.1);
        Part { at: (x, y), size: (w, h) }
    }
}

impl Work {
    pub fn rounds(&self) -> i32 {
        match self {
            Work::Shader { rounds, .. } => *rounds,
            Work::Soft(_) => 1,
        }
    }

    pub fn part(&self) -> Option<Part> {
        match self {
            Work::Shader { part, .. } => *part,
            Work::Soft(_) => None,
        }
    }
}

/// Whether there is anything to do of the steps over a picture that large, and
/// each can be done: it has rounds, and its part lies within the picture.
pub(crate) fn can_be_run(steps: &[Step], (width, height): (i32, i32)) -> bool {
    let within = |at: i32, size: i32, all: i32| at >= 0 && size > 0 && size <= all && at <= all - size;
    let fits = |part: Part| within(part.at.0, part.size.0, width) && within(part.at.1, part.size.1, height);
    !steps.is_empty() && steps.iter().all(|s| s.work.rounds() >= 1 && s.work.part().is_none_or(fits) && s.seen.as_ref().is_none_or(|seen| fits(seen.given) && fits(seen.made)))
}

impl Step {
    /// What of it is looked at, where it can make no more than that. (All of what one is
    /// given that is let through in part, or run over a part of it, and of what it makes:
    /// what is made is laid over the rest.)
    fn looked_at(&self) -> Option<&Within> {
        self.seen.as_ref().filter(|_| self.through >= 1.0 && self.work.part().is_none())
    }

    /// Whether it needs all it is given all the same: worked out on a smaller copy, which
    /// is made of all of it.
    fn needs_all(&self) -> bool {
        matches!(&self.work, Work::Soft(soft) if soft.smaller > 1)
    }
}

/// How much is made of the pictures between the steps, of the one the first is given to
/// what the last makes: what whoever makes one and whoever is given it have to do with.
pub fn made_of(steps: &[Step], size: (i32, i32)) -> Vec<Part> {
    let all = Part::all(size);
    (0..=steps.len())
        .map(|k| {
            let made = k.checked_sub(1).map(|k| steps[k].looked_at().map_or(all, |seen| seen.made));
            let given = steps.get(k).map(|step| step.looked_at().filter(|_| !step.needs_all()).map_or(all, |seen| seen.given));
            made.zip(given).map(|(made, given)| made.with(given)).or(made).or(given).unwrap_or(all)
        })
        .collect()
}

/// And which rows of the picture before the step `k`: every one where what makes it and
/// what is given it are not told the same.
fn rows_of(steps: &[Step], k: usize) -> &[Part] {
    let made = k.checked_sub(1).map(|k| steps[k].looked_at().map_or(&[][..], |seen| &seen.made_rows));
    let given = steps.get(k).map(|step| step.looked_at().filter(|_| !step.needs_all()).map_or(&[][..], |seen| &seen.given_rows));
    match (made, given) {
        (Some(made), Some(given)) if made != given => &[],
        (made, given) => made.or(given).unwrap_or(&[]),
    }
}

/// What is bound drawn into the part of a picture that the target holds: all of it, or
/// these rows of it alone, the rest made clear.
///
/// # Safety
/// `gl` is current on this thread, the target as large as the part at the least.
unsafe fn fill(gl: &Gl, part: Part, rows: &[Part]) {
    unsafe {
        if rows.is_empty() {
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            return;
        }
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.enable(glow::SCISSOR_TEST);
        fill_rows(gl, part, rows, (0, part.size.1));
        gl.disable(glow::SCISSOR_TEST);
    }
}

/// These rows of the part, as far as they lie between two of its own.
unsafe fn fill_rows(gl: &Gl, part: Part, rows: &[Part], (from, to): (i32, i32)) {
    for row in rows {
        let (left, right) = ((row.at.0 - part.at.0).max(0), (row.at.0 + row.size.0 - part.at.0).min(part.size.0));
        let (top, bottom) = ((row.at.1 - part.at.1).max(from), (row.at.1 + row.size.1 - part.at.1).min(to));
        if right > left && bottom > top {
            unsafe {
                gl.scissor(left, top, right - left, bottom - top);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
        }
    }
}

/// The program's own blur (soften.rs, whose numbers these are): three box
/// passes along each axis over the premultiplied picture, nothing beyond its
/// edges -- a wide one's over a smaller copy, drawn back up between its pixels
/// -- and where the soft copy goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Soft {
    /// The box passes' half-width, in the pixels of the copy they run over.
    pub half: i32,
    /// How many times smaller that copy is, 1 for the picture's own size.
    pub smaller: i32,
    pub across: bool,
    pub down: bool,
    pub laid: Laid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Laid {
    /// In the picture's place: a blur.
    Instead,
    /// Behind it, in its own colours: a glow.
    Behind,
    /// Behind it in one colour (straight), so many pixels off, or there with
    /// nothing over it: a shadow.
    Shadow { color: [f32; 4], offset: (f64, f64), alone: bool },
}

/// What a chain took, in milliseconds.
#[derive(Clone, Debug, Default)]
pub struct Took {
    /// The whole of it: asking for it, the picture carried there and, where it
    /// went, back.
    pub whole: f64,
    /// What the card drew each step in: not a number for one it had no need to
    /// draw.
    pub steps: Vec<f64>,
    /// Textures were made for it: it says nothing of what the next will take.
    pub fresh: bool,
}

/// 8-bit premultiplied pixels to straight floats: v * (1 / 255) in single
/// precision, as the processor widens a byte, not the card's own v / 255.
const TO_FLOATS: &str = "#version 330 core
uniform usampler2D src;
out vec4 result;
void main() {
  vec4 p = vec4(texelFetch(src, ivec2(gl_FragCoord.xy), 0)) * uintBitsToFloat(0x3b808081u);
  if (p.a <= 0.0) p = vec4(0.0);
  else if (p.a < 1.0) p.rgb *= 1.0 / p.a;
  result = p;
}
";

/// The same of a picture that is on the card in 8 bits, laid with its corner at
/// (values[0], values[1]) on nothing: its size in the two after.
const PLACED: &str = "#version 330 core
uniform sampler2D src;
uniform float values[256];
out vec4 result;
void main() {
  ivec2 at = ivec2(gl_FragCoord.xy) - ivec2(int(values[0]), int(values[1]));
  vec4 p = vec4(0.0);
  if (at.x >= 0 && at.y >= 0 && at.x < int(values[2]) && at.y < int(values[3])) {
    p = floor(texelFetch(src, at, 0) * 255.0 + 0.5) * uintBitsToFloat(0x3b808081u);
    if (p.a <= 0.0) p = vec4(0.0);
    else if (p.a < 1.0) p.rgb *= 1.0 / p.a;
  }
  result = p;
}
";

/// The same made values[4] times smaller, each pixel the mean of what it holds.
const GATHERED: &str = "#version 330 core
uniform sampler2D src;
uniform float values[256];
out vec4 result;
void main() {
  int less = int(values[4]);
  ivec2 from = ivec2(gl_FragCoord.xy) * less - ivec2(int(values[0]), int(values[1]));
  ivec2 a = max(from, ivec2(0)), b = min(from + less, ivec2(int(values[2]), int(values[3])));
  vec4 sum = vec4(0.0);
  for (int y = a.y; y < b.y; ++y)
    for (int x = a.x; x < b.x; ++x) sum += texelFetch(src, ivec2(x, y), 0);
  sum /= float(less) * float(less);
  result = sum.a > 0.0 ? vec4(sum.rgb / sum.a, sum.a) : vec4(0.0);
}
";

/// The floats of a picture as they are, its pixel (values[0], values[1]) in the
/// corner.
const SHIFTED: &str = "#version 330 core
uniform sampler2D src;
uniform float values[256];
out vec4 result;
void main() {
  result = texelFetch(src, ivec2(gl_FragCoord.xy) + ivec2(int(values[0]), int(values[1])), 0);
}
";

/// And back, rounded half up as the processor rounds; what is not a number
/// is 0.
const TO_BYTES: &str = "#version 330 core
uniform sampler2D src;
out vec4 result;
float whole(float v) { return v > 0.0 ? floor(min(v, 1.0) * 255.0 + 0.5) : 0.0; }
void main() {
  vec4 p = texelFetch(src, ivec2(gl_FragCoord.xy), 0);
  result = vec4(whole(p.r * p.a), whole(p.g * p.a), whole(p.b * p.a), whole(p.a)) / 255.0;
}
";

/// An effect let through in part: what it made over what it was given, mixed
/// premultiplied (effects.rs's let_through).
const THROUGH: &str = "#version 330 core
uniform sampler2D src;
uniform sampler2D wavyOriginalTexture;
uniform float values[256];
out vec4 result;
void main() {
  ivec2 at = ivec2(gl_FragCoord.xy);
  vec4 made = texelFetch(src, at, 0), given = texelFetch(wavyOriginalTexture, at, 0);
  made.rgb *= made.a;
  given.rgb *= given.a;
  vec4 p = given + (made - given) * values[0];
  result = p.a > 0.0 ? vec4(p.rgb / p.a, p.a) : vec4(0.0);
}
";

/// The picture `size` made `less` pixels large, premultiplied: each the mean of
/// those it covers (soften.rs's box_downsample).
const SMALLER: &str = "#version 330 core
uniform sampler2D src;
uniform ivec2 size;
uniform ivec2 less;
out vec4 result;
void main() {
  ivec2 at = ivec2(gl_FragCoord.xy), a = at * size / less, b = (at + 1) * size / less;
  vec4 sum = vec4(0.0);
  for (int y = a.y; y < b.y; ++y)
    for (int x = a.x; x < b.x; ++x) {
      vec4 p = texelFetch(src, ivec2(x, y), 0);
      sum += vec4(p.rgb * p.a, p.a);
    }
  result = sum / float(max(1, (b.x - a.x) * (b.y - a.y)));
}
";

/// A box pass along the lines of a picture of `size`: the sum of the 2r+1
/// pixels round each kept running along its line, whatever r is, a stretch of
/// every line at a time so that there is work for all of the card.
const BOX: &str = "#version 430 core
layout(local_size_x = 64) in;
layout(binding = 0, rgba32f) writeonly uniform image2D into;
uniform sampler2D src;
uniform ivec2 size;
uniform int r;
uniform int down;
uniform int straight;
uniform int stretch;
vec4 at(int n, int line) {
  vec4 p = texelFetch(src, down != 0 ? ivec2(line, n) : ivec2(n, line), 0);
  return straight != 0 ? vec4(p.rgb * p.a, p.a) : p;
}
void main() {
  int along = down != 0 ? size.y : size.x, lines = down != 0 ? size.x : size.y;
  int id = int(gl_GlobalInvocationID.x), line = id % lines, from = id / lines * stretch;
  int to = min(from + stretch, along);
  if (from >= along) return;
  float part = 1.0 / float(2 * r + 1);
  vec4 sum = vec4(0.0);
  for (int n = max(from - r, 0); n <= min(from + r, along - 1); ++n) sum += at(n, line);
  for (int n = from; n < to; ++n) {
    imageStore(into, down != 0 ? ivec2(line, n) : ivec2(n, line), sum * part);
    if (n - r >= 0) sum -= at(n - r, line);
    if (n + r + 1 < along) sum += at(n + r + 1, line);
  }
}
";

/// The same box where the card does not compute (OpenGL before 4.3, which is
/// all macOS has), drawn: `src` read a pixel at a time, or, for a wide one,
/// `block` at a time from `wavyOriginalTexture`, where the round before
/// (`gather`) has put the sum of the `block` pixels that begin at each.
/// Every pixel's sum is its own, so nothing is left over from its neighbours.
/// (Of the picture a part may be there and another be drawn: `wavyFrom` is the corner
/// of what `src` holds of it, `wavySums` of what the sums do, `wavyAt` of what is drawn.)
const DRAWN_BOX: &str = "#version 330 core
uniform sampler2D src;
uniform sampler2D wavyOriginalTexture;
uniform ivec2 size;
uniform int r;
uniform int down;
uniform int straight;
uniform int block;
uniform int gather;
uniform int last;
uniform int bytes;
uniform ivec2 wavyFrom;
uniform ivec2 wavySums;
uniform ivec2 wavyAt;
out vec4 result;
float whole(float v) { return v > 0.0 ? floor(min(v, 1.0) * 255.0 + 0.5) : 0.0; }
vec4 at(int n, int line) {
  vec4 p = texelFetch(src, (down != 0 ? ivec2(line, n) : ivec2(n, line)) - wavyFrom, 0);
  return straight != 0 ? vec4(p.rgb * p.a, p.a) : p;
}
void main() {
  ivec2 here = ivec2(gl_FragCoord.xy) + wavyAt;
  int n = down != 0 ? here.y : here.x, line = down != 0 ? here.x : here.y;
  int along = down != 0 ? size.y : size.x;
  vec4 sum = vec4(0.0);
  if (gather != 0) {
    for (int k = n, end = min(n + block, along); k < end; ++k) sum += at(k, line);
    result = sum;
    return;
  }
  int k = max(n - r, 0), end = min(n + r + 1, along);
  if (block > 1)
    for (; k + block <= end; k += block) sum += texelFetch(wavyOriginalTexture, (down != 0 ? ivec2(line, k) : ivec2(k, line)) - wavySums, 0);
  for (; k < end; ++k) sum += at(k, line);
  sum /= float(2 * r + 1);
  result = last == 0 ? sum : sum.a > 1e-5 ? vec4(sum.rgb / sum.a, sum.a) : vec4(0.0);
  if (bytes != 0) result = vec4(whole(result.r * result.a), whole(result.g * result.a), whole(result.b * result.a), whole(result.a)) / 255.0;
}
";

/// All three boxes along an axis in one round, for one that is not wide: what a
/// round takes the card is mostly the picture's way from and to its memory,
/// however much of it each pixel reads. A pixel reaches another over two between
/// them, each no farther than r from the next, in as many ways as `weights` has
/// it by how far off it is -- less those by way of what lies beyond an edge,
/// where a pass has nothing to hand to the next. `last` where nothing is laid
/// afterwards: straight then, or, `bytes`, as TO_BYTES has it, for a round less.
///
/// A box as wide as one number times another is a narrow one, and as many of what it
/// makes, side by side; and three of them are three narrow ones, and what those make
/// that far `apart`, in the ways `beside` has it. So a round of narrow ones into
/// `wavyOriginalTexture` before, and this reads a few of theirs and not all there is:
/// 13 and 19 pixels for the 103 of three boxes of 35. (Not close to an edge, where what
/// lies beyond is to be left out.)
const DRAWN_AT_ONCE: &str = "#version 330 core
uniform sampler2D src;
uniform sampler2D wavyOriginalTexture;
uniform ivec2 size;
uniform int r;
uniform int down;
uniform int straight;
uniform int last;
uniform int bytes;
uniform int apart;
uniform float weights[MOST];
uniform float beside[MOST];
uniform ivec2 wavyFrom;
uniform ivec2 wavySums;
uniform ivec2 wavyAt;
out vec4 result;
vec4 at(int n, int line) {
  vec4 p = texelFetch(src, (down != 0 ? ivec2(line, n) : ivec2(n, line)) - wavyFrom, 0);
  return straight != 0 ? vec4(p.rgb * p.a, p.a) : p;
}
float whole(float v) { return v > 0.0 ? floor(min(v, 1.0) * 255.0 + 0.5) : 0.0; }
// Of the ways from n to k, n and k so far from an edge, those whose step next
// to k is beyond it.
int past(int n, int k) {
  int from = max(k - r, n - 2 * r);
  return from >= 0 ? 0 : -from * (4 * r + 1 - 2 * n + from) / 2;
}
int beyond(int n, int k) {
  return past(n, k) + past(k, n) - max(r - n, 0) * max(r - k, 0);
}
void main() {
  ivec2 here = ivec2(gl_FragCoord.xy) + wavyAt;
  int n = down != 0 ? here.y : here.x, line = down != 0 ? here.x : here.y;
  int end = (down != 0 ? size.y : size.x) - 1;
  vec4 sum = vec4(0.0);
  float wide = float(2 * r + 1);
  int first = max(n - 3 * r, 0), final = min(n + 3 * r, end);
  if (apart > 0 && n - 3 * r >= 0 && n + 3 * r <= end) {
    int many = (2 * r + 1) / apart, most = 3 * (many - 1) / 2;
    for (int k = -most; k <= most; ++k)
      sum += beside[abs(k)] * texelFetch(wavyOriginalTexture, (down != 0 ? ivec2(line, n + k * apart) : ivec2(n + k * apart, line)) - wavySums, 0);
    wide = float(many);
  } else if (n - 2 * r >= 0 && n + 2 * r <= end)
    for (int k = first; k <= final; ++k) sum += weights[abs(k - n)] * at(k, line);
  else
    for (int k = first; k <= final; ++k)
      sum += (weights[abs(k - n)] - float(beyond(n, k) + beyond(end - n, end - k))) * at(k, line);
  sum /= wide * wide * wide;
  result = last == 0 ? sum : sum.a > 1e-5 ? vec4(sum.rgb / sum.a, sum.a) : vec4(0.0);
  if (bytes != 0) result = vec4(whole(result.r * result.a), whole(result.g * result.a), whole(result.b * result.a), whole(result.a)) / 255.0;
}
";

/// The widest box whose three passes may be drawn at once or in two rounds, by its
/// half-width.
const AT_ONCE: i32 = 24;

/// How three boxes along an axis are drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drawn {
    /// In a round that reads all a pixel is made from.
    AtOnce,
    /// In two: narrower boxes, and what they make so far apart.
    Apart(i32),
    /// One after another, so many pixels summed at a time.
    Boxes(i32),
}

/// The way that is quickest for boxes of that half-width along lines so long, of so many
/// pixels in all: by the pixels read for each that is drawn, as many as a round takes as
/// long as with them. (Weighed on an M4, at three sizes and every half-width to 40.)
pub(crate) fn drawn_as(half: i32, along: i32, pixels: i64) -> Drawn {
    let (wide, every) = (2 * half + 1, 6 * half + 1);
    let block = block_of(wide);
    if half > AT_ONCE.min(along) {
        return Drawn::Boxes(block);
    }
    let n = f64::from;
    let round = 6.0 + 1.5e6 / pixels.max(1) as f64;
    // (What a box reads is only added up, and is quicker for it -- less what no block holds.
    // A tenth more, for the others round less on the way.)
    let sum = match block {
        1 => n(wide) / 1.5,
        _ => n(block + wide / block) / 1.5 + round + if wide % block > 0 { 2.0 + n(wide % block) / 1.5 } else { 0.0 },
    };
    let boxes = 3.0 * (sum + round) * 1.1;
    // (So near an edge every pixel is read, a stretch of them with nothing beside it to do.)
    let edges = 1.75 * n(every) * (n(6 * half) / n(along)).min(1.0);
    let apart = (3..=wide / 3).step_by(2).filter(|apart| wide % apart == 0).map(|apart| (n(3 * (apart + wide / apart) - 4) + edges + 2.0 * round, Drawn::Apart(apart)));
    apart.chain([(n(every) + round, Drawn::AtOnce), (boxes, Drawn::Boxes(block))]).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(Drawn::Boxes(block), |way| way.1)
}

/// So many milliseconds of a chain's first steps are to be spared for all of what they
/// make to be made and kept, where a part of it would do.
const WORTH_ALL: f64 = 3.0;

/// In how many ways three boxes of half-width `half` reach a pixel so many off.
pub(crate) fn three_boxes(half: i32) -> Vec<f32> {
    let wide = (2 * half + 1) as usize;
    let mut ways = vec![1f64];
    for _ in 0..3 {
        let mut next = vec![0f64; ways.len() + wide - 1];
        ways.iter().enumerate().for_each(|(at, w)| next[at..at + wide].iter_mut().for_each(|n| *n += w));
        ways = next;
    }
    ways[ways.len() / 2..].iter().map(|w| *w as f32).collect()
}

/// How many pixels are summed at a time for a box of `wide`: as many as make
/// the fewest read in all, or 1 where reading each is as quick.
fn block_of(wide: i32) -> i32 {
    let reads = |m: i32| if m == 1 { wide } else { m + wide / m + wide % m + 6 };
    (1..=wide.clamp(1, 64)).min_by_key(|&m| reads(m)).unwrap_or(1)
}

/// The soft copy `src`, `less` pixels large, laid where it goes: read between
/// its pixels as soften.rs's bilinear_upsample reads it, and a shadow's once
/// more between those where it falls between pixels (halo_behind_shifted).
/// What the running sums left of nothing is nothing.
const LAY: &str = "#version 330 core
uniform sampler2D src;
uniform sampler2D wavyOriginalTexture;
uniform ivec2 size;
uniform ivec2 less;
uniform int laid;
uniform int bytes;
uniform vec4 tint;
uniform ivec2 off;
uniform vec2 between;
uniform ivec2 wavyFrom;
uniform ivec2 wavyAt;
out vec4 result;
float whole(float v) { return v > 0.0 ? floor(min(v, 1.0) * 255.0 + 0.5) : 0.0; }
vec4 soft(ivec2 at) {
  if (less == size) return texelFetch(src, at - wavyFrom, 0);
  ivec2 n = (2 * at + 1) * less - size, two = 2 * size;
  ivec2 a = ivec2(n.x < 0 ? -1 : n.x / two.x, n.y < 0 ? -1 : n.y / two.y);
  vec2 t = vec2(n - a * two) / vec2(two);
  ivec2 p = clamp(a, ivec2(0), less - 1), q = clamp(a + 1, ivec2(0), less - 1);
  return mix(mix(texelFetch(src, p, 0), texelFetch(src, ivec2(q.x, p.y), 0), t.x),
             mix(texelFetch(src, ivec2(p.x, q.y), 0), texelFetch(src, q, 0), t.x), t.y);
}
vec4 shade(ivec2 at) {
  float a = clamp(soft(clamp(at, ivec2(0), size - 1)).a, 0.0, 1.0) * tint.a;
  return vec4(tint.rgb * a, a);
}
void main() {
  ivec2 at = ivec2(gl_FragCoord.xy) + wavyAt;
  vec4 p = texelFetch(wavyOriginalTexture, at, 0), behind = vec4(0.0);
  p.rgb *= p.a;
  if (laid == 0) p = soft(at);
  else {
    if (laid == 1) behind = soft(at);
    else {
      ivec2 a = at + off;
      bool inside = a.x < size.x && a.y < size.y && float(a.x) + between.x > -1.0 && float(a.y) + between.y > -1.0;
      if (inside)
        behind = between == vec2(0.0) ? shade(a) : mix(mix(shade(a), shade(a + ivec2(1, 0)), between.x),
                                                       mix(shade(a + ivec2(0, 1)), shade(a + 1), between.x), between.y);
      if (laid == 3) p = vec4(0.0);
    }
    p += behind * (1.0 - clamp(p.a, 0.0, 1.0));
  }
  result = p.a > 1e-5 ? vec4(p.rgb / p.a, p.a) : vec4(0.0);
  if (bytes != 0) result = vec4(whole(result.r * result.a), whole(result.g * result.a), whole(result.b * result.a), whole(result.a)) / 255.0;
}
";

/// About how long the card is given to draw at a stretch: everything else
/// that is drawn with it waits as long, the window too.
const AT_A_STRETCH: f64 = 30.0;

/// Megapixels drawn at a stretch of a step not known yet.
const UNKNOWN: f64 = 2.0;

/// A chain in so many has its steps timed where it is known what they take: a
/// clock is read with the driver waited for.
const TIMED: u32 = 16;

/// Textures are kept from one picture to the next up to so many bytes when
/// the card has nothing to do.
const KEPT: usize = 128 << 20;

/// And while it is busy, up to so many: those of a picture 4096 pixels a side,
/// as a floor the camera flies over is. A layer flying past the camera, 5600
/// pixels a side, takes 1.8 GB, given back as soon as it is drawn.
const KEPT_BUSY: usize = 1 << 30;

/// The kinds of `Chains::floats`, and where its halves begin.
const KINDS: [&Kind; 6] = [&FLOATS, &FLOATS, &FLOATS, &HALVES, &HALVES, &HALVES];
const HALF: usize = 3;
/// What is told from those by numbers after theirs: what is kept from a chain
/// before, only read, and `Chains::parts`.
const KEPT_BEFORE: usize = 2 * HALF;
const PARTS: usize = KEPT_BEFORE + 1;

/// A texture, and the size it was made in.
struct Sized {
    texture: glow::Texture,
    size: (i32, i32),
}

/// Textures of a kind: how they are made, and what a pixel of them takes.
struct Kind {
    inner: u32,
    layout: u32,
    channel: u32,
    pixel: usize,
}

const FLOATS: Kind = Kind { inner: glow::RGBA32F, layout: glow::RGBA, channel: glow::FLOAT, pixel: 16 };
/// Half floats: a sixteenth of a step of 8 bits off at the most, for half the
/// way from and to the card's memory, which is most of what a round takes.
const HALVES: Kind = Kind { inner: glow::RGBA16F, layout: glow::RGBA, channel: glow::FLOAT, pixel: 8 };
/// Whole numbers, so that nothing but the shader turns them into colours.
const UP: Kind = Kind { inner: glow::RGBA8UI, layout: glow::RGBA_INTEGER, channel: glow::UNSIGNED_BYTE, pixel: 4 };
const DOWN: Kind = Kind { inner: glow::RGBA8, layout: glow::RGBA, channel: glow::UNSIGNED_BYTE, pixel: 4 };

impl Sized {
    unsafe fn new(gl: &Gl) -> Result<Sized, String> {
        unsafe {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (what, how) in [
                (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
            }
            Ok(Sized { texture, size: (0, 0) })
        }
    }

    /// At least `width` by `height`: the shaders read only as much of it as
    /// they are told there is, so one made for a bigger picture serves.
    /// Whether it had to be made anew, which takes the card long: large ones
    /// grow by large steps.
    unsafe fn room(&mut self, gl: &Gl, held: &mut Pictures, kind: &Kind, width: i32, height: i32, limit: i32) -> Result<bool, String> {
        if self.size.0 >= width && self.size.1 >= height {
            return Ok(false);
        }
        let up = |v: i32| {
            let step = if v > 1024 { 256 } else { 64 };
            ((v + step - 1) / step * step).min(limit)
        };
        let (w, h) = (up(width), up(height));
        // One for this picture and those before it, unless that is far more
        // than either takes (a wide one after a tall one).
        let both = (w.max(self.size.0), h.max(self.size.1));
        let area = |s: (i32, i32)| i64::from(s.0) * i64::from(s.1);
        let size = if area(both) <= area((w, h)).max(area(self.size)) * 3 / 2 { both } else { (w, h) };
        unsafe {
            // (The one there was first, for both not to be there at once.)
            let bytes = size.0 as usize * size.1 as usize * kind.pixel;
            self.make(gl, held, kind, (1, 1));
            held.room_for(gl, bytes)?;
            self.make(gl, held, kind, size);
        }
        Ok(true)
    }

    unsafe fn make(&mut self, gl: &Gl, held: &mut Pictures, kind: &Kind, size: (i32, i32)) {
        // A texture of its own, its size settled when it is made: one given a
        // new size where it lies holds up every run after it for a while (9 ms
        // each, for a fifth of a second).
        unsafe {
            let Ok(made) = Sized::new(gl) else { return };
            gl.delete_texture(std::mem::replace(&mut self.texture, made.texture));
            held.given_back(self.bytes(kind));
            if gl.settles() {
                gl.tex_storage_2d(glow::TEXTURE_2D, 1, kind.inner, size.0, size.1);
            } else {
                gl.tex_image_2d(glow::TEXTURE_2D, 0, kind.inner as i32, size.0, size.1, 0, kind.layout, kind.channel, glow::PixelUnpackData::Slice(None));
            }
        }
        self.size = size;
    }

    unsafe fn fill(&self, gl: &Gl, held: &mut Pictures, kind: &Kind, width: i32, height: i32, pixels: &[u8]) {
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            held.ups.send(gl, (width, height), (kind.layout, kind.channel), pixels);
        }
    }

    fn bytes(&self, kind: &Kind) -> usize {
        self.size.0.max(0) as usize * self.size.1.max(0) as usize * kind.pixel
    }
}

/// The programs of the card's own blur: its boxes computed, where the card
/// does that (OpenGL 4.3), or drawn.
struct Blurs {
    smaller: Named,
    computes: bool,
    at_once: Option<Named>,
    boxes: Named,
    lay: Named,
}

/// What the card's thread runs chains with.
pub(crate) struct Chains {
    vao: glow::VertexArray,
    fbo: glow::Framebuffer,
    /// What a step is given, and the two its rounds go between: whole floats,
    /// and as many of halves after them.
    floats: [Sized; 6],
    /// The same of a step run over a part of the picture, whole floats.
    parts: [Sized; 3],
    up: Sized,
    down: Sized,
    /// What a round of a blur that is drawn adds up for the next: whole floats, and halves.
    sums: [Sized; 2],
    programs: Programs,
    to_floats: Program,
    placed: Program,
    gathered: Program,
    shifted: Program,
    to_bytes: Program,
    through: Program,
    blurs: Option<Blurs>,
    /// Clocks of the card's that no chain under way uses: for how long a step
    /// takes, and for when it comes to something.
    clocks: Vec<glow::Query>,
    stamps: Vec<glow::Query>,
    /// Whether this chain had textures made for it, and how large they may be.
    fresh: bool,
    limit: i32,
    /// Chains begun.
    begun: u32,
    /// What chains came to that another may begin with.
    again: Again,
}

/// A chain the card was asked for: by what it is told, once it has been drawn,
/// what it took.
pub(crate) struct Ran {
    clocks: Vec<glow::Query>,
    stamps: Vec<glow::Query>,
    sending: f64,
    fresh: bool,
    /// What its steps were to take, for one that is not timed.
    known: Vec<f64>,
    /// So many steps were not drawn: what they come to was there.
    done: usize,
}

/// What a round is drawn from.
struct Round<'a> {
    program: &'a Program,
    src: glow::Texture,
    original: glow::Texture,
    into: glow::Texture,
    uniforms: Option<(&'a Uniforms, i32, i32)>,
    /// How large the picture is; the part of it that `src` and `original` hold, and the
    /// one that is drawn.
    size: (i32, i32),
    from: Part,
    to: Part,
    /// Which rows of that are.
    rows: &'a [Part],
    /// Where in `into` it is drawn, from its corner on, and how much of that is used.
    at: (i32, i32),
    of: (i32, i32),
    stretches: i32,
    /// `into` is in half floats.
    halves: bool,
}

/// Whether the boxes of the card's own blur are computed (`BOX`), and not drawn: a sum that runs
/// along its line then, and what its rounding leaves in it goes by where the line begins.
pub(crate) fn computes(gl: &Gl) -> bool {
    let version = gl.version();
    (version.major, version.minor) >= (4, 3) && !version.is_embedded
}

impl Chains {
    /// # Safety
    /// `gl` is current on this thread, here and in what follows.
    pub(crate) unsafe fn new(gl: &Gl, programs: Programs) -> Result<Chains, String> {
        let why = |_| "the card would not make textures".to_string();
        unsafe {
            let computes = computes(gl);
            let blurs = || -> Result<Blurs, String> {
                let drawn = |text: &str, names: &[&'static str]| {
                    let text = crate::rounded(text).ok_or("no main")?;
                    let mut at = Named::new(gl, &[(glow::VERTEX_SHADER, crate::VERTEX), (glow::FRAGMENT_SHADER, &text)], names)?;
                    at.also(gl, crate::TO_HALVES);
                    Ok::<_, String>(at)
                };
                Ok(Blurs {
                    computes,
                    at_once: if computes { None } else { Some(drawn(&DRAWN_AT_ONCE.replace("MOST", &(3 * AT_ONCE + 1).to_string()), &["src", "size", "less", "wavyOriginalTexture", "r", "down", "straight", "last", "bytes", "apart", "weights", "beside", "wavyFrom", "wavySums", "wavyAt"])?) },
                    smaller: drawn(SMALLER, &["src", "wavyOriginalTexture", "less", "size"])?,
                    boxes: if computes {
                        Named::new(gl, &[(glow::COMPUTE_SHADER, BOX)], &["src", "wavyOriginalTexture", "less", "size", "r", "stretch", "down", "straight"])?
                    } else {
                        drawn(DRAWN_BOX, &["src", "wavyOriginalTexture", "less", "size", "r", "block", "gather", "down", "straight", "last", "bytes", "wavyFrom", "wavySums", "wavyAt"])?
                    },
                    lay: drawn(LAY, &["src", "wavyOriginalTexture", "less", "size", "tint", "off", "between", "laid", "bytes", "wavyFrom", "wavyAt"])?,
                })
            };
            Ok(Chains {
                blurs: blurs().ok(),
                vao: gl.create_vertex_array().map_err(why)?,
                fbo: gl.create_framebuffer().map_err(why)?,
                floats: [
                    Sized::new(gl).map_err(why)?,
                    Sized::new(gl).map_err(why)?,
                    Sized::new(gl).map_err(why)?,
                    Sized::new(gl).map_err(why)?,
                    Sized::new(gl).map_err(why)?,
                    Sized::new(gl).map_err(why)?,
                ],
                parts: [Sized::new(gl).map_err(why)?, Sized::new(gl).map_err(why)?, Sized::new(gl).map_err(why)?],
                up: Sized::new(gl).map_err(why)?,
                down: Sized::new(gl).map_err(why)?,
                sums: [Sized::new(gl).map_err(why)?, Sized::new(gl).map_err(why)?],
                to_floats: programs.program(gl, &Shader::new(TO_FLOATS))?,
                placed: programs.program(gl, &Shader::new(PLACED))?,
                gathered: programs.program(gl, &Shader::new(GATHERED))?,
                shifted: programs.program(gl, &Shader::new(SHIFTED))?,
                to_bytes: programs.program(gl, &Shader::new(TO_BYTES))?,
                through: programs.program(gl, &Shader::new(THROUGH))?,
                programs,
                clocks: Vec::new(),
                stamps: Vec::new(),
                fresh: false,
                limit: gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE),
                begun: 0, again: Again::default(),
            })
        }
    }

    /// Whether the card can do the program's own blur.
    pub(crate) fn blurs(&self) -> bool {
        self.blurs.is_some()
    }

    /// The textures given back where they hold much: nothing has been asked
    /// for a while, and other programs draw with the card too.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl, held: &mut Pictures) {
        unsafe {
            self.again.trim(gl, held);
            self.trim_to(gl, held, KEPT)
        }
    }

    /// All of them given back, and what chains came to before.
    ///
    /// # Safety
    /// As the rest.
    pub(crate) unsafe fn slim(&mut self, gl: &Gl, held: &mut Pictures) {
        unsafe {
            self.again.trim(gl, held);
            self.trim_to(gl, held, 0)
        }
    }

    /// Its textures let go where they take more bytes than `most`.
    unsafe fn trim_to(&mut self, gl: &Gl, held: &mut Pictures, most: usize) {
        let bytes = self.floats.iter().zip(KINDS).chain(self.parts.iter().map(|t| (t, &FLOATS))).map(|(t, kind)| t.bytes(kind)).sum::<usize>() + self.sums[0].bytes(&FLOATS) + self.sums[1].bytes(&HALVES) + self.up.bytes(&UP) + self.down.bytes(&DOWN);
        if bytes <= most {
            return;
        }
        unsafe {
            let parts = self.parts.iter_mut().map(|t| (t, &FLOATS));
            for (t, kind) in self.floats.iter_mut().zip(KINDS).chain(parts).chain(self.sums.iter_mut().zip([&FLOATS, &HALVES])).chain([(&mut self.up, &UP), (&mut self.down, &DOWN)]) {
                t.make(gl, held, kind, (1, 1));
            }
            gl.finish();
        }
    }

    unsafe fn draw(gl: &Gl, r: &Round) {
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(r.src));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(r.original));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(r.into), 0);
            gl.only(r.of.0, r.of.1);
            let (width, height) = r.to.size;
            gl.viewport(r.at.0, r.at.1, width, height);
            let p = r.program;
            gl.use_program(Some(p.program));
            gl.uniform_1_i32(p.src.as_ref(), 0);
            gl.uniform_1_i32(p.original.as_ref(), 1);
            gl.uniform_1_i32(p.halves.as_ref(), i32::from(r.halves));
            gl.uniform_2_f32(p.source_size.as_ref(), r.size.0 as f32, r.size.1 as f32);
            for (place, v) in [(&p.from, r.from.at), (&p.has, r.from.size), (&p.at, r.to.at)] {
                gl.uniform_2_i32(place.as_ref(), v.0, v.1);
            }
            if let Some((u, round, rounds)) = r.uniforms {
                if round == 0 {
                    let mut values = [0f32; 256];
                    let count = u.values.len().min(256);
                    values[..count].copy_from_slice(&u.values[..count]);
                    gl.uniform_1_f32_slice(p.values.as_ref(), &values);
                    gl.uniform_1_i32(p.depth.as_ref(), u.depth);
                    gl.uniform_1_f32(p.seconds.as_ref(), u.seconds);
                    gl.uniform_1_f32(p.frame.as_ref(), u.frame);
                    gl.uniform_1_f32(p.scale.as_ref(), u.scale);
                    gl.uniform_4_f32(p.box_.as_ref(), u.box_[0], u.box_[1], u.box_[2], u.box_[3]);
                }
                gl.uniform_1_i32(p.pass.as_ref(), round);
                gl.uniform_1_i32(p.passes.as_ref(), rounds);
            }
            if r.stretches <= 1 {
                fill(gl, r.to, r.rows);
                return;
            }
            // A stretch of rows at a time, each sent off by itself.
            if !r.rows.is_empty() {
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            gl.enable(glow::SCISSOR_TEST);
            for k in 0..r.stretches {
                let from = (i64::from(height) * i64::from(k) / i64::from(r.stretches)) as i32;
                let to = (i64::from(height) * i64::from(k + 1) / i64::from(r.stretches)) as i32;
                if to > from {
                    fill_rows(gl, r.to, if r.rows.is_empty() { std::slice::from_ref(&r.to) } else { r.rows }, (from, to));
                    gl.flush();
                }
            }
            gl.disable(glow::SCISSOR_TEST);
        }
    }

    /// The program's own blur over the picture in `given`, so large, drawn into
    /// another of the textures from `first` on, which is told -- or, where that is
    /// all, in 8 bits premultiplied into `bytes`: the part `to` of it, and no more
    /// than the rows that are looked at, of what is given and of that.
    #[allow(clippy::too_many_arguments)]
    unsafe fn soften(&mut self, gl: &Gl, held: &mut Pictures, soft: &Soft, (given, given_texture): (usize, glow::Texture), first: usize, ((width, height), to): ((i32, i32), Part), [before_rows, rows]: [&[Part]; 2], bytes: Option<glow::Texture>) -> Result<usize, String> {
        let k = soft.smaller.max(1);
        let less = if k > 1 { ((width / k).max(1), (height / k).max(1)) } else { (width, height) };
        // What of the soft copy is read where it is laid, and of the picture as it is on
        // the way there: as far round that as the boxes still to come go.
        let copy = Part::all(less);
        let seen = match soft.laid {
            _ if k > 1 => copy,
            Laid::Shadow { offset, .. } => {
                let far = |v: f64| (-v).floor().clamp(-1e6, 1e6) as i32;
                Part { at: (to.at.0 + far(offset.0), to.at.1 + far(offset.1)), size: (to.size.0 + 1, to.size.1 + 1) }.within(copy)
            }
            _ => to,
        };
        let before = |across: i32, down: i32| seen.wider((across * soft.half, down * soft.half), copy);
        let halves = first >= HALF;
        let ways = [(soft.across, less.0), (soft.down, less.1)].map(|(wanted, along)| wanted.then(|| drawn_as(soft.half, along, i64::from(less.0) * i64::from(less.1))));
        let summed = ways.iter().flatten().any(|way| !matches!(way, Drawn::AtOnce | Drawn::Boxes(1)));
        // Sums in half floats are as good where another box is to run over what is made of
        // them. (The last reads each pixel, then: not so many as that it would take long.)
        let light = halves && soft.half <= AT_ONCE;
        if summed && self.blurs.as_ref().is_some_and(|b| !b.computes) {
            self.fresh |= unsafe { self.sums[usize::from(light)].room(gl, held, if light { &HALVES } else { &FLOATS }, less.0, less.1, self.limit)? };
        }
        let sums_texture = self.sums[usize::from(light)].texture;
        let blurs = self.blurs.as_ref().ok_or("the card has no blur of its own")?;
        let texture = |k: usize| if k == given { given_texture } else { self.floats[k].texture };
        let mut free = (first..first + 3).filter(|&t| t != given);
        let (mut at, mut other) = (free.next().unwrap_or(first), free.next().unwrap_or(first));
        unsafe {
            let sizes = |p: &Named| {
                gl.use_program(Some(p.program));
                p.int(gl, crate::TO_HALVES, i32::from(halves));
                p.int(gl, "src", 0);
                p.int(gl, "wavyOriginalTexture", 1);
                p.two_ints(gl, "less", less);
            };
            let read = |unit: u32, texture: glow::Texture| {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            };
            // Into it a part of the picture, of which `there` is what is read.
            let into = |p: &Named, texture: glow::Texture, there: Part, part: Part| {
                p.two_ints(gl, "wavyFrom", there.at);
                p.two_ints(gl, "wavyAt", part.at);
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
                gl.only(part.size.0, part.size.1);
                gl.viewport(0, 0, part.size.0, part.size.1);
            };
            // Where the passes begin: the picture itself, straight, or its
            // smaller copy.
            let (mut from, mut there) = (given, copy);
            if k > 1 {
                sizes(&blurs.smaller);
                blurs.smaller.two_ints(gl, "size", (width, height));
                read(0, texture(given));
                into(&blurs.smaller, texture(at), copy, copy);
                fill(gl, copy, &[]);
                from = at;
                std::mem::swap(&mut at, &mut other);
            }
            // Nothing is laid afterwards.
            let bare = k == 1 && soft.laid == Laid::Instead;
            for (down, way) in [false, true].into_iter().zip(ways).filter(|_| !blurs.computes) {
                let (Some(way), Some(at_once)) = (way, &blurs.at_once) else { continue };
                let last = bare && (down || !soft.down);
                // (Across, all that the way down reads.)
                let part = if down || !soft.down { seen } else { before(0, 3) };
                let along = |far: i32| part.wider(if down { (0, far) } else { (far, 0) }, copy);
                // How the last round of an axis leaves what it makes, and the others.
                let left = |p: &Named, last: bool| {
                    let to = bytes.filter(|_| last);
                    p.int(gl, "last", i32::from(last));
                    p.int(gl, "bytes", i32::from(to.is_some()));
                    p.int(gl, crate::TO_HALVES, i32::from(halves && to.is_none()));
                    to
                };
                // The sums that the next round reads, and nothing bound that is drawn into.
                let sum_up = |p: &Named, from: usize, there: Part, sums: Part| {
                    read(1, texture(from));
                    read(0, texture(from));
                    into(p, sums_texture, there, sums);
                    fill(gl, sums, before_rows);
                    p.two_ints(gl, "wavySums", sums.at);
                    read(1, sums_texture);
                };
                let begin = |p: &Named| {
                    sizes(p);
                    p.two_ints(gl, "size", less);
                    p.int(gl, "down", i32::from(down));
                };
                if let Drawn::Boxes(block) = way {
                    let boxes = &blurs.boxes;
                    begin(boxes);
                    boxes.int(gl, "r", soft.half);
                    for still in (0..3).rev() {
                        let (part, last) = (along(still * soft.half), last && still == 0);
                        let block = if light && last { 1 } else { block };
                        boxes.int(gl, "straight", i32::from(from == given));
                        boxes.int(gl, "block", block);
                        if block > 1 {
                            boxes.int(gl, "gather", 1);
                            left(boxes, false);
                            boxes.int(gl, crate::TO_HALVES, if light { 2 } else { 0 });
                            sum_up(boxes, from, there, part.wider(if down { (0, soft.half) } else { (soft.half, 0) }, copy));
                        }
                        boxes.int(gl, "gather", 0);
                        let to = left(boxes, last);
                        read(0, texture(from));
                        into(boxes, to.unwrap_or_else(|| texture(at)), there, part);
                        fill(gl, part, if last { rows } else { before_rows });
                        if last {
                            return Ok(at);
                        }
                        (from, there) = (at, part);
                        std::mem::swap(&mut at, &mut other);
                    }
                    continue;
                }
                begin(at_once);
                let ways_of = |name: &str, half: i32| gl.uniform_1_f32_slice(at_once.at.get(name), &three_boxes(half));
                at_once.int(gl, "straight", i32::from(from == given));
                at_once.int(gl, "apart", 0);
                if let Drawn::Apart(apart) = way {
                    let narrow = (apart - 1) / 2;
                    at_once.int(gl, "r", narrow);
                    ways_of("weights", narrow);
                    left(at_once, false);
                    at_once.int(gl, crate::TO_HALVES, if light { 2 } else { 0 });
                    sum_up(at_once, from, there, along(3 * (soft.half - narrow)));
                    at_once.int(gl, "apart", apart);
                    ways_of("beside", ((2 * soft.half + 1) / apart - 1) / 2);
                }
                at_once.int(gl, "r", soft.half);
                ways_of("weights", soft.half);
                let to = left(at_once, last);
                read(0, texture(from));
                into(at_once, to.unwrap_or_else(|| texture(at)), there, part);
                fill(gl, part, if last { rows } else { before_rows });
                if last {
                    return Ok(at);
                }
                (from, there) = (at, part);
                std::mem::swap(&mut at, &mut other);
            }
            if blurs.computes {
                // The attachment let go: the passes write past it.
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, None, 0);
                sizes(&blurs.boxes);
                let set = |name: &str, v: i32| blurs.boxes.int(gl, name, v);
                blurs.boxes.two_ints(gl, "size", less);
                let stretch = (2 * soft.half + 1).clamp(128, 1024);
                set("r", soft.half);
                set("stretch", stretch);
                // What is computed goes into its texture past the order things are
                // drawn in: it is to wait for all that was drawn before it -- the
                // picture it reads, and whoever still reads what lies where it
                // writes, another layer's perhaps --, and what comes after for it.
                let in_turn = || gl.memory_barrier(glow::SHADER_IMAGE_ACCESS_BARRIER_BIT | glow::TEXTURE_FETCH_BARRIER_BIT | glow::TEXTURE_UPDATE_BARRIER_BIT | glow::FRAMEBUFFER_BARRIER_BIT);
                in_turn();
                for (_, down, along, lines) in [(soft.across, 0, less.0, less.1), (soft.down, 1, less.1, less.0)].into_iter().filter(|w| w.0) {
                    set("down", down);
                    let groups = (i64::from(lines) * i64::from((along + stretch - 1) / stretch) + 63) / 64;
                    for _ in 0..3 {
                        set("straight", i32::from(from == given));
                        read(0, texture(from));
                        gl.bind_image_texture(0, Some(texture(at)), 0, false, 0, glow::WRITE_ONLY, glow::RGBA32F);
                        gl.dispatch_compute(groups as u32, 1, 1);
                        in_turn();
                        from = at;
                        std::mem::swap(&mut at, &mut other);
                    }
                }
                gl.bind_image_texture(0, None, 0, false, 0, glow::WRITE_ONLY, glow::RGBA32F);
            }
            // And laid: `at` is the one of the two its last pass did not write.
            sizes(&blurs.lay);
            let place = |name: &str| blurs.lay.at.get(name);
            blurs.lay.two_ints(gl, "size", (width, height));
            let laid = match soft.laid {
                Laid::Instead => 0,
                Laid::Behind => 1,
                Laid::Shadow { color, offset, alone } => {
                    // Where a pixel reads: so many whole pixels off, and so far
                    // between that one and the next.
                    let (x, y) = (-offset.0, -offset.1);
                    let far = |v: f64| v.floor().clamp(-1e6, 1e6);
                    gl.uniform_4_f32(place("tint"), color[0], color[1], color[2], color[3]);
                    gl.uniform_2_i32(place("off"), far(x) as i32, far(y) as i32);
                    gl.uniform_2_f32(place("between"), (x - x.floor()) as f32, (y - y.floor()) as f32);
                    if alone { 3 } else { 2 }
                }
            };
            gl.uniform_1_i32(place("laid"), laid);
            gl.uniform_1_i32(place("bytes"), i32::from(bytes.is_some()));
            blurs.lay.int(gl, crate::TO_HALVES, i32::from(halves && bytes.is_none()));
            read(0, texture(from));
            read(1, texture(given));
            into(&blurs.lay, bytes.unwrap_or_else(|| texture(at)), there, to);
            fill(gl, to, rows);
        }
        Ok(at)
    }

    /// The steps asked for over a picture, and where what comes out goes: what
    /// it is told by, and what it comes down in where it does.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn begin(&mut self, gl: &Gl, held: &mut Pictures, packs: &mut Packs, (source, mark): (&Source, Option<Mark>), width: i32, height: i32, steps: &[Step], into: &Into) -> Result<(Ran, Option<Pack>), String> {
        let began = Instant::now();
        self.fresh = false;
        self.begun = self.begun.wrapping_add(1);
        held.next();
        let known: Option<Vec<f64>> = steps.iter().map(|s| s.expected).collect();
        let known = known.filter(|_| !self.begun.is_multiple_of(TIMED)).unwrap_or_default();
        let mut ran = Ran { clocks: Vec::new(), stamps: Vec::new(), sending: 0.0, fresh: false, known, done: 0 };
        unsafe {
            let made = self.asked(gl, held, packs, (source, mark), (width, height), steps, into, &mut ran);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            held.fresh |= self.fresh;
            match made {
                Ok(pack) => {
                    self.trim_to(gl, held, if held.tight() { KEPT } else { KEPT_BUSY });
                    ran.sending = began.elapsed().as_secs_f64() * 1000.0;
                    ran.fresh = self.fresh;
                    Ok((ran, pack))
                }
                Err(why) => {
                    self.clocks.append(&mut ran.clocks);
                    self.stamps.append(&mut ran.stamps);
                    if self.fresh {
                        self.forget();
                    }
                    Err(why)
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn asked(&mut self, gl: &Gl, held: &mut Pictures, packs: &mut Packs, (source, mark): (&Source, Option<Mark>), (width, height): (i32, i32), steps: &[Step], into: &Into, ran: &mut Ran) -> Result<Option<Pack>, String> {
        unsafe {
            let timed = ran.known.is_empty();
            for (from, to, many) in [(&mut self.clocks, &mut ran.clocks, steps.len()), (&mut self.stamps, &mut ran.stamps, 2)] {
                while timed && to.len() < many {
                    to.push(match from.pop() {
                        Some(clock) => clock,
                        None => gl.create_query()?,
                    });
                }
            }
            if let Some(&begins) = ran.stamps.first() {
                gl.query_counter(begins, glow::TIMESTAMP);
            }
            // (What it goes to had first, for the last step to be drawn there.)
            let last = made_of(steps, (width, height)).last().copied().unwrap_or(Part::all((width, height)));
            let to = match into {
                Into::Bytes => {
                    self.fresh |= self.down.room(gl, held, &DOWN, last.size.0, last.size.1, self.limit)?;
                    Some(self.down.texture)
                }
                Into::Floats => None,
                Into::Still(_) => Some(held.texture(gl, last.size)?),
            };
            let made = match self.steps(gl, held, (source, mark), width, height, steps, to, ran) {
                Ok(made) => made,
                Err(why) => {
                    if let (Into::Still(_), Some(to)) = (into, to) {
                        held.unused(gl, to, last.size);
                    }
                    return Err(why);
                }
            };
            if let (Some(texture), Some(into)) = (made, to) {
                Self::draw(gl, &Round { program: &self.to_bytes, src: texture, original: texture, into, uniforms: None, size: (width, height), from: last, to: last, rows: rows_of(steps, steps.len()), at: (0, 0), of: last.size, stretches: 1, halves: false });
            }
            let pack = match into {
                Into::Bytes => {
                    Some(packs.ask(gl, last.size, false)?)
                }
                Into::Floats => {
                    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, made, 0);
                    Some(packs.ask(gl, last.size, true)?)
                }
                Into::Still(still) => {
                    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, None, 0);
                    held.made(still, to.ok_or("no texture")?);
                    None
                }
            };
            if let Some(&ends) = ran.stamps.get(1) {
                gl.query_counter(ends, glow::TIMESTAMP);
            }
            Ok(pack)
        }
    }

    /// What a chain that has been drawn took.
    pub(crate) unsafe fn took(&mut self, gl: &Gl, mut ran: Ran) -> Took {
        if ran.stamps.len() < 2 {
            // (Told as it was thought to be: nothing is learnt from that.)
            return Took { whole: ran.known.iter().sum(), steps: ran.known, fresh: true };
        }
        let took = |(k, &c): (usize, &glow::Query)| if k < ran.done { f64::NAN } else { f64::from(unsafe { gl.get_query_parameter_u32(c, glow::QUERY_RESULT) }) / 1e6 };
        let steps = ran.clocks.iter().enumerate().map(took).collect();
        let at = |k: usize| unsafe { gl.get_query_parameter_u64(ran.stamps[k], glow::QUERY_RESULT) };
        let drawing = at(1).saturating_sub(at(0)) as f64 / 1e6;
        self.clocks.append(&mut ran.clocks);
        self.stamps.append(&mut ran.stamps);
        Took { whole: ran.sending + drawing, steps, fresh: ran.fresh }
    }

    /// Its textures not counted on: the card may have had no room for them.
    pub(crate) fn forget(&mut self) {
        for t in self.floats.iter_mut().chain(&mut self.parts).chain(&mut self.sums).chain([&mut self.up, &mut self.down]) {
            t.size = (0, 0);
        }
        self.again.forget();
    }

    /// The picture taken up, and every step drawn: which texture holds what
    /// came out, in floats -- none where it is in `bytes` already, 8 bits
    /// premultiplied.
    #[allow(clippy::too_many_arguments)]
    unsafe fn steps(&mut self, gl: &Gl, held: &mut Pictures, (source, mark): (&Source, Option<Mark>), width: i32, height: i32, steps: &[Step], bytes: Option<glow::Texture>, ran: &mut Ran) -> Result<Option<glow::Texture>, String> {
        let limit = self.limit;
        if width > limit || height > limit {
            return Err(format!("larger than the card takes ({limit} pixels a side)"));
        }
        unsafe {
            let mut programs = Vec::with_capacity(steps.len());
            for step in steps {
                programs.push(match &step.work {
                    Work::Shader { uniforms, .. } if uniforms.values.len() > 256 => return Err("more than 256 values".into()),
                    Work::Shader { shader, .. } => Some(self.programs.program(gl, shader)?),
                    Work::Soft(_) => None,
                });
            }
            // What step `k` is given, and what the last leaves: halves, from 8
            // bits to 8 bits, where that does for whoever reads it and whoever
            // draws it can. (A blur that is computed writes whole floats.)
            let eight = bytes.is_some() && !matches!(source, Source::Given(Picture::Floats(_)));
            let computes = self.blurs.as_ref().is_some_and(|b| b.computes);
            let draws = |k: usize| programs[k].as_ref().map_or(!computes, |p| p.halves.is_some());
            let does = |k: usize| steps.get(k).map_or_else(|| steps.last().is_none_or(|s| !s.exact), |s| s.halves);
            let halves = |k: usize| eight && does(k) && (k == 0 || draws(k - 1));
            // Where another chain came to the same before, on from there.
            let mut marks = Vec::new();
            if let Some(mut mark) = mark {
                mark ^= Mark::from(eight);
                for (k, (step, program)) in steps.iter().zip(&programs).enumerate() {
                    mark = again::after(mark, step, program.as_ref());
                    marks.push(mark ^ Mark::from(halves(k + 1)));
                }
            }
            // What of each picture is made: of one that is there or is to be kept all of it,
            // for the next chain to be run on from may see another part. (What the last
            // makes of a part is that alone, and kept by whoever asked for it.)
            let mut boxes = made_of(steps, (width, height));
            let all = Part::all((width, height));
            let in_part = boxes[steps.len()] != all || !rows_of(steps, steps.len()).is_empty();
            if in_part {
                marks.pop();
            }
            let found = self.again.found(&marks);
            let done = found.map_or(0, |(done, _)| done);
            // (Nor all of what a part would do for where that is soon made again, or there
            // is no room to keep it.)
            let long = |k: usize| steps[done..k].iter().map(|s| s.expected.unwrap_or(f64::MAX)).sum::<f64>() >= WORTH_ALL;
            let whole_to = |k: usize| (0..=k).all(|k| boxes[k] == all && rows_of(steps, k).is_empty());
            let worth = self.again.worth(&marks, done).filter(|&k| whole_to(k) || long(k) && again::takes(held, (width, height), halves(k)));
            ran.done = done;
            let kept = (found.is_some() || worth.is_some()).then_some(done.max(worth.unwrap_or(0)));
            if let Some(kept) = kept {
                boxes[..=kept].fill(all);
            }
            let rows = |k: usize| if kept.is_some_and(|kept| k <= kept) { &[] } else { rows_of(steps, k) };
            // (The largest of them, for the textures they go into.)
            let most = boxes[done..].iter().fold((1, 1), |most, part| (part.size.0.max(most.0), part.size.1.max(most.1)));
            let given = match source {
                Source::Still { still, .. } if found.is_none() => Some(held.keep(gl, still, &mut 0)?),
                _ => None,
            };
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.active_texture(glow::TEXTURE0);
            // (One over a part of it has textures of its own in between.)
            let several = |step: &Step| matches!(step.work, Work::Shader { rounds, part: None, .. } if rounds > 1 || step.through < 1.0);
            let used = |half: bool| (found.is_none() && halves(0) == half) || (done..steps.len()).any(|k| halves(k + 1) == half || (several(&steps[k]) && (eight && steps[k].halves && draws(k)) == half));
            for (half, some) in self.floats.chunks_mut(HALF).enumerate() {
                for t in some.iter_mut().filter(|_| used(half == 1)) {
                    self.fresh |= t.room(gl, held, KINDS[half * HALF], most.0, most.1, limit)?;
                }
            }
            for part in steps[done..].iter().filter_map(|s| s.work.part()) {
                for t in &mut self.parts {
                    self.fresh |= t.room(gl, held, &FLOATS, part.size.0, part.size.1, limit)?;
                }
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            for off in [glow::BLEND, glow::DEPTH_TEST, glow::SCISSOR_TEST, glow::DITHER, glow::FRAMEBUFFER_SRGB] {
                gl.disable(off);
            }
            gl.bind_vertex_array(Some(self.vao));
            let (floats, parts) = (self.floats.each_ref().map(|t| t.texture), self.parts.each_ref().map(|t| t.texture));
            let texture = |k: usize| match k {
                KEPT_BEFORE => found.map_or(floats[0], |(_, texture)| texture),
                PARTS.. => parts[k - PARTS],
                _ => floats[k],
            };
            let kind = |half: bool| if half { HALF } else { 0 };
            let first = kind(halves(0));
            let (gathered, placed, shifted, to_floats, through) = (self.gathered, self.placed, self.shifted, self.to_floats, self.through);
            // A part of the picture, all that is there of it, drawn into a texture.
            let whole = |program, src, original, into: usize, part: Part| Round { program, src, original, into: texture(into), uniforms: None, size: (width, height), from: part, to: part, rows: &[], at: (0, 0), of: part.size, stretches: 1, halves: (HALF..KEPT_BEFORE).contains(&into) };

            // Up, as straight floats in the first texture.
            let (began, (wide, high)) = (boxes[done], boxes[done].size);
            match source {
                _ if found.is_some() => {}
                Source::Still { still, at, less } => {
                    let Some(from) = given else { return Err("no picture".into()) };
                    let at = [at.0 - began.at.0 * less.max(&1), at.1 - began.at.1 * less.max(&1)].map(|v| v as f32);
                    let place = Uniforms { values: vec![at[0], at[1], still.width() as f32, still.height() as f32, *less as f32], ..Default::default() };
                    let program = if *less > 1 { &gathered } else { &placed };
                    Self::draw(gl, &Round { uniforms: Some((&place, 0, 1)), rows: rows(done), ..whole(program, from, from, first, began) });
                }
                // (One that is given is as large as is made something of.)
                Source::Given(Picture::Bytes(pixels)) => {
                    self.fresh |= self.up.room(gl, held, &UP, wide, high, limit)?;
                    self.up.fill(gl, held, &UP, wide, high, pixels);
                    Self::draw(gl, &Round { rows: rows(done), ..whole(&to_floats, self.up.texture, self.up.texture, first, began) });
                }
                Source::Given(Picture::Floats(pixels)) => {
                    let raw = std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), std::mem::size_of_val(pixels.as_slice()));
                    self.floats[0].fill(gl, held, &FLOATS, wide, high, raw);
                }
            }

            // The steps: each reads what the one before left as the picture it
            // was given, which stays until its last round is drawn.
            let mut at = if found.is_some() { KEPT_BEFORE } else { first };
            let mut there = false;
            for (k, (step, program)) in steps.iter().zip(&programs).enumerate().skip(done) {
                let clock = ran.clocks.get(k);
                if let Some(&clock) = clock {
                    gl.begin_query(glow::TIME_ELAPSED, clock);
                }
                let (before, left) = (at, halves(k + 1));
                // Run over a part of it, that is cut out, into textures of its own.
                let part = step.work.part();
                // How large the picture is to it, what of it is there, and what of it is made.
                let (size, from, to) = part.map_or(((width, height), boxes[k], boxes[k + 1]), |part| (part.size, Part::all(part.size), Part::all(part.size)));
                let shift = |x: i32, y: i32| Uniforms { values: vec![x as f32, y as f32], ..Default::default() };
                if let Some(part) = part {
                    at = PARTS;
                    let corner = shift(part.at.0, part.at.1);
                    Self::draw(gl, &Round { uniforms: Some((&corner, 0, 1)), ..whole(&shifted, texture(before), texture(before), at, from) });
                }
                let given = at;
                // Another of so many floats than what it was given and what it reads.
                let next = |last: usize, half: bool| {
                    let from = if part.is_some() { PARTS } else { kind(half) };
                    (from..from + HALF).find(|&t| t != given && t != last).unwrap_or(0)
                };
                let within = eight && step.halves && draws(k);
                match &step.work {
                    Work::Shader { uniforms, rounds, .. } => {
                        let program = program.as_ref().ok_or("no program")?;
                        let megapixels = f64::from(from.size.0) * f64::from(from.size.1) / 1e6;
                        let stretches = step.expected.map_or(megapixels / UNKNOWN, |ms| ms / f64::from(*rounds) / AT_A_STRETCH).ceil().clamp(1.0, 64.0) as i32;
                        for round in 0..*rounds {
                            // (What its rounds hand to one another is as much as all of
                            // them together read.)
                            let last = round + 1 == *rounds;
                            let into = next(at, if last && step.through >= 1.0 { left } else { within });
                            let uniforms = Some((uniforms, round, *rounds));
                            let (to, rows) = if last { (to, rows(k + 1)) } else { (from, rows(k)) };
                            let rows = if part.is_some() { &[] } else { rows };
                            Self::draw(gl, &Round { uniforms, stretches, size, from, to, rows, of: to.size, ..whole(program, texture(at), texture(given), into, from) });
                            at = into;
                        }
                    }
                    Work::Soft(soft) => match {
                        let bytes = bytes.filter(|_| k + 1 == steps.len() && step.through >= 1.0 && worth != Some(k + 1));
                        there = bytes.is_some();
                        // (To it what there is of the picture is all of one.)
                        let here = |part: &Part| Part { at: (part.at.0 - from.at.0, part.at.1 - from.at.1), size: part.size };
                        let looked = |k: usize| if part.is_some() { Vec::new() } else { rows(k).iter().map(here).collect() };
                        let (before, after): (Vec<Part>, Vec<Part>) = (looked(k), looked(k + 1));
                        self.soften(gl, held, soft, (given, texture(given)), kind(left), (from.size, here(&to)), [&before, &after], bytes)
                    } {
                        Ok(into) => at = into,
                        Err(why) => {
                            if clock.is_some() {
                                gl.end_query(glow::TIME_ELAPSED);
                            }
                            return Err(why);
                        }
                    },
                }
                if step.through < 1.0 {
                    let into = next(at, left);
                    let much = Uniforms { values: vec![step.through], ..Default::default() };
                    Self::draw(gl, &Round { uniforms: Some((&much, 0, 1)), ..whole(&through, texture(at), texture(given), into, to) });
                    at = into;
                }
                if let Some(part) = part {
                    // Put back in its place: in what it was cut out of, or, where that
                    // is kept or of other floats than are wanted now, in a copy of it.
                    let mut into = before;
                    if before == KEPT_BEFORE || halves(k) != left {
                        into = (kind(left)..kind(left) + HALF).find(|&t| t != before).unwrap_or(0);
                        let as_it_is = shift(0, 0);
                        let copy = whole(&shifted, texture(before), texture(before), into, all);
                        Self::draw(gl, &Round { uniforms: Some((&as_it_is, 0, 1)), halves: left && !halves(k), ..copy });
                    }
                    let corner = shift(-part.at.0, -part.at.1);
                    Self::draw(gl, &Round { uniforms: Some((&corner, 0, 1)), at: part.at, of: (width, height), ..whole(&shifted, texture(at), texture(at), into, Part::all(part.size)) });
                    at = into;
                }
                if clock.is_some() {
                    gl.end_query(glow::TIME_ELAPSED);
                }
                if worth == Some(k + 1) {
                    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture(at)), 0);
                    self.again.keep(gl, held, marks[k], (width, height), left);
                }
            }
            Ok((!there).then(|| texture(at)))
        }
    }
}
