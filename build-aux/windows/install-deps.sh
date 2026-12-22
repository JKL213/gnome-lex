#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gnome Lex
# SPDX-License-Identifier: LGPL-3.0-or-later
#
# Installiert die Build-Abhängigkeiten in einer MSYS2-Umgebung
# (empfohlen: UCRT64; CLANG64 funktioniert ebenso).
set -euo pipefail
: "${MINGW_PACKAGE_PREFIX:?Bitte in einer MSYS2-Shell (UCRT64) ausführen}"
p=$MINGW_PACKAGE_PREFIX
pacman -S --needed --noconfirm \
    "$p-cc" "$p-rust" "$p-pkgconf" "$p-python" \
    "$p-gtk4" "$p-libadwaita" "$p-libsoup3" "$p-glib-networking" \
    "$p-librsvg" "$p-adwaita-icon-theme" "$p-fontconfig" \
    "$p-blueprint-compiler" "$p-gettext-tools" \
    curl unzip zip tar xz
