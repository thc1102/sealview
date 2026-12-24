#!/usr/bin/env bash
set -euo pipefail

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)"
if [ -z "$VERSION" ]; then
  echo "无法从 Cargo.toml 读取版本号" >&2
  exit 1
fi
NAME="sealview-${VERSION}-linux-x86_64"
DIST_ROOT="$ROOT/dist"
PKG="$DIST_ROOT/$NAME"

if [ "$PKG" != "$ROOT/dist/$NAME" ]; then
  echo "拒绝删除意外的路径：$PKG" >&2
  exit 1
fi

"$ROOT/scripts/build-release.sh"

rm -rf "$PKG"
mkdir -p "$PKG/docs/screenshots" "$PKG/demo" "$PKG/vendor/pdfium" \
  "$PKG/crates/sealview-gui/assets"

install -m 755 "$ROOT/target/release/sealview-viewer" "$PKG/sealview-viewer"
install -m 755 "$ROOT/target/release/sealview" "$PKG/sealview"
install -m 755 "$ROOT/scripts/run-viewer.sh" "$PKG/run-viewer.sh"
install -m 644 "$ROOT/vendor/pdfium/lib/libpdfium.so" "$PKG/libpdfium.so"
install -m 644 "$ROOT/vendor/pdfium/LICENSE" "$PKG/vendor/pdfium/LICENSE"
install -m 644 "$ROOT/vendor/pdfium/VERSION" "$PKG/vendor/pdfium/VERSION"
mkdir -p "$PKG/vendor/eframe"
for f in LICENSE-MIT LICENSE-APACHE PATCH_NOTES.md; do
  install -m 644 "$ROOT/vendor/eframe/$f" "$PKG/vendor/eframe/$f"
done
install -m 644 "$ROOT/crates/sealview-gui/assets/icon.png" "$PKG/icon.png"
install -m 644 "$ROOT/crates/sealview-gui/assets/DroidSansFallbackFull.LICENSE.txt" \
  "$PKG/crates/sealview-gui/assets/DroidSansFallbackFull.LICENSE.txt"

if [ -f "$ROOT/docs/PACKAGE_README.md" ]; then
  install -m 644 "$ROOT/docs/PACKAGE_README.md" "$PKG/README.md"
else
  install -m 644 "$ROOT/README.md" "$PKG/README.md"
fi

cp -a "$ROOT/docs/FORMAT.md" "$PKG/docs/FORMAT.md"
cp -a "$ROOT/docs/THREAT_MODEL.md" "$PKG/docs/THREAT_MODEL.md"
cp -a "$ROOT/docs/WINDOWS_BUILD.md" "$PKG/docs/WINDOWS_BUILD.md"
cp -a "$ROOT/docs/GLIBC_COMPAT.md" "$PKG/docs/GLIBC_COMPAT.md"
if [ -d "$ROOT/docs/screenshots" ]; then
  cp -a "$ROOT/docs/screenshots/." "$PKG/docs/screenshots/"
fi
cp -a "$ROOT/demo/." "$PKG/demo/"
install -m 644 "$ROOT/THIRD_PARTY_NOTICES.md" "$PKG/THIRD_PARTY_NOTICES.md"

# Optional: a minimal Debian image may not have libxkbcommon-x11. Bundling the
# two X11 helper libraries makes the release self-contained for that case.
RUNTIME_LIBS_DIR="${SEALVIEW_RUNTIME_LIBS:-}"
if [ -n "$RUNTIME_LIBS_DIR" ] && [ -d "$RUNTIME_LIBS_DIR" ]; then
  mkdir -p "$PKG/runtime-libs"
  for pattern in 'libxkbcommon-x11.so*' 'libxcb-xkb.so*'; do
    # shellcheck disable=SC2086
    cp -a "$RUNTIME_LIBS_DIR"/$pattern "$PKG/runtime-libs/" 2>/dev/null || true
  done
fi

(
  cd "$DIST_ROOT"
  tar -czf "$NAME.tar.gz" "$NAME"
  sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256"
)

echo
echo "发布包：$DIST_ROOT/$NAME.tar.gz"
echo "校验：  $DIST_ROOT/$NAME.tar.gz.sha256"
