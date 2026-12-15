#!/usr/bin/env bash
set -euo pipefail

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$ROOT"

: "${CARGO_BUILD_JOBS:=2}"
export CARGO_BUILD_JOBS

cargo build --release -p sealview-gui -p sealview-cli "$@"

echo
echo "构建完成："
echo "  $ROOT/target/release/sealview-viewer"
echo "  $ROOT/target/release/sealview"
echo
echo "运行：$ROOT/scripts/run-viewer.sh"
