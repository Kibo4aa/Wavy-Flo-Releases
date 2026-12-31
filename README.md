<div align="center">

# Wavy-Flo

**Motion graphics and music videos, in real time, for Windows and Mac.**

Animated titles, particles, 3D, **236 effects** and keyframes, previewed as you work,
even on a computer without a strong graphics card. Free and open source.

[![Newest version](https://img.shields.io/github/v/release/Kibo4aa/Wavy-Flo-Releases?label=newest&color=00D4A0)](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Kibo4aa/Wavy-Flo-Releases/total?color=5EA8FF)](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases)
![Windows 10/11 and macOS](https://img.shields.io/badge/Windows%2010%20%7C%2011%20%C2%B7%20Mac%20M1%20and%20later-F06080)
[![Licence](https://img.shields.io/badge/licence-GPL--3.0--or--later-8A8A8A)](LICENSE)

### [⬇ Download Wavy-Flo RS 0.58.0](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.0)

for Windows and for Mac

<img src="docs/overview.jpg" alt="Wavy-Flo RS with a film open: a comet over an aurora in the preview, its layers and markers in the Timeline" width="100%">

</div>

---

**Wavy-Flo RS** is Wavy-Flo written anew, all of it in [Rust](https://www.rust-lang.org/): the window, the renderer, the effects, sound, video and scripting. It opens the projects of the C++ program this page began with, and that program is still here for those who want it.

## Contents
- [Which version](#which-version)
- [Download and install](#download-and-install)
- [Features](#features)
- [Handy keys](#handy-keys)
- [Updates](#updates)
- [Source code](#source-code)
- [Licence](#licence)

## Which version

| | For | |
|---|---|---|
| **[0.58.0](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.0)** | Windows, Mac | **The one to get.** All of it is new, in Rust, and it opens the projects you made with the versions before it. |
| [0.54.0](https://github.com/Kibo4aa/Wavy-Flo-RS-Releases/releases/tag/v0.54.0) | Windows | The main version before it, should you want to go back. |
| [0.43.1](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.43.1) | Windows | The C++ program: a folder to unpack, nothing to install. Its source is in the branch [`cpp`](https://github.com/Kibo4aa/Wavy-Flo-Releases/tree/cpp/source). |

**You have the C++ program?** It offers you 0.58.0 as it opens. **Update** puts it in place of the old program, in the same folder. To keep both, press **Later** and get 0.58.0 from here.

## Download and install

### Windows
1. Get **Wavy-Flo-RS-…-x64.msi** from [0.58.0](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.0).
2. Open it and press **Install**. It installs for you alone, with no administrator needed, and adds Wavy-Flo RS to the Start menu. A Wavy-Flo RS you already have is replaced; the C++ program stays where it is, and the two share their settings.

To remove it: **Settings → Apps**, then **Wavy-Flo RS → Uninstall**.

**Nothing to install:** get **Wavy-Flo-RS-…-win64.zip** from [0.58.0](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.0) instead. Unpack it wherever you like and open **Wavy-Flo.exe** in its folder. It is the same program. To remove it, delete the folder.

Either way, Windows may say *"Windows protected your PC"* the first time: choose **More info → Run anyway**.

**Needs:** Windows 10 or 11, 64-bit. A graphics card helps but is not required: everything also renders on the processor, across all its cores.

### Mac
1. Get **Wavy-Flo-RS-…-mac.dmg** from [0.58.0](https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v0.58.0).
2. Open it and drag **Wavy-Flo RS** onto **Applications**.
3. Open Wavy-Flo RS once. macOS says it could not check it, because Wavy-Flo is not registered with Apple: press **Done**, go to **System Settings → Privacy & Security**, scroll down and press **Open Anyway** (the button stays for about an hour). From then on it opens like any other app.

To remove it: drag **Wavy-Flo RS** from Applications to the Trash.

**Needs:** a Mac with an Apple processor (M1 or later) and macOS 11 or later. Tested on a Mac mini M4 with macOS 15.

### FFmpeg
MP4 (H.264, H.265) and PNG sequences need nothing more. MOV, GIF, WebM and AV1 go through FFmpeg, which is not included: choose an LGPL `ffmpeg` once in Render's **FFmpeg** box; for Windows, for example, from an *lgpl* build of [BtbN's FFmpeg Builds](https://github.com/BtbN/FFmpeg-Builds/releases). Footage your computer cannot read itself (on Windows ProRes, and HEVC without its extension) goes through the same one.

---

## Features

### Effects
**236 of them**: Blur & Sharpen, Color Correction, Stylize, Noise & Distort, Transition, Generate, Keying, Music Video and more, all in **Effects & Presets**. They stack on a layer in the order you set, each with its own on/off switch, and every number can be keyframed.

<img src="docs/effects.jpg" alt="A field of marbles, each with another effect, and the Effects &amp; Presets panel" width="100%">

### Quick Effects
**Ctrl+Space** opens a small window at the pointer. Type a few letters of an effect or a preset and press Enter. It also knows After Effects' names, nicknames of your own, and a letter typed wrong.

<img src="docs/quick-effects.jpg" alt="Quick Effects open over the preview, listing the effects that match the word glow" width="100%">

### Timeline
Every value of a layer with its keyframes, in the order After Effects has them: Anchor Point, Position, Scale, Orientation, a row for each rotation, Opacity. Drag a number or type one, and press **Tab** to go on to the next.

<img src="docs/timeline.jpg" alt="A 3D title open in the Timeline, its Position, Orientation, X Rotation and Opacity with keyframes" width="100%">

### Graph Editor
Shape any animation with curves: drag the handles to ease in and out, or take one of the curves made to land on a beat (**Ease Curves → On the Beat**).

<img src="docs/graph-editor.jpg" alt="The Graph Editor showing the eased Opacity of a line of text" width="100%">

### 3D
Turn any layer 3D, with an Orientation and a Rotation about each axis, bring in models, add cameras, and light the scene with spot, point and ambient lights that cast soft shadows. The viewer shows it from up to four sides at once.

<img src="docs/two-views.jpg" alt="The same scene through the camera and from a view of its own, side by side" width="100%">

### And also
- **Text Animation:** letters, words or lines fly, spin, scale, fade, blur and change colour on their way in and out; several of them on one text.
- **Music videos:** the sound's waveform and beat markers on the Timeline, **Detect Beats**, Pulse on Beats, Time Remap and Posterize Time.
- **Shapes and masks:** the Pen, feathered masks, shape modifiers, a Repeater with rows and a time offset.
- **Particles**, motion blur, track mattes, blend modes, an Effect Layer that grades everything beneath it.
- **Motion tracker:** follow a point in a video and pin a layer to it, or steady the shot.
- **Expressions**, and **scripts**: Wavy-Flo's own and After Effects' `.jsx`.
- **Effects of your own:** written as a text file with a shader (`.wfxs`) or as a plugin pack (`.wfx`); on Windows OpenFX plug-ins too. [PLUGINS.md](resources/shipped/PLUGINS.md) says how.
- **Render Queue** in the background: MP4 and PNG sequences, and MOV, GIF, WebM and AV1 through FFmpeg.

---

## Handy keys

| Key | Does |
|-----|------|
| **Space** | Play and pause |
| **Ctrl+Space** | Quick Effects |
| **V**, **H**, **Z** | Select, Hand and Zoom tool |
| **Ctrl+T**, **Q**, **G** | Text, Shape and Pen tool |
| **J**, **K** | To the keyframe or marker before, and after |
| **B**, **N** | Start and end of the part that plays |
| **F9** | Easy Ease on the picked keyframes |
| **Ctrl+D**, **Ctrl+Shift+D** | Duplicate; split the layer at the playhead |
| **Ctrl+Z**, **Ctrl+Shift+Z** | Undo and redo |

On a Mac ⌘ does the same as Ctrl; for Quick Effects press Ctrl+Space, since ⌘+Space is Spotlight's. All the keys, and a place to change them, are in **Edit → Keyboard Shortcuts**.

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
