#!/bin/sh
# Builds a release of Tailscale Host Monitor for distribution outside the App
# Store: signs it with a Developer ID and the hardened runtime, notarizes it
# with Apple, staples the ticket, and checks the zip the way a user receives it.
#
# Needs an App Store Connect API key in the environment:
#   ASC_KEY_PATH   path to the AuthKey_<id>.p8 file
#   ASC_KEY_ID     the key's ID
#   ASC_ISSUER_ID  the issuer ID
# SIGN_IDENTITY overrides the signing identity (default: the first
# "Developer ID Application" identity in the keychain).
#
# Produces dist/Tailscale-Host-Monitor-<version>-macos-arm64.zip and prints
# its SHA-256 (also written next to it as <zip>.sha256).
set -eu
cd "$(dirname "$0")/.."

fail() { echo "release: $*" >&2; exit 1; }

: "${ASC_KEY_PATH:?set ASC_KEY_PATH to the App Store Connect API key (.p8)}"
: "${ASC_KEY_ID:?set ASC_KEY_ID}"
: "${ASC_ISSUER_ID:?set ASC_ISSUER_ID}"
[ -f "$ASC_KEY_PATH" ] || fail "no key at $ASC_KEY_PATH"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || fail "could not read the version from Cargo.toml"
identity=${SIGN_IDENTITY:-$(security find-identity -v -p codesigning |
    sed -n 's/.*"\(Developer ID Application:[^"]*\)".*/\1/p' | head -n 1)}
[ -n "$identity" ] || fail "no Developer ID Application identity in the keychain"

name="Tailscale Host Monitor"
app="dist/$name.app"
zip="dist/Tailscale-Host-Monitor-$version-macos-arm64.zip"

echo "==> build $version"
./scripts/bundle.sh >/dev/null

echo "==> sign with $identity"
codesign --force --options runtime --timestamp --sign "$identity" "$app"
codesign --verify --strict --verbose=2 "$app"

echo "==> notarize"
rm -f "$zip"
ditto -c -k --keepParent --sequesterRsrc "$app" "$zip"
# Keep notarytool's JSON even when it exits non-zero, so a rejection's
# submission id still reaches the log fetch below.
result=$(xcrun notarytool submit "$zip" --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" \
    --issuer "$ASC_ISSUER_ID" --wait --output-format json) || true
status=$(printf '%s' "$result" | plutil -extract status raw -o - - 2>/dev/null || true)
if [ "$status" != "Accepted" ]; then
    submission=$(printf '%s' "$result" | plutil -extract id raw -o - - 2>/dev/null || true)
    if [ -n "$submission" ]; then
        xcrun notarytool log "$submission" --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" \
            --issuer "$ASC_ISSUER_ID" >&2 || true
    fi
    fail "notarization did not succeed (status: ${status:-unknown})"
fi

echo "==> staple"
xcrun stapler staple "$app"
# Repackage so the published zip carries the stapled ticket.
rm -f "$zip"
ditto -c -k --keepParent --sequesterRsrc "$app" "$zip"

echo "==> verify the zip as a user receives it"
check=$(mktemp -d)
trap 'rm -rf "$check"' EXIT
ditto -x -k "$zip" "$check"
xcrun stapler validate "$check/$name.app"
codesign --verify --strict --verbose=2 "$check/$name.app"
spctl --assess --type execute --verbose=2 "$check/$name.app"

shasum -a 256 "$zip" | tee "$zip.sha256"
