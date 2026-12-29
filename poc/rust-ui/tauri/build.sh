#!/bin/sh
# Builds the Tauri experiment and puts it in a macOS app bundle. Prints the path of the app.
# CARGO_TARGET_DIR and CARGO_BUILD_JOBS are honoured; cargo is taken from PATH or ~/.cargo/bin.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
PATH="$PATH:$HOME/.cargo/bin"
target=${CARGO_TARGET_DIR:-$here/../target}

(cd "$repo" && node_modules/.bin/vite build --config "$here/vite.config.ts" --logLevel warn) >&2
# from inside poc/rust-ui so that rust-toolchain.toml applies
(cd "$here/src-tauri" && CARGO_TARGET_DIR="$target" cargo build --release --locked) >&2

app="$target/bundle/Arctri Tauri PoC.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$target/release/arctri-tauri-poc" "$app/Contents/MacOS/"

cat >"$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>arctri-tauri-poc</string>
  <key>CFBundleIdentifier</key><string>app.arctri.poc.tauri</string>
  <key>CFBundleName</key><string>Arctri Tauri PoC</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$app" >&2
echo "$app"
