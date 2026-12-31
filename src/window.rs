// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Hauptfenster: Erststart mit Download-Angebot, Fortschrittsanzeige während
//! des Imports, Prüfung auf neue Gesetzesfassungen, Gliederung (Seitenleiste
//! mit Gesetzesauswahl), die Leseansicht mit optionaler Teilung und die
//! Sprungleiste in der Kopfleiste. Die Modusleiste am linken Rand wechselt
//! zwischen den Gesetzen und den Karteikarten.

use std::cell::{Cell, OnceCell, RefCell};

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, gio, glib, CompositeTemplate};
use serde_json::{json, Value};

use crate::db::Database;
use crate::importer::SOURCES;
use crate::importer::{self, ImportError, ImportReport, Progress, UpdateCheck};
use crate::model::{Annotation, AnnotationKind, LawInfo, NormInfo, UnitInfo};
use crate::refs::{JumpTarget, LawRef, NormRef};
use crate::remote::{OpenIn, Request};
use crate::settings;
use crate::widgets::download_center::PendingUpdate;
use crate::widgets::{
    norm_view::AnnotationEvent, reader::PaneInfo, LexChanges, LexDownloadCenter, LexFlashcards,
    LexJumpBar, LexOutlineRow, LexReader, Outline, ReaderState, TabsState,
};

/// Mindestabstand zwischen zwei automatischen Aktualisierungsprüfungen.
const UPDATE_CHECK_INTERVAL_HOURS: i64 = 24;
/// Höchstzahl der Einträge im Verlauf.
const HISTORY_LIMIT: usize = 60;

/// Ergebnis von „Alle aktualisieren“: Statt eines Toasts je Gesetz gibt es
/// am Ende eine Sammelmeldung.
#[derive(Debug, Default)]
pub struct UpdateBatch {
    /// Kürzel der erfolgreich eingespielten Gesetze.
    pub updated: Vec<String>,
    /// Kürzel der fehlgeschlagenen Gesetze und der erste Fehler.
    pub failed: Vec<String>,
    pub first_error: Option<String>,
    pub reanchored: crate::db::ReanchorReport,
}

/// Ein Eintrag im Verlauf der gelesenen Normen.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HistoryEntry {
    pub law: String,
    pub abbrev: String,
    pub norm: String,
    #[serde(default)]
    pub title: String,
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/org/gnomelex/Gesetze/ui/window.ui")]
    pub struct LexWindow {
        #[template_child]
        pub breakpoint: TemplateChild<adw::Breakpoint>,
        #[template_child]
        pub toast_overlay: TemplateChild<adw::ToastOverlay>,
        /// Abschnitt des Hauptmenüs mit Prüfung und Download-Center.
        #[template_child]
        pub updates_section: TemplateChild<gio::Menu>,
        /// Modus: „laws“ (Gesetze), „cards“ (Karteikarten) oder „changes“
        /// (Fassungsvergleich).
        #[template_child]
        pub mode_stack: TemplateChild<adw::ViewStack>,
        #[template_child]
        pub flashcards: TemplateChild<LexFlashcards>,
        #[template_child]
        pub changes: TemplateChild<LexChanges>,
        #[template_child]
        pub cards_badge: TemplateChild<gtk::Label>,
        #[template_child]
        pub stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub empty_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub download_buttons: TemplateChild<gtk::Box>,
        #[template_child]
        pub busy_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub split_view: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub law_dropdown: TemplateChild<gtk::DropDown>,
        #[template_child]
        pub outline_view: TemplateChild<gtk::ListView>,
        #[template_child]
        pub sidebar_stack: TemplateChild<adw::ViewStack>,
        #[template_child]
        pub favorites_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub favorite_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub content_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub jump_bar: TemplateChild<LexJumpBar>,
        #[template_child]
        pub tab_view: TemplateChild<adw::TabView>,
        #[template_child]
        pub tab_overview: TemplateChild<adw::TabOverview>,
        #[template_child]
        pub split_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub tab_button: TemplateChild<adw::TabButton>,
        #[template_child]
        pub new_tab_button: TemplateChild<gtk::Button>,
        /// Zuletzt ausgewählter Tab (wird beim Wechsel in den Hintergrund gestellt).
        pub last_reader: RefCell<Option<LexReader>>,
        #[template_child]
        pub history_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub history_popover: TemplateChild<gtk::Popover>,
        #[template_child]
        pub history_list: TemplateChild<gtk::ListBox>,
        pub settings: OnceCell<gio::Settings>,
        pub outline: OnceCell<Outline>,
        /// Läuft gerade ein Download, Import oder eine Prüfung?
        pub busy: Cell<bool>,
        /// Alle installierten Gesetze (Reihenfolge wie im Auswahlfeld).
        pub laws: RefCell<Vec<LawInfo>>,
        /// Gesetz, dessen Gliederung gezeigt wird (Slug), und seine ID.
        pub outline_slug: RefCell<String>,
        pub outline_law: Cell<i64>,
        /// Norm, die nach dem nächsten Laden der Gliederung markiert wird.
        pub pending_reveal: Cell<Option<i64>>,
        /// Schmale Darstellung (Seitenleiste eingeklappt, Teilung untereinander).
        pub narrow: Cell<bool>,
        /// Unterdrückt die Reaktion auf programmatische Auswahl im Dropdown.
        pub syncing_dropdown: Cell<bool>,
        /// Laufende Nummer der Gliederungsanfragen gegen veraltete Antworten.
        pub outline_serial: Cell<u64>,
        /// Favoriten (Lesezeichen auf Normen) aus der Datenbank.
        pub favorites: RefCell<Vec<Annotation>>,
        /// Installierte Gesetze mit neuer Fassung auf dem Server (persistiert
        /// in GSettings `pending-updates`).
        pub pending_updates: RefCell<Vec<PendingUpdate>>,
        /// Die eine Sammelmeldung über neue Fassungen (wird ersetzt statt
        /// gestapelt).
        pub update_toast: RefCell<Option<adw::Toast>>,
        /// Noch einzuspielende Gesetze bei „Alle aktualisieren“.
        pub update_queue: RefCell<Vec<String>>,
        pub update_batch: RefCell<Option<UpdateBatch>>,
        /// Geöffnetes Download-Center, um es nach Importen zu aktualisieren.
        pub download_center: RefCell<Option<glib::WeakRef<LexDownloadCenter>>>,
        /// Gesetze und Tabs sind nach dem Start gelesen (für [`Request`]).
        pub loaded: Cell<bool>,
        /// Seit dem Start wurde mindestens eine Norm angezeigt.
        pub restored: Cell<bool>,
        /// Verlauf der gelesenen Normen, neueste zuletzt.
        pub history: RefCell<Vec<HistoryEntry>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LexWindow {
        const NAME: &'static str = "LexWindow";
        type Type = super::LexWindow;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            LexReader::ensure_type();
            LexOutlineRow::ensure_type();
            LexJumpBar::ensure_type();
            LexFlashcards::ensure_type();
            LexChanges::ensure_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for LexWindow {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            let settings = settings::settings();
            settings
                .bind("window-width", &*obj, "default-width")
                .build();
            settings
                .bind("window-height", &*obj, "default-height")
                .build();
            settings
                .bind("window-maximized", &*obj, "maximized")
                .build();
            self.settings.set(settings).ok();
            if crate::config::is_development() {
                obj.add_css_class("devel");
            }
            self.busy_page
                .set_paintable(Some(&adw::SpinnerPaintable::new(Some(&*self.busy_page))));
            obj.setup_download_buttons();
            obj.setup_outline();
            for button in [
                self.favorite_button.upcast_ref::<gtk::Widget>(),
                self.split_button.upcast_ref(),
                self.tab_button.upcast_ref(),
                self.new_tab_button.upcast_ref(),
            ] {
                let action = button
                    .dynamic_cast_ref::<gtk::Actionable>()
                    .unwrap()
                    .action_name()
                    .unwrap();
                if let Some(text) = button.tooltip_text() {
                    button.set_tooltip_text(Some(
                        &text.replace("{shortcut}", &crate::platform::shortcuts::label(&action)),
                    ));
                }
            }
            obj.setup_tabs();
            obj.setup_font_size();
            obj.setup_breakpoint();
            obj.setup_actions();
            obj.setup_slash_shortcut();
            obj.setup_jump_bar();
            obj.setup_favorites();
            obj.setup_history();
            obj.setup_modes();
            obj.load_state();
        }
    }

    impl WidgetImpl for LexWindow {}

    impl WindowImpl for LexWindow {
        fn close_request(&self) -> glib::Propagation {
            self.obj().save_state_before_quit();
            self.parent_close_request()
        }
    }

    impl ApplicationWindowImpl for LexWindow {}
    impl AdwApplicationWindowImpl for LexWindow {}
}

glib::wrapper! {
    pub struct LexWindow(ObjectSubclass<imp::LexWindow>)
        @extends gtk::Widget, gtk::Window, gtk::ApplicationWindow, adw::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
                    gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl LexWindow {
    pub fn new(app: &impl IsA<gtk::Application>) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    pub fn settings(&self) -> &gio::Settings {
        self.imp().settings.get().expect("settings")
    }

    // ------------------------------------------------------------------
    // Aktionen und Zustand
    // ------------------------------------------------------------------

    fn setup_actions(&self) {
        let download = gio::ActionEntry::builder("download")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(slug) = param.and_then(|p| p.get::<String>()) {
                    win.start_download(&slug);
                }
            })
            .build();
        let check = gio::ActionEntry::builder("check-updates")
            .activate(|win: &Self, _, _| win.start_update_check(true))
            .build();
        let prev = gio::ActionEntry::builder("prev-norm")
            .activate(|win: &Self, _, _| win.show_neighbor(-1))
            .build();
        let next = gio::ActionEntry::builder("next-norm")
            .activate(|win: &Self, _, _| win.show_neighbor(1))
            .build();
        let zoom_in = gio::ActionEntry::builder("zoom-in")
            .activate(|win: &Self, _, _| win.change_font_size(1))
            .build();
        let zoom_out = gio::ActionEntry::builder("zoom-out")
            .activate(|win: &Self, _, _| win.change_font_size(-1))
            .build();
        let zoom_reset = gio::ActionEntry::builder("zoom-reset")
            .activate(|win: &Self, _, _| win.reset_font_size())
            .build();
        // Norm über ihre Bezeichnung („§ 433“) in der aktiven Ansicht anzeigen.
        let show = gio::ActionEntry::builder("show-norm")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(enbez) = param.and_then(|p| p.get::<String>()) {
                    win.show_norm_by_enbez(&enbez);
                }
            })
            .build();
        let split = gio::ActionEntry::builder("split")
            .state(false.to_variant())
            .activate(|win: &Self, action, _| {
                let reader = win.reader();
                reader.toggle_split();
                action.set_state(&reader.split().to_variant());
            })
            .build();
        let switch_pane = gio::ActionEntry::builder("switch-pane")
            .activate(|win: &Self, _, _| win.reader().switch_pane())
            .build();
        let open_other = gio::ActionEntry::builder("open-in-other-pane")
            .parameter_type(Some(&i64::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(id) = param.and_then(|p| p.get::<i64>()) {
                    win.reader().show_in_other_pane(id);
                }
            })
            .build();
        let quick = gio::ActionEntry::builder("quick-search")
            .activate(|win: &Self, _, _| win.open_quick_search())
            .build();
        let new_tab = gio::ActionEntry::builder("new-tab")
            .activate(|win: &Self, _, _| {
                let current = win.reader().active_norm_id();
                let reader = win.new_tab();
                match current {
                    Some(id) => reader.show_norm(id),
                    None => win.open_first_norm(),
                }
            })
            .build();
        let close_tab = gio::ActionEntry::builder("close-tab")
            .activate(|win: &Self, _, _| win.close_current_tab())
            .build();
        let next_tab = gio::ActionEntry::builder("next-tab")
            .activate(|win: &Self, _, _| {
                let view = &win.imp().tab_view;
                if !view.select_next_page() && view.n_pages() > 0 {
                    view.set_selected_page(&view.nth_page(0));
                }
            })
            .build();
        let prev_tab = gio::ActionEntry::builder("prev-tab")
            .activate(|win: &Self, _, _| {
                let view = &win.imp().tab_view;
                if !view.select_previous_page() {
                    let n = view.n_pages();
                    if n > 0 {
                        view.set_selected_page(&view.nth_page(n - 1));
                    }
                }
            })
            .build();
        let overview = gio::ActionEntry::builder("tab-overview")
            .activate(|win: &Self, _, _| {
                let overview = &win.imp().tab_overview;
                overview.set_open(!overview.is_open());
            })
            .build();
        let open_tab = gio::ActionEntry::builder("open-in-new-tab")
            .parameter_type(Some(&i64::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(id) = param.and_then(|p| p.get::<i64>()) {
                    win.new_tab().show_norm(id);
                }
            })
            .build();
        // Nur für Tests: Seite der Seitenleiste („outline“/„favorites“).
        let sidebar_page = gio::ActionEntry::builder("sidebar-page")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(name) = param.and_then(|p| p.get::<String>()) {
                    win.imp().sidebar_stack.set_visible_child_name(&name);
                }
            })
            .build();
        // Nur für Tests: aktive Ansicht scrollen („1“ = Ende, „-1“ = vorherige Norm).
        let scroll = gio::ActionEntry::builder("scroll")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                let fraction = param
                    .and_then(|p| p.get::<String>())
                    .and_then(|s| s.trim().parse::<f64>().ok());
                if let Some(fraction) = fraction {
                    win.reader().scroll_active(fraction);
                }
            })
            .build();
        let view_test = gio::ActionEntry::builder("view-test")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(cmd) = param.and_then(|p| p.get::<String>()) {
                    win.reader().test_command(&cmd);
                }
            })
            .build();
        let close_window = gio::ActionEntry::builder("close-window")
            .activate(|win: &Self, _, _| win.close())
            .build();
        let popup_history = gio::ActionEntry::builder("popup-history")
            .activate(|win: &Self, _, _| win.imp().history_button.popup())
            .build();
        let center = gio::ActionEntry::builder("download-center")
            .activate(|win: &Self, _, _| win.open_download_center())
            .build();
        let update_all = gio::ActionEntry::builder("update-all")
            .activate(|win: &Self, _, _| win.update_all())
            .build();
        let favorite = gio::ActionEntry::builder("toggle-favorite")
            .state(false.to_variant())
            .activate(|win: &Self, _, _| win.toggle_favorite())
            .build();
        let clear_history = gio::ActionEntry::builder("clear-history")
            .activate(|win: &Self, _, _| win.clear_history())
            .build();
        // Modus der Anwendung: „laws“, „cards“ oder „changes“ (Modusleiste,
        // Alt+1 bis Alt+3).
        let mode = gio::ActionEntry::builder("mode")
            .parameter_type(Some(&String::static_variant_type()))
            .state("laws".to_variant())
            .activate(|win: &Self, _, param| {
                if let Some(mode) = param.and_then(|p| p.get::<String>()) {
                    win.set_mode(&mode);
                }
            })
            .build();
        // Nur für Tests: Befehl an den Karteikarten-Modus („import <Pfad>“,
        // „open 0“, „flip“, „known“ …).
        let cards_test = gio::ActionEntry::builder("cards-test")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(cmd) = param.and_then(|p| p.get::<String>()) {
                    win.imp().flashcards.test_command(&cmd);
                }
            })
            .build();
        // Sprungleiste mit vorbelegter Eingabe (Kontextmenü „Auswahl in der
        // Schnellsuche“, Tests).
        let quick_query = gio::ActionEntry::builder("quick-search-query")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(q) = param.and_then(|p| p.get::<String>()) {
                    win.open_quick_search_with(Some(&q));
                }
            })
            .build();
        // Nur für Tests: Befehl an den Änderungen-Modus („select 1“, „scope
        // range“, „next“ …) oder „import <Slug> <Datei>“, das eine lokale
        // XML- oder Zip-Datei als neue Fassung einspielt.
        let changes_test = gio::ActionEntry::builder("changes-test")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|win: &Self, _, param| {
                if let Some(cmd) = param.and_then(|p| p.get::<String>()) {
                    match cmd.strip_prefix("import ") {
                        Some(rest) => win.import_local_version(rest),
                        None => win.imp().changes.test_command(&cmd),
                    }
                }
            })
            .build();
        self.add_action_entries([
            changes_test,
            download,
            check,
            prev,
            next,
            zoom_in,
            zoom_out,
            zoom_reset,
            show,
            split,
            switch_pane,
            open_other,
            new_tab,
            close_tab,
            next_tab,
            prev_tab,
            overview,
            open_tab,
            quick,
            quick_query,
            sidebar_page,
            scroll,
            view_test,
            close_window,
            popup_history,
            center,
            update_all,
            favorite,
            clear_history,
            mode,
            cards_test,
        ]);
        self.update_actions();
    }

    fn update_actions(&self) {
        let imp = self.imp();
        let busy = imp.busy.get();
        let installed = !imp.laws.borrow().is_empty();
        let reader = self.reader();
        // Außerhalb des Gesetze-Modus ruhen die Aktionen der Leseansicht,
        // damit ihre Tastenkürzel dort nichts Unsichtbares auslösen.
        let laws = self.laws_mode();
        let showing = laws && installed && !busy && reader.active_norm_id().is_some();
        let split = reader.split();
        for (name, enabled) in [
            ("download", !busy),
            ("check-updates", !busy && installed),
            ("prev-norm", showing),
            ("next-norm", showing),
            ("show-norm", installed && !busy),
            ("split", laws && installed),
            ("switch-pane", laws && split),
            ("open-in-other-pane", installed && !busy),
            ("quick-search", laws && installed && !busy),
            ("quick-search-query", laws && installed && !busy),
            ("new-tab", laws && installed && !busy),
            ("close-tab", laws && imp.tab_view.n_pages() > 0),
            ("next-tab", laws && imp.tab_view.n_pages() > 1),
            ("prev-tab", laws && imp.tab_view.n_pages() > 1),
            ("tab-overview", laws && installed),
            ("open-in-new-tab", installed && !busy),
            ("download-center", !busy),
            (
                "update-all",
                !busy && !imp.pending_updates.borrow().is_empty(),
            ),
            ("toggle-favorite", showing),
            ("clear-history", !imp.history.borrow().is_empty()),
        ] {
            if let Some(action) = self.lookup_action(name) {
                if let Some(simple) = action.downcast_ref::<gio::SimpleAction>() {
                    simple.set_enabled(enabled);
                }
            }
        }
        if let Some(action) = self
            .lookup_action("split")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_state(&split.to_variant());
        }
        let favorite = reader
            .active_info()
            .is_some_and(|p| self.favorite_id(&p).is_some());
        if let Some(action) = self
            .lookup_action("toggle-favorite")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_state(&favorite.to_variant());
        }
        imp.favorite_button.set_icon_name(if favorite {
            "starred-symbolic"
        } else {
            "non-starred-symbolic"
        });
    }

    fn set_busy(&self, busy: bool, title: &str) {
        let imp = self.imp();
        imp.busy.set(busy);
        if busy {
            imp.busy_page.set_title(title);
            imp.busy_page.set_description(None);
            imp.stack.set_visible_child_name("busy");
        }
        self.update_actions();
    }

    /// Zeigt je nach Zustand die Erststart-Seite oder die Leseansicht.
    fn show_state(&self) {
        let imp = self.imp();
        if imp.busy.get() {
            return;
        }
        if imp.laws.borrow().is_empty() {
            imp.stack.set_visible_child_name("empty");
        } else {
            imp.stack.set_visible_child_name("law");
        }
    }

    fn show_progress(&self, progress: Progress) {
        let text = match progress {
            Progress::Downloading { received, total } => match total {
                Some(total) if total > 0 => {
                    let percent = (received * 100 / total).min(100);
                    format!(
                        "{} {percent} % ({} von {})",
                        gettext("Lade herunter …"),
                        glib::format_size(received),
                        glib::format_size(total)
                    )
                }
                _ => format!(
                    "{} {}",
                    gettext("Lade herunter …"),
                    glib::format_size(received)
                ),
            },
            Progress::Importing => gettext("Verarbeite Gesetzestext und schreibe die Datenbank …"),
        };
        self.imp().busy_page.set_description(Some(&text));
    }

    fn toast(&self, message: &str) {
        self.imp().toast_overlay.add_toast(adw::Toast::new(message));
    }

    fn toast_error(&self, context: &str, err: &ImportError) {
        log::warn!("{context}: {err}");
        let toast = adw::Toast::builder()
            .title(format!("{context}: {err}"))
            .timeout(0)
            .priority(adw::ToastPriority::High)
            .build();
        self.imp().toast_overlay.add_toast(toast);
    }

    fn record_update_check(&self) {
        let now = chrono::Local::now().to_rfc3339();
        if let Err(err) = self.settings().set_string("last-update-check", &now) {
            log::warn!("last-update-check konnte nicht gespeichert werden: {err}");
        }
    }

    /// Erststart-Seite: BGB direkt, alle weiteren Gesetze über das Download-Center.
    fn setup_download_buttons(&self) {
        let imp = self.imp();
        let bgb = gtk::Button::builder()
            .label(gettext("BGB herunterladen"))
            .halign(gtk::Align::Center)
            .action_name("win.download")
            .tooltip_text(gettext(
                "Bürgerliches Gesetzbuch von gesetze-im-internet.de laden",
            ))
            .css_classes(["pill", "suggested-action"])
            .build();
        bgb.set_action_target_value(Some(&"bgb".to_variant()));
        imp.download_buttons.append(&bgb);
        let more = gtk::Button::builder()
            .label(gettext("Weitere Gesetze …"))
            .halign(gtk::Align::Center)
            .action_name("win.download-center")
            .tooltip_text(gettext(
                "Download-Center mit allen verfügbaren Gesetzen öffnen",
            ))
            .css_classes(["pill"])
            .build();
        imp.download_buttons.append(&more);
    }

    fn open_download_center(&self) {
        let imp = self.imp();
        if let Some(open) = imp
            .download_center
            .borrow()
            .as_ref()
            .and_then(|w| w.upgrade())
        {
            open.present(Some(self));
            return;
        }
        let dialog = LexDownloadCenter::new();
        dialog.refresh(&imp.laws.borrow(), &imp.pending_updates.borrow());
        *imp.download_center.borrow_mut() = Some(dialog.downgrade());
        dialog.present(Some(self));
    }

    /// Bei Schmalbreite liegen die Ansichten eines geteilten Tabs untereinander.
    fn setup_breakpoint(&self) {
        let imp = self.imp();
        imp.breakpoint.connect_apply(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_| win.set_narrow(true)
        ));
        imp.breakpoint.connect_unapply(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_| win.set_narrow(false)
        ));
    }

    fn set_narrow(&self, narrow: bool) {
        self.imp().narrow.set(narrow);
        for reader in self.readers() {
            reader.set_vertical(narrow);
        }
    }

    /// „/“ fokussiert die Sprungleiste, solange kein Eingabefeld den Fokus hat.
    fn setup_slash_shortcut(&self) {
        let controller = gtk::ShortcutController::new();
        controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        let action = gtk::CallbackAction::new(|widget, _| {
            let Some(win) = widget.downcast_ref::<LexWindow>() else {
                return glib::Propagation::Proceed;
            };
            let focus = GtkWindowExt::focus(win);
            let in_entry = focus.as_ref().is_some_and(|f| {
                f.is::<gtk::Text>()
                    || f.is::<gtk::Editable>()
                    || f.downcast_ref::<gtk::TextView>()
                        .is_some_and(|tv| tv.is_editable())
            });
            if in_entry || !win.laws_mode() {
                return glib::Propagation::Proceed;
            }
            if win
                .lookup_action("quick-search")
                .is_some_and(|a| a.is_enabled())
            {
                win.open_quick_search();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let trigger = gtk::KeyvalTrigger::new(gdk::Key::slash, gdk::ModifierType::empty());
        controller.add_shortcut(gtk::Shortcut::new(Some(trigger), Some(action)));
        self.add_controller(controller);
    }

    // ------------------------------------------------------------------
    // Modus: Gesetze, Karteikarten oder Änderungen
    // ------------------------------------------------------------------

    /// Name des sichtbaren Modus.
    fn mode(&self) -> String {
        self.imp()
            .mode_stack
            .visible_child_name()
            .map_or_else(|| "laws".to_owned(), |name| name.to_string())
    }

    fn laws_mode(&self) -> bool {
        self.mode() == "laws"
    }

    /// Wechselt den Modus („laws“, „cards“ oder „changes“).
    fn set_mode(&self, mode: &str) {
        if matches!(mode, "laws" | "cards" | "changes") {
            self.imp().mode_stack.set_visible_child_name(mode);
        }
    }

    /// Nur für Tests: spielt eine lokale Datei („<Slug> <Pfad>“, XML oder
    /// Zip) als neue Fassung des Gesetzes ein, ohne Netzzugriff.
    fn import_local_version(&self, spec: &str) {
        let Some((slug, file)) = spec.trim().split_once(' ') else {
            return;
        };
        let (slug, file) = (slug.to_owned(), file.trim().to_owned());
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let law = slug.clone();
                let result = gio::spawn_blocking(move || -> Result<(), ImportError> {
                    let bytes =
                        std::fs::read(&file).map_err(|e| ImportError::Zip(e.to_string()))?;
                    let xml = if file.ends_with(".zip") {
                        importer::extract_xml(&bytes)?
                    } else {
                        String::from_utf8_lossy(&bytes).into_owned()
                    };
                    importer::import_xml(&path, &law, &xml).map(|_| ())
                })
                .await;
                match result {
                    Ok(Ok(())) => {
                        if let Err(err) = win.remote_law_imported(&slug).await {
                            log::warn!("Testimport {slug}: {err}");
                        }
                    }
                    Ok(Err(err)) => log::warn!("Testimport {slug} fehlgeschlagen: {err}"),
                    Err(_) => log::warn!("Testimport {slug} abgebrochen"),
                }
            }
        ));
    }

    /// Verbindet Modusleiste, Einstellung, Karteikarten und Änderungen.
    fn setup_modes(&self) {
        let imp = self.imp();
        imp.mode_stack
            .connect_visible_child_name_notify(glib::clone!(
                #[weak(rename_to = win)]
                self,
                move |stack| {
                    let mode = stack
                        .visible_child_name()
                        .map(|name| name.to_string())
                        .unwrap_or_else(|| "laws".into());
                    if let Some(action) = win
                        .lookup_action("mode")
                        .and_downcast::<gio::SimpleAction>()
                    {
                        action.set_state(&mode.to_variant());
                    }
                    let settings = win.settings();
                    if settings.string("mode") != mode.as_str() {
                        if let Err(err) = settings.set_string("mode", &mode) {
                            log::warn!("mode konnte nicht gespeichert werden: {err}");
                        }
                    }
                    win.update_actions();
                    match mode.as_str() {
                        "cards" => win.imp().flashcards.focus_study(),
                        "changes" => win.imp().changes.focus_list(),
                        _ => {}
                    }
                }
            ));
        imp.changes.connect_open(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |slug, enbez| {
                win.set_mode("laws");
                win.open_favorite(slug, enbez);
            }
        ));
        imp.flashcards.connect_navigate(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |target| win.open_card_reference(target.clone())
        ));
        imp.flashcards.connect_message(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |text| win.toast(text)
        ));
        imp.flashcards.connect_due_changed(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |due| {
                let badge = &win.imp().cards_badge;
                badge.set_visible(due > 0);
                badge.set_label(&if due > 99 {
                    "99+".to_owned()
                } else {
                    due.to_string()
                });
                badge.set_tooltip_text(Some(
                    &ngettext("{n} Karte heute fällig", "{n} Karten heute fällig", due)
                        .replace("{n}", &due.to_string()),
                ));
            }
        ));
        let mode = self.settings().string("mode");
        if mode != "laws" {
            self.set_mode(&mode);
        }
    }

    /// Klick auf ein Normzitat einer Karteikarte: Gesetz und Norm auflösen
    /// und in der Leseansicht zeigen. Ohne Kürzel im Zitat gilt das Gesetz,
    /// das gerade gelesen wird.
    fn open_card_reference(&self, target: NormRef) {
        let imp = self.imp();
        let first_law = imp.laws.borrow().first().map(|law| law.slug.clone());
        let Some(first_law) = first_law else {
            self.toast(&gettext(
                "Für Verweise aus Karteikarten muss das Gesetz heruntergeladen sein.",
            ));
            return;
        };
        let law_key = match &target.law {
            LawRef::Abbrev(abbrev) => LawKey::Abbrev(abbrev.clone()),
            _ => LawKey::Slug(
                self.reader()
                    .active_info()
                    .map(|info| info.law_slug)
                    .unwrap_or(first_law),
            ),
        };
        let candidates = target.enbez_candidates();
        if candidates.is_empty() {
            return;
        }
        let inner = target.inner_target();
        self.resolve_reference(law_key, candidates, target.label(), move |win, id| {
            win.set_mode("laws");
            let reader = win.reader();
            let pane = reader.active_pane();
            reader.show_norm_in_pane_at(id, pane, Some(inner).filter(|t| !t.is_empty()));
            win.reveal_content();
        });
    }

    // ------------------------------------------------------------------
    // Abläufe
    // ------------------------------------------------------------------

    /// Liest beim Start die installierten Gesetze, stellt die Tabs wieder
    /// her und stößt gegebenenfalls die Aktualisierungsprüfung an.
    fn load_state(&self) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                match gio::spawn_blocking(move || -> Result<Vec<LawInfo>, ImportError> {
                    Ok(Database::open(&path)?.laws()?)
                })
                .await
                {
                    Ok(Ok(laws)) => {
                        win.load_pending_updates();
                        win.set_laws(laws);
                    }
                    Ok(Err(err)) => {
                        win.toast_error(&gettext("Datenbank konnte nicht geöffnet werden"), &err)
                    }
                    Err(_) => win.toast_error(
                        &gettext("Datenbank konnte nicht geöffnet werden"),
                        &ImportError::Cancelled,
                    ),
                }
                // Erst nach dem ersten Öffnen der Datenbank parallel lesen.
                // Sonst konkurrieren beide Ansichten beim Einrichten von WAL.
                win.imp().flashcards.refresh();
                win.show_state();
                win.load_favorites();
                if !win.imp().laws.borrow().is_empty() {
                    win.restore_reader_state();
                }
                win.imp().loaded.set(true);
                if win.should_check_updates_on_start() {
                    log::info!("Automatische Aktualisierungsprüfung beim Start");
                    win.start_update_check(false);
                }
            }
        ));
    }

    /// Automatische Prüfung nur, wenn ein Gesetz installiert ist, die
    /// Einstellung aktiv ist und die letzte Prüfung lange genug zurückliegt.
    fn should_check_updates_on_start(&self) -> bool {
        if self.imp().laws.borrow().is_empty() {
            return false;
        }
        let settings = self.settings();
        if !settings.boolean("check-updates") {
            return false;
        }
        let last = settings.string("last-update-check");
        update_check_due(&last, chrono::Local::now(), UPDATE_CHECK_INTERVAL_HOURS)
    }

    /// Lädt das Gesetz `slug` herunter und importiert es (Erstimport oder
    /// Aktualisierung). Läuft „Alle aktualisieren“, wird das Ergebnis in
    /// `update_batch` gesammelt und danach das nächste Gesetz geladen.
    fn start_download(&self, slug: &str) {
        if self.imp().busy.get() {
            return;
        }
        let Some(source) = importer::Source::by_slug(slug) else {
            self.toast_error(
                &gettext("Download fehlgeschlagen"),
                &ImportError::UnknownSource(slug.to_owned()),
            );
            if self.imp().update_batch.borrow().is_some() {
                self.continue_update_batch();
            }
            return;
        };
        self.set_busy(
            true,
            &gettext("Lade {name} herunter …").replace("{name}", source.name),
        );
        let slug = slug.to_owned();
        let abbrev = source.abbrev.to_owned();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let result =
                    importer::install_law(path.clone(), &slug, |p| win.show_progress(p)).await;
                let in_batch = win.imp().update_batch.borrow().is_some();
                match result {
                    Ok(report) => {
                        log::info!(
                            "Import abgeschlossen: {} Normen, {} Einheiten, Stand {:?}, Build {}",
                            report.norms,
                            report.units,
                            report.stand,
                            report.builddate
                        );
                        win.record_update_check();
                        win.remove_pending_update(&slug);
                        let laws = gio::spawn_blocking(move || Database::open(&path)?.laws())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        if let Some(batch) = win.imp().update_batch.borrow_mut().as_mut() {
                            batch.updated.push(abbrev);
                            let r = &report.reanchored;
                            batch.reanchored.moved += r.moved;
                            batch.reanchored.orphaned += r.orphaned;
                            batch.reanchored.recovered += r.recovered;
                        } else {
                            win.toast(&describe_report(&report));
                        }
                        win.set_busy(false, "");
                        win.set_laws(laws);
                        win.show_state();
                        win.reload_after_import(&slug, report.law_id);
                    }
                    Err(err) if in_batch => {
                        log::warn!("Aktualisierung {abbrev} fehlgeschlagen: {err}");
                        if let Some(batch) = win.imp().update_batch.borrow_mut().as_mut() {
                            batch.failed.push(abbrev);
                            batch.first_error.get_or_insert_with(|| err.to_string());
                        }
                        win.set_busy(false, "");
                        win.show_state();
                    }
                    Err(err) => {
                        win.toast_error(&gettext("Download fehlgeschlagen"), &err);
                        win.set_busy(false, "");
                        win.show_state();
                    }
                }
                if in_batch {
                    win.continue_update_batch();
                }
            }
        ));
    }

    /// „Alle aktualisieren“: spielt alle ausstehenden Fassungen nacheinander
    /// ein und meldet das Ergebnis am Ende in einem Toast.
    fn update_all(&self) {
        let imp = self.imp();
        if imp.busy.get() || imp.update_batch.borrow().is_some() {
            return;
        }
        let queue: Vec<String> = imp
            .pending_updates
            .borrow()
            .iter()
            .map(|p| p.slug.clone())
            .collect();
        if queue.is_empty() {
            return;
        }
        self.dismiss_update_toast();
        *imp.update_queue.borrow_mut() = queue;
        *imp.update_batch.borrow_mut() = Some(UpdateBatch::default());
        self.continue_update_batch();
    }

    fn continue_update_batch(&self) {
        let imp = self.imp();
        let next = {
            let mut queue = imp.update_queue.borrow_mut();
            (!queue.is_empty()).then(|| queue.remove(0))
        };
        if let Some(slug) = next {
            self.start_download(&slug);
            return;
        }
        let Some(batch) = imp.update_batch.borrow_mut().take() else {
            return;
        };
        let mut text = String::new();
        if !batch.updated.is_empty() {
            text.push_str(
                &ngettext(
                    "{n} Gesetz aktualisiert: {laws}.",
                    "{n} Gesetze aktualisiert: {laws}.",
                    batch.updated.len() as u32,
                )
                .replace("{n}", &batch.updated.len().to_string())
                .replace("{laws}", &batch.updated.join(", ")),
            );
            if let Some(note) = describe_reanchor(&batch.reanchored) {
                text.push(' ');
                text.push_str(&note);
            }
        }
        if !batch.failed.is_empty() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(
                &gettext("Fehlgeschlagen: {laws} ({error}).")
                    .replace("{laws}", &batch.failed.join(", "))
                    .replace("{error}", batch.first_error.as_deref().unwrap_or("")),
            );
        }
        let toast = adw::Toast::builder().title(text).build();
        if !batch.failed.is_empty() {
            toast.set_timeout(0);
            toast.set_priority(adw::ToastPriority::High);
        }
        imp.toast_overlay.add_toast(toast);
    }

    /// Prüft alle installierten Gesetze nacheinander auf neuere Fassungen.
    /// Gefundene Fassungen landen im Hauptmenü und im Download-Center; dazu
    /// erscheint genau eine Meldung, auch wenn viele Gesetze betroffen sind.
    /// Bei `manual` wird auch „aktuell“ und ein Fehler als Toast gemeldet.
    fn start_update_check(&self, manual: bool) {
        if self.imp().busy.get() {
            return;
        }
        let laws: Vec<LawInfo> = self.imp().laws.borrow().clone();
        if laws.is_empty() {
            return;
        }
        self.set_busy(true, &gettext("Prüfe auf Aktualisierung …"));
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let mut up_to_date = Vec::new();
                let mut failed: Vec<(String, ImportError)> = Vec::new();
                for law in laws {
                    let path = Database::default_path();
                    let result =
                        importer::check_update(path, &law.slug, |p| win.show_progress(p)).await;
                    match result {
                        Ok(UpdateCheck::NotInstalled) => {}
                        Ok(UpdateCheck::UpToDate(law)) => {
                            log::info!("Aktualisierungsprüfung {}: aktuell", law.jurabk);
                            win.record_update_check();
                            win.remove_pending_update(&law.slug);
                            up_to_date.push(law.jurabk);
                        }
                        Ok(UpdateCheck::Available { installed, remote }) => {
                            log::info!(
                                "Aktualisierungsprüfung {}: neue Fassung (Stand {:?}, Build {})",
                                installed.jurabk,
                                remote.stand,
                                remote.builddate
                            );
                            win.record_update_check();
                            let stand = remote
                                .stand
                                .clone()
                                .unwrap_or_else(|| format_builddate(&remote.builddate));
                            win.add_pending_update(PendingUpdate {
                                slug: installed.slug,
                                stand,
                            });
                        }
                        Err(err) => {
                            log::warn!(
                                "Aktualisierungsprüfung {} fehlgeschlagen: {err}",
                                law.jurabk
                            );
                            failed.push((law.jurabk, err));
                        }
                    }
                }
                win.set_busy(false, "");
                win.show_state();
                let pending = win.imp().pending_updates.borrow().len();
                if pending > 0 {
                    win.show_update_toast();
                } else if manual && failed.is_empty() && !up_to_date.is_empty() {
                    win.toast(
                        &gettext("Auf dem neuesten Stand: {laws}")
                            .replace("{laws}", &up_to_date.join(", ")),
                    );
                }
                if manual {
                    match failed.as_slice() {
                        [] => {}
                        [(_, err)] => {
                            win.toast_error(&gettext("Aktualisierungsprüfung fehlgeschlagen"), err)
                        }
                        [(_, err), ..] => {
                            let names: Vec<&str> =
                                failed.iter().map(|(name, _)| name.as_str()).collect();
                            win.toast_error(
                                &gettext("Aktualisierungsprüfung fehlgeschlagen für {laws}")
                                    .replace("{laws}", &names.join(", ")),
                                err,
                            );
                        }
                    }
                }
            }
        ));
    }

    // ------------------------------------------------------------------
    // Ausstehende Aktualisierungen
    // ------------------------------------------------------------------

    fn load_pending_updates(&self) {
        let pending: Vec<PendingUpdate> = self
            .settings()
            .strv("pending-updates")
            .iter()
            .filter_map(|v| PendingUpdate::from_setting(v.as_str()))
            .collect();
        *self.imp().pending_updates.borrow_mut() = pending;
    }

    fn save_pending_updates(&self) {
        let values: Vec<String> = self
            .imp()
            .pending_updates
            .borrow()
            .iter()
            .map(PendingUpdate::to_setting)
            .collect();
        let refs: Vec<&str> = values.iter().map(String::as_str).collect();
        if let Err(err) = self.settings().set_strv("pending-updates", refs) {
            log::warn!("pending-updates konnte nicht gespeichert werden: {err}");
        }
    }

    fn add_pending_update(&self, update: PendingUpdate) {
        {
            let mut pending = self.imp().pending_updates.borrow_mut();
            match pending.iter_mut().find(|p| p.slug == update.slug) {
                Some(existing) => *existing = update,
                None => pending.push(update),
            }
        }
        self.pending_updates_changed();
    }

    fn remove_pending_update(&self, slug: &str) {
        let removed = {
            let mut pending = self.imp().pending_updates.borrow_mut();
            let before = pending.len();
            pending.retain(|p| p.slug != slug);
            pending.len() != before
        };
        if removed {
            self.pending_updates_changed();
            if self.imp().pending_updates.borrow().is_empty() {
                self.dismiss_update_toast();
            }
        }
    }

    fn pending_updates_changed(&self) {
        self.save_pending_updates();
        self.refresh_update_menu();
        self.refresh_download_center();
        self.update_actions();
    }

    fn refresh_download_center(&self) {
        let imp = self.imp();
        if let Some(center) = imp
            .download_center
            .borrow()
            .as_ref()
            .and_then(|w| w.upgrade())
        {
            center.refresh(&imp.laws.borrow(), &imp.pending_updates.borrow());
        }
    }

    /// Stellt dem Aktualisierungsabschnitt des Hauptmenüs einen Eintrag
    /// „Neue Fassungen (n) …“ voran, solange Fassungen ausstehen.
    fn refresh_update_menu(&self) {
        let imp = self.imp();
        let section = &*imp.updates_section;
        // Ohne ausstehende Fassungen beginnt der Abschnitt mit der Prüfung;
        // steht dort das Download-Center, ist es der eingefügte Eintrag.
        let has_entry = section.n_items() > 0
            && section
                .item_attribute_value(0, "action", Some(glib::VariantTy::STRING))
                .and_then(|v| v.get::<String>())
                .is_some_and(|a| a == "win.download-center");
        if has_entry {
            section.remove(0);
        }
        let count = imp.pending_updates.borrow().len();
        if count > 0 {
            let label = ngettext(
                "_Neue Fassung verfügbar …",
                "_Neue Fassungen verfügbar ({n}) …",
                count as u32,
            )
            .replace("{n}", &count.to_string());
            section.insert(0, Some(&label), Some("win.download-center"));
        }
    }

    /// Eine einzige Meldung über alle ausstehenden Fassungen. Bei genau
    /// einem Gesetz führt die Schaltfläche direkt zur Aktualisierung, sonst
    /// ins Download-Center (auch über das Hauptmenü erreichbar).
    fn show_update_toast(&self) {
        let imp = self.imp();
        self.dismiss_update_toast();
        let pending = imp.pending_updates.borrow().clone();
        let laws = imp.laws.borrow();
        let abbrev = |slug: &str| {
            laws.iter()
                .find(|l| l.slug == slug)
                .map(|l| l.jurabk.clone())
                .unwrap_or_else(|| slug.to_uppercase())
        };
        let toast = match pending.as_slice() {
            [] => return,
            [update] => {
                let toast = adw::Toast::builder()
                    .title(
                        gettext("Neue Fassung: {law}, {stand}")
                            .replace("{law}", &abbrev(&update.slug))
                            .replace("{stand}", &update.stand),
                    )
                    .button_label(gettext("Aktualisieren"))
                    .action_name("win.download")
                    .build();
                toast.set_action_target_value(Some(&update.slug.to_variant()));
                toast
            }
            many => {
                let names: Vec<String> = many.iter().map(|p| abbrev(&p.slug)).collect();
                adw::Toast::builder()
                    .title(
                        ngettext(
                            "Neue Fassung für {n} Gesetz: {laws}",
                            "Neue Fassungen für {n} Gesetze: {laws}",
                            many.len() as u32,
                        )
                        .replace("{n}", &many.len().to_string())
                        .replace("{laws}", &summarize_names(&names, 4)),
                    )
                    .button_label(gettext("Anzeigen"))
                    .action_name("win.download-center")
                    .build()
            }
        };
        toast.set_timeout(0);
        toast.set_priority(adw::ToastPriority::High);
        toast.connect_dismissed(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |toast| {
                let mut current = win.imp().update_toast.borrow_mut();
                if current.as_ref() == Some(toast) {
                    *current = None;
                }
            }
        ));
        *imp.update_toast.borrow_mut() = Some(toast.clone());
        imp.toast_overlay.add_toast(toast);
    }

    fn dismiss_update_toast(&self) {
        let toast = self.imp().update_toast.borrow_mut().take();
        if let Some(toast) = toast {
            toast.dismiss();
        }
    }

    // ------------------------------------------------------------------
    // Gesetze und Gliederung
    // ------------------------------------------------------------------

    fn outline(&self) -> &Outline {
        self.imp().outline.get().expect("outline")
    }

    /// Übernimmt die Liste installierter Gesetze in Auswahlfeld und Zustand.
    /// Die Gliederung bleibt beim bisherigen Gesetz, falls es noch existiert.
    fn set_laws(&self, laws: Vec<LawInfo>) {
        let imp = self.imp();
        let names: Vec<String> = laws.iter().map(|l| l.jurabk.clone()).collect();
        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let previous = imp.outline_slug.borrow().clone();
        *imp.laws.borrow_mut() = laws;
        imp.syncing_dropdown.set(true);
        imp.law_dropdown
            .set_model(Some(&gtk::StringList::new(&name_refs)));
        let index = imp
            .laws
            .borrow()
            .iter()
            .position(|l| l.slug == previous)
            .unwrap_or(0) as u32;
        imp.law_dropdown.set_selected(index);
        imp.syncing_dropdown.set(false);
        // Ausstehende Fassungen nur für installierte Gesetze behalten.
        imp.pending_updates
            .borrow_mut()
            .retain(|p| imp.laws.borrow().iter().any(|l| l.slug == p.slug));
        self.refresh_update_menu();
        self.refresh_download_center();
        // Nach jedem Import kann eine neue Fassung dazugekommen sein.
        imp.changes.refresh();
        let chosen = imp.laws.borrow().get(index as usize).cloned();
        match chosen {
            Some(law) if law.slug != previous || law.id != imp.outline_law.get() => {
                self.load_outline(&law, None)
            }
            Some(_) => {}
            None => {
                *imp.outline_slug.borrow_mut() = String::new();
                imp.outline_law.set(0);
                self.outline().set_data(&[], &[]);
            }
        }
        self.update_actions();
    }

    fn setup_outline(&self) {
        let imp = self.imp();
        let outline = Outline::new();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                item.set_child(Some(&LexOutlineRow::new()));
            }
        });
        factory.connect_bind(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let row = item.item().and_downcast::<gtk::TreeListRow>();
            if let Some(child) = item.child().and_downcast::<LexOutlineRow>() {
                child.bind(row.as_ref());
            }
        });
        factory.connect_unbind(|_, item| {
            if let Some(child) = item
                .downcast_ref::<gtk::ListItem>()
                .and_then(|i| i.child())
                .and_downcast::<LexOutlineRow>()
            {
                child.bind(None);
            }
        });
        imp.outline_view.set_factory(Some(&factory));
        imp.outline_view.set_model(Some(outline.selection()));
        imp.outline_view.connect_activate(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_, position| win.activate_outline_row(position)
        ));
        imp.outline.set(outline).ok();
        imp.law_dropdown.connect_selected_notify(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |dropdown| {
                let imp = win.imp();
                if imp.syncing_dropdown.get() {
                    return;
                }
                let law = imp.laws.borrow().get(dropdown.selected() as usize).cloned();
                if let Some(law) = law {
                    // Zeigt die Norm der aktiven Ansicht, falls sie zu diesem Gesetz gehört.
                    let reveal = win
                        .reader()
                        .active_info()
                        .filter(|p| p.law_slug == law.slug)
                        .map(|p| p.norm.id);
                    win.load_outline(&law, reveal);
                }
            }
        ));
    }

    /// Liest Gliederung und Normenliste eines Gesetzes aus der Datenbank und
    /// markiert anschließend `reveal` (oder die bereits vorgemerkte Norm).
    fn load_outline(&self, law: &LawInfo, reveal: Option<i64>) {
        let imp = self.imp();
        *imp.outline_slug.borrow_mut() = law.slug.clone();
        imp.outline_law.set(law.id);
        if reveal.is_some() {
            imp.pending_reveal.set(reveal);
        }
        let serial = imp.outline_serial.get().wrapping_add(1);
        imp.outline_serial.set(serial);
        let law_id = law.id;
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let result =
                    gio::spawn_blocking(move || -> Result<OutlineData, rusqlite::Error> {
                        let db = Database::open(&path)?;
                        Ok(OutlineData {
                            units: db.units(law_id)?,
                            norms: db.norm_infos(law_id)?,
                        })
                    })
                    .await;
                if win.imp().outline_serial.get() != serial {
                    return;
                }
                match result {
                    Ok(Ok(data)) => {
                        let norms: Vec<NormInfo> =
                            data.norms.into_iter().filter(is_readable_norm).collect();
                        win.outline().set_data(&data.units, &norms);
                        let pending = win.imp().pending_reveal.take();
                        let target = pending.or_else(|| {
                            win.reader()
                                .active_info()
                                .filter(|p| p.norm.law_id == law_id)
                                .map(|p| p.norm.id)
                        });
                        if let Some(id) = target {
                            win.reveal_in_outline(id);
                        }
                    }
                    Ok(Err(err)) => win.toast_error(
                        &gettext("Gliederung konnte nicht geladen werden"),
                        &ImportError::Db(err),
                    ),
                    Err(_) => win.toast_error(
                        &gettext("Gliederung konnte nicht geladen werden"),
                        &ImportError::Cancelled,
                    ),
                }
            }
        ));
    }

    /// Markiert eine Norm in der Gliederung (klappt den Pfad auf).
    fn reveal_in_outline(&self, norm_id: i64) {
        let imp = self.imp();
        if let Some(position) = self.outline().reveal_norm(norm_id) {
            self.outline().selection().set_selected(position);
            imp.outline_view
                .scroll_to(position, gtk::ListScrollFlags::NONE, None);
        } else {
            self.outline()
                .selection()
                .set_selected(gtk::INVALID_LIST_POSITION);
        }
    }

    /// Lässt die Gliederung der Norm der aktiven Ansicht folgen, notfalls
    /// mit Wechsel des Gesetzes im Auswahlfeld.
    fn sync_outline(&self, info: &PaneInfo) {
        let imp = self.imp();
        if info.law_slug == *imp.outline_slug.borrow() && info.norm.law_id == imp.outline_law.get()
        {
            self.reveal_in_outline(info.norm.id);
            return;
        }
        let found = imp
            .laws
            .borrow()
            .iter()
            .enumerate()
            .find(|(_, l)| l.slug == info.law_slug)
            .map(|(i, l)| (i as u32, l.clone()));
        if let Some((index, law)) = found {
            imp.syncing_dropdown.set(true);
            imp.law_dropdown.set_selected(index);
            imp.syncing_dropdown.set(false);
            self.load_outline(&law, Some(info.norm.id));
        }
    }

    /// Klick oder Eingabetaste auf eine Zeile der Gliederung: Einheiten
    /// auf- bzw. zuklappen, Normen in der aktiven Ansicht anzeigen.
    fn activate_outline_row(&self, position: u32) {
        let Some((row, item)) = self.outline().item_at(position) else {
            return;
        };
        if item.is_unit() {
            row.set_expanded(!row.is_expanded());
            return;
        }
        self.show_norm_in_active(item.id());
        self.reveal_content();
    }

    /// Bei eingeklappter Seitenleiste (Schmalbreite) zur Inhaltsseite wechseln.
    fn reveal_content(&self) {
        let imp = self.imp();
        if imp.split_view.is_collapsed() {
            imp.split_view.set_show_content(true);
        }
    }

    fn setup_font_size(&self) {
        let settings = self.settings();
        settings.connect_changed(
            Some("font-size"),
            glib::clone!(
                #[weak(rename_to = win)]
                self,
                move |settings, _| {
                    for reader in win.readers() {
                        reader.set_font_size(settings.int("font-size"));
                    }
                }
            ),
        );
    }

    fn change_font_size(&self, delta: i32) {
        let settings = self.settings();
        let size = (settings.int("font-size") + delta).clamp(8, 40);
        if let Err(err) = settings.set_int("font-size", size) {
            log::warn!("font-size konnte nicht gespeichert werden: {err}");
        }
    }

    fn reset_font_size(&self) {
        self.settings().reset("font-size");
    }

    // ------------------------------------------------------------------
    // Tabs
    // ------------------------------------------------------------------

    /// Leseansicht des ausgewählten Tabs; ohne Tab wird einer angelegt.
    pub(crate) fn reader(&self) -> LexReader {
        match self.imp().tab_view.selected_page() {
            Some(page) => page.child().downcast().expect("LexReader"),
            None => self.new_tab(),
        }
    }

    /// Leseansichten aller Tabs in Reihenfolge der Tab-Leiste.
    fn readers(&self) -> Vec<LexReader> {
        let view = &self.imp().tab_view;
        (0..view.n_pages())
            .map(|i| view.nth_page(i).child().downcast().expect("LexReader"))
            .collect()
    }

    /// Tab-Seite einer Leseansicht, sofern sie schon eingehängt ist.
    fn page_of(&self, reader: &LexReader) -> Option<adw::TabPage> {
        reader
            .parent()
            .is_some()
            .then(|| self.imp().tab_view.page(reader))
    }

    /// Gehört `reader` zum ausgewählten Tab?
    fn is_current(&self, reader: &LexReader) -> bool {
        self.imp()
            .tab_view
            .selected_page()
            .is_some_and(|p| p.child() == *reader.upcast_ref::<gtk::Widget>())
    }

    /// Legt einen neuen, leeren Tab an, wählt ihn aus und liefert seine Leseansicht.
    fn new_tab(&self) -> LexReader {
        let imp = self.imp();
        let reader = LexReader::new();
        reader.set_font_size(self.settings().int("font-size"));
        reader.set_vertical(imp.narrow.get());
        self.setup_reader(&reader);
        let page = imp.tab_view.append(&reader);
        page.set_title(&gettext("Neuer Tab"));
        imp.tab_view.set_selected_page(&page);
        self.update_actions();
        reader
    }

    /// Tab-Leiste und -Übersicht: Wechsel, Schließen, Anlegen aus der Übersicht.
    fn setup_tabs(&self) {
        let imp = self.imp();
        imp.tab_view.connect_selected_page_notify(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |view| {
                let imp = win.imp();
                let previous = imp.last_reader.borrow_mut().take();
                let current: Option<LexReader> =
                    view.selected_page().and_then(|p| p.child().downcast().ok());
                if let Some(previous) = previous.filter(|p| Some(p) != current.as_ref()) {
                    previous.flush_note_edits();
                    previous.set_background(true);
                }
                if let Some(reader) = &current {
                    reader.set_background(false);
                    win.update_header();
                    let info = reader.active_info();
                    if let Some(info) = &info {
                        win.sync_outline(info);
                        win.record_history(info);
                    }
                }
                *imp.last_reader.borrow_mut() = current;
                win.update_actions();
            }
        ));
        // Ohne Tabs bliebe die Inhaltsseite leer: neuer Tab mit erster Norm.
        // Den Tab hat dann meist schon der Auswahlwechsel angelegt
        // (`reader()`), aber noch ohne Norm.
        imp.tab_view.connect_page_detached(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |view, _, _| {
                if view.n_pages() <= 1
                    && !win.imp().laws.borrow().is_empty()
                    && win.reader().active_norm_id().is_none()
                {
                    win.open_first_norm();
                }
                win.update_actions();
            }
        ));
        imp.tab_view.connect_close_page(|_, page| {
            if let Ok(reader) = page.child().downcast::<LexReader>() {
                reader.flush_note_edits();
            }
            glib::Propagation::Proceed
        });
        imp.tab_overview.connect_create_tab(glib::clone!(
            #[weak(rename_to = win)]
            self,
            #[upgrade_or_panic]
            move |_| {
                let current = win.reader().active_norm_id();
                let reader = win.new_tab();
                match current {
                    Some(id) => reader.show_norm(id),
                    None => win.open_first_norm(),
                }
                win.imp().tab_view.page(&reader)
            }
        ));
    }

    fn close_current_tab(&self) {
        let view = &self.imp().tab_view;
        if let Some(page) = view.selected_page() {
            view.close_page(&page);
        }
    }

    /// Verbindet eine Leseansicht mit Kopfleiste, Gliederung, Verlauf,
    /// Notizen und Tab-Titel. Kopfleiste und Seitenleiste folgen nur dem
    /// ausgewählten Tab.
    fn setup_reader(&self, reader: &LexReader) {
        reader.connect_title_notify(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |reader| {
                let mut title = reader.title();
                if title.is_empty() {
                    title = gettext("Neuer Tab");
                }
                if let Some(page) = win.page_of(reader) {
                    page.set_title(&title);
                }
                if win.is_current(reader) {
                    win.update_header();
                }
            }
        ));
        reader.connect_subtitle_notify(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |reader| {
                if let Some(page) = win.page_of(reader) {
                    let subtitle = reader.subtitle();
                    page.set_tooltip(
                        Some(subtitle.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or(""),
                    );
                }
                if win.is_current(reader) {
                    win.update_header();
                }
            }
        ));
        reader.connect_split_notify(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_| win.update_actions()
        ));
        reader.connect_norm_changed(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |reader, _| {
                win.imp().restored.set(true);
                if !win.is_current(reader) {
                    return;
                }
                win.update_header();
                let info = reader.active_info();
                if let Some(info) = &info {
                    win.sync_outline(info);
                    win.record_history(info);
                }
                win.update_actions();
            }
        ));
        reader.connect_navigate(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_, pane, target, other_pane| win.navigate_reference(pane, target, other_pane)
        ));
        reader.connect_annotation(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_, pane, event| win.on_annotation_event(pane, event)
        ));
    }

    /// Klick auf einen Verweis im Text: Gesetz und Norm auflösen und
    /// anzeigen ({primary}+Klick in der zweiten Ansicht).
    fn navigate_reference(&self, pane: u32, target: NormRef, other_pane: bool) {
        let Some(info) = self.reader().pane_info(pane) else {
            return;
        };
        let law_key = match &target.law {
            LawRef::Same => LawKey::Slug(info.law_slug),
            LawRef::Abbrev(a) => LawKey::Abbrev(a.clone()),
            LawRef::Unknown => return,
        };
        let inner = target.inner_target();
        let candidates = target.enbez_candidates();
        if candidates.is_empty() {
            // „Absatz 3“ ohne Norm: Stelle in der aktuellen Norm.
            if !other_pane && !self.reader().jump_within(pane, info.norm.id, &inner) {
                log::info!(
                    "Stelle {} in {} nicht gefunden",
                    target.label(),
                    info.norm.id
                );
            }
            return;
        }
        let current_norm = info.norm.id;
        self.resolve_reference(law_key, candidates, target.label(), move |win, id| {
            let reader = win.reader();
            let jump = Some(inner).filter(|t| !t.is_empty());
            if other_pane {
                reader.show_in_other_pane_at(id, jump);
            } else if id == current_norm
                && jump
                    .as_ref()
                    .is_some_and(|t| reader.jump_within(pane, id, t))
            {
                // Dieselbe Norm: nur zur Stelle scrollen, nichts neu laden.
            } else {
                reader.show_norm_in_pane_at(id, pane, jump);
            }
        });
    }

    fn resolve_reference(
        &self,
        law_key: LawKey,
        candidates: Vec<String>,
        label: String,
        on_found: impl FnOnce(&Self, i64) + 'static,
    ) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let key = law_key.clone();
                let result = gio::spawn_blocking(move || -> Result<RefLookup, rusqlite::Error> {
                    let db = Database::open(&path)?;
                    let law = match &key {
                        LawKey::Slug(slug) => db.law_by_slug(slug)?,
                        LawKey::Abbrev(abbrev) => db.law_by_abbrev(abbrev)?,
                    };
                    let Some(law) = law else {
                        return Ok(RefLookup::LawMissing);
                    };
                    for candidate in &candidates {
                        if let Some(id) = db.norm_id_by_enbez(law.id, candidate)? {
                            return Ok(RefLookup::Found(id));
                        }
                    }
                    Ok(RefLookup::NormMissing)
                })
                .await;
                match result {
                    Ok(Ok(RefLookup::Found(id))) => on_found(&win, id),
                    Ok(Ok(RefLookup::NormMissing)) => win.toast(
                        &gettext("Verweis {label} wurde nicht gefunden.")
                            .replace("{label}", &label),
                    ),
                    Ok(Ok(RefLookup::LawMissing)) => win.offer_law_download(&law_key),
                    _ => log::warn!("Verweis {label} konnte nicht aufgelöst werden"),
                }
            }
        ));
    }

    /// Toast für ein nicht installiertes Gesetz, mit Download-Angebot, wenn
    /// eine passende Quelle bekannt ist.
    fn offer_law_download(&self, key: &LawKey) {
        let abbrev = match key {
            LawKey::Abbrev(a) => a.clone(),
            LawKey::Slug(s) => importer::Source::by_slug(s)
                .map_or_else(|| s.to_uppercase(), |src| src.abbrev.into()),
        };
        let mut matches = SOURCES.iter().filter(|s| {
            s.abbrev.eq_ignore_ascii_case(&abbrev) || s.slug.eq_ignore_ascii_case(&abbrev)
        });
        let source = matches.next().filter(|_| matches.next().is_none());
        let toast = adw::Toast::builder()
            .title(gettext("{law} ist nicht installiert.").replace("{law}", &abbrev))
            .timeout(6)
            .build();
        if let Some(source) = source {
            toast.set_button_label(Some(&gettext("Herunterladen")));
            toast.set_action_name(Some("win.download"));
            toast.set_action_target_value(Some(&source.slug.to_variant()));
        }
        self.imp().toast_overlay.add_toast(toast);
    }

    // ------------------------------------------------------------------
    // Markierungen und angeheftete Notizen (Persistenz)
    // ------------------------------------------------------------------

    /// Speichert eine Annotation und spiegelt sie in beide Ansichten.
    fn on_annotation_event(&self, pane: u32, event: AnnotationEvent) {
        let Some(law_id) = self.reader().pane_info(pane).map(|p| p.norm.law_id) else {
            return;
        };
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let job = event.clone();
                let result =
                    gio::spawn_blocking(move || -> Result<AnnotationEvent, rusqlite::Error> {
                        let db = Database::open(&path)?;
                        Ok(match job {
                            AnnotationEvent::Create(mut a) => {
                                a.id = db.insert_annotation(&a)?;
                                AnnotationEvent::Create(a)
                            }
                            AnnotationEvent::Update(a) => {
                                db.update_annotation(&a)?;
                                AnnotationEvent::Update(a)
                            }
                            AnnotationEvent::Delete(id) => {
                                db.delete_annotation(id)?;
                                AnnotationEvent::Delete(id)
                            }
                        })
                    })
                    .await;
                match result {
                    Ok(Ok(AnnotationEvent::Create(a))) | Ok(Ok(AnnotationEvent::Update(a))) => {
                        for reader in win.readers() {
                            reader.apply_annotation(law_id, &a);
                        }
                    }
                    Ok(Ok(AnnotationEvent::Delete(id))) => {
                        for reader in win.readers() {
                            reader.remove_annotation(id);
                        }
                    }
                    Ok(Err(err)) => win.toast_error(
                        &gettext("Annotation konnte nicht gespeichert werden"),
                        &ImportError::Db(err),
                    ),
                    Err(_) => {}
                }
            }
        ));
    }

    // ------------------------------------------------------------------
    // Fernsteuerung durch den MCP-Server
    // ------------------------------------------------------------------

    /// Führt eine Anfrage aus und antwortet mit dem Zustand der Tabs.
    pub async fn handle_remote(&self, request: Request) -> Result<Value, String> {
        // Nach einem Kaltstart erst die gemerkten Tabs laden lassen, sonst
        // überschreiben sie die gerade geöffnete Norm.
        let settled = self
            .wait_until(|win| {
                let imp = win.imp();
                imp.loaded.get()
                    && !imp.busy.get()
                    && (imp.restored.get() || imp.laws.borrow().is_empty())
            })
            .await;
        if !settled {
            return Err("Die Anwendung ist gerade beschäftigt (z. B. mit einem Download).".into());
        }
        match request {
            Request::Open {
                law,
                norm,
                target,
                open_in,
            } => self.remote_open(law, norm, target, open_in).await?,
            Request::Close { law, norm } => {
                let (closed, loading) = self.remote_close(law.as_deref(), norm.as_deref());
                // Der letzte geschlossene Tab wird durch einen neuen ersetzt; in
                // geteilten Tabs rückt die verbleibende Norm erst nach links.
                self.wait_until(|win| {
                    win.reader().active_norm_id().is_some()
                        && loading
                            .iter()
                            .all(|(reader, id)| reader.active_norm_id() == Some(*id))
                })
                .await;
                let mut state = self.remote_state();
                state["closed"] = closed.into();
                return Ok(state);
            }
            Request::State => {}
            Request::Study { deck_id, browse } => {
                self.set_mode("cards");
                // Ein eben angelegter Stapel erscheint erst nach dem Neuladen.
                if !self
                    .wait_until(|win| win.imp().flashcards.open_deck(deck_id, browse))
                    .await
                {
                    return Err("Der Kartenstapel wurde nicht gefunden.".into());
                }
                self.present();
            }
            Request::Quit => {
                // Erst antworten, dann schließen: Mit dem Fenster endet die App.
                glib::idle_add_local_once(glib::clone!(
                    #[weak(rename_to = win)]
                    self,
                    move || win.close()
                ));
                return Ok(json!({ "running": false }));
            }
            Request::AnnotationChanged { annotation } => {
                let law_id = self
                    .imp()
                    .laws
                    .borrow()
                    .iter()
                    .find(|l| l.slug == annotation.law)
                    .map(|l| l.id);
                if let Some(law_id) = law_id {
                    for reader in self.readers() {
                        reader.apply_annotation(law_id, &annotation);
                    }
                }
            }
            Request::AnnotationDeleted { id } => {
                for reader in self.readers() {
                    reader.remove_annotation(id);
                }
            }
            Request::LawImported { slug } => self.remote_law_imported(&slug).await?,
            Request::CardsChanged => self.imp().flashcards.refresh(),
        }
        Ok(self.remote_state())
    }

    /// Wartet bis zu zehn Sekunden, ohne die Oberfläche zu blockieren.
    async fn wait_until(&self, condition: impl Fn(&Self) -> bool) -> bool {
        for _ in 0..200 {
            if condition(self) {
                return true;
            }
            glib::timeout_future(std::time::Duration::from_millis(50)).await;
        }
        false
    }

    async fn remote_open(
        &self,
        law: String,
        norm: String,
        target: JumpTarget,
        open_in: OpenIn,
    ) -> Result<(), String> {
        let path = Database::default_path();
        let (slug, enbez) = (law.clone(), norm.clone());
        let id = gio::spawn_blocking(move || -> Result<Option<i64>, rusqlite::Error> {
            let db = Database::open(&path)?;
            match db.law_by_slug(&slug)? {
                Some(law) => db.norm_id_by_enbez(law.id, &enbez),
                None => Ok(None),
            }
        })
        .await
        .map_err(|_| "Die Suche nach der Norm wurde abgebrochen.".to_owned())?
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Norm {norm} ({law}) wurde nicht gefunden."))?;
        self.set_mode("laws");
        let target = Some(target).filter(|t| !t.is_empty());
        let shown = |reader: &LexReader| {
            (0..=1u32).find(|pane| reader.pane_info(*pane).is_some_and(|p| p.norm.id == id))
        };
        match open_in {
            OpenIn::Tab => {
                let open = self
                    .readers()
                    .into_iter()
                    .find_map(|r| shown(&r).map(|pane| (r, pane)));
                let (reader, pane) = match open {
                    Some((reader, pane)) => {
                        if let Some(page) = self.page_of(&reader) {
                            self.imp().tab_view.set_selected_page(&page);
                        }
                        reader.set_active_pane(pane);
                        (reader, pane)
                    }
                    None => (self.new_tab(), 0),
                };
                reader.show_norm_in_pane_at(id, pane, target);
            }
            OpenIn::Current => {
                let reader = self.reader();
                reader.show_norm_in_pane_at(id, reader.active_pane(), target);
            }
            OpenIn::Split => self.reader().show_in_other_pane_at(id, target),
        }
        self.reveal_content();
        self.present();
        if self
            .wait_until(|win| win.reader().active_norm_id() == Some(id))
            .await
        {
            Ok(())
        } else {
            Err(format!("Norm {norm} konnte nicht angezeigt werden."))
        }
    }

    /// Schließt passende Ansichten und liefert ihre Titel. In einem
    /// geteilten Tab bleibt die nicht betroffene Ansicht stehen; muss sie
    /// dafür neu geladen werden, steht sie mit ihrer Norm im zweiten Wert.
    fn remote_close(
        &self,
        law: Option<&str>,
        norm: Option<&str>,
    ) -> (Vec<String>, Vec<(LexReader, i64)>) {
        let mut closed = Vec::new();
        let mut loading = Vec::new();
        let view = &self.imp().tab_view;
        let title = |p: &PaneInfo| {
            format!(
                "{} {}",
                p.norm.enbez.as_deref().unwrap_or_default(),
                p.law_abbrev
            )
        };
        let Some(law) = law else {
            let reader = self.reader();
            let panes = [reader.pane_info(0), reader.pane_info(1)];
            closed.extend(panes.iter().flatten().map(title));
            self.close_current_tab();
            return (closed, loading);
        };
        let matches = |p: &PaneInfo| {
            p.law_slug == law && norm.is_none_or(|n| p.norm.enbez.as_deref() == Some(n))
        };
        for reader in self.readers() {
            let panes = [reader.pane_info(0), reader.pane_info(1)];
            let hits: Vec<bool> = panes
                .iter()
                .map(|p| p.as_ref().is_some_and(matches))
                .collect();
            closed.extend(panes.iter().flatten().filter(|p| matches(p)).map(title));
            match (&panes, hits.as_slice()) {
                (_, [false, false]) => {}
                ([Some(_), Some(_)], [false, true]) => reader.set_split(false),
                ([Some(_), Some(remaining)], [true, false]) => {
                    let id = remaining.norm.id;
                    reader.set_split(false);
                    reader.show_norm_in_pane(id, 0);
                    loading.push((reader, id));
                }
                _ => {
                    if let Some(page) = self.page_of(&reader) {
                        view.close_page(&page);
                    }
                }
            }
        }
        (closed, loading)
    }

    /// Ein anderer Prozess hat ein Gesetz importiert: wie nach einem
    /// eigenen Import Gesetzesliste, Gliederung und Ansichten nachladen.
    async fn remote_law_imported(&self, slug: &str) -> Result<(), String> {
        let path = Database::default_path();
        let laws = gio::spawn_blocking(move || Database::open(&path)?.laws())
            .await
            .map_err(|_| "Das Lesen der Gesetze wurde abgebrochen.".to_owned())?
            .map_err(|e| e.to_string())?;
        let law_id = laws.iter().find(|l| l.slug == slug).map(|l| l.id);
        let toast_visible = self.imp().update_toast.borrow().is_some();
        self.remove_pending_update(slug);
        self.set_laws(laws);
        self.show_state();
        if toast_visible {
            // Die Meldung nennt sonst weiterhin das eben aktualisierte Gesetz.
            self.show_update_toast();
        }
        if let Some(law_id) = law_id {
            self.reload_after_import(slug, law_id);
        }
        Ok(())
    }

    fn remote_state(&self) -> Value {
        let current = self.reader();
        let tabs: Vec<Value> = self
            .readers()
            .iter()
            .map(|reader| {
                let panes: Vec<Value> = (0..=1u32)
                    .filter_map(|pane| {
                        let info = reader.pane_info(pane)?;
                        Some(json!({
                            "citation": format!(
                                "{} {}",
                                info.norm.enbez.as_deref().unwrap_or_default(),
                                info.law_abbrev
                            ),
                            "title": info.norm.titel,
                            "active": pane == reader.active_pane(),
                        }))
                    })
                    .collect();
                json!({ "active": *reader == current, "views": panes })
            })
            .collect();
        json!({
            "running": true,
            "mode": self.mode(),
            "tabs": tabs,
        })
    }

    // ------------------------------------------------------------------
    // Verlauf
    // ------------------------------------------------------------------

    fn setup_history(&self) {
        let imp = self.imp();
        let placeholder = gtk::Label::builder()
            .label(gettext("Noch keine gelesenen Normen."))
            .margin_top(12)
            .margin_bottom(12)
            .css_classes(["dim-label"])
            .build();
        imp.history_list.set_placeholder(Some(&placeholder));
        imp.history_list.connect_row_activated(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_, row| {
                let imp = win.imp();
                imp.history_popover.popdown();
                let index = row.index().max(0) as usize;
                let entry = {
                    let history = imp.history.borrow();
                    // Die Liste zeigt die neuesten Einträge zuerst.
                    history
                        .len()
                        .checked_sub(index + 1)
                        .and_then(|i| history.get(i).cloned())
                };
                if let Some(entry) = entry {
                    win.open_favorite(&entry.law, &entry.norm);
                }
            }
        ));
        let stored: Vec<HistoryEntry> = self
            .settings()
            .strv("history")
            .iter()
            .filter_map(|s| serde_json::from_str(s.as_str()).ok())
            .collect();
        *imp.history.borrow_mut() = stored;
        self.rebuild_history_list();
    }

    /// Merkt sich eine gelesene Norm (keine direkten Wiederholungen).
    fn record_history(&self, info: &PaneInfo) {
        let Some(enbez) = info.norm.enbez.clone() else {
            return;
        };
        let entry = HistoryEntry {
            law: info.law_slug.clone(),
            abbrev: info.law_abbrev.clone(),
            norm: enbez,
            title: info.norm.titel.clone().unwrap_or_default(),
        };
        {
            let mut history = self.imp().history.borrow_mut();
            if history.last() == Some(&entry) {
                return;
            }
            history.retain(|e| e.law != entry.law || e.norm != entry.norm);
            history.push(entry);
            let excess = history.len().saturating_sub(HISTORY_LIMIT);
            if excess > 0 {
                history.drain(..excess);
            }
        }
        self.rebuild_history_list();
    }

    fn rebuild_history_list(&self) {
        let imp = self.imp();
        imp.history_list.remove_all();
        for entry in imp.history.borrow().iter().rev() {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&format!(
                    "{} {}",
                    entry.norm, entry.abbrev
                )))
                .subtitle(glib::markup_escape_text(&entry.title))
                .activatable(true)
                .build();
            imp.history_list.append(&row);
        }
        self.update_actions();
    }

    fn clear_history(&self) {
        self.imp().history.borrow_mut().clear();
        self.rebuild_history_list();
    }

    fn save_history(&self) {
        let entries: Vec<String> = self
            .imp()
            .history
            .borrow()
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .collect();
        let refs: Vec<&str> = entries.iter().map(String::as_str).collect();
        if let Err(err) = self.settings().set_strv("history", refs.as_slice()) {
            log::warn!("history konnte nicht gespeichert werden: {err}");
        }
    }

    /// Vor dem Beenden: Tabs, Verlauf und Inline-Notizen sichern.
    pub fn save_state_before_quit(&self) {
        for reader in self.readers() {
            reader.flush_note_edits();
        }
        self.save_history();
        self.save_reader_state();
    }

    fn update_header(&self) {
        let imp = self.imp();
        let reader = self.reader();
        imp.jump_bar
            .set_context(&reader.title(), &reader.subtitle());
        imp.jump_bar.set_preferred_law(self.preferred_law());
    }

    /// Zeigt eine Norm in der aktiven Ansicht.
    pub fn show_norm_in_active(&self, norm_id: i64) {
        self.reader().show_norm(norm_id);
    }

    /// Öffnet die erste Norm des Gliederungsgesetzes.
    fn open_first_norm(&self) {
        let law_id = self.imp().outline_law.get();
        if law_id == 0 {
            return;
        }
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let result =
                    gio::spawn_blocking(move || Database::open(&path)?.first_norm_id(law_id)).await;
                if let Ok(Ok(Some(id))) = result {
                    win.reader().show_norm(id);
                }
            }
        ));
    }

    /// Zeigt den ersten Treffer der Schnellsuche für `query` („§ 433“,
    /// „253 zpo“) in der aktiven Ansicht; bevorzugt wird das Gesetz der aktiven Ansicht.
    pub fn show_norm_by_enbez(&self, query: &str) {
        let preferred = self.preferred_law();
        let query = query.trim().to_owned();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let lookup = query.clone();
                let result = gio::spawn_blocking(move || {
                    Database::open(&path)?.quick_search(&lookup, preferred, 1)
                })
                .await;
                match result {
                    Ok(Ok(hits)) if !hits.is_empty() => {
                        win.set_mode("laws");
                        win.show_norm_in_active(hits[0].norm.id);
                        win.reveal_content();
                    }
                    Ok(Ok(_)) => win.toast(
                        &gettext("Norm {enbez} wurde nicht gefunden.").replace("{enbez}", &query),
                    ),
                    _ => log::warn!("Norm {query} konnte nicht gesucht werden"),
                }
            }
        ));
    }

    /// Gesetz der aktiven Ansicht, sonst das der Gliederung.
    fn preferred_law(&self) -> Option<i64> {
        self.reader()
            .active_info()
            .map(|p| p.norm.law_id)
            .or_else(|| Some(self.imp().outline_law.get()).filter(|id| *id != 0))
    }

    /// Vorherige (`-1`) oder nächste (`+1`) Norm in Dokumentreihenfolge.
    fn show_neighbor(&self, direction: i64) {
        let Some(current) = self.reader().active_norm_id() else {
            return;
        };
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let result =
                    gio::spawn_blocking(move || -> Result<Option<i64>, rusqlite::Error> {
                        Database::open(&path)?.neighbor_norm(current, direction)
                    })
                    .await;
                if let Ok(Ok(Some(id))) = result {
                    win.reader().show_norm(id);
                }
            }
        ));
    }

    /// Nach einem Import sind die Norm-IDs des Gesetzes neu: Ansichten mit
    /// diesem Gesetz laden ihre Norm über die Bezeichnung nach, die
    /// Gliederung wird neu gelesen. Ohne Norm wird die erste geöffnet.
    fn reload_after_import(&self, slug: &str, law_id: i64) {
        let imp = self.imp();
        let law = imp.laws.borrow().iter().find(|l| l.slug == slug).cloned();
        let Some(law) = law else {
            return;
        };
        if *imp.outline_slug.borrow() == slug {
            self.load_outline(&law, None);
        }
        if self.reader().active_norm_id().is_none() {
            self.open_first_norm();
            return;
        }
        let showing: Vec<(LexReader, u32, String)> = self
            .readers()
            .into_iter()
            .flat_map(|r| {
                r.panes_showing(slug)
                    .into_iter()
                    .map(move |(pane, enbez)| (r.clone(), pane, enbez))
            })
            .collect();
        for (reader, pane, enbez) in showing {
            glib::spawn_future_local(async move {
                let path = Database::default_path();
                let lookup = enbez.clone();
                let result = gio::spawn_blocking(move || {
                    Database::open(&path)?.norm_id_by_enbez(law_id, &lookup)
                })
                .await;
                match result {
                    Ok(Ok(Some(id))) => reader.show_norm_in_pane(id, pane),
                    _ => log::info!("{enbez} nach dem Import nicht mehr gefunden"),
                }
            });
        }
    }

    // ------------------------------------------------------------------
    // Favoriten (Lesezeichen auf Normen, Annotationen der Art „bookmark“)
    // ------------------------------------------------------------------

    fn setup_favorites(&self) {
        let imp = self.imp();
        let placeholder = gtk::Label::builder()
            .label(
                gettext("Noch keine Favoriten. Stern in der Kopfleiste oder {shortcut}.").replace(
                    "{shortcut}",
                    &crate::platform::shortcuts::label("win.toggle-favorite"),
                ),
            )
            .wrap(true)
            .justify(gtk::Justification::Center)
            .margin_top(24)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["dim-label"])
            .build();
        imp.favorites_list.set_placeholder(Some(&placeholder));
        imp.favorites_list.connect_row_activated(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_, row| {
                let index = row.index().max(0) as usize;
                let target = win
                    .imp()
                    .favorites
                    .borrow()
                    .get(index)
                    .map(|a| (a.law.clone(), a.norm.clone()));
                if let Some((law, norm)) = target {
                    win.open_favorite(&law, &norm);
                }
            }
        ));
    }

    /// ID des Favoriten für eine Ansicht, falls vorhanden.
    fn favorite_id(&self, info: &PaneInfo) -> Option<i64> {
        let enbez = info.norm.enbez.as_deref()?;
        self.imp()
            .favorites
            .borrow()
            .iter()
            .find(|a| a.law == info.law_slug && a.norm == enbez)
            .map(|a| a.id)
    }

    fn load_favorites(&self) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let result = gio::spawn_blocking(move || {
                    Database::open(&path)?.annotations_by_kind(Some(AnnotationKind::Bookmark))
                })
                .await;
                if let Ok(Ok(favorites)) = result {
                    win.set_favorites(favorites);
                }
            }
        ));
    }

    fn set_favorites(&self, favorites: Vec<Annotation>) {
        let imp = self.imp();
        imp.favorites_list.remove_all();
        for fav in &favorites {
            let abbrev = imp
                .laws
                .borrow()
                .iter()
                .find(|l| l.slug == fav.law)
                .map(|l| l.jurabk.clone())
                .unwrap_or_else(|| fav.law.to_uppercase());
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&format!("{} {abbrev}", fav.norm)))
                .subtitle(glib::markup_escape_text(fav.note.as_deref().unwrap_or("")))
                .activatable(!fav.orphaned)
                .build();
            if fav.orphaned {
                row.set_subtitle(&gettext("Nicht mehr vorhanden"));
                row.add_css_class("dim-label");
            }
            let remove = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text(gettext("Favorit entfernen"))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let id = fav.id;
            remove.connect_clicked(glib::clone!(
                #[weak(rename_to = win)]
                self,
                move |_| win.remove_favorite(id)
            ));
            row.add_suffix(&remove);
            imp.favorites_list.append(&row);
        }
        *imp.favorites.borrow_mut() = favorites;
        self.update_actions();
    }

    /// Stern: Favorit der aktiven Ansicht anlegen oder entfernen.
    fn toggle_favorite(&self) {
        let Some(info) = self.reader().active_info() else {
            return;
        };
        if let Some(id) = self.favorite_id(&info) {
            self.remove_favorite(id);
            return;
        }
        let Some(enbez) = info.norm.enbez.clone() else {
            return;
        };
        let annotation = Annotation {
            id: 0,
            law: info.law_slug.clone(),
            norm: enbez,
            paragraph: 0,
            start: 0,
            end: 0,
            quote: String::new(),
            kind: AnnotationKind::Bookmark,
            color: None,
            note: info.norm.titel.clone(),
            target: None,
            created: String::new(),
            modified: String::new(),
            orphaned: false,
        };
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let result = gio::spawn_blocking(move || {
                    Database::open(&path)?.insert_annotation(&annotation)
                })
                .await;
                match result {
                    Ok(Ok(_)) => win.load_favorites(),
                    Ok(Err(err)) => win.toast_error(
                        &gettext("Favorit konnte nicht gespeichert werden"),
                        &ImportError::Db(err),
                    ),
                    Err(_) => {}
                }
            }
        ));
    }

    fn remove_favorite(&self, id: i64) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let result =
                    gio::spawn_blocking(move || Database::open(&path)?.delete_annotation(id)).await;
                match result {
                    Ok(Ok(())) => win.load_favorites(),
                    Ok(Err(err)) => win.toast_error(
                        &gettext("Favorit konnte nicht entfernt werden"),
                        &ImportError::Db(err),
                    ),
                    Err(_) => {}
                }
            }
        ));
    }

    /// Öffnet einen Favoriten (Gesetz-Slug und Bezeichnung) in der aktiven Ansicht.
    fn open_favorite(&self, law_slug: &str, enbez: &str) {
        let law_slug = law_slug.to_owned();
        let enbez = enbez.to_owned();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let lookup = enbez.clone();
                let result =
                    gio::spawn_blocking(move || -> Result<Option<i64>, rusqlite::Error> {
                        let db = Database::open(&path)?;
                        match db.law_by_slug(&law_slug)? {
                            Some(law) => db.norm_id_by_enbez(law.id, &lookup),
                            None => Ok(None),
                        }
                    })
                    .await;
                match result {
                    Ok(Ok(Some(id))) => {
                        win.show_norm_in_active(id);
                        win.reveal_content();
                    }
                    Ok(Ok(None)) => win.toast(
                        &gettext("Norm {enbez} wurde nicht gefunden.").replace("{enbez}", &enbez),
                    ),
                    _ => {}
                }
            }
        ));
    }

    // ------------------------------------------------------------------
    // Schnellsuche
    // ------------------------------------------------------------------

    /// Setzt den Fokus in die Sprungleiste.
    fn open_quick_search(&self) {
        self.open_quick_search_with(None);
    }

    /// Fokussiert die Sprungleiste, optional mit vorbelegter Eingabe.
    fn open_quick_search_with(&self, query: Option<&str>) {
        let bar = &self.imp().jump_bar;
        bar.set_preferred_law(self.preferred_law());
        match query {
            Some(query) => bar.set_query(query),
            None => bar.activate_search(),
        }
    }

    fn setup_jump_bar(&self) {
        let bar = &self.imp().jump_bar;
        bar.connect_jump(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |norm_id, other_pane| {
                if other_pane {
                    win.reader().show_in_other_pane(norm_id);
                } else {
                    win.show_norm_in_active(norm_id);
                }
                win.reveal_content();
            }
        ));
        // Nach Sprung oder Escape weiterlesen: Fokus zurück in die Leseansicht.
        bar.connect_done(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move || {
                win.reader().child_focus(gtk::DirectionType::TabForward);
            }
        ));
    }

    // ------------------------------------------------------------------
    // Persistenz der Tabs
    // ------------------------------------------------------------------

    pub fn save_reader_state(&self) {
        if self.imp().laws.borrow().is_empty() {
            // Ohne installiertes Gesetz den alten Stand nicht überschreiben.
            return;
        }
        let imp = self.imp();
        let tabs: Vec<ReaderState> = self
            .readers()
            .iter()
            .map(LexReader::state)
            .filter(|s| !s.panes.is_empty())
            .collect();
        if tabs.is_empty() {
            return;
        }
        let active = imp
            .tab_view
            .selected_page()
            .map(|p| imp.tab_view.page_position(&p).max(0) as usize)
            .unwrap_or(0)
            .min(tabs.len() - 1);
        let state = TabsState { tabs, active };
        let json = serde_json::to_string(&state).unwrap_or_default();
        if let Err(err) = self.settings().set_string("reader-state", &json) {
            log::warn!("reader-state konnte nicht gespeichert werden: {err}");
        }
    }

    /// Stellt die zuletzt gelesenen Tabs wieder her; unbekannte
    /// Bezeichnungen werden still übersprungen, sonst die erste Norm.
    /// Ältere Stände (ein Tab ohne Hülle) werden weiterhin gelesen.
    fn restore_reader_state(&self) {
        let json = self.settings().string("reader-state");
        let state: Option<TabsState> = serde_json::from_str::<TabsState>(json.as_str())
            .ok()
            .or_else(|| {
                serde_json::from_str::<ReaderState>(json.as_str())
                    .ok()
                    .map(|single| TabsState {
                        tabs: vec![single],
                        active: 0,
                    })
            });
        let Some(state) = state.filter(|s| s.tabs.iter().any(|t| !t.panes.is_empty())) else {
            self.open_first_norm();
            return;
        };
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = win)]
            self,
            async move {
                let path = Database::default_path();
                let tabs = state.tabs.clone();
                let resolved = gio::spawn_blocking(
                    move || -> Result<Vec<Vec<Option<i64>>>, rusqlite::Error> {
                        let db = Database::open(&path)?;
                        let mut all = Vec::new();
                        for tab in &tabs {
                            let mut ids = Vec::new();
                            for pane in &tab.panes {
                                let id = match db.law_by_slug(&pane.law)? {
                                    Some(law) => db.norm_id_by_enbez(law.id, &pane.norm)?,
                                    None => None,
                                };
                                ids.push(id);
                            }
                            all.push(ids);
                        }
                        Ok(all)
                    },
                )
                .await;
                let all = match resolved {
                    Ok(Ok(all)) => all,
                    _ => Vec::new(),
                };
                let mut restored = 0usize;
                let mut select: Option<adw::TabPage> = None;
                for (index, (tab, ids)) in state.tabs.iter().zip(&all).enumerate() {
                    let Some(Some(first)) = ids.first() else {
                        continue;
                    };
                    // Den leeren Start-Tab wiederverwenden, sonst neuen anlegen.
                    let reader = match win.imp().tab_view.selected_page() {
                        Some(page) if restored == 0 => {
                            page.child().downcast::<LexReader>().expect("LexReader")
                        }
                        _ => win.new_tab(),
                    };
                    reader.show_norm_in_pane(*first, 0);
                    if let Some(Some(second)) = ids.get(1) {
                        reader.set_split(true);
                        reader.show_norm_in_pane(*second, 1);
                        reader.set_active_pane(tab.active);
                    }
                    if index == state.active {
                        select = win.page_of(&reader);
                    }
                    restored += 1;
                }
                if restored == 0 {
                    win.open_first_norm();
                } else if let Some(page) = select {
                    win.imp().tab_view.set_selected_page(&page);
                }
            }
        ));
    }
}

/// Gesetz eines Verweises: eigenes Gesetz (Slug) oder fremdes Kürzel.
#[derive(Debug, Clone)]
enum LawKey {
    Slug(String),
    Abbrev(String),
}

/// Ergebnis der Verweisauflösung.
enum RefLookup {
    Found(i64),
    NormMissing,
    LawMissing,
}

/// Rahmennorm (ohne Bezeichnung) und Inhaltsübersicht bleiben außen vor.
fn is_readable_norm(norm: &NormInfo) -> bool {
    norm.enbez
        .as_deref()
        .is_some_and(|e| e != "Inhaltsübersicht")
}

/// Aus der Datenbank gelesene Gliederungsdaten.
struct OutlineData {
    units: Vec<UnitInfo>,
    norms: Vec<NormInfo>,
}

// ----------------------------------------------------------------------
// Hilfsfunktionen (ohne GTK, testbar)
// ----------------------------------------------------------------------

/// Meldung nach einem erfolgreichen Import.
fn describe_report(report: &ImportReport) -> String {
    let norms = report.norms;
    let mut text = format!(
        "{} {}",
        report.title,
        ngettext(
            "importiert: {} Norm.",
            "importiert: {} Normen.",
            norms as u32
        )
        .replace("{}", &norms.to_string())
    );
    if let Some(note) = describe_reanchor(&report.reanchored) {
        text.push(' ');
        text.push_str(&note);
    }
    text
}

/// Satz über verschobene, verwaiste und wiedergefundene Annotationen, falls
/// sich etwas geändert hat.
fn describe_reanchor(r: &crate::db::ReanchorReport) -> Option<String> {
    (r.moved > 0 || r.orphaned > 0 || r.recovered > 0).then(|| {
        gettext(
            "Annotationen: {moved} verschoben, {orphaned} verwaist, {recovered} wiedergefunden.",
        )
        .replace("{moved}", &r.moved.to_string())
        .replace("{orphaned}", &r.orphaned.to_string())
        .replace("{recovered}", &r.recovered.to_string())
    })
}

/// „BGB, ZPO, StGB und 7 weitere“: höchstens `max` Namen, der Rest gezählt.
fn summarize_names(names: &[String], max: usize) -> String {
    if names.len() <= max {
        return names.join(", ");
    }
    let rest = names.len() - max;
    ngettext(
        "{laws} und {n} weiteres",
        "{laws} und {n} weitere",
        rest as u32,
    )
    .replace("{laws}", &names[..max].join(", "))
    .replace("{n}", &rest.to_string())
}

/// Wandelt das Build-Datum der XML-Datei (`JJJJMMTThhmmss`) in `TT.MM.JJJJ` um.
fn format_builddate(builddate: &str) -> String {
    match chrono::NaiveDateTime::parse_from_str(builddate, "%Y%m%d%H%M%S") {
        Ok(dt) => dt.format("%d.%m.%Y").to_string(),
        Err(_) => builddate.to_owned(),
    }
}

/// Ist die nächste automatische Prüfung fällig? Ein leerer oder
/// unlesbarer Zeitstempel zählt als „noch nie geprüft“.
fn update_check_due(last: &str, now: chrono::DateTime<chrono::Local>, interval_hours: i64) -> bool {
    match chrono::DateTime::parse_from_rfc3339(last) {
        Ok(last) => now.signed_duration_since(last) >= chrono::Duration::hours(interval_hours),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builddate_formatting() {
        assert_eq!(format_builddate("20260910215507"), "10.09.2026");
        assert_eq!(format_builddate("kaputt"), "kaputt");
        assert_eq!(format_builddate(""), "");
    }

    #[test]
    fn readable_norms() {
        let mut n = NormInfo::default();
        assert!(!is_readable_norm(&n));
        n.enbez = Some("Inhaltsübersicht".into());
        assert!(!is_readable_norm(&n));
        n.enbez = Some("§ 1".into());
        assert!(is_readable_norm(&n));
    }

    #[test]
    fn names_are_summarized() {
        let names: Vec<String> = ["BGB", "ZPO", "StGB", "HGB", "GVG", "AO"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(summarize_names(&names[..2], 4), "BGB, ZPO");
        assert_eq!(summarize_names(&names[..4], 4), "BGB, ZPO, StGB, HGB");
        assert_eq!(
            summarize_names(&names, 4),
            "BGB, ZPO, StGB, HGB und 2 weitere"
        );
    }

    #[test]
    fn update_check_interval() {
        let now = chrono::Local::now();
        assert!(update_check_due("", now, 24));
        assert!(update_check_due("gestern", now, 24));
        let recent = (now - chrono::Duration::hours(1)).to_rfc3339();
        assert!(!update_check_due(&recent, now, 24));
        let old = (now - chrono::Duration::hours(25)).to_rfc3339();
        assert!(update_check_due(&old, now, 24));
        let future = (now + chrono::Duration::hours(5)).to_rfc3339();
        assert!(!update_check_due(&future, now, 24));
    }
}
