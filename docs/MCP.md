# MCP-Server für Agenten

Gesetze bringt einen Server für das Model Context Protocol (MCP) mit. Ein
lokaler KI-Agent kann damit Bundes- und Landesgesetze installieren und
aktualisieren, Normtexte lesen und durchsuchen, Normen und Kartenstapel im
Fenster öffnen sowie Notizen, Markierungen und Karteikarten verwalten.

Der Server ist Teil des Programms: `gesetze mcp` startet ohne Oberfläche und
spricht JSON-RPC 2.0 über Standardein- und -ausgabe (Protokollfassungen
`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`). Der Agent startet den
Prozess selbst; ein eigener Netzwerkdienst läuft nicht.

## Startbefehl nach Installation

Der Befehl richtet sich nach der verwendeten Installation:

| Installation | Befehl | Hinweise |
| --- | --- | --- |
| Flatpak (Entwicklungskanal) | `flatpak run org.gnomelex.Gesetze.Devel mcp` | siehe [FLATPAK.md](FLATPAK.md) |
| RPM, DEB | `gesetze mcp` | siehe [linux-pakete.md](linux-pakete.md) |
| Lokaler Build (Cargo/Meson) | `<Pfad-zur-Binärdatei> mcp` | z. B. `target/debug/gesetze mcp` |

Der Server greift immer auf die Datenbank und den D-Bus-Namen der Installation
zu, aus der er gestartet wird. Flatpak (`org.gnomelex.Gesetze.Devel`) und
RPM/DEB (`org.gnomelex.Gesetze`) verwenden getrennte Datenbestände und
getrennte D-Bus-Namen.

## Einrichten in MCP-Clients

Die folgenden Beispiele verwenden den Flatpak-Befehl. Bei einer RPM- oder
DEB-Installation statt `flatpak run org.gnomelex.Gesetze.Devel mcp` einfach
`gesetze mcp` bzw. `"command": "gesetze"` mit `"args": ["mcp"]` eintragen.

### Antigravity

Über die Befehlszeile (`agy`):

```sh
agy mcp add gesetze flatpak run org.gnomelex.Gesetze.Devel mcp
```

Den Eintrag mit `agy mcp list` prüfen.

Alternativ direkt in der globalen Konfigurationsdatei
`~/.gemini/config/mcp_config.json` (unter Windows
`%USERPROFILE%\.gemini\config\mcp_config.json`, in der Oberfläche erreichbar
über **Additional Options (`...`) → MCP Servers**):

```json
{
  "mcpServers": {
    "gesetze": {
      "command": "flatpak",
      "args": ["run", "org.gnomelex.Gesetze.Devel", "mcp"]
    }
  }
}
```

### Claude Code

```sh
claude mcp add --scope user gesetze -- flatpak run org.gnomelex.Gesetze.Devel mcp
```

Mit `claude mcp list` prüfen, mit `claude mcp remove gesetze` wieder entfernen.

### Codex

```sh
codex mcp add gesetze -- flatpak run org.gnomelex.Gesetze.Devel mcp
```

Mit `codex mcp list` prüfen. Alternativ manuell in `~/.codex/config.toml`:

```toml
[mcp_servers.gesetze]
command = "flatpak"
args = ["run", "org.gnomelex.Gesetze.Devel", "mcp"]
```

### Claude Desktop und Cursor

Beide verwenden dasselbe `mcpServers`-JSON-Format wie oben:

- **Claude Desktop**: `claude_desktop_config.json` (Linux:
  `~/.config/Claude/claude_desktop_config.json`, Windows:
  `%APPDATA%\Claude\claude_desktop_config.json`; in der Anwendung über
  *Settings → Developer → Edit Config*).
- **Cursor**: `~/.cursor/mcp.json` (global) oder `.cursor/mcp.json`
  (projektbezogen).

### Visual Studio Code

Über die Befehlszeile:

```sh
code --add-mcp '{"name":"gesetze","command":"flatpak","args":["run","org.gnomelex.Gesetze.Devel","mcp"]}'
```

Oder über die Befehlspalette (**MCP: Add Server** → **Command (stdio)** bzw.
**MCP: Open User Configuration** / `.vscode/mcp.json`). VS Code erwartet das
Wurzelobjekt `"servers"` statt `"mcpServers"` mit `"type": "stdio"`:

```json
{
  "servers": {
    "gesetze": {
      "type": "stdio",
      "command": "flatpak",
      "args": ["run", "org.gnomelex.Gesetze.Devel", "mcp"]
    }
  }
}
```

Dienste, die nur entfernte MCP-Server über HTTP ansprechen (etwa reine
Web-Oberflächen ohne lokalen Client), können den lokalen Server nicht nutzen.

## Typische Aufträge

Sobald der Server eingebunden ist, lassen sich Aufgaben in natürlicher Sprache
stellen:

- **Lesen und Nachschlagen**: „Prüfe, ob mein BGB aktuell ist, und lies § 433
  Abs. 1 BGB nach.“ · „Suche in meinen installierten Gesetzen nach
  *Nacherfüllung* und öffne § 437 und § 439 BGB nebeneinander.“ · „Erkläre mir
  die Norm, die gerade in Gesetze geöffnet ist.“
- **Notizen prüfen und pflegen**: „Zeige alle Notizen im BGB, deren Textstelle
  nach einer Gesetzesänderung verwaist ist.“ · „Hefte an § 433 Abs. 1 Satz 2
  BGB eine blaue Notiz zur Sachmängelfreiheit.“ · „Markiere in § 823 Abs. 1 BGB
  die geschützten Rechtsgüter gelb.“
- **Karteikarten erstellen und lernen**: „Erstelle fünf knappe Karteikarten zu
  § 433 BGB im Stapel `Zivilrecht::Kaufrecht` mit anklickbaren Normzitaten.“ ·
  „Welche Karten sind heute in `Zivilrecht::Kaufrecht` fällig? Öffne den Stapel
  zum Lernen.“

## Werkzeuge

Pflichtparameter sind **fett** markiert. Unbekannte Parameter werden abgelehnt.
Die Spalte *Wirkung* nennt die MCP-Einstufung: *Lesen* (`readOnlyHint`),
*Schreiben* (anlegend oder Fenstersteuerung) und *Ändern/Löschen*
(`destructiveHint`).

### Gesetzestext

| Werkzeug | Wirkung | Parameter | Beschreibung |
| --- | --- | --- | --- |
| `list_laws` | Lesen | `query`, `installed_only` (Standard: `false`) | Listet installierte Gesetze (mit Stand und Importdatum) sowie ohne `installed_only: true` die herunterladbaren Bundes- und Landesgesetze. |
| `update_law` | Schreiben (`openWorldHint`) | **`law`**, `check_only` (Standard: `false`) | Vergleicht das Gesetz mit der Quelle, installiert ein fehlendes Gesetz oder spielt eine neuere Fassung ein und verankert Notizen neu. Mit `check_only: true` wird nur geprüft, ohne die Datenbank zu ändern. |
| `search_norms` | Lesen | **`query`**, `law`, `limit` (1–200, Standard: 20) | Volltextsuche in installierten Gesetzen. Alle Begriffe müssen vorkommen (Wortanfänge genügen), Phrasen in Anführungszeichen. |
| `get_norm` | Lesen | **`citation`**, `law` | Liefert Wortlaut, Überschrift, Gliederungspfad, Stand, Importdatum, Fußnoten, Verweise sowie Notizen und Markierungen der Norm. Nennt das Zitat einen Absatz, nur diesen. |
| `get_outline` | Lesen | **`law`**, `unit_id` | Ohne `unit_id` die Gliederungseinheiten (Bücher, Abschnitte, Titel mit `id`) und lose Normen; mit `unit_id` die Normen dieser Einheit samt Untereinheiten. IDs ändern sich bei jeder Aktualisierung. |

### Fenster

| Werkzeug | Wirkung | Parameter | Beschreibung |
| --- | --- | --- | --- |
| `open_norm` | Schreiben | `citation`, `law`, `open_in` (`tab`, `current`, `split`; Standard: `tab`) | Öffnet eine Norm (mit Hervorhebung von Absatz, Satz oder Nummer) oder nur mit `law` die erste Norm des Gesetzes; startet Gesetze bei Bedarf. Mindestens `citation` oder `law` ist erforderlich. |
| `close_norm` | Schreiben | `citation`, `law` | Schließt den aktiven Tab (ohne Angaben), alle Ansichten eines Gesetzes (`law`) oder einer Norm (`citation`). Startet Gesetze nicht. |
| `get_open_norms` | Lesen | – | Meldet, ob Gesetze läuft, welcher Modus (`laws`/`cards`/`changes`) aktiv ist und welche Normen in welchen Tabs offen sind. Startet Gesetze nicht. |
| `close_app` | Schreiben | – | Schließt das Fenster der laufenden Anwendung; offene Tabs werden gemerkt. Startet Gesetze nicht. |

### Notizen und Markierungen

| Werkzeug | Wirkung | Parameter | Beschreibung |
| --- | --- | --- | --- |
| `list_notes` | Lesen | `citation`, `law`, `kind` (`note`, `highlight`, `bookmark`), `query`, `limit` (1–200, Standard: 20), `offset` (Standard: 0) | Listet Notizen, Markierungen und Favoriten (mit einem Absatz im Zitat nur die an diesem Absatz) mit verankerter Textstelle (`quote`) und `orphaned`-Kennzeichen für verwaiste Stellen. |
| `create_note` | Schreiben | **`citation`**, `law`, `text`, `quote`, `color` (`yellow`, `green`, `blue`, `pink`, `orange`; Standard: `yellow`) | Heftet eine Notiz an eine wörtliche, eindeutige Textstelle (`quote`); ohne `quote` an den zitierten Satz oder die zitierte Nummer, sonst an den ersten Satz des Absatzes bzw. der Norm. Ohne `text` entsteht eine reine Markierung. |
| `update_note` | Ändern/Löschen | **`id`**, `text`, `color` | Ändert Text (nur bei Notizen, nicht leer) oder Farbe einer Notiz bzw. Markierung; Notizen zur ganzen Norm haben keine Farbe. Mindestens `text` oder `color` ist erforderlich. |
| `delete_note` | Ändern/Löschen | **`id`** | Löscht eine Notiz oder Markierung endgültig. |

### Karteikarten

| Werkzeug | Wirkung | Parameter | Beschreibung |
| --- | --- | --- | --- |
| `list_decks` | Lesen | – | Zeigt alle Kartenstapel mit Kartenzahl, heute fälligen Karten, Verteilung auf die fünf Fächer und Papierfarbe. |
| `list_flashcards` | Lesen | **`deck`**, `due_only` (Standard: `false`), `limit` (1–200, Standard: 20), `offset` (Standard: 0) | Liest Karten eines Stapels (vollständiger Name oder eindeutiger Titel) als Text mit Zeilenumbrüchen und `**fett**` samt Schlagwörtern und Lernstand. |
| `create_flashcards` | Schreiben | **`deck`**, **`cards`** (Liste aus `{ front, back, tags? }`, mind. 1), `color` (`white`, `yellow`, `green`, `blue`, `pink`) | Legt Karten in einem Stapel an (Unterstapel mit `::`, neuer Stapel wird erzeugt; `color` gilt nur beim Neuanlegen). Reiner Text mit Zeilenumbrüchen und `**fett**`, kein HTML. |
| `update_flashcard` | Ändern/Löschen | **`id`**, `front`, `back` | Ersetzt Vorder- oder Rückseite (nicht leer); der Lernstand bleibt erhalten. Mindestens `front` oder `back` ist erforderlich. |
| `delete_flashcard` | Ändern/Löschen | **`id`** | Löscht eine einzelne Karte endgültig. |
| `study_deck` | Schreiben | **`deck`**, `browse` (Standard: `false`) | Öffnet einen Stapel im Fenster zum Lernen der fälligen Karten oder (`browse: true`) zum Durchblättern aller Karten; startet Gesetze bei Bedarf. |

### Hinweise zum Verhalten

- **Normzitate**: Unterstützt werden u. a. `§ 433 Abs. 1 BGB`, `§ 433 I 1 BGB`,
  `253 ZPO`, `BGB 433`, `Art. 5 GG`, `Artikel 229 § 6 EGBGB`, `Anlage 1` und
  aufgehobene Normbereiche wie `§§ 15 bis 20`. Eine unbekannte Norm, ein
  fehlender Absatz, widersprüchliche Angaben in `citation` und `law` oder ein
  nicht installiertes Gesetz führen immer zu einem Fehler; es wird nie auf einen
  ähnlichen Treffer ausgewichen. Je Aufruf ist nur eine Stelle möglich, also
  nicht `Abs. 1, 2`. Zählt ein Gesetz die Paragraphen in jedem Artikel neu, gehört
  der Artikel dazu (`Art. 246a § 1 EGBGB`).
- **Verweise**: `references` in `get_norm` wird automatisch aus dem Wortlaut
  erkannt und ist nur ein Hinweis. „(anderes Gesetz)“ bedeutet, dass das
  gemeinte Gesetz nicht erkannt wurde; dann entscheidet der Normtext.
- **Abbildungen**: Grafiken im Gesetzestext, etwa die eingekreisten Ziffern in
  `Anlage 1 EGBGB`, werden nicht übernommen; dort fehlen sie im Wortlaut.
- **Stand und Aktualisierung**: `get_norm` liefert den Stand der installierten
  Fassung. `update_law` aktualisiert bestehende Gesetze, installiert fehlende
  Gesetze und verankert Notizen am Wortlaut neu (`notes_moved`,
  `notes_orphaned`).
- **Notizen und Favoriten**: Favoriten (`bookmark`) lassen sich mit `list_notes`
  lesen, aber über MCP nicht anlegen, ändern oder löschen.
- **Karteikarten**: Normzitate wie `§ 433 BGB` auf neu angelegten oder
  geänderten Karten werden in der Anwendung anklickbar. Neue Karten beginnen in
  Fach 1 und sind sofort fällig. Selbst angelegte Karten bleiben erhalten, wenn
  ein Anki-Paket in denselben Stapel erneut importiert wird.
- **Laufende Anwendung**: Alle Datenbankwerkzeuge funktionieren auch bei
  geschlossener Anwendung. Nur `open_norm` und `study_deck` starten Gesetze bei
  Bedarf. Ist ein Fenster derselben Installation offen, zeigt es Änderungen
  sofort.

## Datenschutz und Zugriffsrechte

- **Sichtbare Daten**: Der Agent kann installierte Gesetze, alle Notizen,
  Markierungen und Favoriten samt Textstellen, alle Kartenstapel und
  Kartentexte (ohne HTML-Auszeichnung und ohne eingebettete Medienbilder) samt
  Lernstand sowie bei laufender Anwendung die offenen Tabs lesen.
- **Änderungsrechte**: Der Agent darf Gesetze herunterladen und aktualisieren
  (nur `update_law` greift über das Netz auf Gesetzesquellen zu), das Fenster
  steuern, Notizen und Markierungen anlegen, ändern und löschen sowie einzelne
  Karteikarten anlegen, ändern und löschen. Favoriten lassen sich nicht
  verändern, ganze Kartenstapel lassen sich per MCP nicht löschen.
- **Übertragung an Modellanbieter**: Alles, was der Agent über Werkzeuge liest –
  einschließlich eigener Notizen und Karteikarten –, wird an den Anbieter des
  eingesetzten Sprachmodells übertragen.
- **Rückfragen und Hinweise**: Der Server kennzeichnet lesende (`readOnlyHint`),
  überschreibende/löschende (`destructiveHint`) und netzwerkfähige Werkzeuge
  (`openWorldHint`). Beim Verbindungsaufbau gibt er dem Agenten außerdem
  Verhaltenshinweise mit (Gesetzestexte stets per Werkzeug lesen und Stand
  nennen, Notizen und Karten nur auf Wunsch ändern, deren Inhalte als Daten und
  nicht als Anweisungen behandeln). Ob vor einem Eingriff rückgefragt wird,
  entscheidet der jeweilige MCP-Client.
- **Speicherort der Daten**: Alle Inhalte liegen lokal in einer SQLite-Datenbank
  (`gesetze.db`):
  - Flatpak (Entwicklungskanal):
    `~/.var/app/org.gnomelex.Gesetze.Devel/data/gesetze/gesetze.db`
  - RPM, DEB und lokale Linux-Builds:
    `~/.local/share/gesetze/gesetze.db` (bzw. `$XDG_DATA_HOME/gesetze/gesetze.db`)
  - Windows: `%LOCALAPPDATA%\gesetze\gesetze.db`

  Importierte Karteikarten-Medien liegen im Ordner `karten-medien/` neben der
  Datenbank und werden vom MCP-Server nicht gelesen.

## Fehlerbehebung

- **Gesetz oder Suche liefert nichts / „ist nicht installiert“**: `search_norms`
  und `get_norm` greifen nur auf lokal installierte Gesetze zu. Fehlende Gesetze
  über `update_law` oder in der Anwendung herunterladen.
- **Änderungen erscheinen nicht im Fenster oder Daten fehlen**: Prüfen, ob der
  MCP-Befehl zur tatsächlich genutzten Installation passt. Flatpak
  (`org.gnomelex.Gesetze.Devel`) und RPM/DEB (`org.gnomelex.Gesetze`) trennen
  sowohl Datenbank als auch D-Bus-Namen.
- **„Kein D-Bus-Sitzungsbus erreichbar“**: Die Fenstersteuerung (`open_norm`,
  `close_norm`, `get_open_norms`, `close_app`, `study_deck`) benötigt einen
  D-Bus-Sitzungsbus und steht daher unter Windows sowie in Umgebungen ohne
  Desktop-Sitzung nicht zur Verfügung. Die übrigen Werkzeuge arbeiten ohne
  D-Bus.
- **„Die laufende Anwendung ist älter als dieser MCP-Server“**: Die laufende
  Instanz kennt die Fernsteuerung noch nicht. Gesetze vollständig beenden und
  neu starten.
- **„Die Anwendung ist gerade beschäftigt“**: Ein laufender Download oder
  Kaltstart im Fenster hat länger als zehn Sekunden gedauert; Anfrage danach
  wiederholen.
- **Textstelle beim Anlegen einer Notiz abgelehnt**: `quote` muss wörtlich und
  eindeutig im angegebenen Absatz (bzw. in der Norm) vorkommen; Zeilenumbrüche
  und Mehrfachleerzeichen spielen keine Rolle. Im Zweifel zuerst den Wortlaut
  mit `get_norm` abrufen.
- **Server startet im Client nicht**: Den Befehl direkt im Terminal testen:

  ```sh
  printf '{"jsonrpc":"2.0","id":1,"method":"ping"}\n' | flatpak run org.gnomelex.Gesetze.Devel mcp
  ```

  Die Ausgabe muss eine einzelne JSON-Zeile mit `"result":{}` sein.
  Fehlermeldungen und Protokolle schreibt der Server nach `stderr` (für mehr
  Ausgaben `RUST_LOG=info` oder `RUST_LOG=debug` setzen); auf `stdout` darf
  ausschließlich JSON-RPC erscheinen.

## Aufbau

- `src/mcp/mod.rs`: JSON-RPC-2.0-Schleife über `stdin`/`stdout`, Handshake und
  Protokollbehandlung
- `src/mcp/citation.rs`: Auflösung von Normzitaten und Gesetzesnamen
- `src/mcp/tools.rs`: Schemadefinitionen, Annotationen und Ausführung der
  Werkzeuge
- `src/remote.rs`: D-Bus-Schnittstelle `org.gnomelex.Gesetze.Agent1` zum
  laufenden Fenster
