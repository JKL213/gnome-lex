// SPDX-License-Identifier: LGPL-3.0-or-later

//! Startprüfung für Entwicklungsbuilds mit isolierten CI-Daten.
mod functional;

use gtk::{gio, prelude::*};

use crate::{
    config::{APP_ID, VERSION},
    platform::shortcuts,
    window::LexWindow,
};

// GTK vereinheitlicht ISO_Left_Tab bei der Registrierung zu Umschalt+Tab.
fn normalized(key: &str) -> (gtk::gdk::Key, gtk::gdk::ModifierType) {
    let (key, modifiers) = gtk::accelerator_parse(key).expect("Ungültiges Kürzel");
    if key == gtk::gdk::Key::ISO_Left_Tab {
        (
            gtk::gdk::Key::Tab,
            modifiers | gtk::gdk::ModifierType::SHIFT_MASK,
        )
    } else {
        (key, modifiers)
    }
}

pub async fn run(window: LexWindow) {
    let app = window.application().expect("Hauptfenster ohne Anwendung");
    for &(action, _) in shortcuts::ACTIONS {
        let registered = app.accels_for_action(action);
        for key in shortcuts::accelerators(action) {
            let parsed = normalized(&key);
            assert!(
                registered.iter().any(|k| normalized(k) == parsed),
                "{action}: {key}, registriert: {registered:?}"
            );
        }
    }
    if cfg!(target_os = "macos") {
        // Die nativen Fensterübergänge laufen auf macOS asynchron.
        gtk::glib::timeout_future(std::time::Duration::from_millis(500)).await;
        window.close();
        assert!(app.windows().iter().all(|w| !w.is::<LexWindow>()));
        drop(window);
        gtk::glib::timeout_future(std::time::Duration::from_millis(500)).await;
        app.activate();
        gtk::glib::timeout_future(std::time::Duration::from_millis(500)).await;
        assert!(app
            .windows()
            .iter()
            .any(|w| w.is::<LexWindow>() && w.is_mapped()));
        assert_eq!(
            app.windows().iter().filter(|w| w.is::<LexWindow>()).count(),
            1
        );
    }
    assert!(gio::TlsBackend::default().supports_tls(), "TLS fehlt");
    let current = || {
        app.windows()
            .into_iter()
            .find_map(|w| w.downcast::<LexWindow>().ok())
            .unwrap()
    };
    match std::env::var("GESETZE_BUNDLE_TEST").as_deref() {
        Ok("write") => {
            let settings = crate::settings::settings();
            settings.set_boolean("check-updates", false).unwrap();
            functional::empty(&current()).await;
            functional::seed().await;
            settings.set_string("language", "en").unwrap();
            gio::Settings::sync();
        }
        Ok("read") => {
            assert_eq!(crate::settings::preferred_language().as_deref(), Some("en"));
            assert_eq!(gettextrs::gettext("Einstellungen"), "Preferences");
            functional::verify(&current()).await;
            if std::env::var_os("GESETZE_TLS_TEST_PORT").is_some() {
                check_https().await;
            }
            crate::settings::settings()
                .set_string("language", "ru")
                .unwrap();
            gio::Settings::sync();
            println!("GESETZE_BUNDLE_OK");
        }
        Ok("ru") => {
            assert_eq!(gettextrs::gettext("Einstellungen"), "Параметры");
            crate::settings::settings()
                .set_string("language", "de")
                .unwrap();
            gio::Settings::sync();
        }
        Ok("de") => assert_eq!(gettextrs::gettext("Einstellungen"), "Einstellungen"),
        _ => {}
    }
    println!("GESETZE_READY {APP_ID} {VERSION}");
    app.quit();
}

async fn check_https() {
    use soup::prelude::*;
    crate::platform::prepare_tls().await.unwrap();
    let session = soup::Session::new();
    session.set_timeout(20);
    let port: u16 = std::env::var("GESETZE_TLS_TEST_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let msg = soup::Message::new("GET", &format!("https://127.0.0.1:{port}/")).unwrap();
    let error = session
        .send_future(&msg, gtk::glib::Priority::DEFAULT)
        .await
        .unwrap_err();
    assert!(error.matches(gio::TlsError::BadCertificate), "{error}");
    println!("TLS: nicht vertrauenswürdiges Zertifikat abgelehnt");
    let source = crate::importer::Source::by_slug("by-bayverf").unwrap();
    let law = crate::importer::download(&source.url(), |_, _| {})
        .await
        .unwrap();
    assert!(std::str::from_utf8(&law).unwrap().contains(source.name));
    println!("HTTPS: Landesgesetz geladen");
    if std::env::var("GESETZE_CHECK_BGB").as_deref() == Ok("1") {
        let source = crate::importer::Source::by_slug("bgb").unwrap();
        let archive = crate::importer::download(&source.url(), |_, _| {})
            .await
            .unwrap();
        assert!(archive.starts_with(b"PK"), "Kein ZIP-Archiv");
        println!("HTTPS: BGB-Archiv geladen");
    }
}
