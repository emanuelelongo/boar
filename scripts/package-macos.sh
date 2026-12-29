#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
cargo build --locked --release
target_dir=${CARGO_TARGET_DIR:-target}
if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
    target_dir="$target_dir/$CARGO_BUILD_TARGET"
fi

app='build/macos/Boar Note.app'
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target_dir/release/boar" "$app/Contents/MacOS/boar"
xcrun actool assets/Boar.icon --compile "$app/Contents/Resources" \
    --app-icon Boar --target-device mac --platform macosx \
    --minimum-deployment-target 15.0 --output-partial-info-plist /dev/null \
    --output-format human-readable-text --warnings --errors
cp assets/Boar.icns "$app/Contents/Resources/Boar.icns"
cp assets/BoarNote-Info.plist "$app/Contents/Info.plist"
package_id=$(cargo pkgid --locked)
version=${package_id##*@}
plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "$version" "$app/Contents/Info.plist"
if [ -n "${BOAR_MAC_ICLOUD_PROFILE:-}" ]; then
    work_dir=$(mktemp -d)
    trap 'rm -rf -- "$work_dir"' EXIT
    python3 scripts/macos-icloud-profile.py "$BOAR_MAC_ICLOUD_PROFILE" "$BOARNOTE_MAC_SIGN_IDENTITY" "$app" "$work_dir/entitlements.plist"
    cp "$BOAR_MAC_ICLOUD_PROFILE" "$app/Contents/embedded.provisionprofile"
    codesign --force --options runtime --timestamp --entitlements "$work_dir/entitlements.plist" --sign "$BOARNOTE_MAC_SIGN_IDENTITY" "$app"
else
    rm -f "$app/Contents/embedded.provisionprofile"
    codesign --force --sign "${BOARNOTE_MAC_SIGN_IDENTITY:--}" "$app"
fi
codesign --verify --strict "$app"
printf '%s\n' "$app"
