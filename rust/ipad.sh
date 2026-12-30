#!/bin/sh
# Wavy-Flo for an iPad and an iPhone, out of the same source as on a computer: builds it
# and makes of it a program such a device takes. On a Mac with Xcode, and with Rust's part
# for it (rustup target add aarch64-apple-ios-sim aarch64-apple-ios).
#   sh rust/ipad.sh                 for the simulator: target/ipad/simulator/Wavy-Flo.app
#   sh rust/ipad.sh device          for a real one: target/ipad/device/Wavy-Flo.app. (It is
#                                   signed by nobody: Xcode signs it with a person's own
#                                   Apple account before a device takes it.)
#   ... full                        the way it is given to others (as build.sh full)
#   sh rust/ipad.sh install         onto the iPad that is connected, signed with the Apple
#                                   account Xcode is signed in with. Without this script:
#                                   open wavy_touch/Wavy-Flo.xcodeproj in Xcode, choose the
#                                   iPad above and press Run. A free account's signature
#                                   lasts seven days; then the same once more (what is in
#                                   the program's folder on the iPad stays).
set -e
cd "$(dirname "$0")"

# Xcode calls it so while it builds (Wavy-Flo.xcodeproj): what Xcode is to sign is laid
# where it looks for it.
if [ "$1" = for-xcode ]; then
  where=device
  [ "$PLATFORM_NAME" = iphonesimulator ] && where=simulator
  # (What Xcode tells its own compilers by the environment would lead Rust's astray.)
  env -i HOME="$HOME" PATH=/usr/bin:/bin:/usr/sbin:/sbin sh ipad.sh $where
  laid="$TARGET_BUILD_DIR/$WRAPPER_NAME"
  rm -rf "$laid/effects" "$laid/Scripts" "$laid/extensions"
  cp -R "target/ipad/$where/Wavy-Flo.app/" "$laid"
  rm -rf "$laid/_CodeSignature"
  plutil -replace CFBundleIdentifier -string "$PRODUCT_BUNDLE_IDENTIFIER" "$laid/Info.plist"
  exit
fi

if [ "$1" = install ]; then
  signed_in() { defaults read com.apple.dt.Xcode IDEProvisioningTeamByIdentifier 2> /dev/null | sed -n 's/^ *teamID = "*\([A-Z0-9]*\)"*;$/\1/p' | head -1; }
  team="$(signed_in)"
  # (Xcode writes down whose account it is once it has a project open.)
  [ -n "$team" ] || open -g -a Xcode wavy_touch/Wavy-Flo.xcodeproj
  for wait in 1 2 3 4 5 6 7 8 9 10; do [ -n "$team" ] || { sleep 2; team="$(signed_in)"; }; done
  [ -n "$team" ] || { echo "Xcode is not signed in with an Apple account: Xcode > Settings > Apple Accounts."; exit 1; }
  echo "DEVELOPMENT_TEAM = $team" > wavy_touch/Team.xcconfig
  told="$(mktemp -t wavy-flo)"
  xcrun devicectl list devices --filter "hardwareProperties.platform == 'iOS' AND connectionProperties.pairingState == 'paired' AND connectionProperties.tunnelState != 'unavailable'" --json-output "$told" > /dev/null
  ipad="$(plutil -extract result.devices.0.hardwareProperties.udid raw -o - "$told" 2> /dev/null)" || ipad=
  rm -f "$told"
  [ -n "$ipad" ] || { echo "No iPad is connected that trusts this Mac."; exit 1; }
  xcodebuild -project wavy_touch/Wavy-Flo.xcodeproj -scheme Wavy-Flo -destination "id=$ipad" -derivedDataPath target/ipad/xcode \
    -allowProvisioningUpdates -allowProvisioningDeviceRegistration build > ../build-log-ipad-xcode.txt 2>&1 || {
    grep -E "error:|^error" ../build-log-ipad-xcode.txt | sort -u | head -20
    exit 1
  }
  signed="target/ipad/xcode/Build/Products/Release-iphoneos/Wavy-Flo.app"
  codesign --verify --strict "$signed"
  xcrun devicectl device install app --device "$ipad" "$signed" > /dev/null
  echo "Installed: $(plutil -extract CFBundleShortVersionString raw -o - "$signed/Info.plist")"
  # (Whoever starts it before that, by a script again and again above all, has the iPad say
  # so each time, over whatever is on its screen.)
  echo "The first time the iPad has to be told to trust it: Settings > General > VPN & Device Management."
  exit
fi

where=simulator target=aarch64-apple-ios-sim platform=iPhoneSimulator
[ "$1" = device ] && { where=device target=aarch64-apple-ios platform=iPhoneOS; shift; }
# As old a system as it runs on: 16 (2022), which iPads of 2017 and later take.
export IPHONEOS_DEPLOYMENT_TARGET=16.0
if [ "$1" = full ]; then
  unset CARGO_PROFILE_RELEASE_INCREMENTAL CARGO_PROFILE_RELEASE_CODEGEN_UNITS
else
  export CARGO_PROFILE_RELEASE_INCREMENTAL=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
fi
out="${CARGO_TARGET_DIR:-target}"
"$HOME/.cargo/bin/cargo" build --release --offline --target $target -p wavy_touch --features built_in > ../build-log-ipad.txt 2>&1 || {
  grep -E "^error" -A9 ../build-log-ipad.txt | head -60
  exit 1
}
app="$out/ipad/$where/Wavy-Flo.app"
# (Made anew beside the old one, which goes when this one is whole.)
new="$out/ipad/$where/new.app"
rm -rf "$new"
mkdir -p "$new"
cp "$out/$target/release/Wavy-Flo" "$new/"
[ $where = simulator ] || strip -S -x "$new/Wavy-Flo"
sh ../tools/tanpa-nama.sh "$new/Wavy-Flo"
# What comes with the program lies beside it as on a computer; the packs are inside it.
cp -r ../resources/shipped/. "$new/"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' wavy_app/Cargo.toml | head -1)"
sed -e "s/@VERSION@/$version/g" -e "s/@PLATFORM@/$platform/" -e "s/@LEAST@/$IPHONEOS_DEPLOYMENT_TARGET/" wavy_touch/Info.plist > "$new/Info.plist"
plutil -lint -s "$new/Info.plist"
plutil -convert binary1 "$new/Info.plist"
printf 'APPL????' > "$new/PkgInfo"
# The logo, without see-through (an icon may have none), as large as each is asked for.
for icon in "Icon-60@2x 120" "Icon-60@3x 180" "Icon-76@2x~ipad 152" "Icon-83.5@2x~ipad 167"; do
  name="${icon% *}" size="${icon#* }"
  sips -s format jpeg -s formatOptions best -z "$size" "$size" ../resources/wavy-flo.png --out "$new/icon.jpg" > /dev/null
  sips -s format png "$new/icon.jpg" --out "$new/$name.png" > /dev/null
done
rm "$new/icon.jpg"
codesign --force --sign - --timestamp=none "$new" 2> /dev/null
rm -rf "$app"
mv "$new" "$app"
echo "$(cd "$app" && pwd): $version, $(du -sh "$app" | cut -f1 | tr -d ' ')"
