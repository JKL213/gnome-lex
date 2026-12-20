#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-or-later
set -eu
umask 022
cd "$(dirname "$0")/.."
case "${1-}" in
    rpm) tools="rpmbuild" ;;
    deb) tools="dpkg-deb dpkg-shlibdeps dpkg-gencontrol strip" ;;
    *) echo "Aufruf: $0 rpm|deb" >&2; exit 2 ;;
esac
for tool in meson python3 $tools; do
    command -v "$tool" >/dev/null || { echo "$tool fehlt" >&2; exit 1; }
done

python3 build-aux/check-version.py
# Beide Paketformate sortieren ~dev vor der entsprechenden stabilen Version.
version=$(sed 's/^v//; s/-dev$/~dev/' VERSION)
build="$PWD/_build/pkg"
out="$PWD/_build/packages"
mkdir -p "$out"
reconfigure=
if [ -f "$build/meson-private/coredata.dat" ]; then
    reconfigure=--reconfigure
fi
meson setup $reconfigure "$build" --prefix=/usr --buildtype=release -Dprofile=default
stage=$(mktemp -d "$build/stage.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
meson install -C "$build" --destdir "$stage/root"
build-aux/packages/"$1".sh "$stage/root" "$version" "$out"
