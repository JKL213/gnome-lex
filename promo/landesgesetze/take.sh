#!/bin/sh
# Called by promo/capture.sh. Coordinates refer to the 2x GTK display.
set -eu
out=promo/landesgesetze
echo "'download-center'" >"$profile/action"
sleep 1
xdotool mousemove 720 204 click 1
sleep .4
# Record the real search animation. The pointer is composited in Hyperframes.
ffmpeg -nostdin -loglevel error -f x11grab -draw_mouse 0 -framerate 30 \
  -video_size 1360x1000 -i "$DISPLAY+420,80" -frames:v 240 -an \
  -c:v libx264 -preset veryfast -g 30 -movflags +faststart -crf 12 -pix_fmt yuv420p "$profile/search.mp4" &
recorder=$!
sleep 4
xdotool type --delay 310 Bayern
sleep 1
wait "$recorder"
xdotool mousemove 1480 724 click 1
# Do not bake variable network latency into the film.
python3 - "$profile/data/gesetze/gesetze.db" <<'PY'
import sqlite3, sys, time
with sqlite3.connect("file:" + sys.argv[1] + "?mode=ro", uri=True) as db:
    for _ in range(120):
        if db.execute("SELECT 1 FROM laws WHERE slug='by-baybo'").fetchone():
            break
        time.sleep(.25)
    else:
        sys.exit("BayBO konnte nicht importiert werden.")
PY
sleep .6
xdotool mousemove 1740 128 click 1 mousemove 2199 1439
sleep 5
import -window root "$profile/reader.png"
cp "$profile/search.mp4" "$profile/reader.png" "$out/"
