#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
simulator="${IOS_SIMULATOR:-iPhone 17 Pro}"
xcrun simctl bootstatus "$simulator" -b
xcrun simctl install "$simulator" ios/build/DerivedData/Build/Products/Debug-iphonesimulator/BoarNote.app
xcrun simctl launch --terminate-running-process "$simulator" app.boarnote.ios "$@"
open -a Simulator
