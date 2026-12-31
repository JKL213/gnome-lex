// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

// Release-Builds für Windows öffnen kein Konsolenfenster. Standardein- und
// -ausgabe bleiben für `gesetze mcp` nutzbar, wenn der Aufrufer sie umleitet.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![doc = include_str!("../README.md")]

mod application;
mod cards;
mod config;
mod db;
mod hints;
mod importer;
mod mcp;
mod model;
mod platform;
mod refs;
mod remote;
mod settings;
mod startup_test;
mod versions;
mod widgets;
mod window;
#[cfg(windows)]
mod windows;

use gettextrs::{bind_textdomain_codeset, bindtextdomain, setlocale, textdomain, LocaleCategory};
use gtk::prelude::*;
use gtk::{gio, glib};

use crate::application::LexApplication;
use crate::config::{GETTEXT_PACKAGE, RESOURCE_PREFIX};

fn main() -> glib::ExitCode {
    platform::init();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    // „gesetze mcp“: Werkzeugserver für Agenten über stdin/stdout, ohne GTK.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "mcp") {
        return mcp::run();
    }

    // Gewählte Oberflächensprache (Einstellung „language“) vor der
    // Locale-Initialisierung über LANGUAGE setzen; gettext wertet die
    // Variable mit Vorrang vor LC_MESSAGES aus – außer in der Locale „C“.
    // SAFETY: wird vor dem Start weiterer Threads einmalig aufgerufen.
    unsafe {
        #[cfg(windows)]
        windows::prepare_environment();
        let preferred = settings::preferred_language();
        if let Some(lang) = &preferred {
            #[cfg(windows)]
            windows::set_env("LANGUAGE", lang);
            #[cfg(not(windows))]
            std::env::set_var("LANGUAGE", lang);
        }
        setlocale(LocaleCategory::LcAll, "");
        if let Some(lang) = &preferred {
            ensure_messages_locale(lang);
        }
    }
    // GTK darf die bereits gewählte Nachrichtensprache nicht zurücksetzen.
    gtk::disable_setlocale();
    bindtextdomain(GETTEXT_PACKAGE, platform::locale_dir()).expect("bindtextdomain");
    bind_textdomain_codeset(GETTEXT_PACKAGE, "UTF-8").expect("bind_textdomain_codeset");
    textdomain(GETTEXT_PACKAGE).expect("textdomain");

    glib::set_application_name("Gesetze");

    gio::resources_register_include!("gesetze.gresource").expect("GResource laden");

    let app = LexApplication::new();
    app.set_resource_base_path(Some(RESOURCE_PREFIX));
    // Unter macOS bleibt die Anwendung nach dem Schließen des letzten
    // Fensters über das Dock erreichbar. app.quit beendet sie ausdrücklich.
    let _dock = cfg!(target_os = "macos").then(|| app.hold());
    app.run()
}

/// In der Locale „C“ (auch „C.UTF-8“) ignoriert gettext die Variable
/// LANGUAGE. Läuft die App ohne konfigurierte Systemsprache, wird für
/// LC_MESSAGES eine installierte UTF-8-Locale gewählt – bevorzugt eine der
/// gewünschten Sprache –, damit die Übersetzung greift.
///
/// # Safety
/// Nur vor dem Start weiterer Threads aufrufen (setlocale ist nicht threadsicher).
unsafe fn ensure_messages_locale(lang: &str) {
    // Erneut aus der Umgebung setzen liefert den Namen der aktiven Locale.
    let current = setlocale(LocaleCategory::LcMessages, "")
        .map(|c| String::from_utf8_lossy(&c).to_string())
        .unwrap_or_default();
    let is_c = matches!(current.as_str(), "" | "C" | "POSIX" | "C.UTF-8" | "C.utf8");
    if !is_c {
        return;
    }
    let region = match lang {
        "de" => "de_DE",
        "en" => "en_US",
        "ru" => "ru_RU",
        other => other,
    };
    let candidates = [
        format!("{region}.UTF-8"),
        format!("{region}.utf8"),
        "en_US.UTF-8".to_owned(),
        "de_DE.UTF-8".to_owned(),
        "C.UTF-8".to_owned(),
    ];
    for candidate in &candidates {
        if setlocale(LocaleCategory::LcMessages, candidate.as_str()).is_some() {
            log::debug!("LC_MESSAGES auf {candidate} gesetzt (Sprache {lang})");
            return;
        }
    }
    log::warn!("Keine passende Locale für die Sprache {lang} gefunden");
}
