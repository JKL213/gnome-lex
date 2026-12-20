# RPM und DEB lokal bauen

Im Projektverzeichnis auf der jeweiligen Zieldistribution einen der folgenden
Befehle ausführen. Für den Paketbau sind keine Root-Rechte nötig.

| Ziel | Befehl | Ergebnis |
| --- | --- | --- |
| Fedora | `build-aux/package.sh rpm` | `_build/packages/<Architektur>/*.rpm` |
| Debian oder Ubuntu | `build-aux/package.sh deb` | `_build/packages/*.deb` |

Das Skript baut mit Meson im Release-Modus unter `_build/pkg`, installiert
vorübergehend mit `DESTDIR` und übernimmt die Version aus dem Meson-Projekt.
Die Pakete verwenden das Standardprofil und den Präfix `/usr`. Der erste
Build benötigt Netzwerkzugriff für Cargo. Bei einem Wechsel der Distribution
ein frisches Build-Verzeichnis verwenden, damit die ermittelten Abhängigkeiten
zur Zielumgebung passen.

## Voraussetzungen

Benötigt werden Rust ab 1.92 mit Cargo, ein C-Compiler, Python 3, Meson ab
1.0, Ninja, pkg-config, gettext, Blueprint-Compiler und die GLib-Werkzeuge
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

Die Pakete sind unsigniert und für lokale Builds vorgesehen. Vor einer
Veröffentlichung die Platzhalteradresse in `build-aux/packages/control` ersetzen.
