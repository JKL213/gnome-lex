#!/bin/sh
# Run a capture script against the real GTK application on a private display.
set -eu
cd "$(dirname "$0")/.."
if [ "${1:-}" != --inside ]; then
  tools=${XDG_CACHE_HOME:-$HOME/.cache}/gnome-lex/promo
  if ! command -v xvfb-run >/dev/null || ! command -v xdotool >/dev/null; then
    export PATH="$PATH:$tools/bin" LD_LIBRARY_PATH="$tools/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  fi
  build-aux/sdk-cargo.sh build
  exec xvfb-run -a -s '-screen 0 2200x1440x24 -nolisten tcp' sh promo/capture.sh --inside "$@"
fi
shift
profile=$(mktemp -d "$PWD/.capture.XXXXXX")
export profile
trap 'touch "$profile/stop"; wait "$sdk" || :; rm -rf "$profile"' EXIT
flatpak run --share=network --socket=x11 --filesystem="$PWD" --command=sh \
  --env=GDK_BACKEND=x11 --env=GDK_SCALE=2 --env=GSK_RENDERER=cairo \
  --env=LANG=de_DE.UTF-8 --env=GSETTINGS_BACKEND=memory \
  --env=XDG_DATA_HOME="$profile/data" --env=XDG_CONFIG_HOME="$profile/config" \
  --env=profile="$profile" org.gnome.Sdk//51 -c '
    cd "$profile"
    exec dbus-run-session -- sh ../promo/session.sh
  ' >"$profile/log" 2>&1 &
sdk=$!
if ! timeout 15 xdotool search --sync --onlyvisible --name '^Gesetze$' >/dev/null; then
  cat "$profile/log" >&2
  exit 1
fi
sleep 1
sh -eu "$@"
