<div align="center">

# Wavy-Flo

**Motion graphics and music videos, in real time, for Windows and Mac.**

Animated titles, particles, 3D, **236 effects** and keyframes, previewed as you work,
even on a computer without a strong graphics card. Free and open source.

[![Newest version](https://img.shields.io/github/v/release/Kibo4aa/Wavy-Flo-Releases?label=newest&color=00D4A0)](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/latest)
[![236 effects](https://img.shields.io/badge/effects-236-FFB347)](EFFECTS.md)
[![Downloads](https://img.shields.io/github/downloads/Kibo4aa/Wavy-Flo-Releases/total?color=5EA8FF)](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases)
![Windows 10/11 and macOS](https://img.shields.io/badge/Windows%2010%20%7C%2011%20%C2%B7%20Mac%20M1%20and%20later-F06080)
[![Licence](https://img.shields.io/badge/licence-GPL--3.0--or--later-8A8A8A)](LICENSE)

### [⬇ Download Wavy-Flo RS 0.58.2](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.2)

for Windows and for Mac

<img src="docs/overview.jpg" alt="Wavy-Flo RS with a film open: a comet over an aurora in the preview, its layers and markers in the Timeline" width="100%">

<!-- counts -->
| **236** | **44** | **47** | **29** | **18** | **18** | **508** |
|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| effects | text<br>animations | animation<br>presets | blend<br>modes | camera<br>moves | sound<br>effects | menu<br>commands |
<!-- /counts -->

</div>

---

**Wavy-Flo RS** is Wavy-Flo written anew, all of it in [Rust](https://www.rust-lang.org/): the window, the renderer, the effects, sound, video and scripting. It opens the projects of the C++ program this page began with, and that program is still here for those who want it.

## Contents
- [Which version](#which-version) · [Download and install](#download-and-install) · [First steps](#first-steps)
- **Features:** [Effects](#effects) · [Quick Effects](#quick-effects) · [Text and lyrics](#text-and-lyrics) · [Music and beats](#music-and-beats) · [Timeline and keyframes](#timeline-and-keyframes) · [Graph Editor](#graph-editor) · [3D, cameras and light](#3d-cameras-and-light) · [Shapes, masks and particles](#shapes-masks-and-particles) · [Colours](#colours) · [Tracking and cutting out](#tracking-and-cutting-out) · [Time](#time) · [Larger projects](#larger-projects) · [Expressions, scripts and effects of your own](#expressions-scripts-and-effects-of-your-own) · [Preview and speed](#preview-and-speed) · [Rendering](#rendering)
- [Files it opens](#files-it-opens) · [Handy keys](#handy-keys) · [Coming from After Effects](#coming-from-after-effects) · [Questions](#questions)
- [Updates](#updates) · [Source code](#source-code) · [Licence](#licence)

## Which version

| | For | |
|---|---|---|
| **[0.58.2](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.2)** | Windows, Mac | **The one to get.** All of it is new, in Rust, and it opens the projects you made with the versions before it. |
| [0.54.0](https://github.com/Kibo4aa/Wavy-Flo-RS-Releases/releases/tag/v0.54.0) | Windows | An older one of Wavy-Flo RS, from before the new preview engine, should you want to go back. |
| [0.43.1](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.43.1) | Windows | The C++ program: a folder to unpack, nothing to install. Its source is in the branch [`cpp`](https://github.com/Kibo4aa/Wavy-Flo-Releases/tree/cpp/source). |

**You have the C++ program?** It offers you 0.58.2 as it opens. **Update** puts it in place of the old program, in the same folder. To keep both, press **Later** and get 0.58.2 from here.

## Download and install

### Windows
1. Get **Wavy-Flo-RS-…-x64.msi** from [0.58.2](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.2).
2. Open it and press **Install**. It installs for you alone, with no administrator needed, and adds Wavy-Flo RS to the Start menu. A Wavy-Flo RS you already have is replaced; the C++ program stays where it is, and the two share their settings.

To remove it: **Settings → Apps**, then **Wavy-Flo RS → Uninstall**.

**Nothing to install:** get **Wavy-Flo-RS-…-win64.zip** from [0.58.2](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.2) instead. Unpack it wherever you like and open **Wavy-Flo.exe** in its folder. It is the same program. To remove it, delete the folder.

Either way, Windows may say *"Windows protected your PC"* the first time: choose **More info → Run anyway**.

**Needs:** Windows 10 or 11, 64-bit. A graphics card helps but is not required: everything also renders on the processor, across all its cores.

### Mac
1. Get **Wavy-Flo-RS-…-mac.dmg** from [0.58.2](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.2).
2. Open it and drag **Wavy-Flo RS** onto **Applications**.
3. Open Wavy-Flo RS once. macOS says it could not check it, because Wavy-Flo is not registered with Apple: press **Done**, go to **System Settings → Privacy & Security**, scroll down and press **Open Anyway** (the button stays for about an hour). From then on it opens like any other app.

To remove it: drag **Wavy-Flo RS** from Applications to the Trash.

**Needs:** a Mac with an Apple processor (M1 or later) and macOS 11 or later. Tested on a Mac mini M4 with macOS 15.

### FFmpeg
MP4 (H.264, H.265) and PNG sequences need nothing more. MOV, GIF, WebM and AV1 go through FFmpeg, which is not included: choose an LGPL `ffmpeg` once in Render's **FFmpeg** box; for Windows, for example, from an *lgpl* build of [BtbN's FFmpeg Builds](https://github.com/BtbN/FFmpeg-Builds/releases). Footage your computer cannot read itself (on Windows ProRes, and HEVC without its extension) goes through the same one.

---

## First steps

1. **File → New Project**, then **Main → Main Settings**: the size of the picture (Full HD, 4K, portrait, square or your own), the frames a second and the length. The *Main* is what After Effects calls the composition.
2. **Bring something in.** Drop pictures, videos or a song on the window, or press **Ctrl+I**. To write, press **Ctrl+T** and click in the picture; **Q** draws shapes. **Layer → New** has the rest: cameras, lights, 3D models, Effect Layers.
3. **Make it move.** Click the keyframe icon beside a value in the Timeline, go to another moment, change the value. Pick the keyframes and press **F9** to ease them.
4. **Put an effect on it.** Pick the layer, press **Ctrl+Space**, type *glow*, press Enter.
5. **Space** plays it. **Ctrl+M** puts it in the Render Queue, which makes the video.

---

## Features

### Effects

**236 effects**, with 2,147 settings between them: numbers, points, colours, switches and choices, and nearly all of them take keyframes and expressions. They stack on a layer in the order you set, each with its own on/off switch, and each can be let through in part. On an Effect Layer they work on everything beneath it.

<a href="EFFECTS.md"><img src="docs/all-effects.jpg" alt="All 236 effects, each on its own small square, drawn by Wavy-Flo itself" width="100%"></a>

<!-- effects -->
| Category | Effects | Some of them |
|---|---:|---|
| [Blur & Sharpen](EFFECTS.md#blur--sharpen) | 15 | Gaussian Blur, Lens Blur, Tilt-Shift, Zoom Blur, Remove Noise |
| [Color Correction](EFFECTS.md#color-correction) | 26 | Curves, Levels, Three-Way Color Corrector, Selective Color, LUT Look |
| [Stylize](EFFECTS.md#stylize) | 50 | Deep Glow, Halftone, Glass, Cel Shade, Watercolor, Retro Dither |
| [Noise & Distort](EFFECTS.md#noise--distort) | 33 | Liquify, Corner Pin, Turbulent Displace, Sway, Steady Footage |
| [Transition](EFFECTS.md#transition) | 20 | Page Peel, Burn Away, Shards, Luma Wipe, Slat Sweep |
| [Generate](EFFECTS.md#generate) | 22 | Flow Gradient, Lightning Bolt, Lens Flare, Magic Circle, Cinematic Bars |
| [Keying](EFFECTS.md#keying) | 12 | Screen Key, Refine Matte, Luma Key, Wire Removal, Difference Key |
| [Compositing](EFFECTS.md#compositing) | 6 | Light Wrap, Match Colors, Stereo 3D, Grain from Layer |
| [Text](EFFECTS.md#text) | 2 | Timecode, Text Along Path |
| [Music Video](EFFECTS.md#music-video) | 28 | Glitch, VHS, Datamosh, Pixel Sort, Audio Visualizer, Kaleidoscope |
| [Time](EFFECTS.md#time) | 7 | Time Trails, Posterize Time, Pixel Motion Blur, Time Displace |
| [Simulation](EFFECTS.md#simulation) | 11 | Rain on Glass, Flames, Smoke, Snow, Card Wave |
| [Shadow Play](EFFECTS.md#shadow-play) | 4 | Bird, Plant, Feather, Solid |
| **Together** | **236** | |
<!-- /effects -->

**[See every effect with its picture and what it does →](EFFECTS.md)**

<details>
<summary>All their names</summary>

<!-- effect-names -->
**Blur & Sharpen:** Gaussian Blur, Blur by Layer, Spin Blur, Lens Blur, Median, Dust Removal, Silk Blur, Tilt-Shift, Flow Blur, Skin Smooth, Remove Noise, Directional Blur, Zoom Blur, Sharpen, Channel Blur.

**Color Correction:** Curves, HSL, Hue Ranges, Levels, Exposure, Brightness & Contrast, Vibrance, Color Balance, Three-Way Color Corrector, Temperature & Tint, Black & White, LUT Look, Shadows & Lights, Channel Shuffle, Auto Balance, Equalize, Selective Color, Tritone, Photo Filter, Channel Mixer, Change Color, Keep One Color, Gradient Map, Threshold, Color Cycle, Duotone.

**Stylize:** Glow, Drop Shadow, Stroke, Texturize, Spotlight, Long Shadow, Halation, Lens Dirt, Strobe, Cel Shade, Oil Paint, Honeycomb, Light Rays, Chromatic Aberration, Deep Glow, Fur, Tint, RGB Split, Film Grain, Vignette, Posterize, Halftone, Scanlines, Light Sweep, Find Edges, Emboss, Tile Repeat, Retro Dither, Glyph Mosaic, Pixel Scatter, Erode & Dilate, Glass, Gooey, Drips, Chrome, Weave, Tile Jumble, Kernel Filter, Paint Strokes, Pencil Sketch, Watercolor, Inner Shadow, Inner Glow, Satin, Ragged Edges, Bevel Edges, Lamp Shadow, Floor Reflection, Advanced Glow, Soft Bloom.

**Noise & Distort:** Displace by Layer, Lens Distortion, Spherize, 360 View, Offset, Corner Pin, Bend, Transform, Grid Warp, Globe, Cylinder, Cube, Loupe, Steady Footage, Rolling Shutter Fix, Liquify, Noise, Turbulent Noise, Displacement Map, Wave Warp, Ripple, Twirl, Bulge, Polar Coordinates, Shockwave, Envelope Warp, Pixel Stretch, HLS Noise, Endless Spiral, Sway, Glass Wobble, Fractal Noise, Turbulent Displace.

**Transition:** Gradient Wipe, Linear Wipe, Radial Wipe, Iris Wipe, Venetian Blinds, Block Dissolve, Luma Wipe, Page Peel, Card Flip, Shape Wipe, Burn Away, Twister, Light Wipe, Split Open, Grid Wipe, Block Build, Burst Open, Slat Sweep, Shards, Dust Away.

**Generate:** Fill, Gradient, Four-Color Gradient, Checkerboard, Grid, Lens Flare, Fractal Set, Cells, Pattern, Sunburst, Doodle Fill, Neon Floor, Sky, Code Rain, Magic Circle, Flood Fill, Lightning Bolt, Laser Beam, Edge Runner, Cinematic Bars, Flow Gradient, Gradient Ramp.

**Keying:** Chroma Key, Screen Key, Refine Matte, Luma Key, Background to Alpha, Spill Remover, Matte Choker, Wire Removal, Fill Holes, Color Range, Remove Color Matting, Difference Key.

**Compositing:** Light Wrap, Matte from Layer, Blend with Layer, Stereo 3D, Match Colors, Grain from Layer.

**Text:** Timecode, Text Along Path.

**Music Video:** Glitch, Shake, Mirror, Kaleidoscope, Tunnel, Infinite Zoom, Pixelate, Speed Lines, Pixel Sort, Datamosh, Sparkles, Bokeh Lights, Light Leak, TV Screen, Old Film, VHS, Ball Grid, Star Glints, Hologram, Impact Frame, Constellation, Neon Sign, Stage Lights, Fireworks, Aurora, Nebula, Audio Visualizer, Pulse Rings.

**Time:** Posterize Time, Time Trails, Time Displace, Long Exposure, Frame Difference, Remove Flicker, Pixel Motion Blur.

**Simulation:** Card Wave, Rain, Snow, Star Field, Soap Bubbles, Caustics, Rain Ripples, Flames, Fog, Smoke, Rain on Glass.

**Shadow Play:** Bird, Plant, Feather, Solid.
<!-- /effect-names -->

</details>

They work together on one layer, and on many at once:

<img src="docs/effects.jpg" alt="A field of marbles, each with another effect, and the Effects &amp; Presets panel" width="100%">

### Quick Effects

**Ctrl+Space** opens a small window at the pointer. Type a few letters of an effect or a preset and press Enter. It also knows After Effects' names, nicknames of your own, and a letter typed wrong.

<img src="docs/quick-effects.jpg" alt="Quick Effects open over the preview, listing the effects that match the word glow" width="100%">

### Text and lyrics

**44 text animations** are ready to use, by the letter, the word or the line. Here is each of them half-way in:

<img src="docs/text-animations.jpg" alt="The 44 text animations, each caught half-way: letters rising, scattering, spinning, decoding" width="100%">

- Change any of them, or make your own from position, depth, scale, rotation, blur, colour, tracking and more. Several can run on one text, each with its own keyframes.
- Text on one line or in a box, across or downwards, with gradients and outlines, round a circle or along a path, and with furigana over kanji.
- **Lyrics:** bring in a lyrics or subtitle file (`.lrc`, `.srt`, `.vtt`, `.ass`), give every line a **Lyric Motion**, or turn markers into karaoke.
- Counters, timers and text driven by an expression. Text can be split into lines, words or letters, or turned into shapes and masks.

<details>
<summary>All 44 text animations</summary>

<!-- text-animations -->
**Letters In:** Fade Up, Soft Rise, Slide In, Blur Slide, Drop Down, Bounce Up, Roll In, Scatter In, Zigzag In, Edges In, Random Fade, Typewriter, Spread In, Color Flash.

**Grow and Turn:** Pop, Elastic Pop, Stamp, Zoom Down, Blur In, Center Out, Spin In, Flip In, Card Turn.

**In Depth:** Depth Fly In, Depth Rush In, Depth Scatter In, Depth Flip In.

**Words and Lines:** Word Pop, Word Drop, Word Bounce, Word Zoom, Word Random, Line Slide, Line Rise.

**Decoding:** Decode, Random Decode, Binary Decode, Glitch In, Counter Roll.

**Loops:** Wiggle Float, Jitter, Flicker, Breathing, Wave Through.
<!-- /text-animations -->

</details>

### Music and beats

Wavy-Flo is made for music videos, so the song is part of the Timeline.

- **Detect Beats** listens to the song and puts a marker on each beat. Layers and keyframes snap to them, are laid out along them or are cut at them.
- **Pulse on Beats** makes a layer move with the beat, **Camera on Beats** the camera. **Audio to Keyframes** turns loudness into keyframes for anything.
- **On the Beat**, in the Ease Curves: four curves made to hit on the beat and glide out of it.
- Effects that hear the song: Audio Visualizer, Pulse Rings, Constellation, Card Wave.
- **18 sound effects** and tools for voices: Clean Up Voice, Lower Under Voice (the music steps back while someone speaks), Normalize, Cut Out Silences, Line Up by Sound.

<details>
<summary>All 18 sound effects</summary>

<!-- sound-effects -->
Low and High Cut, Hum Remover, Three-Band EQ, Compressor, Limiter, Noise Gate, De-Esser, Echo, Room, Chorus, Phaser, Pan and Width, Tremolo, Lo-Fi, Pitch Shift, Vibrato, Robot Voice, Play Backwards.
<!-- /sound-effects -->

</details>

### Timeline and keyframes

Every value of a layer with its keyframes, in the order After Effects has them: Anchor Point, Position, Scale, Orientation, a row for each rotation, Opacity. Drag a number or type one, and press **Tab** to go on to the next. Position can be split into X, Y and Z.

<img src="docs/timeline.jpg" alt="A 3D title open in the Timeline, its Position, Orientation, X Rotation and Opacity with keyframes" width="100%">

- **47 animation presets** for any layer: ways in, ways out, loops and accents.
- **Keyframe Assistant:** Stagger, Follow Through (parts lag behind and settle), Wiggler, Smoother, Amplify, Time-Reverse, Even Speed, Morph Shapes and more.
- Markers with numbers to jump to, a play range, onion skin, 16 colours for labels, layers you can tuck away.
- **29 blend modes**, track mattes by shape or by light, parents, motion blur per layer.

<details>
<summary>All 47 animation presets and 29 blend modes</summary>

<!-- animation-presets -->
**Entrances:** Fade In, Pop In, Slide Up In, Slide Down In, Slide In From Left, Slide In From Right, Rise In, Grow In, Slam In, Spin In, Swing In, Bounce In, Squash In, Switch On, Flicker In.

**Exits:** Fade Out, Pop Out, Slide Down Out, Slide Up Out, Slide Out To Left, Slide Out To Right, Sink Out, Shrink Out, Grow Out, Spin Out, Swing Out, Fall Out, Squash Out, Switch Off, Flicker Out.

**Loops:** Float, Breathe, Pulse, Hop, Rock, Spin, Wiggle, Glitch Jitter, Neon Flicker.

**Accents:** Punch, Heartbeat, Jelly, Jump, Shake, Wobble, Tilt, Blink.
<!-- /animation-presets -->

**Blend modes:**

<!-- blend-modes -->
Normal, Darken, Multiply, Color Burn, Linear Burn, Darker Color, Lighten, Screen, Color Dodge, Add, Lighter Color, Overlay, Soft Light, Hard Light, Linear Light, Vivid Light, Pin Light, Hard Mix, Difference, Exclusion, Subtract, Divide, Hue, Saturation, Color, Luminosity, Clip to Below, Reveal Below, Cut Out Below.
<!-- /blend-modes -->

</details>

### Graph Editor

Shape any animation with curves, as value or as speed: drag the handles to ease in and out, or take one of the ready ones, from a gentle sine to a wind-up and overshoot.

<img src="docs/graph-editor.jpg" alt="The Graph Editor showing the eased Opacity of a line of text" width="100%">

### 3D, cameras and light

Turn any layer 3D, with an Orientation and a Rotation about each axis, give text and shapes depth with a bevel, and look at the scene from up to four sides at once.

<img src="docs/two-views.jpg" alt="The same scene through the camera and from a view of its own, side by side" width="100%">

- **Cameras** with focal length and depth of field, and **18 camera moves** ready to use: dolly, truck, crane, pan, tilt, roll, orbit, spiral, crash zoom, whip pan. Also Rack Focus, Follow Focus, Dolly Zoom, a handheld camera (steady hands to earthquake) and depth fog.
- **5 kinds of light:** point, spot, sun, ambient and environment, with soft shadows.
- **3D models:** glTF, OBJ, FBX, and characters in VRM and PMX (MMD): poses, dances and motion capture (`.vrma`, `.vmd`, `.bvh`, `.vpd`), lip sync from the voice, blinking by itself. Made with VTubers in mind.
- Camera moves from other programs (`.chan`, `.fbx`, MMD's `.vmd`).

### Shapes, masks and particles

- Eleven ready shapes and a **Pen**; shapes united, subtracted and intersected; SVG files turned into shapes you can edit.
- **9 shape modifiers:** Trim Paths, Dashes, Taper, Zig Zag, Twist, Wiggle Paths, Offset Path, Round Corners, Pucker & Bloat. And a **Repeater** with rows and a time offset.
- **Masks** whose path can be keyframed, with a feather that can differ from point to point.
- **Particles** with 10 looks to start from (sparkle, snow, petals, bokeh, sparks, confetti, dust, fireflies, hearts, music notes), in 2D or in depth.
- **Drop with Physics** lets layers fall, bounce and pile up. **Reach Chain** bends arms and legs. **Make Chart** builds columns, bars, a donut or a line from your numbers.

### Colours

One panel for every colour in the program, laid out like the one in Adobe's programs. What you pick is on the picture at once. The new colour stands above the old one; click the old one to go back to it.

<img src="docs/colours.jpg" alt="The colour panel beside the preview: a 3D title turning from orange to blue while its colour is picked" width="100%">

- Hue, saturation and brightness, or red, green and blue: any of them on the strip, the numbers dragged or typed, or a hex code pasted.
- An **eyedropper** for any colour on the screen, 18 ready colours, and the ones you used last.

### Tracking and cutting out

- **Track Motion** follows a point and pins a layer to it or steadies the shot; **Surface Track** follows a flat surface such as a screen or a sign.
- **Solve Camera** works out how the camera moved, so that text and 3D stand still in the filmed room.
- **Subject Brush:** paint over a person once, and the cut-out is carried from frame to frame.
- A screen key, a matte refiner, spill and wire removal: see [Keying](EFFECTS.md#keying).

### Time

Time Remap, **Speed Ramp**, freeze, reverse and loop; slow motion with frames in between (**Frame Mix** or **Pixel Motion**); **Find Cuts in Footage** splits or marks a video where its shots change; **Transition at Cut** joins two layers.

### Larger projects

- Layers grouped into a layer of their own (pre-compose), and **instances** of a group that each have their own text, colours and values.
- **Proxies** made in the background for heavy footage. **Pack Project** collects all files in one folder; **Find Missing Files** finds what was moved.
- A copy is saved every two minutes while you work, and offered again after a crash.
- **Try Variations** shows an effect in eight other versions to choose from; **Save Look as LUT File** takes your colours to other programs.

### Expressions, scripts and effects of your own

- **Expressions** in After Effects' words: `wiggle`, `loopOut`, `valueAtTime`, `linear`, `textIndex` and 90 more, a pick whip, and 8 expression controls.
- **Scripts:** Wavy-Flo's own and After Effects' `.jsx`, with panels; a Script Console; nine come with it.
- **Effects of your own:** written as a text file with a shader (`.wfxs`), right in the program, or as a plugin pack (`.wfx`); on Windows OpenFX plug-ins too. They get the same rows, keyframes and speed as ours. [PLUGINS.md](resources/shipped/PLUGINS.md) says how.

### Preview and speed

- What you change is on screen at once. The frames ahead are drawn while you work (a green line shows which are ready) and play in real time.
- **With a graphics card or without one:** everything can also be drawn by the processor alone, across all its cores. You choose which in the status bar.
- Whatever has not changed is kept and used again: a picture is made once, whoever asks for it.
- Resolution from Full to Quarter, or by itself; 8, 16 or 32 bits a channel.
- Four looks for the window (Classic, Dark, Grey, Light), panels you can move, and workspaces you can save.

### Rendering

The **Render Queue** works in the background while you go on.

| Format | Sound | Transparent | Needs FFmpeg |
|---|:-:|:-:|:-:|
| MP4, H.264 or H.265 | ✓ | | |
| PNG sequence | a `.wav` beside it | ✓ | |
| MOV, ProRes 4444, Animation or PNG | ✓ | ✓ | ✓ |
| MOV, ProRes 422 HQ or DNxHR HQ | ✓ | | ✓ |
| WebM, VP9 | ✓ | ✓ | ✓ |
| MP4, AV1 | ✓ | | ✓ |
| GIF, WebP, APNG | | ✓ | ✓ |

---

## Files it opens

| | |
|---|---|
| **Pictures** | PNG, JPEG, WebP, GIF, BMP, TIFF, TGA, DDS, SVG, Photoshop (`.psd`, with its layers or as one picture), HEIC, AVIF, JPEG XL and camera RAW (`.dng`, `.cr3`, `.nef`, `.arw`…). For the last four Windows needs its own extensions from the Microsoft Store. |
| **Video** | MP4, MOV, MKV, WebM, AVI, WMV, MPEG, MTS, MXF and more: by the computer's own readers, or through FFmpeg where it has none |
| **Sound** | MP3, WAV, FLAC, OGG, M4A, AAC, Opus, WMA, AIFF and more |
| **3D** | `.glb`, `.gltf`, `.obj`, `.fbx`, `.vrm`, `.pmx`; motion as `.vrma`, `.vmd`, `.bvh`, `.vpd` |
| **Lyrics and data** | `.lrc`, `.srt`, `.vtt`, `.ass`, `.ssa`, `.txt`; `.csv`, `.tsv`, `.json` |
| **Projects** | `.wavyflo`, those of the C++ program too |

---

## Handy keys

| Key | Does |
|-----|------|
| **Space** | Play and pause |
| **Ctrl+Space** | Quick Effects |
| **V**, **H**, **Z** | Select, Hand and Zoom tool |
| **W**, **Y** | Rotation and Anchor Point tool |
| **Ctrl+T**, **Q**, **G** | Text, Shape and Pen tool |
| **J**, **K** | To the keyframe or marker before, and after |
| **I**, **O** | To the first and the last frame of the layer |
| **[**, **]** | Move the layer's start or end to the playhead; with **Alt**, trim it there |
| **B**, **N** | Start and end of the part that plays |
| **F9** | Easy Ease on the picked keyframes |
| **Shift+F3** | Graph Editor |
| **Ctrl+D**, **Ctrl+Shift+D** | Duplicate; split the layer at the playhead |
| **Ctrl+G** | Group the picked layers (pre-compose) |
| **Ctrl+Z**, **Ctrl+Shift+Z** | Undo and redo |
| **Ctrl+M** | Add to the Render Queue |

On a Mac ⌘ does the same as Ctrl; for Quick Effects press Ctrl+Space, since ⌘+Space is Spotlight's. All the keys, and a place to change them, are in **Edit → Keyboard Shortcuts**: every menu command and every effect can have one.

---

## Coming from After Effects

Much is where you expect it, and the keys are mostly the same. Some things have another name here, and **Help → Find a Command** (Ctrl+Shift+P) and **Quick Effects** find them by the name you know:

| After Effects | Wavy-Flo | | After Effects | Wavy-Flo |
|---|---|---|---|---|
| Composition | Main | | Echo | Time Trails |
| Adjustment Layer | Effect Layer | | Motion Tile | Tile Repeat |
| Solid | Fill Layer | | Mosaic | Pixelate |
| Null Object | Empty | | Roughen Edges | Ragged Edges |
| Work Area | Play Range | | Hue/Saturation | HSL |
| Effect Controls | Effect Setting | | Set Matte | Matte from Layer |
| Collect Files | Pack Project | | Keylight | Screen Key |
| Interpret Footage | Footage Settings | | Shatter | Shards |
| Shy | Tuck Layer | | Card Wipe | Card Flip |
| Roto Brush | Subject Brush | | Vegas | Edge Runner |
| 3D Camera Tracker | Solve Camera | | Scribble | Doodle Fill |
| Auto-trace | Trace Outline | | Radio Waves | Pulse Rings |

It does not open After Effects projects (`.aep`).

---

## Questions

**Is it really free?** Yes, all of it, with nothing held back and no watermark. What you make with it is yours, for paid work too.

**Why do Windows and macOS warn me the first time?** Because Wavy-Flo is not signed with the certificates Microsoft and Apple sell. The steps above get you past it once. To see that a download is ours, compare its SHA-256 with the one on the [release's page](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/latest).

**My computer has no graphics card.** It works all the same, drawn by the processor. If it is slow, set the preview to Half or let it choose by itself; the finished video is always made in full.

**Can it open the projects I made with the C++ program?** Yes. Keep a copy of the project before you save it here.

**Does it send anything about me?** No. As it opens it asks GitHub whether there is a newer version, and you can turn that off in **Help → Check for Updates**.

**Is there one for iPad or Android?** Both are being made. They are not finished, so they are not here yet.

**I found a mistake, or miss something.** Please tell us on the [Issues](https://github.com/Kibo4aa/Wavy-Flo-Releases/issues) page.

---

## Updates
Wavy-Flo RS looks for a newer version as it opens, and from **Help → Check for Updates**.

**On Windows** a newer version is downloaded while you work and checked to have arrived whole. Then choose **Restart & Update**: it closes, installs out of sight and opens again by itself. A copy unpacked from the .zip asks you first, and is then updated in its own folder.

**On a Mac** it tells you. Press **Update**: it downloads the new .dmg, checks it and shows it in the Finder. Open it and drag Wavy-Flo RS onto Applications again.

What changed in each version is on the [Releases](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases) page.

---

## Source code

Wavy-Flo is open source, and all of its own code is here; the libraries it is built on come from [crates.io](https://crates.io/).

| Folder | What |
|---|---|
| [`rust/wavy_app`](rust/wavy_app) | the program: its window, panels, Timeline, viewer and menus |
| [`rust/wavy_render`](rust/wavy_render), [`rust/wavy_gpu`](rust/wavy_gpu) | the renderer: layers, text, shapes, 3D and effects, on the processor and on the graphics card |
| [`rust/wavy_core`](rust/wavy_core) | the project, keyframes, expressions and edits |
| [`rust/wavy_media`](rust/wavy_media), [`rust/wavy_export`](rust/wavy_export) | footage and sound; rendering movies |
| [`rust/wavy_script`](rust/wavy_script) | scripts: Wavy-Flo's `wavy` and After Effects' `.jsx` |
| [`rust/wavy_window`](rust/wavy_window), [`rust/wavy_touch`](rust/wavy_touch), [`rust/wavy_android`](rust/wavy_android) | the window on each system; an iPad and an Android version in the making |
| [`rust/packs`](rust/packs) | the effect packs |
| [`rust/wavy_sdk`](rust/wavy_sdk), [`rust/samples`](rust/samples) | what an effect pack is written with, and five small ones |
| [`resources`](resources), [`installer`](installer) | what comes with the program; the `.msi`, the `.zip` and the `.dmg` |

[ALL-RUST.md](ALL-RUST.md) tells how it came to be written anew, stage by stage.

### Building it

With [Rust](https://rustup.rs/) (1.100 is what we use), and on Windows Visual Studio's C++ build tools and Git Bash, on a Mac Xcode's command line tools:

```sh
git clone https://github.com/Kibo4aa/Wavy-Flo-Releases.git
cd Wavy-Flo-Releases/rust
cargo fetch --locked     # once: the libraries it is built on
sh build.sh              # the program, in rust/target/release
```

`Wavy-Flo-RS` runs from there, with its effects beside it. The tests draw with those effects, so build first:

```sh
cargo test --release --offline -p wavy_core -p wavy_render --lib
```

The packages: `py -3.12 installer/make_msi.py --zip` on Windows (the `.msi` and the `.zip`), `sh installer/make_dmg.sh` on a Mac; what each needs is written at its top.

Bug reports, ideas and pull requests are welcome: [CONTRIBUTING.md](CONTRIBUTING.md). The source of the C++ program is in the branch [`cpp`](https://github.com/Kibo4aa/Wavy-Flo-Releases/tree/cpp/source).

---

## Licence

Wavy-Flo is free software: you can redistribute it and/or modify it under the terms of the **GNU General Public License, version 3 or (at your option) any later version** ([LICENSE](LICENSE)). Copyright (C) 2026 Keblackan and the Wavy-Flo contributors ([CREDITS.md](CREDITS.md)).

- What you make *with* Wavy-Flo (videos, pictures, projects) is yours, under any terms you like.
- The libraries it is built on keep their own licences: [THIRD-PARTY.md](THIRD-PARTY.md) lists them, and their words come with the program, in [THIRD-PARTY.txt](resources/shipped/THIRD-PARTY.txt).

Wavy-Flo is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
