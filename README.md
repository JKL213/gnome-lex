<img width="1280" height="640" alt="github-social-preview_2" src="https://raw.githubusercontent.com/JKL213/gnome-lex/refs/heads/main/docs/banner.png" />


# gnome-lex

[![Flatpak – Entwicklungsversion installieren](docs/flatpak-install.svg)](https://jkl213.github.io/gnome-lex/gnome-lex.flatpakref)

gnome-lex ist eine mit dem GTK-Toolkit für GNOME-Desktopumgebungen zusammengestellte App zum Lesen deutscher Gesetze. 
Sie befindet sich in reger Entwicklung und ist seit August 2026 in einer äußerst frühen ausführbaren Version. (Für die drei deutschen Juristen die tatsächlich mal mit GNOME arbeiten).

Als Besonderheit fügt sich gnome-lex nahtlos in bestehende GNOME-Desktops ein und erreicht somit einen schönen Look & Feel ohne nervigen Electron-/Browser-Overhead. Die Gesetzestexte werden in XML-Form von gesetze-im-internet.de bezogen.

gnome-lex entstand aus meinem Bedarf heraus, eine GNOME-native App für Gesetzestexte im Repetitorium zu haben, und ist stark auf meine eigenen Bedürfnisse adaptiert. PRs, falls jemals welche kommen sollten, nehme ich aber natürlich immer gerne an. 

gnome-lex ist [freie](https://www.gnu.org/philosophy/free-sw) Software, und folgt den Prinzipien des [Debian-Projekts](https://www.debian.org/intro/philosophy) für freie Software. Es ist juristisch unter der GNU LGPL v3 lizensiert und kann von jedermann bearbeitet und verändert werden. 



## Bauen
WARNUNG! gnome-lex wurde von AI-Agents mitentwickelt. Den größten Teil des Adwaita/GTK-Displaystacks habe ich jedoch selbst implementiert. Da sich die Meinungen bei AI-Code spalten, sei es jedem selbst überlassen, wie er dieses Projekt verwenden möchte. Es werden jedoch keine ungetesteten Builds publiziert. Jede Zeile Code wird von mir entweder selbst geschrieben oder selbst geprüft. 

Im Umkehrschluss ist es natürlich erlaubt, eigene PRs mit KI zu generieren oder zu beschreiben, das ist mir im Rahmen dieses Projektes egal. 


### Installation (Flatpak)

Die signierte Entwicklungsversion für `x86_64` folgt `main` und lässt sich über die [Installationsdatei](https://jkl213.github.io/gnome-lex/gnome-lex.flatpakref) in GNOME Software öffnen oder direkt im Terminal installieren (die GNOME-Laufzeit kommt von Flathub):

```sh
flatpak install --user --from https://jkl213.github.io/gnome-lex/gnome-lex.flatpakref
flatpak update --user org.gnomelex.Gesetze.Devel
```

Zusätzlich werden bei Versionstags (`v*`) fertige `.flatpak`-Bundles als GitHub-Pre-Releases bereitgestellt. Hinweise zur Repository-Einbindung und zum Wechsel von älteren Bundle-Installationen stehen in [docs/FLATPAK.md](docs/FLATPAK.md).

### Selbst bauen

Flatpak lokal aus dem Quellcode bauen:

```sh
flatpak remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install flathub org.gnome.Platform//51 org.gnome.Sdk//51 \
  org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak-builder --user --install --force-clean _flatpak build-aux/org.gnomelex.Gesetze.Devel.json
flatpak run org.gnomelex.Gesetze.Devel
```

Nur Cargo (Entwicklung):

```sh
cargo build
cargo run
```

Liefert das Host-System noch keine ausreichend neue GLib/GTK-Version (z. B. Fedora 43 mit GLib 2.86), laufen Cargo-Befehle in der GNOME-SDK-Sandbox:

```sh
build-aux/sdk-cargo.sh build
build-aux/sdk-cargo.sh test
```

Mit Meson (Installation, Übersetzungen, Tests):

```sh
meson setup _build -Dprofile=development
meson compile -C _build
meson test -C _build
meson install -C _build
```

Voraussetzungen (nativ): Rust ≥ 1.92, GLib ≥ 2.88, GTK ≥ 4.22, libadwaita ≥ 1.9,
libsoup ≥ 3.6, blueprint-compiler 0.20, Meson ≥ 1.0, Gettext. Einrichtung unter
Fedora KDE: siehe [docs/SETUP-FEDORA-KDE.md](docs/SETUP-FEDORA-KDE.md).

### Windows

Für Windows gibt es ein eigenständiges Paket: ein Ordner mit `bin\gesetze.exe`, allen DLLs (GTK, libadwaita, libsoup …), Symbolen, Übersetzungen und den Schriften, die auch unter GNOME verwendet werden. Auf dem Zielrechner muss nichts installiert sein, und die App sieht aus wie unter Linux. Der Ordner kann direkt weitergegeben oder in einen Installer gepackt werden. Bei Versionstags liegt er als ZIP im Pre-Release.

Windows-Builds entstehen ausschließlich auf GitHub im Workflow `Pakete` (Job `windows`, MSYS2 UCRT64): Er baut das Paket, führt die Tests unter Windows aus, prüft den Start der gebündelten EXE und stellt das ZIP als Artefakt `gesetze-windows` bereit. Einen Build für einen beliebigen Branch startet **Actions → Pakete → Run workflow**. Details zum Paketaufbau, zum Aussehen und zum Installer: [docs/WINDOWS.md](docs/WINDOWS.md).
