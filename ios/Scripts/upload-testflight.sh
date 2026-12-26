#!/bin/bash
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 || ! "$1" =~ ^[1-9][0-9]*$ || ( $# -eq 2 && "$2" != --upload ) ]]; then
    echo "Usage: $0 BUILD_NUMBER [--upload]" >&2
    exit 2
fi
build_number=$1
destination=export
if [[ ${2:-} == --upload ]]; then destination=upload; fi
set --
if [[ -n ${BOARNOTE_IOS_TEAM:-} ]]; then
    set -- "DEVELOPMENT_TEAM=$BOARNOTE_IOS_TEAM"
fi
cd "$(dirname "$0")/.."
output="$PWD/build/testflight/build-$build_number"
archive="$output/BoarNote.xcarchive"
mkdir -p "$output"

xcodebuild -project BoarNote.xcodeproj -scheme BoarNote -configuration Release \
    -destination 'generic/platform=iOS' -derivedDataPath build/testflight/DerivedData \
    -archivePath "$archive" -allowProvisioningUpdates \
    ARCHS=arm64 CURRENT_PROJECT_VERSION="$build_number" "$@" archive

app="$archive/Products/Applications/BoarNote.app"
test "$(plutil -extract CFBundleVersion raw -o - "$app/Info.plist")" = "$build_number"
test -f "$archive/dSYMs/BoarNote.app.dSYM/Contents/Resources/DWARF/BoarNote"
test -f "$app/PrivacyInfo.xcprivacy"
codesign --verify --strict "$app"

options="$output/ExportOptions.plist"
plutil -create xml1 "$options"
plutil -insert method -string app-store-connect "$options"
plutil -insert destination -string "$destination" "$options"
plutil -insert signingStyle -string automatic "$options"
plutil -insert manageAppVersionAndBuildNumber -bool NO "$options"
if [[ -n ${BOARNOTE_IOS_TEAM:-} ]]; then
    plutil -insert teamID -string "$BOARNOTE_IOS_TEAM" "$options"
fi
xcodebuild -exportArchive -archivePath "$archive" -exportOptionsPlist "$options" \
    -exportPath "$output/export" -allowProvisioningUpdates
