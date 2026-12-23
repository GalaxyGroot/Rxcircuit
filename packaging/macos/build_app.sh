#!/usr/bin/env bash
# build_app.sh - build Rxcircuit.app (macOS) and a zip of it into Rxcircuit/dist/.
#
#   packaging/macos/build_app.sh            release build for this Mac's architecture
#
# The bundle contains the rxcircuit binary, a launcher that opens the GUI, XCircuit's
# library directory (fonts, .lps libraries, Tcl scripts, toolbar pixmaps; without the
# Windows Tcl/Tk runtime), the app icon and Info.plist. It is signed ad hoc (codesign -s -),
# which is enough to run it on this Mac; distribution needs a Developer ID and notarization.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)          # Rxcircuit/
LIB="$ROOT/runtime/lib"
ICON="$HERE/Rxcircuit.icns"
[ -d /opt/homebrew/opt/rustup/bin ] && export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
# TARGET=x86_64-apple-darwin (or aarch64-apple-darwin) cross-builds; default: this Mac
TARGET=${TARGET:-}
case "$TARGET" in
  x86_64-*) ARCH=x86_64 ;;
  aarch64-*) ARCH=arm64 ;;
  *) ARCH=$(uname -m) ;;
esac
DIST="$ROOT/dist"
APP="$DIST/Rxcircuit.app"

echo "== building rxcircuit $VERSION ($ARCH, release)"
if [ -n "$TARGET" ]; then
  (cd "$ROOT" && cargo build --release -p rxc-cli --target "$TARGET")
  BIN="$ROOT/target/$TARGET/release/rxcircuit"
else
  (cd "$ROOT" && cargo build --release -p rxc-cli)
  BIN="$ROOT/target/release/rxcircuit"
fi

echo "== assembling $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/lib"
# (macOS file systems ignore case: the binary must not be named like the launcher)
cp "$BIN" "$APP/Contents/MacOS/rxcircuit-bin"

# the GUI launcher: Finder starts the bundle without arguments
cat > "$APP/Contents/MacOS/Rxcircuit" <<'EOS'
#!/bin/sh
HERE="$(cd "$(dirname "$0")" && pwd)"
export XCIRCUIT_LIB_DIR="$HERE/../Resources/lib"
cd "$HOME" || exit 1
exec "$HERE/rxcircuit-bin" gui "$@"
EOS
chmod +x "$APP/Contents/MacOS/Rxcircuit"

# XCircuit's library directory, without the Windows runtime
rsync -a "$LIB/" "$APP/Contents/Resources/lib/"
[ -f "$ICON" ] && cp "$ICON" "$APP/Contents/Resources/Rxcircuit.icns"
cp "$ROOT/LICENSE" "$APP/Contents/Resources/LICENSE"

cat > "$APP/Contents/Info.plist" <<EOP
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Rxcircuit</string>
  <key>CFBundleDisplayName</key><string>Rxcircuit</string>
  <key>CFBundleIdentifier</key><string>org.rxcircuit.Rxcircuit</string>
  <key>CFBundleExecutable</key><string>Rxcircuit</string>
  <key>CFBundleIconFile</key><string>Rxcircuit</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>MIT License</string>
</dict>
</plist>
EOP

echo "== signing (ad hoc)"
codesign --force --deep -s - "$APP"
codesign --verify --deep "$APP" && echo "signature ok"

ZIP="$DIST/Rxcircuit-$VERSION-macos-$ARCH.zip"
rm -f "$ZIP"
(cd "$DIST" && ditto -c -k --keepParent Rxcircuit.app "$(basename "$ZIP")")
echo "== done"
du -sh "$APP" "$ZIP"
echo "open it with:  open \"$APP\""
