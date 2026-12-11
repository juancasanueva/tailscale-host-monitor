#!/usr/bin/env bash
# Build thm-app in release mode and assemble "dist/Tailscale Host Monitor.app".
#
#   scripts/bundle.sh            build, strip, bundle, ad-hoc sign
#   CARGO=/path/to/cargo scripts/bundle.sh
#   SKIP_BUILD=1 scripts/bundle.sh   reuse target/release/thm-app
#
# The release profile keeps `strip = false` because rust-objcopy in Rust 1.100
# is broken on macOS; the bundled copy is stripped with the system `strip -x`.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

app_name="Tailscale Host Monitor"
bin_name="thm-app"
dist="$root/dist"
app="$dist/$app_name.app"
cargo="${CARGO:-cargo}"

die() { echo "bundle: $*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || die "macOS is required"
for tool in strip codesign plutil; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool not found (install the Xcode command-line tools)"
done

# Version from [workspace.package] in the workspace Cargo.toml.
version="$(awk '
  /^\[/ { in_pkg = ($0 == "[workspace.package]") }
  in_pkg && /^[[:space:]]*version[[:space:]]*=/ {
    sub(/^[^"]*"/, ""); sub(/".*$/, ""); print; exit
  }' Cargo.toml)"
[ -n "$version" ] || die "could not read [workspace.package] version from Cargo.toml"

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  command -v "$cargo" >/dev/null 2>&1 || die "cargo not found; set CARGO=/path/to/cargo"
  echo "bundle: cargo build --release -p $bin_name"
  "$cargo" build --release -p "$bin_name"
fi

target_dir="${CARGO_TARGET_DIR:-$root/target}"
binary="$target_dir/release/$bin_name"
[ -x "$binary" ] || die "missing $binary"

echo "bundle: assembling $app (version $version)"
mkdir -p "$dist"
# Replace only this script's own previous output.
if [ -e "$app" ]; then
  rm -rf "$app"
fi
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

sed "s/@VERSION@/$version/g" packaging/Info.plist.in > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist" || die "generated Info.plist is invalid"
printf 'APPL????' > "$app/Contents/PkgInfo"

cp "$binary" "$app/Contents/MacOS/$bin_name"
strip -x "$app/Contents/MacOS/$bin_name"
chmod 755 "$app/Contents/MacOS/$bin_name"

if [ -f packaging/AppIcon.icns ]; then
  cp packaging/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
else
  echo "bundle: warning: packaging/AppIcon.icns missing; run scripts/make-icon.sh" >&2
fi

# Ad-hoc signature: required on Apple silicon, no developer identity needed.
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"

size="$(du -sh "$app" | awk '{print $1}')"
echo "bundle: done → $app ($size)"
