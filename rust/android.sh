#!/bin/sh
# Wavy-Flo for Android, out of the same source as on a computer: builds its library and
# makes of it what a phone or a tablet installs. On a Mac or on Linux (on Windows with the
# sh that comes with Git), with Rust's part for it (rustup target add
# aarch64-linux-android) and Google's NDK: where ANDROID_NDK_HOME says, or in
# target/android-sdk/sdk/ndk. Android 8 and later, 64 bits.
#   sh rust/android.sh              target/android/Wavy-Flo.apk, to be tried out: a computer
#                                   it is joined to may look into it and start it with words
#   ... full                        the way it is given to others (as build.sh full)
#   sh rust/android.sh install      the one made last onto the device that is joined to this
#                                   computer with "USB debugging" on, or the emulator
# It is signed with a key made here the first time (wavy_android/key, never to be handed
# on): only one signed with the same replaces it on a device and keeps what is in it.
set -e
cd "$(dirname "$0")"
kit=target/android-sdk/sdk
apk=target/android/Wavy-Flo.apk

if [ "$1" = install ]; then
  adb="$(command -v adb || echo "$kit/platform-tools/adb")"
  "$adb" ${2:+-s "$2"} install -r "$apk"
  exit
fi

ndk="$ANDROID_NDK_HOME"
[ -n "$ndk" ] || ndk="$(ls -d "$PWD/$kit"/ndk/* 2> /dev/null | tail -1)"
[ -d "$ndk/toolchains/llvm/prebuilt" ] || { echo "No Android NDK: put one into $kit/ndk or say where it is by ANDROID_NDK_HOME."; exit 1; }
tools="$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/bin | head -1)"
end=; [ -f "$tools/aarch64-linux-android26-clang.cmd" ] && end=.cmd
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$tools/aarch64-linux-android26-clang$end"
if [ "$1" = full ]; then
  given=given
  unset CARGO_PROFILE_RELEASE_INCREMENTAL CARGO_PROFILE_RELEASE_CODEGEN_UNITS
else
  given=
  export CARGO_PROFILE_RELEASE_INCREMENTAL=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
fi
out="${CARGO_TARGET_DIR:-target}"
cargo="$HOME/.cargo/bin/cargo"
{
  "$cargo" build --release --offline --target aarch64-linux-android -p wavy_android --example wavy_flo --features built_in &&
  "$cargo" build --release --offline -p wavy_pack
} > ../build-log-android.txt 2>&1 || {
  grep -E "^error" -A9 ../build-log-android.txt | head -60
  exit 1
}
mkdir -p target/android
"$tools/llvm-strip" --strip-debug -o target/android/libwavy_flo.so "$out/aarch64-linux-android/release/examples/libwavy_flo.so"
sh ../tools/tanpa-nama.sh target/android/libwavy_flo.so
"$out/release/wavy_pack" target/android/libwavy_flo.so ../resources/shipped ../resources/wavy-flo.png wavy_android/key "$apk" $given
echo "$PWD/$apk: $(sed -n 's/^version = "\(.*\)"/\1/p' wavy_app/Cargo.toml | head -1), $(du -sh "$apk" | cut -f1 | tr -d ' ')"
