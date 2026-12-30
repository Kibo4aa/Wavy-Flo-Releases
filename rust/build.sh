#!/bin/sh
# Builds the program, its effect packs and the SDKs' sample plugins
# (target/release/effects), and puts beside it the files that come with it
# (../resources/shipped: Scripts, extensions, the text effects), with fast
# rebuilds while the interface is being worked on. `sh build.sh effects`: the
# packs and the samples alone, which the tests draw with. `sh build.sh full`: the
# way it is given to others: it takes two or three times as long, draws the same
# pictures up to a sixteenth faster, and the program is a tenth smaller.
# (CARGO_TARGET_DIR=target/full beside it: the quick build is kept.)
cd "$(dirname "$0")"
if [ "$1" = full ]; then
  shift
  unset CARGO_PROFILE_RELEASE_INCREMENTAL CARGO_PROFILE_RELEASE_CODEGEN_UNITS
else
  export CARGO_PROFILE_RELEASE_INCREMENTAL=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
fi
out="${CARGO_TARGET_DIR:-target}/release"
# What Cargo is called, and what it calls a library, on this system.
case "$(uname -s)" in
  Darwin) cargo=cargo before=lib after=.dylib ;;
  *) cargo=cargo.exe before= after=.dll ;;
esac
packs="color key lens motion noise pop stylize sway transition vfx wayang"
# The sample plugins of the SDKs (samples/), installed beside the packs as the
# Qt build installs them.
samples="invert:WavyInvert tint:WavyTint vertical_blur:WavyVerticalBlur host_halo:WavyHostHalo glass_wobble:WavyGlassWobble"
args="-p wavy_app"
[ "$1" = effects ] && { args=; shift; }
for p in $packs; do args="$args -p wavy_$p"; done
for s in $samples; do args="$args -p wavy_sample_${s%%:*}"; done
"$HOME/.cargo/bin/$cargo" build --release --offline $args "$@" > ../build-log.txt 2>&1
code=$?
grep -E "^(error|warning)|Finished|could not|^\s+-->" ../build-log.txt | head -40
[ $code -eq 0 ] || exit $code
mkdir -p "$out/effects"
# Only the files that come with Wavy-Flo are written: a person's own scripts,
# extensions and effects beside them stay as they are.
cp -r ../resources/shipped/. "$out/"
for p in $packs; do
  name="$(printf %s "$p" | cut -c1 | tr a-z A-Z)$(printf %s "$p" | cut -c2-)"
  [ "$p" = vfx ] && name=VFX
  cp "$out/${before}wavy_$p$after" "$out/effects/Wavy-$name.wfx"
done
for s in $samples; do
  cp "$out/${before}wavy_sample_${s%%:*}$after" "$out/effects/${s##*:}.wfx"
done
