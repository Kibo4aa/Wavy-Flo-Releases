#!/bin/sh
# Puts the Mac version that is given to people together in a folder of its own: what
# `CARGO_TARGET_DIR=target/full sh build.sh full` made (in rust/), without the name of the
# account it was built in, signed for this Mac, and looked over.
#   sh tools/rakit-mac.sh dist/Wavy-Flo-Mac-<date>
# A folder whose Wavy-Flo somebody has open is left as it is.
set -e
root="$(cd "$(dirname "$0")/.." && pwd)"
made="$root/rust/target/full/release"
[ -n "$1" ] && [ -x "$made/Wavy-Flo-RS" ] || { echo "sh tools/rakit-mac.sh <folder>, after the full build" >&2; exit 1; }
case "$1" in /*) to="$1" ;; *) to="$PWD/$1" ;; esac
if pgrep -f "$to/Wavy-Flo-RS" > /dev/null; then echo "$to is open: left as it is" >&2; exit 1; fi
mkdir -p "$to"
cp "$made/Wavy-Flo-RS" "$made/PLUGINS.md" "$made/THIRD-PARTY.txt" "$to/"
for part in effects Scripts extensions; do mkdir -p "$to/$part"; cp -R "$made/$part/." "$to/$part/"; done
find "$to/Wavy-Flo-RS" "$to/effects" -type f | while read -r file; do
  file -b "$file" | grep -q "^Mach-O" || continue
  sh "$root/tools/tanpa-nama.sh" "$file"
  codesign -s - -f "$file" 2>&1 | grep -v "replacing existing signature" || true
  codesign -v "$file"
done
if LC_ALL=C grep -rlaF "$(basename "$HOME")" "$to"; then echo "the account's name is in the files above" >&2; exit 1; fi
echo "$to: $(find "$to" -type f | wc -l | tr -d ' ') files, $(du -sm "$to" | cut -f1) MB, signed"
