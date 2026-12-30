# Effects for Wavy-Flo, and what the program does for them

An effect says what a picture becomes. Keeping it quick in the viewer is the
program's work: nothing below has to be written into an effect.

## Three ways to write one

| | File | For |
|---|---|---|
| Text | `.wfxs` in `effects/` | A description and a GLSL function. Edit it in the program (Effects & Presets > New Effect), read again as it is saved. Runs on the graphics card, and compiled on every core where there is none. |
| Pack | `.wfx`, a library exporting `wfxEffectCount` and `wfxEffectAt` (`wavy_sdk`) | Several effects, code of your own, sound, other layers, other frames. |
| OpenFX | `.ofx.bundle` | Plug-ins made for other programs. |

`effects/soft-bloom.wfxs` is a text effect in full; `rust/samples/` holds
packs. A new control needs a line in the description and nothing else. With it
come:

- its row in the panel and, under the effect's own heading, in the Timeline;
- keyframes for every kind there is -- numbers, switches, choices, points and
  colours (a colour's four channels are keyed together);
- expressions, with `value` the whole of a point or colour, and the pick whip
  onto it: `effect("Name")("id")`;
- for a 2D point, a handle in the viewer while the effect is picked. Points
  called `start` and `end`, `from` and `to`, the four corners `upperLeft`,
  `upperRight`, `lowerRight`, `lowerLeft`, or a grid `a1` to `d4` are joined by
  lines;
- undo, presets, copy and paste, templates.

Every effect also has **Compositing Options > Effect Opacity**, whoever made
it: do not add an opacity or "mix with original" of your own.

## What the program does for every effect

- **It is run only when it must be.** Its picture is kept by what it was made
  from -- the picture it was given, its values, the moment if it moves with
  time -- and used again until one of those changes. Moving the layer, or
  changing an effect after it, does not run it.
- **A slider runs it and what comes after it**, never the effects before it.
- **The viewer never waits for it.** While a layer is dragged or a value
  changed, each step is on screen at once, at full resolution, with the last
  picture there is where the new one is not ready; the exact one is made behind
  it and takes its place, and it is what stays when the mouse is let go.
  Rendering always uses exact pictures.
- **Other layers and other frames it asks for are followed.** An echo, a matte
  or a displacement map is kept as well, until a picture it was shown changes.
- **One picture is made once**, whoever wants it: the viewer, the pre-render
  and motion blur's samples share them.
- **It is given only the part that shows** of a layer far larger than the
  frame, and as much round that as it says it reads (3 below). One that does not
  say is given all of the layer: always right, and slower. The same of what lies
  beneath an Effect Layer over a part of the frame: that part, and as much round
  it as it reads, or all of the frame. (The box it is told is the part.) One that
  takes all of its layer has that part for its layer, and nothing round it unless
  it says so (4 below).
- **It makes no more of its picture than is looked at.** A
  floor in perspective lies askew in a picture many times as large as what shows
  of it. The squares of it that show at any moment of the frame are marked,
  sixteen pixels a side, and it is gone back from the last effect to the first
  that moves: what each must make is what the one after it reads. On the
  processor a text effect is run so by itself, and so is one that works pixel by
  pixel; a pack's other `process()` says that it can be ("No more than is asked
  for", below). On the graphics card every shader is drawn so, for the box that
  those squares lie in.
- **Shaders one after another go to the graphics card together** ("Use GPU as
  well"): the picture up once, every one of them drawn there, down once. Each
  is timed both ways as it is used, and goes the way that is quicker for the
  picture at hand.
- **It is stopped from getting in the way**: what is no longer wanted is given
  up between effects, and runs behind the frame being dragged.
- **Without a graphics card, a text effect becomes the processor's own
  instructions**: four pixels at a time on Apple's processors, eight on Intel's
  and AMD's that know AVX2. A blur or a glow written as a loop over the
  neighbours in the row or the column has the middle of each row drawn by a
  program of its own, which works out what a neighbour gives once and not for
  every pixel that reads it.
- **A pack's loops are made twice**, for any PC and for one with AVX2, and the
  processor at hand takes the one it can run (`for_rows`, `each_row` and
  `stretch` of `wavy_sdk`). Mark the loop you hand over, and every function it
  calls for each pixel, `#[inline(always)]`: what is not marked is made once,
  the slow way. See "A pack's own loops".
- **A pack's working memory is the program's** (`export_effects!`): what an
  effect gives back is handed to the next, still in the processor's cache.
  Leave the exporting to that macro (`export_effects!(from table())` where the
  list is made by a function): a pack that writes the functions itself asks the
  system for every picture it works in, 8 ms each at full HD on Windows.

OpenFX plug-ins are kept and followed in the same way.

## What it must keep to

1. **The same values give the same picture.** Draw from the values, the
   picture, `wavyFrame`/`wavySeconds` and a seed -- not from chance, a clock, or
   what was drawn the last time. Frames are drawn in any order, several at once.
2. **Say when it moves with time**: `"movesAlone": true` (`WFX_MOVES_ALONE`),
   and `"varies"` where that depends on the values (a speed of 0 holds still).
   One that does not say so is kept for every frame.
3. **Say how far it draws past the layer**: `"reach"`, in layer units
   (`param_radius * 1.5`; `reach` in a pack is given the scale). Too small cuts
   it off, much too large makes every picture bigger. The room is held while a
   slider moves, so it need not be rounded.
   **And how far off it takes a pixel from**: `"reads"`, in layer units too
   (`reads` in a pack, `reads_like!(blur_reach)` where the two are the same). A
   twirl draws nothing past the layer and reads across half of it. `WAVY_ALL`
   (`reads_all`) where that may be anywhere. What it reads of its own drawing
   counts as well: a shadow that is cast and then blurred reads as far as the
   blur does. Too small, and a layer far larger than the frame comes out wrong
   near the frame's edges, and what lies beneath a small Effect Layer near its
   own; the check finds it.
4. **Say `"wholeLayer": true`** (`WFX_WHOLE_LAYER`) when a pixel depends on the
   whole layer (its average, its bounds): it is then never given a part of it.
   With `"reads": "0"` besides it is given the layer's box alone; without, the
   clear room round the box too.
   **On an Effect Layer over a part of the frame** its layer is the part that one
   covers, and what the effects there draw round it, or read of what it makes. That
   is right for one that works on what is in the picture, or cuts it into pieces.
   One that draws **along its layer's edges**, within them -- a shadow or a glow
   inside, a bevel, a ragged rim -- would draw along the edges of all that, out where
   nothing shows: it says `"alongEdges": true` (`along_edges()` in a pack), and is
   given that part and what it draws round it itself, whatever else is on the layer.
   (A pack is handed that where it lies in a larger picture, its rows `stride` bytes
   apart, which is more than they take: `Pixels` minds that, and the check looks.)
   One that takes pixels **from elsewhere** -- a mirror, a spin, a corner pin -- would
   find nothing past that part, and leave holes: it says `"readsBeneath"`
   (`reads_beneath` in a pack), how far past the picture it is to make it takes
   pixels from, in layer units, and is given that much of what lies beneath.
   `WAVY_ALL` for anywhere: right, and slower. The picture it is to make is its box
   and `wavyBox.xy` more on every side, as an effect after it may read round the box.
   In a pack `wavy_sdk::past_the_picture` works it out from where each place is taken
   from. (Both are asked on Effect Layers alone: on any other layer nothing changes
   by them. The check says when an effect draws as if it were one of the first kind.)
5. **Say `"inert"`** when the values leave the picture as it is: it is skipped.
6. **Say what it asks for**, in a pack: `WFX_SEES_LAYERS` for
   `layer_picture`, `WFX_SEES_TIMES` for `layer_picture_at`, `WFX_HEARS_SOUND`
   for `sound`. Ask through those and it is followed; read a file or another
   layer by a way of your own and it is not.
7. **Lay a pattern out from the layer's box** -- `wavyBox`, the context's
   `box_x` to `box_height` -- and not from `coord` or `size` alone: those are the
   picture's it is given, which holds more or less of the layer as it moves. A
   ramp is `(coord.x - wavyBox.x) / wavyBox.z`, not `coord.x / size.x`.

Worth having, not needed: `"perPixel": true` where a pixel depends on itself
alone (a text effect is looked at and told by itself), `scale` honoured for
anything measured in pixels, and `parallel_for` in a pack's `process()`. A
pack's effect with a `process()` and a shader says `WFX_CARD` where the two draw
the same picture at every setting: without it only `process()` is run.
`"halves": true` (`WFX_HALVES`) where the shader only moves, mixes or blurs
colours, its passes too: the card then works in half floats, in about a third
less time. Not for one that cuts by a threshold or counts levels, nor where a
pass hands on places or distances. `"anySize": true` where it looks the same
however large the picture is that it is run over ("No finer than its blur" below).
`"clearBeyond": true` (`WFX_CLEAR_BEYOND`)
where it draws and reads far, as long rays do, and takes what lies past the
picture's edges for clear wherever those are, as `wavySample` does: a layer far
larger than the frame is then made without the clear room round it, which may be
many times the layer. Not for one that minds where the picture ends: that counts
the pixels it blurs over, or holds the last of them (`wavySampleEdge`).
And `wavyFour(p, a, b, c, d)` where a shader mixes four neighbours itself, many times
a pixel (a blur along a line or round a point): the pixel `p`, the one right of it, the
one below it and the one right of that, each as `wavyPixel` has it. Whether they lie in
the picture is asked once and not four times, which spares such an effect a quarter of
its time on the card. `wavySample` goes by it already. (New after 0.56: before that the
card does not know it, and the effect's `process()` is run.)

**One that draws by itself**, whatever the picture it is given -- a bird, a shape,
a pattern of holes --, may tell a shadow what it needs: how much of each pixel it
covers, and nothing of its colours. In a pack `.covering(ready, covers, release)`:
`ready` makes of the values whatever each part of that is drawn from (null at
settings at which it goes by the picture after all, and is drawn in full), `covers`
writes some rows of it, one number a pixel, the same as the alpha `process()`
leaves there, where `raster_place` says; several threads ask at once. A layer that
throws a shadow in 3D is drawn so at every moment the shutter is open, at a tenth
of the work of as many pictures: with a bird that takes up the whole frame, 60
frames a second where there were 26. The check holds the two against each other.

And where all that it leaves lies, `.lying(lies)`: four numbers, the left, top, right
and bottom in the picture's pixels. Its layer's picture is then made no larger than
that box, and not as large as the layer with all the room its `reach` asks for: a
bird on a layer as large as the frame, or one of a thousand of a Repeater, each with
room for every way its wings beat. `LIES_BY_ITSELF` where it draws the same whatever
picture it is given, `LIES_AS_CUT` where each pixel is made from that same pixel of
the picture and from no other, `LIES_ANYWHERE` where neither is so (laid over its
layer, it is as large as that). A box too large costs time; one too small cuts the
drawing, which the check finds.

And what it draws, `.drawing(draws)`: its outlines, and what they are painted with --
one colour going into another, how soft the edges are at the one end and at the other, a
faint shade round it. `draws` hands each closed outline to `drawing.outline` (straight
from corner to corner, either way round; `cuts` 1 for a hole), fills in the rest of
`Drawing`, and answers 1; or 0 at settings at which that is not all there is of it, and
it is drawn as ever. The program then carries the outlines to where the layer is seen at
every moment the shutter is open, draws all of those moments at once -- on the graphics
card, where that is the quicker way -- and softens them once: not sixteen pictures of a
bird that flies past the camera, but one, in the frame's own pixels and so as crisp as
it was told however it lies. It does that for a layer in depth, for a flat one that
moves while what it shows does too, and for copies of a Repeater that are seen large: on
a Mac mini M4 a field of 1,575 birds beating their wings, each a little later than the
last, plays at 60 frames a second where it did at 31. (One with a matte, or in a blend
mode that goes by what lies beneath at each moment, such as Darken, is drawn through its
picture as ever.) A curve is told as straight pieces, so many that none is seen at the
`scale` it is asked for. It may be asked twice for a frame, the first time only for
whether it tells. The check holds what is told against what `process()` draws.

## A pack's own loops

A processor works out four or eight numbers in the time of one, if the loop lets
it. What the shipped packs do, some of them three to seven times quicker for it:

    use wavy_sdk::{each_row, quick, noise::{run, Run, RUN}};

    each_row(pixels, width, height, &context, #[inline(always)] |y, row| {
        // for each run of 32 pixels: the numbers first, a small loop for each step ...
        let angle: Run = run(|i| quick::atan2_f32(dy, dx[i]));
        // ... then the picture is read, then the colours are worked out.
    });

- **Several small loops over a run rather than one long one over the pixels.** The
  compiler gives up on a long one, and then does all of it pixel by pixel.
- **No branches in them.** `if a { x } else { y }` between two numbers already
  worked out is none; a `return`, a `continue`, a `match` or a look into a table is.
  Look into tables in a loop of its own.
- **`quick::sin_cos`, `exp`, `ln`, `pow`, `atan2`** (and `_f32` of each) in place of
  the library's, which are calls, one at a time. They give the same on every system.
- **`noise::Corners`** for smooth noise: 32 places at once.
- **What waits for its last step, several side by side.** A running sum, or a point
  followed until it runs off, is not made quicker by any run: each step needs the one
  before. Two lines, four planes or eight points at once wait together.
- **Nothing where nothing shows.** Ask of a whole run first whether any pixel of it
  holds anything, or whether what you draw comes near it.
- **`noise::whole`, not `as i32`; `wavy_sdk::max` and `min`, not `f32::max`**: the
  others mind what is no number, one at a time.
- **`stretch(pixels, #[inline(always)] |pixels| ...)`** in an effect's `span`.

An effect that is quick already gains nothing by it: one line for each pixel, over
the pixels as they lie, is best left alone.

### No more than is asked for

A pack's effect that reads round its pixels says `.in_parts()` (`WFX_IN_PARTS`), and
goes by the squares it is told of, sixteen pixels a side:

- `context.wanted()`: those of what it makes that anybody looks at. `each_run` is
  `each_row` with only these: `|y, x, pixels|`, a stretch of row `y` from column `x` on.
- `context.given()`: those of the picture it is given that hold anything. A copy it
  makes of that needs no more (`runs(given, y, width)`); past them the memory is as it
  was left. One that takes several rounds makes these in every round but the last.
- **None of either: all of it.** That is so for most layers, and costs nothing.

What it reads it says as ever, by `reads` -- or, where it reads far but always in one
place for one place, by `.reading_where(...)`: told the box of a square it makes, it
gives the box that is made from. A twirl turns a square about its middle by so much
here and by less further out:

    unsafe extern "C" fn twirl_reads_where(v: *const f32, n: i32, context: *const Context, made: *const f64, from: *mut f64) -> i32 {
        // ... the middle and the least and the most it turns a pixel of this square, then:
        *from.cast::<[f64; 4]>() = wavy_sdk::turned(wavy_sdk::part_made(made), middle, (least, most));
        1
    }

An effect that says neither is given all of the picture and makes all of it, and so
does every one before it.

**The graphics card** draws an effect's shader for no more than shows, too, and out of
no more than that is made from, whether `process()` can do that or not: `reads` or
`.reading_where(...)` tells how much that is. `coord`, `size` and `wavyPixel` stay the
whole picture's all the while. A shader of several rounds says `.rounds_in_parts()`
(`WFX_ROUNDS_IN_PARTS`) besides, when all of them together read no further round a pixel
than that, and none leaves anything for the next at a place of its own -- a table in the
picture's corner, a sum that runs along a whole row. Without it every round but the last
is drawn over the whole picture: right, and slower. (A text effect's `"reads"` counts
what its passes read of one another already.) The check holds a part against the same of
the whole there as well.

### No finer than its blur

A layer whose effects end in its own Gaussian Blur need not be drawn finer than that
leaves it. The program then draws it smaller, the effects before the blur and all --
at a blur of 30, in a sixth of the pixels -- and lays it as large as ever. It does so only
where each of those effects says it looks the same at any size:

- `.at_any_size()` (a text effect: `"anySize": true`): all it draws is measured on the
  layer, by `scale` and `wavyBox`, and nothing goes by the picture's own pixels. A grain,
  a dither and a mosaic of them do; so does a threshold, whose edge falls between two rows
  of pixels and so elsewhere where those are larger.
- `.at_any_size_inside()`: so, but along the picture's edges: it fills the picture to
  them, or pushes what it holds past them. The layer is then drawn as ever while an edge
  of it shows.
- `.at_any_size_where(at)`: `at` is given the values and answers `WFX_ALIKE`,
  `WFX_ALIKE_INSIDE` or 0.

One that says nothing is drawn as finely as ever, and all before it in the layer. To see
whether yours may say it, put a Gaussian Blur of 30 to 90 after it and look at the layer
with the word and without: the two should be apart by no more than a few of 255 levels.

## The same picture everywhere

The card and the processor run the same text. They agree where it uses the
program's helpers -- `wavyNoise`, `wavySample`, `wavySampleEdge`, `wavyFour`, `wavyLuma`,
`wavyGradient` -- instead of `fract(sin(...))` noise or `texture()`, and reads
nothing it has not set.

## Checking one

    Wavy-Flo-RS --check-effect my-effect.wfxs

(or Check, in the effect editor) compiles it for the card and the processor and
compares the two, tries every slider at both ends, sees that it keeps to 1, 2,
3, 4 and 7 above -- it draws the effect on a part of a large layer and on all of
it, and on an Effect Layer with as much of what lies beneath as it says it takes
and with all of that, and compares; one that says it makes no more than is asked
for it asks for a few squares, with no number at all in the others -- and says what
a drag on a layer wearing it costs. The report is written beside the file.
