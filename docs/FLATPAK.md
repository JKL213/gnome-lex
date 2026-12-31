# Gesetze über Flatpak installieren

Die [Installationsdatei](https://jkl213.github.io/gnome-lex/gnome-lex.flatpakref)
mit GNOME Software oder einer anderen Flatpak-fähigen Softwareverwaltung öffnen.
Der Entwicklungskanal für x86_64 folgt dem Stand von `main`. Er enthält auch
Änderungen, die noch in keiner stabilen Version erschienen sind.

Alternativ im Terminal installieren und aktualisieren.

```sh
flatpak install --user --from https://jkl213.github.io/gnome-lex/gnome-lex.flatpakref
flatpak update --user org.gnomelex.Gesetze.Devel
```

Wer die Quelle separat hinzufügen möchte, kann die
[Repository-Datei](https://jkl213.github.io/gnome-lex/gnome-lex.flatpakrepo)
verwenden. Die GNOME-Laufzeit kommt von Flathub.

## Bereits installierte Versionen

Mit `flatpak info --user --show-origin org.gnomelex.Gesetze.Devel` die bisherige
Quelle prüfen. Eine alte Einzelinstallation aus einem Bundle wechselt nicht von
selbst zur neuen Quelle. Für den Wechsel bei einer Benutzerinstallation die
Quelle hinzufügen und die App unter derselben ID neu installieren.

```sh
flatpak remote-add --user --if-not-exists gnome-lex https://jkl213.github.io/gnome-lex/gnome-lex.flatpakrepo
flatpak install --user --reinstall gnome-lex org.gnomelex.Gesetze.Devel
```

## MCP-Server für KI-Agenten

Das Flatpak enthält einen lokalen MCP-Server, der über
`flatpak run org.gnomelex.Gesetze.Devel mcp` gestartet wird und die Datenbank
dieser Flatpak-Installation verwendet. Einrichtung und Werkzeuge sind in
[MCP.md](MCP.md) beschrieben.

## Veröffentlichung

Der Flatpak-Workflow übergibt den Build auf `main` an einen getrennten
Veröffentlichungsjob. Dieser signiert die App, verfügbare Übersetzungen,
AppStream und die Repository-Metadaten. GitHub Pages erhält jeweils einen
vollständigen neuen Stand. Die Datei [revision.txt](https://jkl213.github.io/gnome-lex/revision.txt)
enthält den veröffentlichten Quellcommit. Reine Änderungen unter `website/`
lösen keinen Build aus. Bei Bedarf den Workflow auf `main` manuell starten.

Das GitHub-Environment `github-pages` darf nur Deployments von `main` zulassen.
Sein Secret `FLATPAK_GPG_KEY` enthält den Base64-kodierten binären Export des
privaten Signaturschlüssels. Den privaten Schlüssel separat gesichert halten.
Ein Wechsel des Schlüssels erfordert die Migration bestehender Installationen.

Der [öffentliche Schlüssel](../build-aux/flatpak-public.asc) hat den Fingerabdruck
`F0FE 11B0 8654 72C1 49B1 5294 A118 B7A1 4FDB 9D50`.
