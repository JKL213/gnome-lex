# MCP-Server für Agenten

Gesetze bringt einen Server für das Model Context Protocol (MCP) mit. Ein
Agent wie Claude oder Codex kann damit Normen öffnen und schließen, den
Wortlaut lesen und durchsuchen, Gesetze aktualisieren sowie Notizen und
Karteikarten lesen, anlegen und ändern.

Der Server ist Teil des Programms: `gesetze mcp` spricht MCP über
Standardein- und -ausgabe. Der Agent startet ihn selbst; ein Netzwerkdienst
läuft nicht.

## Einrichten

Der Befehl hängt von der Installation ab:

| Installation | Befehl |
| --- | --- |
| Flatpak (Entwicklungskanal) | `flatpak run org.gnomelex.Gesetze.Devel mcp` |
| RPM, DEB | `gesetze mcp` |

Claude Code:

```sh
claude mcp add --scope user gesetze -- flatpak run org.gnomelex.Gesetze.Devel mcp
```

Codex:

```sh
codex mcp add gesetze -- flatpak run org.gnomelex.Gesetze.Devel mcp
```

Programme mit JSON-Konfiguration (z. B. Claude Desktop):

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

Dienste, die nur entfernte MCP-Server über HTTP ansprechen (etwa ChatGPT im
Browser), können den lokalen Server nicht nutzen.

Der Server verwendet die Datenbank der Installation, aus der er gestartet
wird. Flatpak und RPM/DEB haben getrennte Datenbestände.

## Werkzeuge

| Bereich | Werkzeuge |
| --- | --- |
| Gesetzestext | `list_laws`, `update_law`, `search_norms`, `get_norm`, `get_outline` |
| Fenster | `open_norm`, `close_norm`, `get_open_norms`, `close_app` |
| Notizen | `list_notes`, `create_note`, `update_note`, `delete_note` |
| Karteikarten | `list_decks`, `list_flashcards`, `create_flashcards`, `update_flashcard`, `delete_flashcard`, `study_deck` |

- Normen werden wie „§ 433 Abs. 1 BGB“, „§ 433 I 1 BGB“ oder „Art. 5 GG“
  zitiert. Eine unbekannte Norm ist ein Fehler; es wird nie ein ähnlicher
  Treffer geliefert.
- `get_norm` nennt den Stand der installierten Fassung. `update_law`
  vergleicht mit der Quelle und spielt eine neuere Fassung ein.
- Notizen hängen am Wortlaut und wandern bei Aktualisierungen mit.
- Selbst angelegte Karten bleiben erhalten, wenn ein Anki-Paket in denselben
  Stapel erneut importiert wird.

Lesen, Notizen und Karteikarten funktionieren auch bei geschlossener
Anwendung. `open_norm` und `study_deck` starten sie bei Bedarf. Ein offenes
Fenster zeigt Änderungen sofort.

Was der Agent liest, auch Notizen und Karteikarten, geht an den Anbieter des
Sprachmodells. Ändernde und löschende Werkzeuge sind als solche
gekennzeichnet; ob vorher gefragt wird, entscheidet das Agentenprogramm.

## Aufbau

- `src/mcp/mod.rs`: JSON-RPC und Protokoll
- `src/mcp/citation.rs`: Auflösung von Normzitaten
- `src/mcp/tools.rs`: Beschreibung und Ausführung der Werkzeuge
- `src/remote.rs`: D-Bus-Schnittstelle `org.gnomelex.Gesetze.Agent1` zum
  laufenden Fenster

Die Fenstersteuerung braucht einen D-Bus-Sitzungsbus und fehlt daher unter
Windows; die übrigen Werkzeuge kommen ohne ihn aus.
