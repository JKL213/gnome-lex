#!/bin/sh
# Runs inside the SDK, with a private session bus and a fresh profile.
set -eu
../target-sdk/debug/gesetze &
app=$!
trap 'kill "$app" 2>/dev/null || true' EXIT
while kill -0 "$app" 2>/dev/null && ! test -f stop; do
  if test -f action; then
    gapplication action org.gnomelex.Gesetze.Devel window-action "$(cat action)"
    rm action
  fi
  sleep .1
done
