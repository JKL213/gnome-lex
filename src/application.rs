// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! `AdwApplication`-Subklasse: Aktionen, Tastenkürzel, Dialoge.

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};
use serde_json::Value;

use crate::config::{APP_ID, VERSION};
use crate::remote::Request;
use crate::widgets::{
    preferences::{apply_color_scheme, apply_reading_font},
    LexPreferences,
};
use crate::window::LexWindow;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LexApplication {
        startup_test_started: std::cell::Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LexApplication {
        const NAME: &'static str = "LexApplication";
        type Type = super::LexApplication;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for LexApplication {}

    impl ApplicationImpl for LexApplication {
        fn dbus_register(
            &self,
            connection: &gio::DBusConnection,
            object_path: &str,
        ) -> Result<(), glib::Error> {
            self.parent_dbus_register(connection, object_path)?;
            crate::remote::export(&self.obj(), connection, object_path)
        }

        fn activate(&self) {
            let app = self.obj();
            if let Some(window) = app
                .active_window()
                .or_else(|| app.windows().into_iter().find(|win| win.is::<LexWindow>()))
            {
                window.present();
                return;
            }
            let test = crate::config::is_development()
                && std::env::var("GESETZE_STARTUP_TEST").as_deref() == Ok("1");
            if test && std::env::var_os("GESETZE_TEST_HOME").is_some() {
                gtk::Settings::default()
                    .unwrap()
                    .set_gtk_enable_animations(false);
            }
            let window = LexWindow::new(&*app);
            // Der CI-Starttest wartet auf die erste Aktualisierung des Fensters.
            if test && !self.startup_test_started.replace(true) {
                window.add_tick_callback(|window, _| {
                    if window.is_mapped() {
                        let window = window.clone();
                        glib::idle_add_local_once(move || {
                            let app = window.application().expect("Hauptfenster ohne Anwendung");
                            let check = glib::spawn_future_local(crate::startup_test::run(window));
                            glib::spawn_future_local(async move {
                                if let Err(err) = check.await {
                                    eprintln!("Startprüfung fehlgeschlagen: {err}");
                                    app.quit();
                                }
                            });
                        });
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }
            window.present();
        }

        fn startup(&self) {
            self.parent_startup();
            #[cfg(windows)]
            crate::windows::apply_gnome_settings();
            let app = self.obj();
            app.setup_actions();
            app.setup_accels();
            app.load_css();
            let settings = crate::settings::settings();
            apply_color_scheme(&settings);
            apply_reading_font(&settings);
        }
    }

    impl GtkApplicationImpl for LexApplication {}
    impl AdwApplicationImpl for LexApplication {}
}

glib::wrapper! {
    pub struct LexApplication(ObjectSubclass<imp::LexApplication>)
        @extends gio::Application, gtk::Application, adw::Application,
        @implements gio::ActionGroup, gio::ActionMap;
}

impl Default for LexApplication {
    fn default() -> Self {
        Self::new()
    }
}

impl LexApplication {
    pub fn new() -> Self {
        glib::Object::builder()
            .property("application-id", APP_ID)
            .property("flags", gio::ApplicationFlags::HANDLES_OPEN)
            .build()
    }

    /// Führt eine Anfrage des MCP-Servers aus (siehe [`crate::remote`]). Nur
    /// das Öffnen legt bei Bedarf ein Fenster an.
    pub async fn handle_remote(&self, request: Request) -> Result<Value, String> {
        let opens = matches!(request, Request::Open { .. } | Request::Study { .. });
        if opens && self.active_window().is_none() {
            self.activate();
        }
        match self.active_window().and_downcast::<LexWindow>() {
            Some(window) => window.handle_remote(request).await,
            None => Ok(serde_json::json!({ "running": false })),
        }
    }

    fn setup_actions(&self) {
        // Beim Beenden über die Aktion die Tabs sichern (kein close-request).
        let quit = gio::ActionEntry::builder("quit")
            .activate(|app: &Self, _, _| {
                for window in app.windows() {
                    if let Some(window) = window.downcast_ref::<LexWindow>() {
                        window.save_state_before_quit();
                    }
                }
                app.quit()
            })
            .build();
        let about = gio::ActionEntry::builder("about")
            .activate(|app: &Self, _, _| app.show_about())
            .build();
        let preferences = gio::ActionEntry::builder("preferences")
            .activate(|app: &Self, _, _| {
                LexPreferences::new().present(app.active_window().as_ref());
            })
            .build();
        let shortcuts = gio::ActionEntry::builder("shortcuts")
            .activate(|app: &Self, _, _| app.show_shortcuts())
            .build();
        // Norm im aktiven Fenster anzeigen (Parameter: Bezeichnung wie „§ 433“).
        let show_norm = gio::ActionEntry::builder("show-norm")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|app: &Self, _, param| {
                let Some(enbez) = param.and_then(|p| p.get::<String>()) else {
                    return;
                };
                if let Some(window) = app.active_window().and_downcast::<LexWindow>() {
                    window.show_norm_by_enbez(&enbez);
                }
            })
            .build();
        // Fensteraktion im aktiven Fenster auslösen („download bgb“,
        // „new-tab“); ein Wort nach dem Namen wird als String-Parameter
        // übergeben. Nur für Tests per D-Bus, da GTK das Fensterobjekt
        // derzeit nicht exportiert.
        let window_action = gio::ActionEntry::builder("window-action")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|app: &Self, _, param| {
                let Some(spec) = param.and_then(|p| p.get::<String>()) else {
                    return;
                };
                let (name, arg) = match spec.split_once(' ') {
                    Some((n, a)) => (n.to_owned(), Some(a.trim().to_variant())),
                    None => (spec.clone(), None),
                };
                if let Some(window) = app.active_window().and_downcast::<LexWindow>() {
                    ActionGroupExt::activate_action(&window, &name, arg.as_ref());
                }
            })
            .build();
        self.add_action_entries([
            quit,
            about,
            preferences,
            shortcuts,
            show_norm,
            window_action,
        ]);
    }

    fn setup_accels(&self) {
        for &(name, _) in crate::platform::shortcuts::ACTIONS {
            let keys = crate::platform::shortcuts::accelerators(name);
            self.set_accels_for_action(name, &keys.iter().map(String::as_str).collect::<Vec<_>>());
        }
    }

    fn load_css(&self) {
        let provider = gtk::CssProvider::new();
        provider.load_from_resource("/org/gnomelex/Gesetze/style.css");
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    }

    /// Übersicht der Tastenkürzel (`Adw.ShortcutsDialog`).
    fn show_shortcuts(&self) {
        let dialog = adw::ShortcutsDialog::new();
        let sections: [(&str, &[(&str, &str)]); 6] = [
            (
                &gettext("Navigation"),
                &[
                    (&gettext("Springen (Sprungleiste)"), "win.quick-search"),
                    (&gettext("Vorherige Norm"), "win.prev-norm"),
                    (&gettext("Nächste Norm"), "win.next-norm"),
                    (
                        &gettext("Favorit setzen oder entfernen"),
                        "win.toggle-favorite",
                    ),
                ],
            ),
            (
                &gettext("Ansicht"),
                &[
                    (&gettext("Geteilte Ansicht"), "win.split"),
                    (
                        &gettext("Zwischen den Ansichten wechseln"),
                        "win.switch-pane",
                    ),
                    (&gettext("Neuer Tab"), "win.new-tab"),
                    (&gettext("Tab schließen"), "win.close-tab"),
                    (&gettext("Nächster / vorheriger Tab"), "win.next-tab"),
                    (&gettext("Tab-Übersicht"), "win.tab-overview"),
                ],
            ),
            (
                &gettext("Karteikarten"),
                &[
                    (&gettext("Karte umdrehen"), "space"),
                    (&gettext("Gewusst (ein Fach weiter)"), "Right 2"),
                    (&gettext("Nicht gewusst (zurück in Fach 1)"), "Left 1"),
                    (
                        &gettext("Beim Durchblättern: nächste / vorherige Karte"),
                        "Right Left",
                    ),
                ],
            ),
            (
                &gettext("Änderungen"),
                &[
                    (&gettext("Nächste geänderte Norm"), "j"),
                    (&gettext("Vorherige geänderte Norm"), "k"),
                ],
            ),
            (
                &gettext("Schrift"),
                &[
                    (&gettext("Vergrößern"), "win.zoom-in"),
                    (&gettext("Verkleinern"), "win.zoom-out"),
                    (&gettext("Zurücksetzen"), "win.zoom-reset"),
                ],
            ),
            (
                &gettext("Allgemein"),
                &[
                    (&gettext("Modus Gesetze"), "win.mode::laws"),
                    (&gettext("Modus Karteikarten"), "win.mode::cards"),
                    (&gettext("Modus Änderungen"), "win.mode::changes"),
                    (&gettext("Einstellungen"), "app.preferences"),
                    (&gettext("Tastenkürzel"), "app.shortcuts"),
                    (&gettext("Beenden"), "app.quit"),
                ],
            ),
        ];
        for (title, items) in sections {
            let section = adw::ShortcutsSection::new(Some(title));
            for (name, accel) in items {
                section.add(adw::ShortcutsItem::new(
                    name,
                    &crate::platform::shortcuts::overview(accel),
                ));
            }
            dialog.add(section);
        }
        dialog.present(self.active_window().as_ref());
    }

    fn show_about(&self) {
        let dialog = adw::AboutDialog::builder()
            .application_name(gettext("Gesetze"))
            .application_icon(APP_ID)
            .developer_name("Gnome Lex")
            .version(VERSION)
            .license_type(gtk::License::Lgpl30)
            .comments(gettext(
                "Deutsche Bundesgesetze lesen und annotieren. Datenquelle: gesetze-im-internet.de",
            ))
            .website("https://github.com/gnome-lex/gnome-lex")
            .issue_url("https://github.com/gnome-lex/gnome-lex/issues")
            .build();
        dialog.present(self.active_window().as_ref());
    }
}
