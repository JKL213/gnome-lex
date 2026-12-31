"""Prüft Projektversion und gegebenenfalls den gepushten Git-Tag."""

import os
from pathlib import Path
import re
import tomllib

root = Path(__file__).resolve().parents[1]
version = (root / "VERSION").read_text().removesuffix("\n")
match = re.fullmatch(r"v([0-9])\.([0-9]{2})\.([0-9]{4})-dev", version)
if not match:
    raise SystemExit("VERSION muss das Format vX.XX.XXXX-dev haben")

cargo = tomllib.loads((root / "Cargo.toml").read_text())["package"]
expected = ".".join(str(int(part)) for part in match.groups()) + "-dev"
if cargo["version"] != expected:
    raise SystemExit(f"Cargo.toml muss {expected} enthalten")
packages = tomllib.loads((root / "Cargo.lock").read_text())["package"]
if not any(p["name"] == cargo["name"] and p["version"] == expected for p in packages):
    raise SystemExit("Cargo.lock ist nicht aktuell")

ref = os.environ.get("GITHUB_REF", "")
if ref.startswith("refs/tags/") and ref != f"refs/tags/{version}":
    raise SystemExit(f"Git-Tag muss {version} lauten")
