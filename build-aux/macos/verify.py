#!/usr/bin/env python3
"""Prüft das tatsächlich ausgelieferte Archiv ohne Cargo- oder Homebrew-Umgebung."""
from http.server import HTTPServer, BaseHTTPRequestHandler
import os
import shutil
import sys
import ssl
import threading
from pathlib import Path
import subprocess
import tempfile

from bundle import OUT, ROOT, links, run

sys.path.insert(0, str(ROOT / "build-aux/qa"))
from fixtures import prepare


def verify(contents):
    app = contents.parent
    run("codesign", "--verify", "--deep", "--strict", app)
    run("plutil", "-lint", contents / "Info.plist")
    main = contents / "MacOS/gesetze"
    for binary in [main, *(contents / "Frameworks").rglob("*")]:
        if binary.is_dir():
            continue
        run("lipo", binary, "-verify_arch", "arm64")
        for name in links(binary):
            target = (binary.parent / name.removeprefix("@loader_path/")).resolve()
            if not (name.startswith("@loader_path/") and target.is_relative_to(contents)
                    and target.is_file()):
                raise RuntimeError(f"{binary}: ungelöster Verweis {name}")
    share = contents / "Resources/share"
    required = [share / "glib-2.0/schemas/gschemas.compiled", share / "icons/Adwaita/index.theme",
                contents / "Resources/Gesetze.icns"]
    for lang in (ROOT / "po/LINGUAS").read_text().split():
        required.append(share / f"locale/{lang}/LC_MESSAGES/gesetze.mo")
    for path in required:
        if not path.is_file() or not path.stat().st_size:
            raise RuntimeError(f"Ressource fehlt: {path}")
    home = app.parent
    prepare(home)
    env = dict(PATH="/usr/bin:/bin", HOME=str(home), GESETZE_STARTUP_TEST="1",
               XDG_DATA_HOME=str(home / "data"), XDG_CONFIG_HOME=str(home / "config"),
               XDG_CACHE_HOME=str(home / "cache"), GESETZE_TEST_HOME=str(home), DYLD_PRINT_LIBRARIES="1")
    launch(main, home, dict(env, GESETZE_BUNDLE_TEST="write"))
    # Manche Runner erreichen den Bundesdienst nicht. Bei erreichbarem
    # Dienst muss auch der Importer das Archiv erfolgreich laden.
    probe = subprocess.run(["curl", "--fail", "--silent", "--show-error", "--head",
                            "--max-time", "12", "https://www.gesetze-im-internet.de/bgb/xml.zip"],
                           stdout=subprocess.DEVNULL)
    if probe.returncode == 0:
        env["GESETZE_CHECK_BGB"] = "1"
    else:
        print("::warning::BGB-Dienst vom Runner nicht erreichbar. HTTPS-Test mit Landesrecht.")
    # Lokaler Server mit absichtlich nicht vertrauenswürdigem Zertifikat.
    key, cert = home / "key.pem", home / "cert.pem"
    run("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-subj", "/CN=localhost", "-keyout", key, "-out", cert)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    with HTTPServer(("127.0.0.1", 0), BaseHTTPRequestHandler) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            launch(main, home, dict(env, GESETZE_BUNDLE_TEST="read",
                                    GESETZE_TLS_TEST_PORT=str(server.server_port)))
        finally:
            server.shutdown()
            thread.join()
    for language in ("ru", "de"):
        launch(main, home, dict(env, GESETZE_BUNDLE_TEST=language))


def launch(main, home, env):
    result = subprocess.run([main], env=env, cwd=home, text=True, capture_output=True, timeout=180)
    print(result.stdout)
    for line in result.stderr.splitlines():
        if "/opt/homebrew/" in line or "/usr/local/" in line:
            raise RuntimeError(f"Externe Bibliothek: {line}")
        if not line.startswith("dyld"):
            print(line)
    result.check_returncode()
    if env["GESETZE_BUNDLE_TEST"] == "read" and "GESETZE_BUNDLE_OK" not in result.stdout:
        raise RuntimeError("Neustart- oder TLS-Test fehlt")
    if "database is locked" in result.stderr:
        raise RuntimeError("Datenbank beim Erststart gesperrt")
    expected = "GESETZE_READY org.gnomelex.Gesetze.Devel "
    if not any(line.startswith(expected) and line.endswith(os.getenv("GITHUB_SHA", "")[:7])
               for line in result.stdout.splitlines()):
        raise RuntimeError("Hauptfenster oder Buildkennung fehlt")


if __name__ == "__main__":
    os.chdir(OUT)
    run("shasum", "-a", "256", "-c", "Gesetze-macOS-arm64.zip.sha256")
    with tempfile.TemporaryDirectory(prefix="Verschoben ä ") as tmp:
        run("ditto", "-x", "-k", "Gesetze-macOS-arm64.zip", tmp)
        home = Path(tmp).resolve()
        try:
            verify(home / "Gesetze.app/Contents")
        finally:
            if (home / "screenshots").exists():
                shutil.copytree(home / "screenshots", OUT / "screenshots", dirs_exist_ok=True)
