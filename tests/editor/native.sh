#!/bin/bash
# Run from the repository root on an Apple Silicon Mac with Xcode 27.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sdk=macosx
target=arm64-apple-macos27.0
lib=target/release
out=$work/Native
case "${1:-macos}" in
    macos) cargo build --release -p calcium-ffi ;;
    ios)
        device=${2:?Supply a booted iOS simulator UDID}
        sdk=iphonesimulator
        target=arm64-apple-ios27.0-simulator
        lib=target/aarch64-apple-ios-sim/release
        cargo build --release -p calcium-ffi --target aarch64-apple-ios-sim
        app=$work/Native.app
        mkdir "$app"
        out=$app/Native
        ;;
    *) echo 'Usage: native.sh [macos | ios UDID]' >&2; exit 1 ;;
esac

sources=()
for file in apps/Calcium/Sources/*.swift; do
    [[ $file == */CalciumApp.swift ]] || sources+=("$file")
done
xcrun --sdk "$sdk" swiftc -parse-as-library -swift-version 6 -target "$target" \
    -I crates/calcium-ffi/include -L "$lib" -lcalcium_ffi \
    "${sources[@]}" tests/editor/native.swift -o "$out"

if [[ $sdk == macosx ]]; then
    "$out"
    exit
fi
id=org.calcium.NativeChecks
cat >"$app/Info.plist" <<PLIST
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>$id</string>
<key>CFBundleExecutable</key><string>Native</string>
<key>CFBundleName</key><string>Native</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>UILaunchScreen</key><dict/>
<key>UIApplicationSceneManifest</key><dict><key>UIApplicationSupportsMultipleScenes</key><false/></dict>
</dict></plist>
PLIST
codesign -s - --force "$app"
xcrun simctl install "$device" "$app"
xcrun simctl launch --console "$device" "$id" | tee "$work/log"
grep -q "Native editor checks passed" "$work/log"
