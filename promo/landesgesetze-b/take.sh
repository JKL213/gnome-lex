#!/bin/sh
set -eu
out=promo/landesgesetze-b
echo "'download by-baybo'" >"$profile/action"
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
sleep 5
xdotool mousemove 196 458 click 1 mousemove 2180 1400
sleep .8
import -window root -crop 2200x840+0+0 "$out/jump.png"
xdotool mousemove 365 680 click 1 mousemove 2180 1400
sleep 1
import -window root -crop 2200x840+0+0 "$out/article.png"
