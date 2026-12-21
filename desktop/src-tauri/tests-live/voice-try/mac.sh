#!/bin/sh
# Builds the try as a Mac app, so that the system asks for the microphone by its name, runs it, and shows the table.
#   sh mac.sh [minutes=10]     build only: sh mac.sh build
set -e
cd "$(dirname "$0")"
cargo build --release
APP="target/Voice Try.app"
mkdir -p "$APP/Contents/MacOS"
cp target/release/voice-try "$APP/Contents/MacOS/"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.voice-try</string>
  <key>CFBundleName</key><string>Voice Try</string>
  <key>CFBundleExecutable</key><string>voice-try</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Voice Try records while it plays a voice, to hear whether the voice is left out.</string>
</dict></plist>
PLIST
codesign --force --sign - "$APP"
[ "$1" = build ] && exit 0
OUT="$HOME/voice-try-$(date +%H%M)"   # not on the Desktop: the system would ask for that too
open -W "$APP" --args "$OUT" "${1:-10}"
cat "$OUT/results.md"
echo "The recordings are in $OUT"
open "$OUT"
