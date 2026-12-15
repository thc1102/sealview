#!/usr/bin/env bash
set -euo pipefail

# Works both from a source checkout (scripts/run-viewer.sh) and from an
# extracted release directory (run-viewer.sh next to the binaries).
SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT=""
BIN=""
for candidate in "$SCRIPT_DIR" "$SCRIPT_DIR/.."; do
  candidate="$(CDPATH= cd -- "$candidate" && pwd)"
  if [ -x "$candidate/target/release/sealview-viewer" ]; then
    ROOT="$candidate"
    BIN="$candidate/target/release/sealview-viewer"
    break
  fi
  if [ -x "$candidate/sealview-viewer" ]; then
    ROOT="$candidate"
    BIN="$candidate/sealview-viewer"
    break
  fi
done

if [ -z "$BIN" ]; then
  echo "未找到 sealview-viewer。请先运行 scripts/build-release.sh，或执行发布包中的 run-viewer.sh。" >&2
  exit 1
fi

if [ -z "${SEALVIEW_PDFIUM:-}" ]; then
  if [ -f "$ROOT/libpdfium.so" ]; then
    export SEALVIEW_PDFIUM="$ROOT/libpdfium.so"
  elif [ -f "$ROOT/vendor/pdfium/lib/libpdfium.so" ]; then
    export SEALVIEW_PDFIUM="$ROOT/vendor/pdfium/lib/libpdfium.so"
  fi
fi

# A minimal Linux image may lack libxkbcommon-x11; the release directory can
# ship the X11 helper libraries in runtime-libs/.
RUNTIME_LIBS="${SEALVIEW_RUNTIME_LIBS:-$ROOT/runtime-libs}"
if [ -d "$RUNTIME_LIBS" ]; then
  export LD_LIBRARY_PATH="$RUNTIME_LIBS${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi

exec "$BIN" "$@"
