#!/bin/sh
# Usage: sh promo/render.sh [landesgesetze] [--capture] [--reel]
set -eu
cd "$(dirname "$0")"
clip=${1:-gesetze}
case "$clip" in ''|*[!a-z0-9_-]*) echo "Ungültiger Clipname" >&2; exit 2;; esac
if [ "$clip" = gesetze ]; then
  project=.
  fps=24
else
  project="$clip"
  fps=30
fi
test -f "$project/index.html" || { echo "Unbekannter Clip: $clip" >&2; exit 2; }
suffix=
capture=no
if [ "$#" -gt 0 ]; then shift; fi
for option in "$@"; do
  case "$option" in
    --capture) capture=yes;;
    --reel)
      case "$clip" in
        landesgesetze|landesgesetze-b|fall-c|quiz-d) suffix=-reel;;
        *) echo "Kein Hochkantlayout für $clip" >&2; exit 2;;
      esac;;
    *) echo "Unbekannte Option: $option" >&2; exit 2;;
  esac
done
if [ "$capture" = yes ]; then sh capture.sh "promo/$project/take.sh"; fi
# Only A in landscape goes to GitHub Pages.
name="$clip$suffix"
output="$PWD/$name.mp4"
poster="$PWD/$name.webp"
if [ "$name" = landesgesetze ]; then
  output="$PWD/../website/$name.mp4"
  poster="$PWD/../website/img/$name.webp"
fi
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/src"
cp "$project/index.html" ../website/img/logo.svg "$stage/src/"
if [ "$suffix" = -reel ]; then
  sed -i 's/data-width="1920" data-height="1080"/data-width="1080" data-height="1920" class="reel"/' "$stage/src/index.html"
fi
if [ "$project" = . ]; then
  cp ../website/img/*.webp "$stage/src/"
else
  case "$clip" in
    landesgesetze) cp ../website/img/wappen/*.svg "$stage/src/";;
    fall-c) cp ../website/img/vergleich.webp "$stage/src/";;
    quiz-d) cp ../website/img/lernen.webp "$stage/src/";;
  esac
  for asset in "$project"/*.png "$project"/*.mp4 "$project"/*.webp "$project"/*.svg; do
    if test -f "$asset"; then cp "$asset" "$stage/src/"; fi
  done
fi
curl -fsSL https://cdn.jsdelivr.net/npm/gsap@3.13.0/dist/gsap.min.js -o "$stage/src/gsap.min.js"
npx --yes hyperframes@0.10.54 render "$stage/src" --fps "$fps" --output "$stage/clip.mp4"
python3 verify.py "$stage/src/index.html" "$stage/clip.mp4" "$fps"
if [ "$clip" = landesgesetze ]; then
  ffmpeg -loglevel error -ss 1.6 -i "$stage/clip.mp4" -frames:v 1 -vf "scale=min(1200\,iw):-2" -quality 90 "$stage/poster.webp"
  mv "$stage/poster.webp" "$poster"
fi
mv "$stage/clip.mp4" "$output"
echo "$output"
