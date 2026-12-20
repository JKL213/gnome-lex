#!/bin/bash
# Native Build-Abhängigkeiten für Apple Silicon. Rust kommt über rustup.
set -euo pipefail

if [[ $(uname -s) != Darwin || $(uname -m) != arm64 ]]; then
    echo "Eine native ARM64-Shell unter macOS ist erforderlich." >&2
    exit 1
fi

brew install pkgconf gtk4 libadwaita glib libsoup glib-networking \
    blueprint-compiler gettext adwaita-icon-theme librsvg ca-certificates
rustup component add clippy rustfmt
