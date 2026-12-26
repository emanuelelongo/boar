#!/bin/sh
set -eu

export PATH="$PATH:$HOME/.cargo/bin"
renderer="$SRCROOT/Renderer"
export CARGO_TARGET_DIR="$renderer/target"
set --
for arch in $ARCHS; do
    case "$PLATFORM_NAME:$arch" in
        iphoneos:arm64) triple=aarch64-apple-ios ;;
        iphonesimulator:arm64) triple=aarch64-apple-ios-sim ;;
        iphonesimulator:x86_64) triple=x86_64-apple-ios ;;
        *) printf 'Unsupported iOS architecture: %s %s\n' "$PLATFORM_NAME" "$arch" >&2; exit 1 ;;
    esac
    cargo build --locked --release --target "$triple" --manifest-path "$renderer/Cargo.toml"
    set -- "$@" "$CARGO_TARGET_DIR/$triple/release/libboarnote_ios_renderer.a"
done
xcrun lipo -create "$@" -output "$BUILT_PRODUCTS_DIR/libboarnote_ios_renderer.a"
