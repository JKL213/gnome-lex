// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Einstellungsdialog (`Adw.PreferencesDialog`): Farbschema, Schriftgröße
//! und Aktualisierungsprüfung, direkt an GSettings gebunden.

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib, pango, CompositeTemplate};

use super::changes::{retention_label, RETENTION_CHOICES};
use crate::settings;

/// Schriftfamilien, die der Reihe nach versucht werden, wenn keine
/// eigene eingestellt ist.
pub const DEFAULT_READING_FONTS: &str =
    "\"Source Serif 4\", \"Source Serif Pro\", \"Libertinus Serif\", \"Noto Serif\", \"Liberation Serif\", \"DejaVu Serif\", serif";

/// Werte des GSettings-Schlüssels `color-scheme` in Reihenfolge des Auswahlfelds.
/// Sprachcodes in der Reihenfolge der Auswahlzeile (Index 0 = System).
const LANGUAGES: [&str; 4] = ["", "de", "en", "ru"];
const COLOR_SCHEMES: [&str; 3] = ["default", "light", "dark"];

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/org/gnomelex/Gesetze/ui/preferences.ui")]
    pub struct LexPreferences {
        #[template_child]
        pub language_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub color_scheme_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub font_size_row: TemplateChild<adw::SpinRow>,
        #[template_child]
        pub font_button: TemplateChild<gtk::FontDialogButton>,
        #[template_child]
        pub font_reset_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub check_updates_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub retention_row: TemplateChild<adw::ComboRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LexPreferences {
        const NAME: &'static str = "LexPreferences";
        type Type = super::LexPreferences;
        type ParentType = adw::PreferencesDialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for LexPreferences {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().bind_settings();
        }
    }

    impl WidgetImpl for LexPreferences {}
    impl AdwDialogImpl for LexPreferences {}
    impl PreferencesDialogImpl for LexPreferences {}
}

glib::wrapper! {
    pub struct LexPreferences(ObjectSubclass<imp::LexPreferences>)
        @extends gtk::Widget, adw::Dialog, adw::PreferencesDialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for LexPreferences {
    fn default() -> Self {
        Self::new()
    }
}

impl LexPreferences {
    pub fn new() -> Self {
        glib::Object::new()
    }

    fn bind_settings(&self) {
        let imp = self.imp();
        let settings = settings::settings();
        if let Some(text) = imp.font_size_row.subtitle() {
            imp.font_size_row.set_subtitle(
                &text
                    .replace(
                        "{zoom_in}",
                        &crate::platform::shortcuts::label("win.zoom-in"),
                    )
                    .replace(
                        "{zoom_out}",
                        &crate::platform::shortcuts::label("win.zoom-out"),
                    ),
            );
        }
        settings
            .bind("font-size", &*imp.font_size_row, "value")
            .build();
        settings
            .bind("check-updates", &*imp.check_updates_row, "active")
            .build();
        // Aufbewahrungsdauer der Änderungen zwischen den Fassungen.
        let labels: Vec<String> = RETENTION_CHOICES
            .iter()
            .map(|days| retention_label(*days))
            .collect();
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        imp.retention_row
            .set_model(Some(&gtk::StringList::new(&label_refs)));
        let days = settings.int("changes-retention-days").max(0) as u32;
        let index = RETENTION_CHOICES
            .iter()
            .position(|d| *d == days)
            .or_else(|| {
                RETENTION_CHOICES
                    .iter()
                    .position(|d| *d == crate::versions::DEFAULT_RETENTION_DAYS)
            })
            .unwrap_or(0);
        imp.retention_row.set_selected(index as u32);
        imp.retention_row.connect_selected_notify(glib::clone!(
            #[strong]
            settings,
            move |row| {
                let Some(days) = RETENTION_CHOICES.get(row.selected() as usize) else {
                    return;
                };
                if settings.int("changes-retention-days") == *days as i32 {
                    return;
                }
                if let Err(err) = settings.set_int("changes-retention-days", *days as i32) {
                    log::warn!("changes-retention-days konnte nicht gespeichert werden: {err}");
                }
            }
        ));
        // Schriftfamilie: Schaltfläche zeigt die Einstellung, Änderung speichert.
        let family = settings.string("reading-font");
        if !family.is_empty() {
            imp.font_button
                .set_font_desc(&pango::FontDescription::from_string(&family));
        }
        imp.font_button.connect_font_desc_notify(glib::clone!(
            #[strong]
            settings,
            move |button| {
                let family = button
                    .font_desc()
                    .and_then(|d| d.family().map(|f| f.to_string()))
                    .unwrap_or_default();
                if let Err(err) = settings.set_string("reading-font", &family) {
                    log::warn!("reading-font konnte nicht gespeichert werden: {err}");
                }
            }
        ));
        imp.font_reset_button.connect_clicked(glib::clone!(
            #[strong]
            settings,
            #[weak(rename_to = button)]
            imp.font_button,
            move |_| {
                settings.reset("reading-font");
                button.set_font_desc(&pango::FontDescription::from_string("Public Sans"));
            }
        ));
        // Sprache: Index 0 = Systemsprache, danach wie `LANGUAGES`.
        let current_lang = settings.string("language");
        let lang_index = LANGUAGES
            .iter()
            .position(|l| *l == current_lang.as_str())
            .unwrap_or(0);
        imp.language_row.set_selected(lang_index as u32);
        imp.language_row.connect_selected_notify(glib::clone!(
            #[strong]
            settings,
            #[weak(rename_to = dialog)]
            self,
            move |row| {
                let value = LANGUAGES
                    .get(row.selected() as usize)
                    .copied()
                    .unwrap_or("");
                if value == settings.string("language").as_str() {
                    return;
                }
                if let Err(err) = settings.set_string("language", value) {
                    log::warn!("language konnte nicht gespeichert werden: {err}");
                    return;
                }
                dialog.add_toast(adw::Toast::new(&gettext(
                    "Die neue Sprache gilt nach dem nächsten Start.",
                )));
            }
        ));
        let current = settings.string("color-scheme");
        let index = COLOR_SCHEMES
            .iter()
            .position(|s| *s == current.as_str())
            .unwrap_or(0);
        imp.color_scheme_row.set_selected(index as u32);
        imp.color_scheme_row.connect_selected_notify(move |row| {
            let value = COLOR_SCHEMES
                .get(row.selected() as usize)
                .copied()
                .unwrap_or("default");
            if let Err(err) = settings.set_string("color-scheme", value) {
                log::warn!("color-scheme konnte nicht gespeichert werden: {err}");
            }
        });
    }
}

/// Setzt die Schriftfamilie des Lesetexts per CSS und folgt der Einstellung.
pub fn apply_reading_font(settings: &gio::Settings) {
    let provider = gtk::CssProvider::new();
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
    let apply = move |settings: &gio::Settings| {
        let family = settings.string("reading-font");
        let stack = if family.is_empty() {
            DEFAULT_READING_FONTS.to_owned()
        } else {
            format!("\"{}\", {DEFAULT_READING_FONTS}", family.replace('"', ""))
        };
        provider.load_from_string(&format!(
            ".norm-text, .norm-text label, .card-text, .diff-text {{ font-family: {stack}; }}"
        ));
    };
    apply(settings);
    settings.connect_changed(Some("reading-font"), move |settings, _| apply(settings));
}

/// Wendet das in GSettings gewählte Farbschema an und folgt Änderungen.
pub fn apply_color_scheme(settings: &gio::Settings) {
    let apply = |settings: &gio::Settings| {
        let scheme = match settings.string("color-scheme").as_str() {
            "light" => adw::ColorScheme::ForceLight,
            "dark" => adw::ColorScheme::ForceDark,
            _ => adw::ColorScheme::Default,
        };
        adw::StyleManager::default().set_color_scheme(scheme);
    };
    apply(settings);
    settings.connect_changed(Some("color-scheme"), move |settings, _| apply(settings));
}
