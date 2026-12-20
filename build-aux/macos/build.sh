#!/bin/bash
# Lokaler Build und CI verwenden dieselben Prüfungen.
set -euo pipefail
cd "$(dirname "$0")/../.."

if [[ $(uname -s) != Darwin || $(uname -m) != arm64 ]]; then
    echo "Eine native ARM64-Shell unter macOS ist erforderlich." >&2
    exit 1
fi

prefix=$(brew --prefix)
export GETTEXT_DIR="$(brew --prefix gettext)"
export PATH="$GETTEXT_DIR/bin:$prefix/bin:$PATH"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig:$prefix/share/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export GI_TYPELIB_PATH="$prefix/lib/girepository-1.0${GI_TYPELIB_PATH:+:$GI_TYPELIB_PATH}"

rust_info=$(rustc -Vv)
echo "$rust_info"
if ! grep -qx 'host: aarch64-apple-darwin' <<< "$rust_info"; then
    echo "Bitte eine native ARM64-Rust-Toolchain verwenden." >&2
    exit 1
fi
for tool in msgfmt blueprint-compiler glib-compile-resources glib-compile-schemas; do
    command -v "$tool" || { echo "$tool fehlt. Bitte install-deps.sh ausführen." >&2; exit 1; }
done
pkg-config --print-errors --exists 'glib-2.0 >= 2.88' 'gio-2.0 >= 2.88' \
    'gtk4 >= 4.22' 'libadwaita-1 >= 1.9' 'libsoup-3.0 >= 3.6'
for lib in glib-2.0 gio-2.0 gtk4 libadwaita-1 libsoup-3.0; do
    echo "$lib $(pkg-config --modversion "$lib")"
done

cargo fmt --check
cargo clippy --locked -- -D warnings
cargo test --locked
cargo build --locked
cargo build --locked --release
lipo "${CARGO_TARGET_DIR:-target}/release/gesetze" -verify_arch arm64
