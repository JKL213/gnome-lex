# Windows-Paket

Gesetze läuft unter Windows mit demselben GTK 4 und libadwaita wie unter
Linux. Das Windows-Paket ist ein eigenständiger Ordner: Neben
`bin\gesetze.exe` liegen alle Bibliotheken und Daten, die das Programm
braucht. Auf dem Zielrechner muss nichts installiert sein (Windows 10 oder
11, x86_64).

## Aufbau des Pakets

```
Gesetze\
  bin\gesetze.exe           Programm (mit Symbol und Versionsangaben)
  bin\*.dll                 GTK, libadwaita, libsoup, GLib, Pango, …
  bin\gdbus.exe             Sitzungsbus für Einzelinstanz und MCP-Anbindung
  lib\gio\modules\          TLS (GnuTLS) für den Download der Gesetze
  lib\gdk-pixbuf-2.0\       Bildlader (SVG, GIF, …) samt loaders.cache
  share\glib-2.0\schemas\   GSettings-Schemas (Einstellungen in der Registry)
  share\icons\              Adwaita-Symbolthema und Programmsymbol
  share\locale\             Übersetzungen (Programm, GTK, libadwaita, GLib)
  share\fonts\gesetze\      Adwaita Sans/Mono, Source Serif 4
  etc\fonts\                Fontconfig-Konfiguration
  share\licenses\           Lizenzen der mitgelieferten Bibliotheken und Schriften
```

Der Ordner wird als Ganzes verteilt; `bin\gesetze.exe` ist das Programm, auf
das Verknüpfungen oder ein Installer zeigen. Die DLLs müssen im selben
Ordner wie die EXE bleiben, `lib`, `share` und `etc` daneben. Benutzerdaten
liegen unter `%LOCALAPPDATA%\gesetze\`, Einstellungen in der Registry unter
`HKEY_CURRENT_USER\Software\GSettings\org\gnomelex\Gesetze`. Ein Installer
kann den Ordner deshalb ohne Nacharbeit z. B. nach `C:\Program Files\Gesetze`
kopieren.

## Gleiches Erscheinungsbild wie unter Linux

`src/windows.rs` sorgt dafür, dass das Paket wie unter GNOME aussieht:

- **Schrift wie unter Linux:** Pango setzt Text über Fontconfig und FreeType
  (`PANGOCAIRO_BACKEND=fc`) statt über DirectWrite. Die Oberfläche nutzt
  Adwaita Sans, der Gesetzestext Source Serif 4; beide liegen im Paket. Die
  Windows-Schriften bleiben als Rückfall für Symbole und Emoji eingebunden.
  Beim allerersten Start legt Fontconfig einen Cache unter
  `%LOCALAPPDATA%\fontconfig\cache` an, das dauert einige Sekunden.
- **GTK-Einstellungen von GNOME:** Oberflächenschrift „Adwaita Sans 11“ statt
  Segoe UI. Die Kopfleiste zeigt rechts Minimieren, Maximieren und Schließen
  (`appmenu:minimize,maximize,close`), gezeichnet im Adwaita-Stil.
- Fensterrahmen, Kopfleisten, Symbole und Farben kommen ohnehin aus
  libadwaita und dem mitgelieferten Adwaita-Thema. Das Farbschema lässt
  sich wie unter Linux in den Einstellungen wählen.

Die Umgebungsvariablen setzt das Programm über `_wputenv_s`, weil die
C-Bibliotheken (Pango, Fontconfig, libintl) mit `getenv` lesen und Rusts
`std::env::set_var` unter Windows nur den Prozessblock ändert.

Release-Builds öffnen kein Konsolenfenster. `gesetze.exe mcp` funktioniert
trotzdem, wenn der Aufrufer (z. B. ein KI-Client) Ein- und Ausgabe umleitet.

## Bauen und Testen (nur auf GitHub)

Windows-Pakete entstehen ausschließlich im Workflow `Pakete`
(`.github/workflows/flatpak.yml`), Job `windows`, auf `windows-latest` mit
MSYS2 UCRT64. Lokale Windows- oder Cross-Builds sind nicht vorgesehen.

Der Job läuft bei Pushes auf `main`, bei Versions-Tags und bei manuellem
Start (**Actions → Pakete → Run workflow**, dort lässt sich auch ein anderer
Branch wählen). Er

1. installiert die Abhängigkeiten (`build-aux/windows/install-deps.sh`),
2. baut und bündelt das Paket (`build-aux/windows/build.sh`),
3. führt die Unit-Tests unter Windows aus (`cargo test --release`),
4. startet `gesetze.exe mcp` außerhalb von MSYS2, damit nur die gebündelten
   DLLs greifen (Rauchtest),
5. stellt `gesetze-<Version>-windows-x86_64.zip` als Artefakt
   `gesetze-windows` bereit; bei Versions-Tags kommt das ZIP zusammen mit
   Flatpak, RPM und DEB ins Pre-release.

`build.sh` baut mit `cargo build --release` im Standardprofil (App-ID
`org.gnomelex.Gesetze`, wie die Linux-Pakete) und ruft danach
`build-aux/windows/bundle.sh` auf. Das Bündelungsskript ermittelt die
benötigten DLLs über die Importtabellen (`objdump -p`) rekursiv, übernimmt
GIO-Module, Bildlader, Schemas, Symbole, Übersetzungen und Fontconfig aus
dem MSYS2-Präfix und lädt die Schriften mit festen Prüfsummen herunter.

## Installer

Das Paket ist für einen Installer vorbereitet: Er kopiert den Ordner
`Gesetze` vollständig, legt eine Verknüpfung auf `bin\gesetze.exe` an
(Symbol ist eingebettet) und entfernt beim Deinstallieren den Ordner. Eine
Laufzeitumgebung (VC++ Redistributable o. Ä.) ist nicht nötig; die
Universal C Runtime ist ab Windows 10 Teil des Systems.
