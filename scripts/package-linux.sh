#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case "${1:-}" in
    x86_64-unknown-linux-gnu)
        zig_target=x86_64-linux-gnu.2.28
        package=deepl-basic-linux-x64
        ;;
    *)
        echo "Usage: $0 x86_64-unknown-linux-gnu" >&2
        exit 2
        ;;
esac

target=$1
target_dir=${CARGO_TARGET_DIR:-target}
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export DEEPL_ZIG_EXECUTABLE
DEEPL_ZIG_EXECUTABLE=$(command -v zig)
export DEEPL_ZIG_TARGET=$zig_target

cat > "$scratch/zig-cc" <<'WRAPPER'
#!/usr/bin/env bash
set -euo pipefail
case "${0##*/}" in
    zig-cxx) driver=c++ ;;
    *) driver=cc ;;
esac
args=()
for arg do
    # cc-rs supplies a Rust target triple. Use Zig's triple and libc version instead.
    case "$arg" in
        --target=*) ;;
        *) args+=("$arg") ;;
    esac
done
exec "$DEEPL_ZIG_EXECUTABLE" "$driver" -target "$DEEPL_ZIG_TARGET" "${args[@]}"
WRAPPER
chmod +x "$scratch/zig-cc"
ln -s zig-cc "$scratch/zig-cxx"

target_env=${target//-/_}
export "CC_$target_env=$scratch/zig-cc"
export "CXX_$target_env=$scratch/zig-cxx"
export "CARGO_TARGET_${target_env^^}_LINKER=$scratch/zig-cc"

cargo build --release --locked --target "$target" --target-dir "$target_dir"

mkdir -p "$scratch/$package" "$target_dir/dist"
install -m755 "$target_dir/$target/release/deepl-basic" "$scratch/$package/deepl-basic"
install -m644 assets/deepl-basic.desktop assets/logo.png "$scratch/$package/"
tar -C "$scratch" -czf "$target_dir/dist/$package.tar.gz" "$package"
