# Linux-Pakete und GitHub Releases

Der Workflow `Pakete` baut bei Pushes auf `main`, bei Versions-Tags
und bei manuellem Start ein Flatpak, ein RPM für Fedora 44 (x86_64) und
ein DEB für Ubuntu 26.04 (amd64), dazu das Windows-Paket als ZIP (siehe
[WINDOWS.md](WINDOWS.md)). Reine Website-Änderungen auf `main`
sind ausgenommen. Die Dateien stehen im jeweiligen Actions-Lauf als
Artefakte bereit.

Ein Tag muss exakt dem Inhalt von `VERSION` entsprechen. Für einen
solchen Tag wartet der Release-Job auf alle vier Builds und die
Installationsprüfungen der nativen Pakete. Dann veröffentlicht er die
Dateien gemeinsam als direkte Downloads unter **Releases → Assets**
im GitHub-Pre-release. Ein Push auf `main` allein erstellt kein Release.

Die nativen Pakete sind unsigniert. Nach dem Download im entsprechenden
Verzeichnis mit `sudo dnf install ./gesetze-*.rpm` oder
`sudo apt install ./gesetze_*.deb` installieren. Dabei sollte jeweils
nur eine passende Paketdatei im Verzeichnis liegen. Nach der Installation steht
mit `gesetze mcp` auch der lokale MCP-Server für KI-Agenten bereit (siehe
[MCP.md](MCP.md)).

## RPM und DEB lokal bauen

Im Projektverzeichnis auf der jeweiligen Zieldistribution einen der folgenden
Befehle ausführen. Für den Paketbau sind keine Root-Rechte nötig.

| Ziel | Befehl | Ergebnis |
| --- | --- | --- |
| Fedora | `build-aux/package.sh rpm` | `_build/packages/<Architektur>/*.rpm` |
| Debian oder Ubuntu | `build-aux/package.sh deb` | `_build/packages/*.deb` |

Das Skript baut mit Meson im Release-Modus unter `_build/pkg`, installiert
vorübergehend mit `DESTDIR` und prüft die Version mit `build-aux/check-version.py`.
Aus `v0.01.0000-dev` wird in den Paketmetadaten `0.01.0000~dev`.
Das führende `v` und der Bindestrich entfallen wegen der Paketformate.
Die Version der Anwendung und der Git-Tag bleiben unverändert.
Die Pakete verwenden das Standardprofil und den Präfix `/usr`. Der erste
Build benötigt Netzwerkzugriff für Cargo. Bei einem Wechsel der Distribution
ein frisches Build-Verzeichnis verwenden, damit die ermittelten Abhängigkeiten
zur Zielumgebung passen.

## Voraussetzungen

Benötigt werden Rust ab 1.92 mit Cargo, ein C-Compiler, Python ab 3.11, Meson ab
1.0, Ninja, pkg-config, gettext, desktop-file-utils, Blueprint-Compiler und die GLib-Werkzeuge
für Ressourcen und Schemas. Die Mindestversionen der Entwicklungsbibliotheken
stehen in `meson.build`. Vor dem Build lassen sie sich so prüfen:

```sh
pkg-config --print-errors --exists 'glib-2.0 >= 2.88' 'gio-2.0 >= 2.88' \
    'gtk4 >= 4.22' 'libadwaita-1 >= 1.9' 'libsoup-3.0 >= 3.6'
```

- Fedora benötigt zusätzlich `rpm-build` und `redhat-rpm-config`.
- Debian und Ubuntu benötigen zusätzlich `dpkg-dev` und `binutils`.

Beim Paketbau ermitteln RPM bzw. `dpkg-shlibdeps` die Abhängigkeiten der
Binärdatei. Bei Änderungen der Mindestversionen auch die Vorgaben in
`build-aux/packages/gesetze.spec` und `build-aux/packages/control` anpassen.

## Pakete prüfen

```sh
rpm -qpl _build/packages/*/gesetze-*.rpm
rpm -qpR _build/packages/*/gesetze-*.rpm
dpkg-deb --contents _build/packages/gesetze_*.deb
dpkg-deb --info _build/packages/gesetze_*.deb
```
