#!/bin/bash
# phase.app for macOS 14 and newer, for Intel and Apple silicon in one.
#   scripts/package/mac.sh <output folder>      (builds both halves itself)
set -euo pipefail
out=$1
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
shown=${version%.0}; shown=${shown%.0}
export MACOSX_DEPLOYMENT_TARGET=14.0
targets=(x86_64-apple-darwin aarch64-apple-darwin)
rustup target add "${targets[@]}"
for t in "${targets[@]}"; do cargo build --release --target "$t" -p phase-app; done
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app=$work/phase.app/Contents
mkdir -p "$app/MacOS" "$app/Resources"
for f in phase phase-cli; do
  lipo -create -output "$app/MacOS/$f" "target/${targets[0]}/release/$f" "target/${targets[1]}/release/$f"
done
cp LICENSE "$app/Resources/"
set=$work/phase.iconset
mkdir "$set"
for n in 16 32 128 256 512; do
  cp "brand/icon-$n.png" "$set/icon_${n}x${n}.png"
  cp "brand/icon-$((n * 2)).png" "$set/icon_${n}x${n}@2x.png"
done
iconutil -c icns -o "$app/Resources/phase.icns" "$set"
cat > "$app/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>io.github.twayst0.phase</string>
<key>CFBundleName</key><string>phase</string>
<key>CFBundleDisplayName</key><string>phase</string>
<key>CFBundleExecutable</key><string>phase</string>
<key>CFBundleIconFile</key><string>phase</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$shown</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>LSUIElement</key><true/>
<key>NSHighResolutionCapable</key><true/>
<key>NSMicrophoneUsageDescription</key><string>phase listens while you speak to it.</string>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>
P
plutil -lint "$app/Info.plist"
# no Apple certificate: signed only so that Apple silicon runs it and macOS can tell it apart
codesign --force --sign - "$app/MacOS/phase-cli"
codesign --force --sign - "$work/phase.app"
codesign --verify --strict "$work/phase.app"
lipo -archs "$app/MacOS/phase"
ditto -c -k --keepParent "$work/phase.app" "$out/phase-macos.zip"
ls -l "$out"
