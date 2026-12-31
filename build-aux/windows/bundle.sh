#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gnome Lex
# SPDX-License-Identifier: LGPL-3.0-or-later
#
# Stellt aus einer gebauten gesetze.exe ein eigenständiges Windows-Paket
# zusammen: EXE, alle benötigten DLLs, GIO-Module (TLS), Bildlader,
# GSettings-Schemas, Symbolthema, Übersetzungen, Fontconfig und die
# Schriften, die das Programm unter GNOME verwendet.
#
# Aufruf: bundle.sh <gesetze.exe> <Zielverzeichnis>
#
# Umgebungsvariablen:
#   PREFIX     MSYS2-Präfix mit GTK & Co. (Standard: $MINGW_PREFIX)
#   OBJDUMP    objdump oder llvm-objdump (Standard: objdump)
#   STRIP      strip-Programm für die EXE (leer = nicht strippen)
#   APP_ID     App-ID des Builds (Standard: org.gnomelex.Gesetze)
#   CACHE_DIR  Ablage für heruntergeladene Schriften
#              (Standard: <Repo>/_build/windows-cache)
#
# Native Hilfsprogramme (glib-compile-schemas, msgfmt) kommen aus PATH.
set -euo pipefail

exe=${1:?Aufruf: $0 <gesetze.exe> <Zielverzeichnis>}
out=${2:?Aufruf: $0 <gesetze.exe> <Zielverzeichnis>}
src=$(cd "$(dirname "$0")/../.." && pwd)
prefix=${PREFIX:-${MINGW_PREFIX:-}}
[ -n "$prefix" ] && [ -d "$prefix/bin" ] || {
    echo "PREFIX zeigt auf kein MSYS2-Präfix (z. B. /ucrt64)" >&2
    exit 1
}
objdump=${OBJDUMP:-objdump}
app_id=${APP_ID:-org.gnomelex.Gesetze}
cache=${CACHE_DIR:-$src/_build/windows-cache}
for tool in "$objdump" glib-compile-schemas msgfmt; do
    command -v "$tool" >/dev/null || { echo "$tool fehlt" >&2; exit 1; }
done

# Schriften, die das Programm unter GNOME nutzt: Adwaita Sans/Mono
# (Oberfläche, Standard ab GNOME 48) und Source Serif 4 (Lesetext, siehe
# DEFAULT_READING_FONTS). Alle unter der SIL Open Font License.
adwaita_fonts_url=https://download.gnome.org/sources/adwaita-fonts/51/adwaita-fonts-51.0.tar.xz
adwaita_fonts_sha=fa104ae2c1b96580d322f563ffe8b2dfca5296b0eca4971efd2d8011405123d2
source_serif_url=https://github.com/adobe-fonts/source-serif/releases/download/4.005R/source-serif-4.005_Desktop.zip
source_serif_sha=549fdb8f9a682bd06944298621404969f6de77c2e422ff3b8244a1dcd6a0c425

rm -rf "$out"
mkdir -p "$out/bin" "$out/lib" "$out/share" "$out/etc"

# --- Programm und Hilfsprogramme von GLib --------------------------------
install -m 755 "$exe" "$out/bin/gesetze.exe"
if [ -n "${STRIP:-}" ]; then
    "$STRIP" "$out/bin/gesetze.exe"
fi
# gdbus.exe startet bei Bedarf den Sitzungsbus (Einzelinstanz, MCP-Anbindung),
# die gspawn-Helfer braucht g_spawn unter Windows.
for helper in gdbus.exe gspawn-win64-helper.exe gspawn-win64-helper-console.exe; do
    if [ -f "$prefix/bin/$helper" ]; then
        install -m 755 "$prefix/bin/$helper" "$out/bin/"
    fi
done

# --- GIO-Module und Bildlader --------------------------------------------
# TLS für libsoup (Download von gesetze-im-internet.de).
mkdir -p "$out/lib/gio/modules"
cp "$prefix/lib/gio/modules/libgiognutls.dll" "$out/lib/gio/modules/"

pixbuf_rel=lib/gdk-pixbuf-2.0/2.10.0
mkdir -p "$out/$pixbuf_rel/loaders"
find "$prefix/$pixbuf_rel/loaders" -maxdepth 1 -name '*.dll' \
    -exec cp {} "$out/$pixbuf_rel/loaders/" \;

# --- DLL-Abhängigkeiten --------------------------------------------------
# Alles, was die EXE, die Hilfsprogramme und Module importieren und im
# Präfix liegt, kommt nach bin/. Systembibliotheken (KERNEL32, api-ms-win-*,
# …) liegen nicht im Präfix und bleiben außen vor.
declare -A available=() copied=()
for dll in "$prefix"/bin/*.dll; do
    name=$(basename "$dll")
    available[${name,,}]=$dll
done
queue=("$out"/bin/*.exe "$out"/lib/gio/modules/*.dll "$out/$pixbuf_rel"/loaders/*.dll)
while [ ${#queue[@]} -gt 0 ]; do
    file=${queue[0]}
    queue=("${queue[@]:1}")
    while read -r name; do
        key=${name,,}
        [ -n "${available[$key]:-}" ] || continue
        [ -z "${copied[$key]:-}" ] || continue
        copied[$key]=1
        cp "${available[$key]}" "$out/bin/"
        queue+=("$out/bin/$(basename "${available[$key]}")")
    done < <("$objdump" -p "$file" | sed -n 's/^[[:space:]]*DLL Name: *//p' | tr -d '\r')
done
echo "${#copied[@]} DLLs übernommen"

# Bildlader-Cache mit relativen Pfaden (gdk-pixbuf löst sie zum Präfix auf).
query="$prefix/bin/gdk-pixbuf-query-loaders.exe"
if [ -f "$query" ]; then
    cp "$query" "$out/bin/"
    (cd "$out" && GDK_PIXBUF_MODULEDIR="$pixbuf_rel/loaders" \
        bin/gdk-pixbuf-query-loaders.exe) | tr -d '\r' \
        | sed -E 's#^"[^"]*(lib[\\/]+gdk-pixbuf-2\.0[^"]*)"#"\1"#' \
        > "$out/$pixbuf_rel/loaders.cache"
    rm "$out/bin/gdk-pixbuf-query-loaders.exe"
    grep -q '^"lib' "$out/$pixbuf_rel/loaders.cache" || {
        echo "loaders.cache ist leer – gdk-pixbuf-query-loaders fehlgeschlagen" >&2
        exit 1
    }
fi

# --- GSettings-Schemas ---------------------------------------------------
schemas=$out/share/glib-2.0/schemas
mkdir -p "$schemas"
cp "$prefix"/share/glib-2.0/schemas/org.gtk.gtk4.*.gschema.xml "$schemas/"
cp "$src/data/org.gnomelex.Gesetze.gschema.xml" "$schemas/"
glib-compile-schemas --strict "$schemas"

# --- Symbole -------------------------------------------------------------
icons=$out/share/icons
mkdir -p "$icons/hicolor/scalable/apps" "$icons/hicolor/symbolic/apps"
cp -r "$prefix/share/icons/Adwaita" "$icons/"
cp "$prefix/share/icons/hicolor/index.theme" "$icons/hicolor/"
cp "$src/data/icons/hicolor/scalable/apps/org.gnomelex.Gesetze.svg" \
    "$icons/hicolor/scalable/apps/$app_id.svg"
cp "$src/data/icons/hicolor/symbolic/apps/org.gnomelex.Gesetze-symbolic.svg" \
    "$icons/hicolor/symbolic/apps/$app_id-symbolic.svg"
if command -v gtk4-update-icon-cache >/dev/null; then
    for theme in "$icons/Adwaita" "$icons/hicolor"; do
        gtk4-update-icon-cache -q -f -t "$theme"
    done
fi

# --- Übersetzungen -------------------------------------------------------
while read -r lang; do
    [ -n "$lang" ] || continue
    dir=$out/share/locale/$lang/LC_MESSAGES
    mkdir -p "$dir"
    msgfmt --check-format -o "$dir/gesetze.mo" "$src/po/$lang.po"
    for domain in gtk40 libadwaita glib20; do
        mo=$prefix/share/locale/$lang/LC_MESSAGES/$domain.mo
        if [ -f "$mo" ]; then
            cp "$mo" "$dir/"
        fi
    done
done < <(sed 's/#.*//' "$src/po/LINGUAS" | tr ' ' '\n')

# --- Schriften und Fontconfig --------------------------------------------
fetch() { # url sha256 → Pfad im Cache
    local file=$cache/$(basename "$1")
    mkdir -p "$cache"
    if ! echo "$2  $file" | sha256sum -c --status 2>/dev/null; then
        curl -fsSL --retry 3 -o "$file.part" "$1"
        mv "$file.part" "$file"
        echo "$2  $file" | sha256sum -c --status || {
            echo "Prüfsumme von $(basename "$1") stimmt nicht" >&2
            exit 1
        }
    fi
    printf '%s\n' "$file"
}
fonts=$out/share/fonts/gesetze
licenses=$out/share/licenses
mkdir -p "$fonts" "$licenses/adwaita-fonts" "$licenses/source-serif"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xJf "$(fetch "$adwaita_fonts_url" "$adwaita_fonts_sha")" -C "$tmp"
cp "$tmp"/adwaita-fonts-*/sans/*.ttf "$tmp"/adwaita-fonts-*/mono/*.ttf "$fonts/"
cp "$tmp"/adwaita-fonts-*/LICENSE "$licenses/adwaita-fonts/"
unzip -q "$(fetch "$source_serif_url" "$source_serif_sha")" \
    'source-serif-4.005_Desktop/OTF/*' 'source-serif-4.005_Desktop/LICENSE.md' -d "$tmp"
for style in Regular It Semibold SemiboldIt Bold BoldIt; do
    cp "$tmp/source-serif-4.005_Desktop/OTF/SourceSerif4-$style.otf" "$fonts/"
done
cp "$tmp/source-serif-4.005_Desktop/LICENSE.md" "$licenses/source-serif/"

cp -r "$prefix/etc/fonts" "$out/etc/"
cp "$src/build-aux/windows/fonts.conf" "$out/etc/fonts/conf.d/09-gesetze.conf"

# --- Lizenzen und Kennung ------------------------------------------------
cp -r "$prefix/share/licenses/." "$licenses/"
cp "$src/COPYING" "$src/COPYING.LESSER" "$out/"
# Kennzeichnet das Paket für src/windows.rs (bundle_prefix).
mkdir -p "$out/share/gesetze"
printf 'Gesetze %s\n' "$(cat "$src/VERSION")" > "$out/share/gesetze/bundle.txt"

echo "Paket fertig: $out ($(du -sh "$out" | cut -f1))"
