#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-or-later
set -eu
root="$1"
install -d "$root/DEBIAN" "$root/usr/share/doc/gesetze"
cat COPYING.LESSER COPYING > "$root/usr/share/doc/gesetze/copyright"
strip --strip-unneeded "$root/usr/bin/gesetze"

# Die Debian-Werkzeuge arbeiten relativ zum Verzeichnis mit debian/control.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
install -Dm644 build-aux/packages/control "$work/debian/control"
cd "$work"
cat > debian/changelog <<CHANGELOG
gesetze ($2-1) unstable; urgency=medium

  * Lokaler Paketbau.

 -- $(sed -n "s/^Maintainer: //p" debian/control)  $(LC_ALL=C date -R)
CHANGELOG
dpkg-shlibdeps "$root/usr/bin/gesetze"
dpkg-gencontrol -P"$root"
dpkg-deb --root-owner-group --build "$root" "$3/"
