"""Check rendered silent videos against the composition's metadata."""
import json
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path


class Composition(HTMLParser):
    def handle_starttag(self, tag, attrs):
        if tag == "main":
            self.spec = dict(attrs)


html, video, fps = sys.argv[1:]
page = Composition()
page.feed(Path(html).read_text(encoding="utf-8"))
info = subprocess.check_output([
    "ffprobe", "-v", "error", "-show_streams", "-of", "json", video
])
streams = json.loads(info)["streams"]
if len(streams) != 1 or streams[0]["codec_type"] != "video":
    sys.exit("Genau eine Videospur ohne Ton erwartet.")
stream = streams[0]
for key in ("width", "height"):
    if stream[key] != int(page.spec["data-" + key]):
        sys.exit(f"Unerwartete Auflösung: {key}")
duration = float(page.spec["data-duration"])
if int(stream["nb_frames"]) != round(duration * int(fps)) or abs(float(stream["duration"]) - duration) > 0.04:
    sys.exit("Laufzeit oder Bildanzahl stimmt nicht mit der Komposition überein.")
subprocess.run(["ffmpeg", "-v", "error", "-xerror", "-i", video, "-f", "null", "-"], check=True)
