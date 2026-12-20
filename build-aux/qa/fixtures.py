"""Erzeugt ein kleines lokales Anki-Paket ohne Nutzerdaten."""
import json
import sqlite3
from pathlib import Path
import shutil
import zipfile


def prepare(home):
    (home / "screenshots").mkdir()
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
