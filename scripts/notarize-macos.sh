#!/usr/bin/env bash
set -euo pipefail

input_dir=${1:?Pass the directory containing the GitHub Actions macOS ZIPs}
output_dir=${2:?Pass a directory for the notarized ZIPs}
mode=${3:-}
if [[ $# -gt 3 || ( -n "$mode" && "$mode" != --ci ) ]]; then
    echo "Usage: $0 INPUT_DIR OUTPUT_DIR [--ci]" >&2
    exit 2
fi
if [[ "$mode" == --ci ]]; then
    : "${MACOS_CERTIFICATE_P12:?Configure the MACOS_CERTIFICATE_P12 GitHub secret}"
    : "${MACOS_CERTIFICATE_PASSWORD:?Configure the MACOS_CERTIFICATE_PASSWORD GitHub secret}"
    : "${MACOS_PROVISION_PROFILE:?Configure the MACOS_PROVISION_PROFILE GitHub secret}"
    : "${APPLE_ACCOUNT:?Configure the APPLE_ACCOUNT GitHub secret}"
    : "${APPLE_TEAM_ID:?Configure the APPLE_TEAM_ID GitHub secret}"
    : "${APPLE_NOTARY_PASSWORD:?Configure the APPLE_NOTARY_PASSWORD GitHub secret}"
else
    identity=${BOAR_DEVELOPER_ID:?Set BOAR_DEVELOPER_ID to your Developer ID Application identity}
    profile=${BOAR_MAC_ICLOUD_PROFILE:?Set BOAR_MAC_ICLOUD_PROFILE to the Boar Note Developer ID CloudKit profile}
    notary_auth=(--keychain-profile "${BOAR_NOTARY_PROFILE:?Set BOAR_NOTARY_PROFILE to your notarytool Keychain profile}")
fi

repo_dir=$(cd "$(dirname "$0")/.." && pwd)
umask 077
work_dir=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/boar-notarize.XXXXXX")
keychain=
previous_keychains=()
cleanup() {
    if [[ -n "$keychain" ]]; then
        security list-keychains -d user -s ${previous_keychains[@]+"${previous_keychains[@]}"} || true
        security delete-keychain "$keychain" 2>/dev/null || true
    fi
    rm -rf -- "$work_dir"
}
trap 'status=$?; cleanup; exit "$status"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [[ "$mode" == --ci ]]; then
    while read -r path; do
        path=${path#\"}
        previous_keychains+=("${path%\"}")
    done < <(security list-keychains -d user)
    keychain="$work_dir/signing.keychain-db"
    keychain_password=$(openssl rand -hex 32)
    printf '%s' "$MACOS_CERTIFICATE_P12" | base64 -D > "$work_dir/signing.p12"
    security create-keychain -p "$keychain_password" "$keychain"
    security unlock-keychain -p "$keychain_password" "$keychain"
    security list-keychains -d user -s "$keychain" ${previous_keychains[@]+"${previous_keychains[@]}"}
    security import "$work_dir/signing.p12" -f pkcs12 -P "$MACOS_CERTIFICATE_PASSWORD" \
        -T /usr/bin/codesign -k "$keychain"
    if ! security find-certificate -c 'Developer ID Certification Authority' "$keychain" >/dev/null 2>&1; then
        curl --fail --silent --show-error https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer \
            -o "$work_dir/developer-id-g2.cer"
        security import "$work_dir/developer-id-g2.cer" -t cert -k "$keychain"
    fi
    security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" >/dev/null
    identity=$(security find-identity -v -p codesigning "$keychain" |
        awk -v team="($APPLE_TEAM_ID)" '/Developer ID Application:/ && index($0, team) {print $2}')
    if [[ ! "$identity" =~ ^[0-9A-F]{40}$ ]]; then
        echo "Expected one valid Developer ID Application identity for the configured team." >&2
        exit 1
    fi
    profile="$work_dir/Boar.provisionprofile"
    printf '%s' "$MACOS_PROVISION_PROFILE" | base64 -D > "$profile"
    notary_auth=(--apple-id "$APPLE_ACCOUNT" --team-id "$APPLE_TEAM_ID" --password "$APPLE_NOTARY_PASSWORD")
fi

for arch in arm64 x64; do
    name="Boar-macos-$arch"
    ditto -x -k "$input_dir/$name.zip" "$work_dir/apps"
    package="$work_dir/apps/$name"
    app="$package/Boar Note.app"
    binary_arch=$arch
    if [[ $arch == x64 ]]; then binary_arch=x86_64; fi
    [[ $(lipo -archs "$app/Contents/MacOS/boar") == "$binary_arch" ]]
    cmp "$repo_dir/LICENSE" "$package/LICENSE"
    python3 "$repo_dir/scripts/macos-icloud-profile.py" "$profile" "$identity" "$app" "$work_dir/entitlements.plist"
    cp "$profile" "$app/Contents/embedded.provisionprofile"
    codesign --force --options runtime --timestamp --entitlements "$work_dir/entitlements.plist" --sign "$identity" "$app"
    codesign --verify --deep --strict "$app"
done

ditto -c -k --sequesterRsrc "$work_dir/apps" "$work_dir/Boar-macOS-notarization.zip"
status="$work_dir/status.json"
if ! xcrun notarytool submit "$work_dir/Boar-macOS-notarization.zip" \
    "${notary_auth[@]}" --wait --timeout 25m --output-format json > "$status" ||
    [[ $(plutil -extract status raw -o - "$status") != Accepted ]]; then
    if submission=$(plutil -extract id raw -o - "$status" 2>/dev/null); then
        xcrun notarytool log "$submission" "${notary_auth[@]}"
    fi
    cat "$status"
    exit 1
fi
cat "$status"

mkdir -p "$work_dir/packages" "$output_dir"
for arch in arm64 x64; do
    name="Boar-macos-$arch"
    package="$work_dir/apps/$name"
    app="$package/Boar Note.app"
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
    if [[ "$mode" != --ci ]]; then
        spctl --assess --type execute --verbose=4 "$app"
    fi
    codesign --verify --deep --strict "$app"
    ditto -c -k --sequesterRsrc --keepParent "$package" "$work_dir/packages/$name.zip"
    unzip -tq "$work_dir/packages/$name.zip"
done
cp "$work_dir/packages/"*.zip "$output_dir/"
