#!/bin/sh
# Builds "Tinycorder.app" (in target/release/) from a release build: the executable, its Info.plist
# and its icon, signed ad hoc so that macOS keeps the Screen Recording, Camera and Microphone
# permissions given to it from one launch to the next (not after another build, which macOS asks
# for them again).
#
# Usage: packaging/macos/bundle.sh [--universal]
#   --universal  builds for Apple silicon and Intel and joins both into one executable (needs
#                both targets: rustup target add aarch64-apple-darwin x86_64-apple-darwin).
set -eu

cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)

if [ "${1:-}" = "--universal" ]; then
    cargo build --locked --release --target aarch64-apple-darwin
    cargo build --locked --release --target x86_64-apple-darwin
    out=target/release
    mkdir -p "$out"
    lipo -create -output "$out/tinycorder" \
        target/aarch64-apple-darwin/release/tinycorder target/x86_64-apple-darwin/release/tinycorder
    # Where build.rs drew the icon for these builds.
    build=target/aarch64-apple-darwin/release
else
    cargo build --locked --release
    out=target/release
    build=$out
fi

app="$out/Tinycorder.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$out/tinycorder" "$app/Contents/MacOS/tinycorder"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"

# The icon, drawn by build.rs at 256 px, at every size the system asks of an .icns. It is in
# build/tinycorder/<hash>/out since Rust 1.100, in build/tinycorder-<hash>/out before.
icon=$(ls -t "$build"/build/tinycorder/*/out/icon256.png "$build"/build/tinycorder-*/out/icon256.png 2>/dev/null | head -n 1)
if [ -n "$icon" ]; then
    set_dir=$(mktemp -d)/tinycorder.iconset
    mkdir -p "$set_dir"
    for size in 16 32 128 256; do
        sips -z "$size" "$size" "$icon" --out "$set_dir/icon_${size}x${size}.png" >/dev/null
        double=$((size * 2))
        [ "$double" -le 256 ] && sips -z "$double" "$double" "$icon" --out "$set_dir/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns "$set_dir" -o "$app/Contents/Resources/tinycorder.icns"
    rm -rf "$(dirname "$set_dir")"
fi

codesign --force --sign - "$app"
echo "$app"
