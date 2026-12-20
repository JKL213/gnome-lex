#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-or-later
set -eu
spec="$PWD/build-aux/packages/gesetze.spec"
install -Dm644 COPYING COPYING.LESSER -t "$1/usr/share/licenses/gesetze"
rpmbuild -bb --define "_topdir $1/rpmbuild" --define "_rpmdir $3" \
    --define "app_version $2" --define "stage_dir $1" "$spec"
