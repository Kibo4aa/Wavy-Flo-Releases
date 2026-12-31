#!/bin/sh
# Wavy-Flo RS for a Mac as it is given to people: an application, in a disk image it is
# dragged out of. (Windows' installer: make_msi.py.)
#
#     cd rust && CARGO_TARGET_DIR=target/full sh build.sh full && cd ..
#     sh installer/make_dmg.sh
#
# writes dist/Wavy-Flo-RS-<version>-mac.dmg. What goes in is what the .msi carries: the
# program, its effects, Scripts and extensions, PLUGINS.md, CREDITS.md and the licences
# (its own and those of the work by others in it), and no FFmpeg.
# They lie in the application's Resources, where the program looks for them
# (wavy_core's place.rs); it writes nothing in there, since what is changed is no longer
# what was signed.
#
# Signed for this Mac alone (`codesign -s -`): there is no Apple developer's account behind
# it, so the first time it is opened macOS says it could not check it, and it is let through
# in System Settings > Privacy & Security ("Open Anyway"). READ ME FIRST.txt says so.
set -e
root="$(cd "$(dirname "$0")/.." && pwd)"
made="$root/rust/target/full/release"
version="$(sed -n 's/^version *= *"\([0-9.]*\)".*/\1/p' "$root/rust/wavy_app/Cargo.toml" | head -1)"
[ -x "$made/Wavy-Flo-RS" ] || { echo "No $made/Wavy-Flo-RS: build it first (in rust/: CARGO_TARGET_DIR=target/full sh build.sh full)" >&2; exit 1; }
LC_ALL=C grep -aqF "$version" "$made/Wavy-Flo-RS" || { echo "The program in $made is not $version: build it again" >&2; exit 1; }
# (Laid out in a folder for passing things, which the system clears by itself.)
work="$(mktemp -d "${TMPDIR:-/tmp}/wavy-flo-mac.XXXXXX")"
app="$work/Wavy-Flo RS.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$root/dist"

cp "$made/Wavy-Flo-RS" "$app/Contents/MacOS/"
for part in effects Scripts extensions; do cp -R "$made/$part" "$app/Contents/Resources/"; done
cp "$made/PLUGINS.md" "$made/THIRD-PARTY.txt" "$root/CREDITS.md" "$root/resources/wavy-flo.icns" "$app/Contents/Resources/"
cp "$root/LICENSE" "$app/Contents/Resources/LICENSE.txt"
sed "s/@VERSION@/$version/g" "$root/installer/Info.plist" > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"
find "$app" -name .DS_Store -delete

# Without the name of the account it was built in; then signed, from the inside out.
find "$app/Contents/MacOS" "$app/Contents/Resources/effects" -type f | while read -r file; do
  file -b "$file" | grep -q "^Mach-O" || continue
  sh "$root/tools/tanpa-nama.sh" "$file"
  codesign -s - -f "$file" 2>&1 | grep -v "replacing existing signature" || true
done
if LC_ALL=C grep -rlaF "$(basename "$HOME")" "$app"; then echo "the account's name is in the files above" >&2; exit 1; fi
codesign -s - -f "$app" 2>&1 | grep -v "replacing existing signature" || true
codesign --verify --deep --strict "$app"

# What the image shows when it is opened.
ln -s /Applications "$work/Applications"
sed "s/@VERSION@/$version/g" "$root/installer/READ ME FIRST.txt" > "$work/READ ME FIRST.txt"
image="$root/dist/Wavy-Flo-RS-$version-mac.dmg"
hdiutil create -quiet -ov -volname "Wavy-Flo RS $version" -srcfolder "$work" -fs HFS+ -format ULMO "$image"
hdiutil verify -quiet "$image"
echo "$(basename "$image")  $(stat -f %z "$image") bytes  SHA-256 $(shasum -a 256 "$image" | cut -d' ' -f1)"
