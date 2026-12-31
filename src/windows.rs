// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Einrichtung des gebündelten Windows-Pakets (`build-aux/windows/bundle.sh`).
//!
//! Das Paket bringt GTK, libadwaita, Symbole, Übersetzungen und Schriften
//! mit. Damit es wie unter Linux aussieht, setzt Pango Schrift über
//! Fontconfig und FreeType (statt DirectWrite) mit den mitgelieferten
//! Schriften, und GTK bekommt die Einstellungen eines GNOME-Desktops statt
//! der Windows-Vorgabe Segoe UI.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

/// Schrift der Oberfläche, wie sie GNOME vorgibt.
const INTERFACE_FONT: &str = "Adwaita Sans 11";

/// Fensterknöpfe rechts: Minimieren, Maximieren, Schließen (wie unter
/// Windows üblich, im Adwaita-Stil gezeichnet).
const DECORATION_LAYOUT: &str = "appmenu:minimize,maximize,close";

/// Wurzel des Pakets: `<prefix>\bin\gesetze.exe` → `<prefix>`.
pub fn bundle_prefix() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?;
    let prefix = bin.parent()?;
    prefix
        .join("share")
        .join("gesetze")
        .is_dir()
        .then(|| prefix.to_path_buf())
}

/// Vor jeder GTK- und Pango-Initialisierung aufrufen.
///
/// # Safety
/// Verändert Umgebungsvariablen; nur aufrufen, solange keine weiteren
/// Threads laufen.
pub unsafe fn prepare_environment() {
    let Some(prefix) = bundle_prefix() else {
        return;
    };
    let fonts_conf = prefix.join("etc").join("fonts").join("fonts.conf");
    if fonts_conf.is_file() && std::env::var_os("PANGOCAIRO_BACKEND").is_none() {
        // Fontconfig findet seine Konfiguration relativ zur DLL; die Datei
        // wird trotzdem ausdrücklich genannt, damit eine systemweit gesetzte
        // FONTCONFIG_FILE-Variable das Paket nicht umlenkt.
        set_env("PANGOCAIRO_BACKEND", "fc");
        set_env("FONTCONFIG_FILE", &fonts_conf);
    }
}

/// Setzt eine Umgebungsvariable so, dass auch C-Bibliotheken sie sehen.
///
/// `std::env::set_var` ändert unter Windows nur den Prozessblock
/// (`SetEnvironmentVariableW`); Pango, Fontconfig und libintl lesen aber
/// mit `getenv` die Kopie der C-Laufzeit. `_wputenv_s` aktualisiert beide.
///
/// # Safety
/// Wie `std::env::set_var`: nur ohne weitere laufende Threads aufrufen.
pub unsafe fn set_env(key: &str, value: impl AsRef<OsStr>) {
    extern "C" {
        fn _wputenv_s(name: *const u16, value: *const u16) -> i32;
    }
    let wide = |s: &OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let (name, val) = (wide(OsStr::new(key)), wide(value.as_ref()));
    if _wputenv_s(name.as_ptr(), val.as_ptr()) != 0 {
        log::warn!("Umgebungsvariable {key} konnte nicht gesetzt werden");
    }
    std::env::set_var(key, value);
}

/// GTK-Einstellungen eines GNOME-Desktops übernehmen. Nach `gtk::init`
/// (im `startup` der Anwendung) aufrufen.
pub fn apply_gnome_settings() {
    if bundle_prefix().is_none() {
        return;
    }
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    settings.set_gtk_font_name(Some(INTERFACE_FONT));
    settings.set_gtk_decoration_layout(Some(DECORATION_LAYOUT));
}
