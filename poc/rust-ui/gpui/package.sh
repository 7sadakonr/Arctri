#!/bin/sh
# Release build of the GPUI experiment in a minimal .app, to compare size and startup fairly.
set -eu
cd "$(dirname "$0")"
# With the Metal Toolchain installed (`xcodebuild -downloadComponent MetalToolchain`) make this `FEATURES=""`.
FEATURES="runtime-shaders"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../target}"
PATH="$HOME/.cargo/bin:$PATH" cargo build --release --features "$FEATURES"
app="$CARGO_TARGET_DIR/gpui-bundle/Arctri GPUI.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$CARGO_TARGET_DIR/release/arctri-gpui-poc" "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>arctri-gpui-poc</string>
  <key>CFBundleIdentifier</key><string>dev.arctri.poc.gpui</string>
  <key>CFBundleName</key><string>Arctri GPUI</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
echo "$app"
du -sk "$app"
