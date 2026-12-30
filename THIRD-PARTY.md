# Third-party software

Wavy-Flo RS is built on the following work by others. Each part keeps its own licence;
all of them may be part of a program under the GNU General Public License, version 3.

## In the program and beside it

| Part | Used for | Licence |
|---|---|---|
| [Rust](https://www.rust-lang.org/)'s standard library | the whole program | MIT or Apache-2.0 |
| Ubuntu Light, Hack, Noto Emoji and emoji-icon-font, which come with [egui](https://github.com/emilk/egui) | the letters and signs of the window | Ubuntu font licence, MIT and Bitstream Vera, OFL-1.1, MIT |
| Microsoft Visual C++ runtime (`vcruntime140.dll`) | installed beside the program on Windows | Microsoft's redistributable terms |

FFmpeg does not come with Wavy-Flo. It is run as a program of its own when you choose one: see
[third_party/FFMPEG.md](third_party/FFMPEG.md).

The host for [OpenFX](https://openeffects.org/) plug-ins (`rust/wavy_ofx`) is written from the
OpenFX API, which is under the BSD-3-Clause licence, and holds none of its files.

## Libraries (Rust crates)

312 of them, from [crates.io](https://crates.io/), as `rust/Cargo.lock` lists them.

| Library | Version | Licence | In the program for |
|---|---|---|---|
| [accesskit](https://github.com/AccessKit/accesskit) | 0.25.2 | MIT OR Apache-2.0 | both |
| [accesskit_consumer](https://github.com/AccessKit/accesskit) | 0.39.2 | MIT OR Apache-2.0 | both |
| [accesskit_macos](https://github.com/AccessKit/accesskit) | 0.27.2 | MIT OR Apache-2.0 | Mac |
| [accesskit_windows](https://github.com/AccessKit/accesskit) | 0.35.2 | MIT OR Apache-2.0 | Windows |
| [accesskit_winit](https://github.com/AccessKit/accesskit) | 0.34.2 | Apache-2.0 | both |
| [adler2](https://github.com/oyvindln/adler2) | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | both |
| [ahash](https://github.com/tkaitchuck/ahash) | 0.8.12 | MIT OR Apache-2.0 | both |
| [aligned-vec](https://github.com/sarah-ek/aligned-vec/) | 0.6.4 | MIT | both |
| [allocator-api2](https://github.com/zakarumych/allocator-api2) | 0.2.21 | MIT OR Apache-2.0 | both |
| [arrayref](https://github.com/droundy/arrayref) | 0.3.9 | BSD-2-Clause | both |
| [arrayvec](https://github.com/bluss/arrayvec) | 0.7.8 | MIT OR Apache-2.0 | both |
| [async-channel](https://github.com/smol-rs/async-channel) | 2.5.0 | Apache-2.0 OR MIT | both |
| [autocfg](https://github.com/cuviper/autocfg) | 1.5.1 | Apache-2.0 OR MIT | both |
| [bitflags](https://github.com/bitflags/bitflags) | 1.3.2 | MIT OR Apache-2.0 | Mac |
| [bitflags](https://github.com/bitflags/bitflags) | 2.13.2 | MIT OR Apache-2.0 | both |
| [block2](https://github.com/madsmtm/objc2) | 0.5.1 | MIT | Mac |
| [block2](https://github.com/madsmtm/objc2) | 0.6.2 | MIT | Mac |
| [boa_ast](https://github.com/boa-dev/boa) | 0.22.0 | Unlicense OR MIT | both |
| [boa_engine](https://github.com/boa-dev/boa) | 0.22.0 | Unlicense OR MIT | both |
| [boa_gc](https://github.com/boa-dev/boa) | 0.22.0 | Unlicense OR MIT | both |
| [boa_interner](https://github.com/boa-dev/boa) | 0.22.0 | Unlicense OR MIT | both |
| [boa_macros](https://github.com/boa-dev/boa) | 0.22.0 | Unlicense OR MIT | both |
| [boa_parser](https://github.com/boa-dev/boa) | 0.22.0 | Unlicense OR MIT | both |
| [boa_string](https://github.com/boa-dev/boa) | 0.22.0 | Unlicense OR MIT | both |
| [bytemuck](https://github.com/Lokathor/bytemuck) | 1.25.2 | Zlib OR Apache-2.0 OR MIT | both |
| [bytemuck_derive](https://github.com/Lokathor/bytemuck) | 1.12.1 | Zlib OR Apache-2.0 OR MIT | both |
| [byteorder-lite](https://github.com/image-rs/byteorder-lite) | 0.1.0 | Unlicense OR MIT | both |
| [calendrical_calculations](https://github.com/unicode-org/icu4x) | 0.2.4 | Apache-2.0 | both |
| [cfg-if](https://github.com/rust-lang/cfg-if) | 1.0.5 | MIT OR Apache-2.0 | both |
| [cfg_aliases](https://github.com/katharostech/cfg_aliases) | 0.2.2 | MIT | both |
| [cgl](https://github.com/servo/cgl-rs) | 0.3.2 | MIT OR Apache-2.0 | Mac |
| [chacha20](https://github.com/RustCrypto/stream-ciphers) | 0.10.2 | MIT OR Apache-2.0 | both |
| [color](https://github.com/linebender/color) | 0.3.3 | Apache-2.0 OR MIT | both |
| [color_quant](https://github.com/image-rs/color_quant.git) | 1.1.0 | MIT | both |
| [concurrent-queue](https://github.com/smol-rs/concurrent-queue) | 2.5.0 | Apache-2.0 OR MIT | both |
| [core-foundation](https://github.com/servo/core-foundation-rs) | 0.9.4 | MIT OR Apache-2.0 | Mac |
| [core-foundation-sys](https://github.com/servo/core-foundation-rs) | 0.8.7 | MIT OR Apache-2.0 | Mac |
| [core-graphics](https://github.com/servo/core-foundation-rs) | 0.23.2 | MIT OR Apache-2.0 | Mac |
| [core-graphics-types](https://github.com/servo/core-foundation-rs) | 0.1.3 | MIT OR Apache-2.0 | Mac |
| [core_maths](https://github.com/robertbastian/core_maths) | 0.1.1 | MIT | both |
| [cosmic-text](https://github.com/pop-os/cosmic-text) | 0.19.0 | MIT OR Apache-2.0 | both |
| [cow-utils](https://github.com/RReverser/cow-utils-rs) | 0.1.3 | MIT | both |
| [cpufeatures](https://github.com/RustCrypto/utils) | 0.3.1 | MIT OR Apache-2.0 | Windows |
| [crc32fast](https://github.com/srijs/rust-crc32fast) | 1.5.5 | MIT OR Apache-2.0 | both |
| [crossbeam-deque](https://github.com/crossbeam-rs/crossbeam) | 0.8.8 | MIT OR Apache-2.0 | both |
| [crossbeam-epoch](https://github.com/crossbeam-rs/crossbeam) | 0.9.21 | MIT OR Apache-2.0 | both |
| [crossbeam-utils](https://github.com/crossbeam-rs/crossbeam) | 0.8.23 | MIT OR Apache-2.0 | both |
| [cursor-icon](https://github.com/rust-windowing/cursor-icon) | 1.2.0 | MIT OR Apache-2.0 OR Zlib | both |
| [dashmap](https://github.com/xacrimon/dashmap) | 6.2.1 | MIT | both |
| [deranged](https://github.com/jhpratt/deranged) | 0.5.9 | MIT OR Apache-2.0 | both |
| [dispatch](http://github.com/SSheldon/rust-dispatch) | 0.2.0 | MIT | Mac |
| [dispatch2](https://github.com/madsmtm/objc2) | 0.3.1 | Zlib OR Apache-2.0 OR MIT | Mac |
| [displaydoc](https://github.com/yaahc/displaydoc) | 0.2.7 | MIT OR Apache-2.0 | both |
| [document-features](https://github.com/slint-ui/document-features) | 0.2.12 | MIT OR Apache-2.0 | both |
| [dpi](https://github.com/rust-windowing/winit) | 0.1.2 | Apache-2.0 AND MIT | both |
| [duplicate](https://github.com/Emoun/duplicate) | 2.0.1 | MIT OR Apache-2.0 | both |
| [dynify](https://github.com/loichyan/dynify) | 0.1.2 | MIT OR Apache-2.0 | both |
| [dynify-macros](https://github.com/loichyan/dynify) | 0.1.2 | MIT OR Apache-2.0 | both |
| [ecolor](https://github.com/emilk/egui) | 0.37.0 | MIT OR Apache-2.0 | both |
| [eframe](https://github.com/emilk/egui/tree/main/crates/eframe) | 0.37.0 | MIT OR Apache-2.0 | both |
| [egui](https://github.com/emilk/egui) | 0.37.0 | MIT OR Apache-2.0 | both |
| [egui-winit](https://github.com/emilk/egui/tree/main/crates/egui-winit) | 0.37.0 | MIT OR Apache-2.0 | both |
| [egui_dock](https://github.com/anhosh/egui_dock) | 0.22.0 | MIT | both |
| [egui_glow](https://github.com/emilk/egui/tree/main/crates/egui_glow) | 0.37.0 | MIT OR Apache-2.0 | both |
| [either](https://github.com/rayon-rs/either) | 1.19.0 | MIT OR Apache-2.0 | both |
| [emath](https://github.com/emilk/egui/tree/main/crates/emath) | 0.37.0 | MIT OR Apache-2.0 | both |
| [epaint](https://github.com/emilk/egui/tree/main/crates/epaint) | 0.37.0 | MIT OR Apache-2.0 | both |
| [epaint_default_fonts](https://github.com/emilk/egui/tree/main/crates/epaint_default_fonts) | 0.37.0 | (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 | both |
| [equator](https://github.com/sarah-ek/equator/) | 0.4.2 | MIT | both |
| [equator-macro](https://github.com/sarah-ek/equator/) | 0.4.2 | MIT | both |
| [equivalent](https://github.com/indexmap-rs/equivalent) | 1.0.3 | Apache-2.0 OR MIT | both |
| [euclid](https://github.com/servo/euclid) | 0.22.14 | MIT OR Apache-2.0 | both |
| [event-listener](https://github.com/smol-rs/event-listener) | 5.4.2 | Apache-2.0 OR MIT | both |
| [event-listener-strategy](https://github.com/smol-rs/event-listener-strategy) | 0.5.4 | Apache-2.0 OR MIT | both |
| [fast-float2](https://github.com/Alexhuszagh/fast-float-rust) | 0.2.4 | MIT OR Apache-2.0 | both |
| [fastrand](https://github.com/smol-rs/fastrand) | 2.5.0 | Apache-2.0 OR MIT | both |
| [fax](https://github.com/pdf-rs/fax) | 0.2.7 | MIT | both |
| [fdeflate](https://github.com/image-rs/fdeflate) | 0.3.7 | MIT OR Apache-2.0 | both |
| [fearless_simd](https://github.com/linebender/fearless_simd) | 0.4.1 | Apache-2.0 OR MIT | both |
| [fixedbitset](https://github.com/petgraph/fixedbitset) | 0.5.9 | MIT OR Apache-2.0 | both |
| [flate2](https://github.com/rust-lang/flate2-rs) | 1.1.11 | MIT OR Apache-2.0 | both |
| [float16](https://github.com/Alexhuszagh/float16) | 0.1.7 | MIT OR Apache-2.0 | both |
| [foldhash](https://github.com/orlp/foldhash) | 0.2.0 | Zlib | both |
| [font-types](https://github.com/googlefonts/fontations) | 0.11.3 | MIT OR Apache-2.0 | both |
| [font-types](https://github.com/googlefonts/fontations) | 0.12.7 | MIT OR Apache-2.0 | both |
| [fontdb](https://github.com/RazrFalcon/fontdb) | 0.23.0 | MIT | both |
| [foreign-types](https://github.com/sfackler/foreign-types) | 0.5.0 | MIT OR Apache-2.0 | Mac |
| [foreign-types-macros](https://github.com/sfackler/foreign-types) | 0.2.4 | MIT OR Apache-2.0 | Mac |
| [foreign-types-shared](https://github.com/sfackler/foreign-types) | 0.3.1 | MIT OR Apache-2.0 | Mac |
| [futures-concurrency](https://github.com/yoshuawuyts/futures-concurrency) | 7.7.1 | MIT OR Apache-2.0 | both |
| [futures-core](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | both |
| [futures-io](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | both |
| [futures-lite](https://github.com/smol-rs/futures-lite) | 2.6.1 | Apache-2.0 OR MIT | both |
| [getrandom](https://github.com/rust-random/getrandom) | 0.3.4 | MIT OR Apache-2.0 | both |
| [getrandom](https://github.com/rust-random/getrandom) | 0.4.3 | MIT OR Apache-2.0 | both |
| [gif](https://github.com/image-rs/image-gif) | 0.14.2 | MIT OR Apache-2.0 | both |
| [gl_generator](https://github.com/brendanzab/gl-rs/) | 0.14.0 | Apache-2.0 | Windows |
| [glifo](https://github.com/linebender/vello) | 0.3.0 | Apache-2.0 OR MIT | both |
| [glow](https://github.com/grovesNL/glow) | 0.17.0 | MIT OR Apache-2.0 OR Zlib | both |
| [glutin](https://github.com/rust-windowing/glutin) | 0.32.3 | Apache-2.0 | both |
| [glutin-winit](https://github.com/rust-windowing/glutin) | 0.5.0 | MIT | both |
| [glutin_egl_sys](https://github.com/rust-windowing/glutin) | 0.7.1 | Apache-2.0 | Windows |
| [glutin_wgl_sys](https://github.com/rust-windowing/glutin) | 0.6.1 | Apache-2.0 | Windows |
| [guillotiere](https://github.com/nical/guillotiere) | 0.7.0 | MIT OR Apache-2.0 | both |
| [half](https://github.com/VoidStarKat/half-rs) | 2.7.1 | MIT OR Apache-2.0 | both |
| [harfrust](https://github.com/harfbuzz/harfrust) | 0.12.0 | MIT | both |
| [harfrust](https://github.com/harfbuzz/harfrust) | 0.5.2 | MIT | both |
| [hashbrown](https://github.com/rust-lang/hashbrown) | 0.14.5 | MIT OR Apache-2.0 | both |
| [hashbrown](https://github.com/rust-lang/hashbrown) | 0.17.2 | MIT OR Apache-2.0 | both |
| [heck](https://github.com/withoutboats/heck) | 0.5.0 | MIT OR Apache-2.0 | both |
| [i_float](https://github.com/iShape-Rust/iFloat) | 5.0.0 | MIT | both |
| [i_key_sort](https://github.com/iShape-Rust/iKeySort) | 0.12.0 | MIT | both |
| [i_overlay](https://github.com/iShape-Rust/iOverlay) | 9.2.0 | MIT OR Apache-2.0 | both |
| [i_shape](https://github.com/iShape-Rust/i_shape) | 5.0.0 | MIT | both |
| [i_tree](https://github.com/iShape-Rust/iTree) | 0.20.0 | MIT | both |
| [icu_calendar](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_calendar_data](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_collections](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_locale_core](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | both |
| [icu_locale_fallback](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_locale_fallback_data](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_normalizer](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_normalizer_data](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_properties](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_properties_data](https://github.com/unicode-org/icu4x) | 2.3.0 | Unicode-3.0 | both |
| [icu_provider](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | both |
| [image](https://github.com/image-rs/image) | 0.25.10 | MIT OR Apache-2.0 | both |
| [image-webp](https://github.com/image-rs/image-webp) | 0.2.4 | MIT OR Apache-2.0 | both |
| [indexmap](https://github.com/indexmap-rs/indexmap) | 2.14.2 | Apache-2.0 OR MIT | both |
| [intrusive-collections](https://github.com/Amanieu/intrusive-rs) | 0.10.3 | MIT OR Apache-2.0 | both |
| [itertools](https://github.com/rust-itertools/itertools) | 0.15.0 | MIT OR Apache-2.0 | both |
| [itoa](https://github.com/dtolnay/itoa) | 1.0.19 | MIT OR Apache-2.0 | both |
| [ixdtf](https://github.com/unicode-org/icu4x) | 0.6.7 | Unicode-3.0 | both |
| [khronos_api](https://github.com/brendanzab/gl-rs/) | 3.1.0 | Apache-2.0 | Windows |
| [kurbo](https://github.com/linebender/kurbo) | 0.13.1 | Apache-2.0 OR MIT | both |
| [libc](https://github.com/rust-lang/libc) | 0.2.191 | MIT OR Apache-2.0 | Mac |
| [libloading](https://github.com/nagisa/rust_libloading/) | 0.8.9 | ISC | both |
| [libm](https://github.com/rust-lang/compiler-builtins) | 0.2.16 | MIT | both |
| [linebender_resource_handle](https://github.com/linebender/raw_resource_handle) | 0.1.1 | Apache-2.0 OR MIT | both |
| [litemap](https://github.com/unicode-org/icu4x) | 0.8.3 | Unicode-3.0 | both |
| [litrs](https://github.com/LukasKalbertodt/litrs) | 1.0.1 | MIT OR Apache-2.0 | both |
| [lock_api](https://github.com/Amanieu/parking_lot) | 0.4.14 | MIT OR Apache-2.0 | both |
| [log](https://github.com/rust-lang/log) | 0.4.35 | MIT OR Apache-2.0 | both |
| [memchr](https://github.com/BurntSushi/memchr) | 2.8.3 | Unlicense OR MIT | both |
| [memmap2](https://github.com/RazrFalcon/memmap2-rs) | 0.9.12 | MIT OR Apache-2.0 | both |
| [miniz_oxide](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) | 0.8.9 | MIT OR Zlib OR Apache-2.0 | both |
| [miniz_oxide](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) | 0.9.1 | MIT OR Zlib OR Apache-2.0 | both |
| [moxcms](https://github.com/awxkee/moxcms.git) | 0.8.1 | BSD-3-Clause OR Apache-2.0 | both |
| [nohash-hasher](https://github.com/paritytech/nohash-hasher) | 0.2.0 | Apache-2.0 OR MIT | both |
| [num-bigint](https://github.com/rust-num/num-bigint) | 0.5.1 | MIT OR Apache-2.0 | both |
| [num-conv](https://github.com/jhpratt/num-conv) | 0.2.2 | MIT OR Apache-2.0 | both |
| [num-integer](https://github.com/rust-num/num-integer) | 0.1.47 | MIT OR Apache-2.0 | both |
| [num-traits](https://github.com/rust-num/num-traits) | 0.2.19 | MIT OR Apache-2.0 | both |
| [num_enum](https://github.com/illicitonion/num_enum) | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | both |
| [num_enum_derive](https://github.com/illicitonion/num_enum) | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | both |
| [num_threads](https://github.com/jhpratt/num_threads) | 0.1.8 | MIT OR Apache-2.0 | Mac |
| [objc-sys](https://github.com/madsmtm/objc2) | 0.3.5 | MIT | Mac |
| [objc2](https://github.com/madsmtm/objc2) | 0.5.3 | MIT | Mac |
| [objc2](https://github.com/madsmtm/objc2) | 0.6.5 | MIT | Mac |
| [objc2-app-kit](https://github.com/madsmtm/objc2) | 0.2.2 | MIT | Mac |
| [objc2-app-kit](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | Mac |
| [objc2-core-data](https://github.com/madsmtm/objc2) | 0.2.2 | MIT | Mac |
| [objc2-core-foundation](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | Mac |
| [objc2-core-image](https://github.com/madsmtm/objc2) | 0.2.2 | MIT | Mac |
| [objc2-encode](https://github.com/madsmtm/objc2) | 4.1.0 | MIT | Mac |
| [objc2-foundation](https://github.com/madsmtm/objc2) | 0.2.2 | MIT | Mac |
| [objc2-foundation](https://github.com/madsmtm/objc2) | 0.3.2 | MIT | Mac |
| [objc2-metal](https://github.com/madsmtm/objc2) | 0.2.2 | MIT | Mac |
| [objc2-quartz-core](https://github.com/madsmtm/objc2) | 0.2.2 | MIT | Mac |
| [objc2-uniform-type-identifiers](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | Mac |
| [once_cell](https://github.com/matklad/once_cell) | 1.21.4 | MIT OR Apache-2.0 | both |
| [oneshot](https://github.com/faern/oneshot) | 0.2.1 | MIT OR Apache-2.0 | both |
| [parking](https://github.com/smol-rs/parking) | 2.2.1 | Apache-2.0 OR MIT | both |
| [parking_lot](https://github.com/Amanieu/parking_lot) | 0.12.5 | MIT OR Apache-2.0 | both |
| [parking_lot_core](https://github.com/Amanieu/parking_lot) | 0.9.12 | MIT OR Apache-2.0 | both |
| [paste](https://github.com/dtolnay/paste) | 1.0.15 | MIT OR Apache-2.0 | both |
| [pastey](https://github.com/as1100k/pastey) | 0.2.3 | MIT OR Apache-2.0 | both |
| [peniko](https://github.com/linebender/peniko) | 0.6.1 | Apache-2.0 OR MIT | both |
| [phf](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | both |
| [phf_generator](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | both |
| [phf_macros](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | both |
| [phf_shared](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | both |
| [pin-project](https://github.com/taiki-e/pin-project) | 1.2.0 | Apache-2.0 OR MIT | both |
| [pin-project-internal](https://github.com/taiki-e/pin-project) | 1.2.0 | Apache-2.0 OR MIT | both |
| [pin-project-lite](https://github.com/taiki-e/pin-project-lite) | 0.2.18 | Apache-2.0 OR MIT | both |
| [png](https://github.com/image-rs/image-png) | 0.18.1 | MIT OR Apache-2.0 | both |
| [polycool](https://github.com/linebender/kurbo) | 0.4.0 | MIT OR Apache-2.0 | both |
| [portable-atomic](https://github.com/taiki-e/portable-atomic) | 1.15.0 | Apache-2.0 OR MIT | both |
| [potential_utf](https://github.com/unicode-org/icu4x) | 0.1.6 | Unicode-3.0 | both |
| [powerfmt](https://github.com/jhpratt/powerfmt) | 0.2.1 | MIT OR Apache-2.0 | both |
| [proc-macro-crate](https://github.com/bkchr/proc-macro-crate) | 3.5.0 | MIT OR Apache-2.0 | both |
| [proc-macro2](https://github.com/dtolnay/proc-macro2) | 1.0.107 | MIT OR Apache-2.0 | both |
| [proc-macro2-diagnostics](https://github.com/SergioBenitez/proc-macro2-diagnostics) | 0.10.1 | MIT OR Apache-2.0 | both |
| [profiling](https://github.com/aclysma/profiling) | 1.0.18 | MIT OR Apache-2.0 | both |
| [pxfm](https://github.com/awxkee/pxfm) | 0.1.30 | BSD-3-Clause OR Apache-2.0 | both |
| [quick-error](http://github.com/tailhook/quick-error) | 2.0.1 | MIT OR Apache-2.0 | both |
| [quote](https://github.com/dtolnay/quote) | 1.0.47 | MIT OR Apache-2.0 | both |
| [rand](https://github.com/rust-random/rand) | 0.10.4 | MIT OR Apache-2.0 | both |
| [rand_core](https://github.com/rust-random/rand_core) | 0.10.1 | MIT OR Apache-2.0 | both |
| [rangemap](https://github.com/jeffparsons/rangemap) | 1.8.0 | MIT OR Apache-2.0 | both |
| [raw-window-handle](https://github.com/rust-windowing/raw-window-handle) | 0.6.2 | MIT OR Apache-2.0 OR Zlib | both |
| [rayon](https://github.com/rayon-rs/rayon) | 1.12.0 | MIT OR Apache-2.0 | both |
| [rayon-core](https://github.com/rayon-rs/rayon) | 1.13.0 | MIT OR Apache-2.0 | both |
| [read-fonts](https://github.com/googlefonts/fontations) | 0.37.0 | MIT OR Apache-2.0 | both |
| [read-fonts](https://github.com/googlefonts/fontations) | 0.41.0 | MIT OR Apache-2.0 | both |
| [regress](https://github.com/ridiculousfish/regress) | 0.12.0 | MIT OR Apache-2.0 | both |
| [rfd](https://github.com/PolyMeilex/rfd) | 0.18.0 | MIT | both |
| [roxmltree](https://github.com/RazrFalcon/roxmltree) | 0.20.0 | MIT OR Apache-2.0 | both |
| [rustc-hash](https://github.com/rust-lang/rustc-hash) | 2.1.3 | Apache-2.0 OR MIT | both |
| [rustc_version](https://github.com/djc/rustc-version-rs) | 0.4.1 | MIT OR Apache-2.0 | both |
| [rustversion](https://github.com/dtolnay/rustversion) | 1.0.23 | MIT OR Apache-2.0 | both |
| [ryu-js](https://github.com/boa-dev/ryu-js) | 1.0.4 | Apache-2.0 OR BSL-1.0 | both |
| [scopeguard](https://github.com/bluss/scopeguard) | 1.2.0 | MIT OR Apache-2.0 | both |
| [self_cell](https://github.com/Voultapher/self_cell) | 1.3.0 | Apache-2.0 OR GPL-2.0-only | both |
| [semver](https://github.com/dtolnay/semver) | 1.0.28 | MIT OR Apache-2.0 | both |
| [serde](https://github.com/serde-rs/serde) | 1.0.229 | MIT OR Apache-2.0 | both |
| [serde_core](https://github.com/serde-rs/serde) | 1.0.229 | MIT OR Apache-2.0 | both |
| [serde_derive](https://github.com/serde-rs/serde) | 1.0.229 | MIT OR Apache-2.0 | both |
| [serde_json](https://github.com/serde-rs/json) | 1.0.154 | MIT OR Apache-2.0 | both |
| [simd-adler32](https://github.com/mcountryman/simd-adler32) | 0.3.10 | MIT | both |
| [siphasher](https://github.com/jedisct1/rust-siphash) | 1.0.4 | MIT OR Apache-2.0 | both |
| [skrifa](https://github.com/googlefonts/fontations) | 0.40.0 | MIT OR Apache-2.0 | both |
| [skrifa](https://github.com/googlefonts/fontations) | 0.44.0 | MIT OR Apache-2.0 | both |
| [slotmap](https://github.com/orlp/slotmap) | 1.1.1 | Zlib | both |
| [small_btree](https://github.com/boa-dev/boa) | 0.1.0 | Unlicense OR MIT | both |
| [smallvec](https://github.com/smallvec/smallvec) | 1.16.6 | MIT OR Apache-2.0 | both |
| [smol_str](https://github.com/rust-analyzer/smol_str) | 0.2.2 | MIT OR Apache-2.0 | both |
| [smol_str](https://github.com/rust-lang/rust-analyzer/tree/master/lib/smol_str) | 0.3.7 | MIT OR Apache-2.0 | both |
| [stable_deref_trait](https://github.com/storyyeller/stable_deref_trait) | 1.2.1 | MIT OR Apache-2.0 | both |
| [static_assertions](https://github.com/nvzqz/static-assertions-rs) | 1.1.0 | MIT OR Apache-2.0 | both |
| [strict-num](https://github.com/RazrFalcon/strict-num) | 0.1.1 | MIT | both |
| [strum](https://github.com/Peternator7/strum) | 0.28.0 | MIT | both |
| [strum_macros](https://github.com/Peternator7/strum) | 0.28.0 | MIT | both |
| [swash](https://github.com/dfrg/swash) | 0.2.10 | Apache-2.0 OR MIT | both |
| [syn](https://github.com/dtolnay/syn) | 2.0.119 | MIT OR Apache-2.0 | both |
| [syn](https://github.com/dtolnay/syn) | 3.0.10 | MIT OR Apache-2.0 | both |
| [synstructure](https://github.com/mystor/synstructure) | 0.14.0 | MIT | both |
| [sys-locale](https://github.com/1Password/sys-locale) | 0.3.2 | MIT OR Apache-2.0 | both |
| [tag_ptr](https://github.com/boa-dev/boa) | 0.1.0 | Unlicense OR MIT | both |
| [tap](https://github.com/myrrlyn/tap) | 1.0.1 | MIT | both |
| [temporal_rs](https://github.com/boa-dev/temporal) | 0.2.6 | MIT OR Apache-2.0 | both |
| [thin-vec](https://github.com/mozilla/thin-vec) | 0.2.21 | MIT OR Apache-2.0 | both |
| [thiserror](https://github.com/dtolnay/thiserror) | 2.0.21 | MIT OR Apache-2.0 | both |
| [thiserror-impl](https://github.com/dtolnay/thiserror) | 2.0.21 | MIT OR Apache-2.0 | both |
| [tiff](https://github.com/image-rs/image-tiff) | 0.11.3 | MIT | both |
| [time](https://github.com/time-rs/time) | 0.3.55 | MIT OR Apache-2.0 | both |
| [time-core](https://github.com/time-rs/time) | 0.1.9 | MIT OR Apache-2.0 | both |
| [time-macros](https://github.com/time-rs/time) | 0.2.32 | MIT OR Apache-2.0 | both |
| [timezone_provider](https://github.com/boa-dev/temporal) | 0.2.6 | MIT OR Apache-2.0 | both |
| [tiny-skia](https://github.com/linebender/tiny-skia) | 0.12.0 | BSD-3-Clause | both |
| [tiny-skia-path](https://github.com/linebender/tiny-skia/tree/master/path) | 0.12.0 | BSD-3-Clause | both |
| [tinystr](https://github.com/unicode-org/icu4x) | 0.8.5 | Unicode-3.0 | both |
| [tinyvec](https://github.com/Lokathor/tinyvec) | 1.13.3 | Zlib OR Apache-2.0 OR MIT | both |
| [toml_datetime](https://github.com/toml-rs/toml) | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | both |
| [toml_edit](https://github.com/toml-rs/toml) | 0.25.20+spec-1.1.0 | MIT OR Apache-2.0 | both |
| [toml_parser](https://github.com/toml-rs/toml) | 1.1.6+spec-1.1.0 | MIT OR Apache-2.0 | both |
| [tracing](https://github.com/tokio-rs/tracing) | 0.1.44 | MIT | both |
| [tracing-attributes](https://github.com/tokio-rs/tracing) | 0.1.31 | MIT | both |
| [tracing-core](https://github.com/tokio-rs/tracing) | 0.1.36 | MIT | both |
| [ttf-parser](https://github.com/harfbuzz/ttf-parser) | 0.25.1 | MIT OR Apache-2.0 | both |
| [unicode-bidi](https://github.com/servo/unicode-bidi) | 0.3.18 | MIT OR Apache-2.0 | both |
| [unicode-general-category](https://github.com/yeslogic/unicode-general-category) | 1.1.0 | Apache-2.0 | both |
| [unicode-ident](https://github.com/dtolnay/unicode-ident) | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | both |
| [unicode-linebreak](https://github.com/axelf4/unicode-linebreak) | 0.1.5 | Apache-2.0 | both |
| [unicode-properties](https://github.com/unicode-rs/unicode-properties) | 0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 | both |
| [unicode-script](https://github.com/unicode-rs/unicode-script) | 0.5.9 | MIT OR Apache-2.0 | both |
| [unicode-segmentation](https://github.com/unicode-rs/unicode-segmentation) | 1.13.3 | MIT OR Apache-2.0 | both |
| [utf16_iter](https://github.com/hsivonen/utf16_iter) | 1.1.0 | Apache-2.0 OR MIT | both |
| [utf8_iter](https://github.com/hsivonen/utf8_iter) | 1.1.0 | Apache-2.0 OR MIT | both |
| [utf_types](https://github.com/hsivonen/utf_types) | 1.0.0 | Apache-2.0 OR MIT | both |
| [uuid](https://github.com/uuid-rs/uuid) | 1.29.3 | Apache-2.0 OR MIT | both |
| [vello_common](https://github.com/linebender/vello) | 0.2.0 | Apache-2.0 OR MIT | both |
| [vello_cpu](https://github.com/linebender/vello) | 0.2.0 | Apache-2.0 OR MIT | both |
| [version_check](https://github.com/SergioBenitez/version_check) | 0.9.5 | MIT OR Apache-2.0 | both |
| [web-time](https://github.com/daxpedda/web-time) | 1.1.0 | MIT OR Apache-2.0 | both |
| [weezl](https://github.com/image-rs/weezl) | 0.1.12 | MIT OR Apache-2.0 | both |
| [windows](https://github.com/microsoft/windows-rs) | 0.62.2 | MIT OR Apache-2.0 | Windows |
| [windows-collections](https://github.com/microsoft/windows-rs) | 0.3.2 | MIT OR Apache-2.0 | Windows |
| [windows-core](https://github.com/microsoft/windows-rs) | 0.62.2 | MIT OR Apache-2.0 | Windows |
| [windows-future](https://github.com/microsoft/windows-rs) | 0.3.2 | MIT OR Apache-2.0 | Windows |
| [windows-implement](https://github.com/microsoft/windows-rs) | 0.60.2 | MIT OR Apache-2.0 | Windows |
| [windows-interface](https://github.com/microsoft/windows-rs) | 0.59.3 | MIT OR Apache-2.0 | Windows |
| [windows-link](https://github.com/microsoft/windows-rs) | 0.2.1 | MIT OR Apache-2.0 | Windows |
| [windows-numerics](https://github.com/microsoft/windows-rs) | 0.3.1 | MIT OR Apache-2.0 | Windows |
| [windows-result](https://github.com/microsoft/windows-rs) | 0.4.1 | MIT OR Apache-2.0 | Windows |
| [windows-strings](https://github.com/microsoft/windows-rs) | 0.5.1 | MIT OR Apache-2.0 | Windows |
| [windows-sys](https://github.com/microsoft/windows-rs) | 0.52.0 | MIT OR Apache-2.0 | Windows |
| [windows-sys](https://github.com/microsoft/windows-rs) | 0.61.2 | MIT OR Apache-2.0 | Windows |
| [windows-targets](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | Windows |
| [windows-threading](https://github.com/microsoft/windows-rs) | 0.2.1 | MIT OR Apache-2.0 | Windows |
| [windows_x86_64_msvc](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | Windows |
| [winit](https://github.com/rust-windowing/winit) | 0.30.13 | Apache-2.0 | both |
| [winnow](https://github.com/winnow-rs/winnow) | 1.0.5 | MIT | both |
| [write16](https://github.com/hsivonen/write16) | 1.0.0 | Apache-2.0 OR MIT | both |
| [writeable](https://github.com/unicode-org/icu4x) | 0.6.4 | Unicode-3.0 | both |
| [xml-rs](https://github.com/kornelski/xml-rs) | 0.8.29 | MIT | Windows |
| [xsum](https://github.com/Gumichocopengin8/xsum.rs) | 0.1.6 | MIT | both |
| [yazi](https://github.com/dfrg/yazi) | 0.2.2 | Apache-2.0 OR MIT | both |
| [yoke](https://github.com/unicode-org/icu4x) | 0.8.4 | Unicode-3.0 | both |
| [yoke-derive](https://github.com/unicode-org/icu4x) | 0.8.4 | Unicode-3.0 | both |
| [zeno](https://github.com/dfrg/zeno) | 0.3.3 | Apache-2.0 OR MIT | both |
| [zerocopy](https://github.com/google/zerocopy) | 0.8.64 | BSD-2-Clause OR Apache-2.0 OR MIT | both |
| [zerocopy-derive](https://github.com/google/zerocopy) | 0.8.64 | BSD-2-Clause OR Apache-2.0 OR MIT | both |
| [zerofrom](https://github.com/unicode-org/icu4x) | 0.1.8 | Unicode-3.0 | both |
| [zerofrom-derive](https://github.com/unicode-org/icu4x) | 0.1.8 | Unicode-3.0 | both |
| [zerotrie](https://github.com/unicode-org/icu4x) | 0.2.5 | Unicode-3.0 | both |
| [zerovec](https://github.com/unicode-org/icu4x) | 0.11.9 | Unicode-3.0 | both |
| [zerovec-derive](https://github.com/unicode-org/icu4x) | 0.11.7 | Unicode-3.0 | both |
| [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) | 0.6.8 | Zlib | both |
| [zmij](https://github.com/dtolnay/zmij) | 1.0.23 | MIT | both |
| [zune-core](https://github.com/etemesi254/zune-image) | 0.5.3 | MIT OR Apache-2.0 OR Zlib | both |
| [zune-jpeg](https://github.com/etemesi254/zune-image/tree/dev/crates/zune-jpeg) | 0.5.15 | MIT OR Apache-2.0 OR Zlib | both |
