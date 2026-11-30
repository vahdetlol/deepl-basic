#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) != Darwin ]]; then
    echo "Run this script on macOS with the Xcode Command Line Tools and Rust installed." >&2
    exit 2
fi

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

if [[ $# -eq 0 ]]; then
    case "$(uname -m)" in
        arm64) set -- aarch64-apple-darwin ;;
        x86_64) set -- x86_64-apple-darwin ;;
    esac
fi

case "${1:-}" in
    aarch64-apple-darwin) package=deepl-basic-macos-apple-silicon ;;
    x86_64-apple-darwin) package=deepl-basic-macos-intel ;;
    *)
        echo "Usage: $0 [aarch64-apple-darwin|x86_64-apple-darwin]" >&2
        exit 2
        ;;
esac

target=$1
target_dir=${CARGO_TARGET_DIR:-target}
export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --release --locked --target "$target" --target-dir "$target_dir"

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
app="$scratch/DeepL Basic.app"
iconset="$scratch/DeepL Basic.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$iconset" "$target_dir/dist"
install -m755 "$target_dir/$target/release/deepl-basic" "$app/Contents/MacOS/deepl-basic"
install -m644 assets/Info.plist "$app/Contents/Info.plist"

for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/logo.png --out "$iconset/icon_${size}x${size}.png"
    retina=$((size * 2))
    sips -z "$retina" "$retina" assets/logo.png --out "$iconset/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/DeepL Basic.icns"
codesign --force --sign - "$app"
ditto -c -k --keepParent "$app" "$scratch/$package.zip"
mv -f "$scratch/$package.zip" "$target_dir/dist/$package.zip"
