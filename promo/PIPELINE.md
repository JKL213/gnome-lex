# Stummfilme für Gesetze

Alle Befehle im Projektstamm ausführen.

| Befehl | Ergebnis |
| --- | --- |
| `sh promo/render.sh landesgesetze` | Vorhandene Aufnahmen zu `website/landesgesetze.mp4` rendern |
| `sh promo/render.sh landesgesetze-b` | Alternative „Der Abstand“ mit eigener Fallskizze zu `promo/landesgesetze-b.mp4` rendern |
| `sh promo/render.sh landesgesetze --reel` | Hochformat A in `promo/landesgesetze-reel.mp4` mit Vorschaubild im selben Ordner |
| `sh promo/render.sh landesgesetze-b --reel` | Hochformat B für den Vergleich in `promo/landesgesetze-b-reel.mp4` |
| `sh promo/render.sh fall-c` | C · Die Spur der 120 Euro, 20 Sekunden, `promo/fall-c.mp4` |
| `sh promo/render.sh quiz-d` | D · Fünf Sekunden BGB, 19 Sekunden, `promo/quiz-d.mp4` |
| `sh promo/render.sh landesgesetze --capture` | App bauen, Suche und Lesefenster neu aufnehmen, anschließend rendern |
| `sh promo/render.sh` | Den allgemeinen 15-Sekunden-Clip in `promo/gesetze.mp4` erneuern |

Zum Rendern werden Node.js mit npx, curl, Python 3, FFmpeg und ffprobe benötigt.
Das Skript lädt GSAP 3.13.0 und nutzt Hyperframes 0.10.54. Beim ersten Start
kann Hyperframes einen Browser herunterladen. Die technische Prüfung vergleicht
Größe, Bildzahl und Laufzeit mit der Komposition, schließt Tonspuren aus und
dekodiert den Film vollständig. Anschließend ersetzt die neue MP4 die alte.

## Aufnahme

Für neue Aufnahmen werden zusätzlich das GNOME-SDK 51 mit Rust-Erweiterung,
Flatpak, Xvfb mit xvfb-run, xauth, xdotool, ImageMagick mit import und FFmpeg
mit x11grab und libx264 gebraucht. Auf Fedora heißen die zusätzlichen
X11-Pakete unter anderem `xorg-x11-server-Xvfb`, `xorg-x11-xauth` und `xdotool`.
Fehlen die Werkzeuge im PATH, berücksichtigt das Skript auch lokal entpackte
Programme in `$XDG_CACHE_HOME/gnome-lex/promo/bin` und Bibliotheken in `lib`
(Standard unter `~/.cache`).

`capture.sh` startet einen virtuellen Bildschirm mit 2200 × 1440 Pixeln.
`session.sh` startet die App mit doppelter Skalierung, deutscher Sprache,
eigener D-Bus-Sitzung, temporärem Datenverzeichnis und leeren Einstellungen.
Die Aufnahme verwendet keine persönlichen Gesetze oder Anmerkungen.

`landesgesetze/take.sh` öffnet den Download-Dialog und zeichnet die Suche
nach Bayern als `search.mp4` auf. Die App lädt die BayBO über ihre normale
Netzwerkquelle. Nach erfolgreichem Import wird die Leseansicht als
`reader.png` gespeichert. Der Film überspringt die Wartezeit und animiert
den Mauszeiger in der Komposition. Bei Änderungen am GTK-Layout die
Klickpositionen in `take.sh` und die Zeigerposition in `index.html` prüfen.

## Weiterer Release-Clip

1. Einen Ordner wie `promo/suche` anlegen und die Komposition aus
   `landesgesetze/index.html` als Vorlage verwenden. Dauer, Auflösung und
   Timeline anpassen. Das Logo und die vier Wappen stehen unter ihren
   Dateinamen bereit. Eigene PNG-, WebP-, SVG- und MP4-Dateien im Ordner ablegen.
2. Optional ein `take.sh` ergänzen. Es läuft im Projektstamm auf dem virtuellen
   Bildschirm und kann über `$profile/action` eine Fensteraktion anfordern.
3. `sh promo/render.sh suche` ausführen und die Übergänge sowie die Lesbarkeit
   im Ergebnis prüfen. Neue Clips landen mit 30 Bildern pro Sekunde in
   `promo/`. Eine Veröffentlichung erfolgt separat.

Hinweise zu den Landeswappen stehen in [QUELLEN.md](landesgesetze/QUELLEN.md).

## A/B-Vergleich

Die Option `--reel` nutzt die eigene Hochkantgestaltung der jeweiligen
Komposition mit 1080 × 1920 Pixeln und 30 Bildern pro Sekunde. Sie lässt
sich mit `--capture` kombinieren. Die App-Aufnahmen werden für beide
Seitenverhältnisse gemeinsam verwendet.

Nur A im Querformat liegt unter `website/` und wird über GitHub Pages ausgeliefert. Alle anderen Filme bleiben unter `promo/` im Repository. Mit
`sh promo/render.sh landesgesetze-b --capture` werden Gliederung und
Lesefenster zu [Art. 6 BayBO](https://www.gesetze-bayern.de/Content/Document/BayBO-6)
neu aufgenommen. Die animierte Skizze illustriert die Frage nach dem Abstand
und ist nicht maßstäblich.


## C und D

Beide Entwürfe bleiben im Verzeichnis `promo/`. Die Hochkantfassungen
entstehen mit `sh promo/render.sh fall-c --reel` und
`sh promo/render.sh quiz-d --reel`. Sie übernehmen die vorhandenen
App-Aufnahmen aus `website/img/` und benötigen keinen Aufnahmelauf.

- C zeigt den Kauf eines Fahrrads und die geteilte Ansicht aus
  `vergleich.webp`. Die Unterscheidung zwischen Kaufvertrag und
  Eigentumsübertragung folgt [§ 433 BGB](https://www.gesetze-im-internet.de/bgb/__433.html)
  und [§ 929 BGB](https://www.gesetze-im-internet.de/bgb/__929.html).
- D gibt nach dem Einblenden aller Antworten fünf Sekunden Bedenkzeit.
  Die Auflösung folgt [§ 1 BGB](https://www.gesetze-im-internet.de/bgb/__1.html).
  Die Quizgrafik gehört zum Film. Die Aufnahme `lernen.webp` zeigt die
  tatsächliche Lernkartei.
