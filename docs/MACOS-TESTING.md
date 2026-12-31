# Gesetze auf einem privaten Mac prüfen

Die automatische Prüfung läuft auf macOS 15 mit Apple Silicon. Für die manuelle Abnahme ist ein echter Mac ab M1 ohne installierte GTK-Entwicklungsumgebung vorgesehen. Ein iPad oder iPhone kann die App nicht ausführen.

## Vorbereitung

1. Ein separates Benutzerkonto oder ausschließlich entbehrliche Testdaten verwenden. Entwicklungsstände können dieselbe lokale Datenbank öffnen. Keine vertraulichen Fälle oder Lernkarten für den Bericht verwenden.
2. Im Pre-Release das ZIP mit der Endung `-macos-arm64.zip` und `SHA256SUMS` herunterladen. Alternativ im erfolgreichen macOS-Lauf unter „Artifacts“ die Datei `Gesetze-macOS-arm64.zip` und die zugehörige `.sha256` herunterladen. GitHub verlangt dafür eine Anmeldung. Alternativ beide unveränderten Dateien direkt von der Projektleitung beziehen. Buildkennung und Datum notieren.
3. Für das Pre-Release im Downloadordner mit `grep 'macos-arm64.zip$' SHA256SUMS | shasum -a 256 -c -` den Eintrag für das Mac-ZIP prüfen. Für das Actions-Artefakt optional `shasum -a 256 -c Gesetze-macOS-arm64.zip.sha256` ausführen. Bei einer Abweichung abbrechen. Die Prüfsumme bestätigt die Übertragung, die Herkunft muss separat feststehen.
4. Das ZIP im Finder entpacken und Gesetze in „Programme“ verschieben. Weder Homebrew noch Rust oder GTK installieren. Die App ist ad hoc signiert und nicht notarisiert. Beim ersten Start kann macOS eine Warnung zeigen. Den genauen Wortlaut notieren. Nur bei eindeutig geprüfter Herkunft die Freigabe für diese einzelne App in „Datenschutz & Sicherheit“ verwenden. Keine globalen Sicherheitseinstellungen ändern.

## Prüfliste

Für jeden Punkt **bestanden**, **Fehler** oder **nicht geprüft** festhalten.

- [ ] **Erststart** – Aus dem Finder starten. Fenster, Dock-Symbol und Beschriftungen sind sichtbar. Die Version im Infodialog stimmt mit dem getesteten Build überein.
- [ ] **Gesetze** – BGB herunterladen und § 1 öffnen. Über ⌘K „Volljährigkeit“ suchen. ⌘Eingabe öffnet den Treffer rechts. ⌘Klick auf einen Normverweis prüfen. Bei einem Netzwerkfehler dieselbe Quelle im Browser auf Erreichbarkeit prüfen.
- [ ] **Bedienung** – Mit ⌘T einen Tab öffnen, mit Ctrl+Tab wechseln und mit ⌘W schließen. ⌘D und ⌘⇧D für Favoriten und geteilte Ansicht prüfen. Mit ⌥3 zum Fassungsvergleich wechseln. Mit dem Trackpad scrollen, Text auswählen und mit ⌘C kopieren.
- [ ] **Darstellung** – Fenster verkleinern, maximieren und Vollbild prüfen. Hell- und Dunkelmodus, Retina-Schärfe, Icons und Schriftzoom mit ⌘Plus, ⌘Minus und ⌘0 beurteilen.
- [ ] **Speichern** – Testnotiz und Markierung anlegen, mit ⌘Komma die Sprache ändern. Fenster schließen und über das Dock wieder öffnen. Mit ⌘Q beenden, neu starten und Sprache, Favorit, Notiz und Markierung prüfen.
- [ ] **Karten** – Ein eigenes kleines Anki-Paket über die Dateiauswahl importieren, Karte umdrehen und bewerten. Nach einem Neustart Stapel und Lernfortschritt prüfen.
- [ ] **Offline** – Ohne Netz ein bereits geladenes Gesetz öffnen. Beim Download muss eine verständliche Fehlermeldung erscheinen. Danach die Verbindung wiederherstellen.
- [ ] **Update** – Falls ein älterer Testbuild vorliegt, dessen App nach dem Beenden durch den neuen Build ersetzen. Daten und Einstellungen müssen erhalten bleiben. Versionswechsel dokumentieren.

## Bericht zum Kopieren

```text
Buildkennung und Datum
Mac-Modell, Chip und macOS-Version
Vorheriger Build / Erstinstallation
Homebrew bzw. GTK bereits installiert?
Erste Gatekeeper-Meldung und Ergebnis
Bestandene Punkte
Nicht geprüfte Punkte
Fehler mit Schritten, Erwartung und tatsächlichem Ergebnis
Abnahme möglich? Ja / Nein / noch offen
```

Screenshots vor der Weitergabe auf persönliche Daten prüfen. Keine Datenbanken, Kartenpakete oder privaten Notizen anhängen.

## Automatische Prüfung

Der zweite Mac-Runner entpackt das ZIP in einen temporären Pfad und prüft Signatur, Architektur und Bibliotheksverweise. Vier Starts mit derselben isolierten Datenablage prüfen Import, Suche, Notiz, Karten, Darstellung, Sprachen und HTTPS. Unter Linux lässt sich der lokale Funktionsteil nach `build-aux/sdk-cargo.sh build` mit `python3 -B build-aux/qa/linux.py` in einer grafischen Sitzung ausführen.

Die GTK-Aufnahmen zeigen App-Inhalte. Dock, Systemdialoge, Trackpad und die tatsächliche Retina-Darstellung erfordern die manuelle Prüfung. Fehlende Aufnahmen werden separat gemeldet. Die manuelle Abnahme bleibt bis zum Eingang eines Testberichts offen.

### BGB-Archiv und Liveabruf

Die Archivprüfung verwendet das unveränderte [XML-ZIP des Bundesdienstes](https://www.gesetze-im-internet.de/bgb/xml.zip) vom 2. Dezember 2026 in `build-aux/qa/bgb-20261202.zip`. Die Prüfsumme ist in `fixtures.py` hinterlegt. Das Archiv dient ausschließlich dem Integrationstest. Es wird weder im App-Bundle ausgeliefert noch bei einem fehlgeschlagenen Benutzerdownload eingespielt.

Der Test entpackt das Archiv, importiert es in eine eigene temporäre Datenbank und prüft Dokumentkennung, Umfang und die §§ 1, 433 und 2385. Der Mac-Runner protokolliert die Zeiten für DNS, TCP und TLS separat. Bei fehlender Verbindung vor dem TLS-Handshake wird der Liveabruf im Laufbericht als übersprungen ausgewiesen. Zertifikatsfehler und fehlgeschlagene Importe lassen den Test fehlschlagen.

Unter Linux prüft `python3 -B build-aux/qa/linux.py --live-bgb` zusätzlich den echten Download mit dem regulären Importer. Für diesen Aufruf ist Netzwerkzugriff erforderlich. Der manuelle Download auf einem privaten Mac bleibt ein eigener Prüfpunkt.
