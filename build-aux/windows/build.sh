#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gnome Lex
# SPDX-License-Identifier: LGPL-3.0-or-later
#
# Baut gesetze.exe in einer MSYS2-Shell (UCRT64) und stellt das
# eigenständige Windows-Paket zusammen:
#
#   _build/windows/Gesetze/              Paketverzeichnis (bin\gesetze.exe)
#   _build/windows/gesetze-<Version>-windows-x86_64.zip
#
# Läuft im CI-Job „windows“ (.github/workflows/flatpak.yml); Windows-Pakete
# werden nur dort gebaut und getestet (siehe docs/WINDOWS.md).
# Abhängigkeiten: build-aux/windows/install-deps.sh
set -euo pipefail
: "${MINGW_PREFIX:?Bitte in einer MSYS2-Shell (UCRT64) ausführen}"
cd "$(dirname "$0")/../.."

python3 build-aux/check-version.py
version=$(cat VERSION)
out=_build/windows
mkdir -p "$out"

# Release-Profil wie die Linux-Pakete (App-ID ohne .Devel).
APP_ID=org.gnomelex.Gesetze GESETZE_PROFILE=default cargo build --release --locked

objdump=$(command -v objdump || command -v llvm-objdump)
strip=$(command -v strip || command -v llvm-strip || true)
PREFIX=$MINGW_PREFIX OBJDUMP=$objdump STRIP=$strip APP_ID=org.gnomelex.Gesetze \
    build-aux/windows/bundle.sh target/release/gesetze.exe "$out/Gesetze"

zip_name=gesetze-$version-windows-x86_64.zip
rm -f "$out/$zip_name"
(cd "$out" && zip -qr9 "$zip_name" Gesetze)
echo "Archiv: $out/$zip_name"
