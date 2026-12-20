"""Erzeugt ein kleines lokales Anki-Paket ohne Nutzerdaten."""
import hashlib
import json
import sqlite3
from pathlib import Path
import shutil
import zipfile


def prepare(home):
    (home / "screenshots").mkdir()
    (home / "bgb.zip").write_bytes(bgb_archive())
    shutil.copy(Path(__file__).with_name("gesetz.xml"), home)
    collection = home / "collection.anki2"
    db = sqlite3.connect(collection)
    with db:
        db.executescript("""
            CREATE TABLE col (models TEXT, decks TEXT);
            CREATE TABLE notes (id INTEGER, mid INTEGER, flds TEXT, tags TEXT);
            CREATE TABLE cards (id INTEGER, nid INTEGER, did INTEGER, odid INTEGER, ord INTEGER);
            INSERT INTO cards VALUES (1, 1, 5, 0, 0), (2, 2, 5, 0, 0);
        """)
        model = dict(name="Grundlagen", type=0,
                     flds=[dict(name="Frage", ord=0), dict(name="Antwort", ord=1)],
                     tmpls=[dict(name="Karte", ord=0, qfmt="{{Frage}}", afmt="{{Antwort}}")])
        db.execute("INSERT INTO col VALUES (?, ?)",
                   (json.dumps({"1": model}), json.dumps({"5": {"name": "Allgemeiner Teil"}})))
        db.executemany("INSERT INTO notes VALUES (?, 1, ?, ' BGB ')", [
            (1, "Wann beginnt die Rechtsfähigkeit?\x1fMit der Vollendung der Geburt (§ 1 BGB)."),
            (2, "Wann tritt die Volljährigkeit ein?\x1fMit Vollendung des 18. Lebensjahres (§ 2 BGB)."),
        ])
    db.close()
    with zipfile.ZipFile(home / "Grundlagen.apkg", "w") as archive:
        archive.write(collection, collection.name)
        archive.writestr("media", "{}")


def bgb_archive():
    """Unverändertes XML-ZIP des Bundesdienstes, nur für die isolierte Prüfung."""
    data = Path(__file__).with_name("bgb-20261202.zip").read_bytes()
    if hashlib.sha256(data).hexdigest() != "8db01227871bec86358f0b79f24629538150edbaf8b783dec30471b08e5fc52a":
        raise RuntimeError("Die BGB-Testdatei stimmt nicht mit der gespeicherten Prüfsumme überein")
    return data
