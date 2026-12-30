#!/bin/sh
# Builds one effect pack and holds it to the C++ pack it replaces (wavy_parity).
#
#   sh parity.sh Stylize                 every effect of Wavy-Stylize, 40 random runs each
#   sh parity.sh Stylize --effect Threshold --runs 200
#
# The C++ DLLs are read from the folder CPP_EFFECTS names (the C++ build's effects).
cd "$(dirname "$0")"
pack="$1"; shift
[ -n "$pack" ] || { echo "usage: sh parity.sh <Pack> [wavy_parity options]"; exit 2; }
lower="$(printf %s "$pack" | tr A-Z a-z)"
: "${CPP_EFFECTS:?the folder with the effects of the C++ build, its Wavy-*.wfx}"
export CARGO_PROFILE_RELEASE_INCREMENTAL=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
"$HOME/.cargo/bin/cargo.exe" build --release --offline -p "wavy_$lower" -p wavy_parity > ../parity-build.txt 2>&1
code=$?
grep -E "^(error|warning)|Finished|could not|^\s+-->" ../parity-build.txt | head -40
[ $code -eq 0 ] || exit $code
mkdir -p target/release/effects
cp "target/release/wavy_$lower.dll" "target/release/effects/Wavy-$pack.wfx"
./target/release/wavy_parity.exe --cpp "$CPP_EFFECTS/Wavy-$pack.wfx" --rust "target/release/effects/Wavy-$pack.wfx" "$@"
