#!/usr/bin/env python3
"""Funktionstest des SDK-Builds in einer eigenen Sitzung."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

from fixtures import prepare

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--live-bgb", action="store_true", help="Zusätzlich das BGB vom Bundesdienst laden")
args = parser.parse_args()
target = Path(__file__).resolve().parents[2] / "target-sdk"
with tempfile.TemporaryDirectory(dir=target) as tmp:
    home = Path(tmp)
    prepare(home)
    for mode in ("write", "read", "ru", "de"):
        result = subprocess.run([
            "flatpak", "run", "--no-documents-portal", "--no-a11y-bus", "--filesystem=home",
            *(["--share=network", "--env=GESETZE_CHECK_BGB=1"] if args.live_bgb else []),
            "--socket=wayland", "--socket=fallback-x11", "--env=GSK_RENDERER=cairo",
            "--env=GSETTINGS_BACKEND=keyfile", "--env=GESETZE_STARTUP_TEST=1",
            f"--env=GESETZE_BUNDLE_TEST={mode}", f"--env=GESETZE_TEST_HOME={home}",
            f"--env=XDG_DATA_HOME={home}/data", f"--env=XDG_CONFIG_HOME={home}/config",
            f"--env=XDG_CACHE_HOME={home}/cache", "--command=dbus-run-session",
            "org.gnome.Sdk//51", "--", target / "debug/gesetze"
        ], text=True, stdout=subprocess.PIPE, timeout=90, check=True)
        print(result.stdout)
        if "GESETZE_READY " not in result.stdout:
            raise RuntimeError(f"Startprüfung fehlgeschlagen: {mode}")
    shutil.copytree(home / "screenshots", target / "screenshots", dirs_exist_ok=True)
