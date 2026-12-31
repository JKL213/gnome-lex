#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-or-later
# Nur in den kurzlebigen Build-Containern der CI ausführen.
set -eu
case "$1" in
    rpm)
        dnf install -y gcc rust cargo python3 meson ninja-build pkgconf-pkg-config \
            gettext gettext-devel desktop-file-utils blueprint-compiler glib2-devel gtk4-devel \
            libadwaita-devel libsoup3-devel rpm-build redhat-rpm-config
        ;;
    deb)
        apt-get update
        DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
            build-essential cargo rustc python3 meson ninja-build pkg-config gettext \
            desktop-file-utils blueprint-compiler libglib2.0-dev libgtk-4-dev libadwaita-1-dev \
            libsoup-3.0-dev dpkg-dev binutils ca-certificates
        ;;
    *) exit 2 ;;
esac
