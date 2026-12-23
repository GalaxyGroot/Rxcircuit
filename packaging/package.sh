#!/usr/bin/env bash
# package.sh - build the release package for this OS into Rxcircuit/dist/.
#
#   packaging/package.sh                 macOS: Rxcircuit.app + zip (see macos/build_app.sh)
#                                        Windows (Git Bash): Rxcircuit-<v>-windows-x86_64.zip
#                                        Linux: Rxcircuit-<v>-linux-<arch>.tar.gz
#   TARGET=<rust target triple> packaging/package.sh   cross-build for that target
#
# Every package holds the rxcircuit binary, XCircuit's runtime library (runtime/lib: fonts,
# .lps libraries, Tcl scripts, toolbar pixmaps), a launcher that opens the GUI, LICENSE
# and README.md. rxcircuit finds the library next to itself (see default_env in
# crates/rxc-cli/src/main.rs).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
[ -d /opt/homebrew/opt/rustup/bin ] && export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
TARGET=${TARGET:-}
DIST="$ROOT/dist"
mkdir -p "$DIST"

build() {
  if [ -n "$TARGET" ]; then
    (cd "$ROOT" && cargo build --release -p rxc-cli --target "$TARGET")
    echo "$ROOT/target/$TARGET/release"
  else
    (cd "$ROOT" && cargo build --release -p rxc-cli)
    echo "$ROOT/target/release"
  fi
}

case "$(uname -s)" in
  Darwin)
    TARGET="$TARGET" "$HERE/macos/build_app.sh"
    ;;
  MINGW*|MSYS*|CYGWIN*)
    OUT=$(build | tail -1)
    NAME="Rxcircuit-$VERSION-windows-x86_64"
    STAGE="$DIST/$NAME"
    rm -rf "$STAGE" "$DIST/$NAME.zip"
    mkdir -p "$STAGE/lib"
    cp "$OUT/rxcircuit.exe" "$OUT/rxcircuit-gui.exe" "$STAGE/"
    cp -R "$ROOT/runtime/lib/." "$STAGE/lib/"
    cp "$ROOT/LICENSE" "$ROOT/README.md" "$STAGE/"
    cp "$HERE/windows/rxcircuit.ico" "$STAGE/"
    # double-click rxcircuit-gui.exe for the window; rxcircuit.exe is the command-line tool.
    # The .cmd stays for those who already use it.
    printf '@echo off\r\nstart "" "%%~dp0rxcircuit-gui.exe" %%*\r\n' > "$STAGE/Rxcircuit.cmd"
    (cd "$DIST" && powershell -NoProfile -Command \
      "Compress-Archive -Path '$NAME' -DestinationPath '$NAME.zip' -Force")
    echo "== $DIST/$NAME.zip"
    ;;
  Linux)
    OUT=$(build | tail -1)
    ARCH=$(uname -m)
    case "$TARGET" in aarch64-*) ARCH=aarch64 ;; x86_64-*) ARCH=x86_64 ;; esac
    NAME="Rxcircuit-$VERSION-linux-$ARCH"
    STAGE="$DIST/$NAME"
    rm -rf "$STAGE" "$DIST/$NAME.tar.gz"
    mkdir -p "$STAGE/bin" "$STAGE/share/rxcircuit" "$STAGE/share/applications"
    cp "$OUT/rxcircuit" "$STAGE/bin/"
    cp -R "$ROOT/runtime/lib/." "$STAGE/share/rxcircuit/"
    cp "$ROOT/LICENSE" "$ROOT/README.md" "$STAGE/"
    cat > "$STAGE/bin/rxcircuit-gui" <<'EOS'
#!/bin/sh
exec "$(dirname "$(readlink -f "$0")")/rxcircuit" gui "$@"
EOS
    chmod +x "$STAGE/bin/rxcircuit-gui"
    cat > "$STAGE/share/applications/rxcircuit.desktop" <<EOS
[Desktop Entry]
Type=Application
Name=Rxcircuit
Comment=Circuit schematic editor (XCircuit in Rust)
Exec=rxcircuit-gui %f
Icon=rxcircuit
Categories=Graphics;Electronics;Engineering;
EOS
    cp "$ROOT/runtime/lib/pixmaps/xcircuit.png" "$STAGE/share/rxcircuit/rxcircuit.png" 2>/dev/null || true
    tar -C "$DIST" -czf "$DIST/$NAME.tar.gz" "$NAME"
    echo "== $DIST/$NAME.tar.gz"
    ;;
  *)
    echo "unsupported OS: $(uname -s)" >&2
    exit 2
    ;;
esac
