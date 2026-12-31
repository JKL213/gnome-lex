#!/usr/bin/env python3
"""Erzeugt aus dem nativen Release-Build ein verschiebbares ARM64-Bundle."""
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
OUT = TARGET / "macos"


def run(*args):
    subprocess.run(args, check=True)


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def links(binary):
    for line in output("otool", "-L", binary).splitlines()[1:]:
        name = line.strip().split(" (compatibility version")[0]
        if not name.startswith(("/usr/lib/", "/System/Library/")):
            yield name


def resolve(name, binary, prefix):
    if name.startswith("@rpath/"):
        leaf = name.removeprefix("@rpath/")
        for directory in (binary.parent, prefix / "lib"):
            if (directory / leaf).is_file():
                return (directory / leaf).resolve()
    path = Path(name.replace("@loader_path", str(binary.parent)))
    if not path.is_absolute() or not path.is_file():
        raise RuntimeError(f"{binary}: Abhängigkeit fehlt: {name}")
    return path.resolve()


def libraries(contents, prefix):
    frameworks = contents / "Frameworks"
    gio = frameworks / "gio"
    gio.mkdir(parents=True)
    main = contents / "MacOS/gesetze"
    main.parent.mkdir()
    pending = {main: TARGET / "release/gesetze"}
    modules = prefix / "opt/glib-networking/lib/gio/modules"
    for module in modules.glob("*gnutls*"):
        if module.suffix in (".so", ".dylib"):
            pending[gio / module.name] = module.resolve()
    if len(pending) == 1:
        raise RuntimeError(f"Kein TLS-Modul in {modules}")
    copied = {}
    while pending:
        dest, src = pending.popitem()
        copied[dest] = src
        shutil.copyfile(src, dest)
        dest.chmod(0o755)
        edits = []
        ids = output("otool", "-D", src).splitlines()[1:]
        if ids:
            edits.extend(["-id", "@loader_path/" + dest.name])
        for name in links(src):
            if name in ids:
                continue
            lib = resolve(name, src, prefix)
            target = frameworks / lib.name
            previous = copied.get(target, pending.get(target))
            if previous is None:
                pending[target] = lib
            elif previous != lib:
                raise RuntimeError(f"Namenskonflikt: {previous} und {lib}")
            relative = os.path.relpath(target, dest.parent)
            edits.extend(["-change", name, "@loader_path/" + relative])
        # Keine Suchpfade zum Build-Rechner im Bundle belassen.
        lines = output("otool", "-l", src).splitlines()
        for i, line in enumerate(lines):
            if line.strip() == "cmd LC_RPATH":
                path = lines[i + 2].strip()[5:].split(" (offset")[0]
                edits.extend(["-delete_rpath", path])
        if edits:
            run("install_name_tool", *edits, dest)
        run("codesign", "--force", "--sign", "-", dest)
    return list(copied.values())


def icon(resources, work):
    iconset = work / "Gesetze.iconset"
    iconset.mkdir()
    svg = ROOT / "data/icons/hicolor/scalable/apps/org.gnomelex.Gesetze.svg"
    for size in (16, 32, 128, 256, 512):
        for factor, suffix in ((1, ""), (2, "@2x")):
            png = iconset / f"icon_{size}x{size}{suffix}.png"
            run("rsvg-convert", "-w", str(size * factor), "-o", png, svg)
    run("iconutil", "-c", "icns", iconset, "-o", resources / "Gesetze.icns")


def resources(dest, prefix):
    shutil.copy(prefix / "opt/ca-certificates/share/ca-certificates/cacert.pem", dest)
    share = dest / "share"
    schemas = share / "glib-2.0/schemas"
    schemas.mkdir(parents=True)
    shutil.copy(ROOT / "data/org.gnomelex.Gesetze.gschema.xml", schemas)
    for schema in (prefix / "share/glib-2.0/schemas").glob("org.gtk.*.xml"):
        shutil.copy(schema, schemas)
    run("glib-compile-schemas", "--strict", schemas)
    for lang in (ROOT / "po/LINGUAS").read_text().split():
        messages = share / "locale" / lang / "LC_MESSAGES"
        messages.mkdir(parents=True)
        run(prefix / "opt/gettext/bin/msgfmt", "--check-format", "-o",
            messages / "gesetze.mo", ROOT / f"po/{lang}.po")
        for domain in ("gtk40", "glib20", "libadwaita"):
            mo = prefix / f"share/locale/{lang}/LC_MESSAGES/{domain}.mo"
            if mo.exists():
                shutil.copy(mo, messages)
    for theme in ("Adwaita", "AdwaitaLegacy", "hicolor"):
        source = prefix / "share/icons" / theme
        if source.exists():
            shutil.copytree(source, share / "icons" / theme,
                            ignore=shutil.ignore_patterns("icon-theme.cache"))
    shutil.copytree(ROOT / "data/icons/hicolor", share / "icons/hicolor", dirs_exist_ok=True)


def licenses(dest, sources):
    dest.mkdir()
    for name in ("COPYING", "COPYING.LESSER"):
        shutil.copy(ROOT / name, dest)
    formulae = {"adwaita-icon-theme", "hicolor-icon-theme", "ca-certificates"}
    for src in sources:
        if "Cellar" in src.parts:
            formulae.add(src.parts[src.parts.index("Cellar") + 1])
    info = json.loads(output("brew", "info", "--json=v2", *sorted(formulae)))
    notices = {item["name"]: [item["license"], item["homepage"]]
               for item in info["formulae"]}
    cargo = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1",
                              "--filter-platform", "aarch64-apple-darwin"))
    for package in cargo["packages"]:
        key = package["name"] + "-" + package["version"]
        notices[key] = [package["license"], package["repository"]]
        directory = Path(package["manifest_path"]).parent
        for file in directory.glob("LICENSE*"):
            if file.is_file():
                shutil.copy(file, dest / (key + "-" + file.name))
    (dest / "dependencies.json").write_text(json.dumps(notices, indent=2, sort_keys=True))


def main():
    os.chdir(ROOT)
    prefix = Path(output("brew", "--prefix"))
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        work = Path(tmp)
        app = work / "Gesetze.app"
        contents = app / "Contents"
        dest = contents / "Resources"
        dest.mkdir(parents=True)
        version = json.loads(output("cargo", "metadata", "--no-deps", "--format-version", "1"))["packages"][0]["version"].removesuffix("-dev")
        info = dict(CFBundleName="Gesetze", CFBundleExecutable="gesetze",
                    CFBundleIdentifier="org.gnomelex.Gesetze.Devel",
                    CFBundlePackageType="APPL", CFBundleIconFile="Gesetze.icns",
                    CFBundleShortVersionString=version, CFBundleVersion=version,
                    LSMinimumSystemVersion="15.0", NSHighResolutionCapable=True)
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        icon(dest, work)
        resources(dest, prefix)
        sources = libraries(contents, prefix)
        licenses(dest / "Licenses", sources)
        run("codesign", "--force", "--sign", "-", app)
        run("codesign", "--verify", "--deep", "--strict", app)
        archive = work / "Gesetze-macOS-arm64.zip"
        run("ditto", "-c", "-k", "--keepParent", app, archive)
        archive.replace(OUT / archive.name)


if __name__ == "__main__":
    main()
