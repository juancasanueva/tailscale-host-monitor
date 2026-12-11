#!/usr/bin/env bash
# Regenerate packaging/AppIcon.icns from scripts/make-icon.swift.
#
# Needs only the Xcode command-line tools (swift, sips, iconutil).
# Usage: scripts/make-icon.sh [output.icns]
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${1:-$root/packaging/AppIcon.icns}"

for tool in swift sips iconutil; do
  command -v "$tool" >/dev/null 2>&1 || { echo "make-icon: $tool not found (install the Xcode command-line tools)" >&2; exit 1; }
done

work="$(mktemp -d "${TMPDIR:-/tmp}/thm-icon.XXXXXX")"
trap 'rm -rf "$work"' EXIT

master="$work/icon-1024.png"
# Keep the Swift module cache in the scratch directory, not the repository.
CLANG_MODULE_CACHE_PATH="$work/module-cache" swift "$root/scripts/make-icon.swift" "$master"

iconset="$work/AppIcon.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$master" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$master" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done

mkdir -p "$(dirname "$out")"
iconutil -c icns "$iconset" -o "$out"
echo "make-icon: wrote $out"
