// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Änderungen-Modus: Vergleich der Gesetzesfassungen nach Art von Git.
//! Links steht der Graph der eingespielten Fassungen (je Gesetz ein Zweig,
//! je Fassung ein Punkt), rechts der Vergleich: je geänderter Norm eine
//! Karte mit entfernten (rot, „−“) und eingefügten (grün, „+“) Zeilen,
//! innerhalb geänderter Zeilen sind die betroffenen Wörter hinterlegt.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, gio, glib, graphene, pango, CompositeTemplate};

use super::commit_graph::{LexCommitGraph, LANE_COLORS};
use crate::db::Database;
use crate::model::text::paragraph_label;
use crate::versions::diff::{Line, Piece};
use crate::versions::{
    self, amendment_subject, graph, ChangeKind, FileDiff, Stat, Summary, VersionInfo,
};

/// Wählbare Aufbewahrungsdauer in Tagen (0 = unbegrenzt).
pub const RETENTION_CHOICES: [u32; 5] = [90, 180, 365, 730, 0];

/// Anzeigename einer Aufbewahrungsdauer aus [`RETENTION_CHOICES`].
pub fn retention_label(days: u32) -> String {
    match days {
        0 => gettext("Unbegrenzt"),
        90 => gettext("3 Monate"),
        180 => gettext("6 Monate"),
        365 => gettext("1 Jahr"),
        730 => gettext("2 Jahre"),
        _ => ngettext("{n} Tag", "{n} Tage", days).replace("{n}", &days.to_string()),
    }
}

/// Farben der Hinterlegung geänderter Wörter (Pango-Markup, mit Deckkraft).
const WORD_ADDED: &str = "#2ea043";
const WORD_REMOVED: &str = "#f0524b";
/// Ab so vielen betroffenen Normen ist die Übersicht zunächst eingeklappt.
const FILE_LIST_COLLAPSE: usize = 12;
/// Karten, die je Durchlauf der Hauptschleife gebaut werden.
const CARD_CHUNK: usize = 8;
/// Mehr Zeilen zeigt eine Karte nicht (sehr große Tabellen).
const MAX_CARD_LINES: usize = 400;
/// Kästchen der Statistikleiste.
const STAT_BOXES: usize = 5;

type OpenCallback = Box<dyn Fn(&str, &str)>;

/// Karten, die noch auf ihren Aufbau warten.
pub struct Pending {
    files: Rc<Vec<FileDiff>>,
    next: usize,
    /// Slug des Gesetzes (für „in der Leseansicht öffnen“).
    law: String,
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/org/gnomelex/Gesetze/ui/changes.ui")]
    pub struct LexChanges {
        #[template_child]
        pub stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub empty_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub split: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub graph_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub footer_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub diff_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub scope_group: TemplateChild<adw::ToggleGroup>,
        #[template_child]
        pub diff_scroll: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub diff_clamp: TemplateChild<adw::Clamp>,
        #[template_child]
        pub diff_box: TemplateChild<gtk::Box>,
        /// Fassungen in der Reihenfolge der Liste (neueste zuerst).
        pub versions: RefCell<Vec<VersionInfo>>,
        /// Farbindex des Zweigs je Gesetz (Slug).
        pub colors: RefCell<HashMap<String, usize>>,
        /// Gewählte Fassung.
        pub selected: Cell<Option<i64>>,
        /// Die Liste wird gerade neu aufgebaut; Auswahlsignale ruhen.
        pub rebuilding: Cell<bool>,
        /// Karten der geänderten Normen in Leserichtung.
        pub cards: RefCell<Vec<gtk::Widget>>,
        pub pending: RefCell<Option<Pending>>,
        /// Kennungen zum Verwerfen überholter Antworten.
        pub list_serial: Cell<u64>,
        pub diff_serial: Cell<u64>,
        pub on_open: RefCell<Option<OpenCallback>>,
        pub actions: OnceCell<gio::SimpleActionGroup>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LexChanges {
        const NAME: &'static str = "LexChanges";
        type Type = super::LexChanges;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for LexChanges {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.setup_actions();
            obj.setup_widgets();
            obj.setup_keys();
        }
    }

    impl WidgetImpl for LexChanges {}
    impl BinImpl for LexChanges {}
}

glib::wrapper! {
    pub struct LexChanges(ObjectSubclass<imp::LexChanges>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for LexChanges {
    fn default() -> Self {
        Self::new()
    }
}

impl LexChanges {
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// Rückruf für „in der Leseansicht öffnen“: Slug des Gesetzes und
    /// Bezeichnung der Norm.
    pub fn connect_open(&self, f: impl Fn(&str, &str) + 'static) {
        self.imp().on_open.replace(Some(Box::new(f)));
    }

    /// Setzt den Fokus in die Liste der Fassungen.
    pub fn focus_list(&self) {
        let list = &self.imp().graph_list;
        match list.selected_row() {
            Some(row) => {
                row.grab_focus();
            }
            None => {
                list.grab_focus();
            }
        }
    }

    fn retention_days() -> u32 {
        crate::settings::settings()
            .int("changes-retention-days")
            .max(0) as u32
    }

    // ------------------------------------------------------------------
    // Aufbau
    // ------------------------------------------------------------------

    fn setup_actions(&self) {
        let group = gio::SimpleActionGroup::new();
        for (name, forward) in [("next", true), ("prev", false)] {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_, _| this.step(forward)
            ));
            group.add_action(&action);
        }
        self.insert_action_group("changes", Some(&group));
        self.imp().actions.set(group).ok();
    }

    fn setup_widgets(&self) {
        let imp = self.imp();
        imp.graph_list.connect_row_selected(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, row| {
                if this.imp().rebuilding.get() {
                    return;
                }
                let id = row
                    .and_then(|r| usize::try_from(r.index()).ok())
                    .and_then(|i| this.imp().versions.borrow().get(i).map(|v| v.id));
                if this.imp().selected.replace(id) != id {
                    this.load_diff();
                }
            }
        ));
        // Bei eingeklappter Ansicht führt erst das Aktivieren zum Vergleich.
        imp.graph_list.connect_row_activated(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, _| this.imp().split.set_show_content(true)
        ));
        imp.scope_group.connect_active_name_notify(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.load_diff()
        ));
        crate::settings::settings().connect_changed(
            Some("changes-retention-days"),
            glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_, _| this.refresh()
            ),
        );
    }

    /// J/N und K/P springen zur nächsten bzw. vorherigen geänderten Norm.
    fn setup_keys(&self) {
        let controller = gtk::EventControllerKey::new();
        controller.connect_key_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| {
                let blocking = gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK;
                if modifiers.intersects(blocking) {
                    return glib::Propagation::Proceed;
                }
                match key {
                    gdk::Key::j | gdk::Key::J | gdk::Key::n | gdk::Key::N => this.step(true),
                    gdk::Key::k | gdk::Key::K | gdk::Key::p | gdk::Key::P => this.step(false),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            }
        ));
        self.add_controller(controller);
    }

    // ------------------------------------------------------------------
    // Liste der Fassungen
    // ------------------------------------------------------------------

    /// Liest die Fassungen neu ein. Zuvor werden Fassungen entfernt, die
    /// älter sind als die eingestellte Aufbewahrungsdauer.
    pub fn refresh(&self) {
        let imp = self.imp();
        let serial = imp.list_serial.get() + 1;
        imp.list_serial.set(serial);
        let days = Self::retention_days();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let path = Database::default_path();
                let result = gio::spawn_blocking(move || -> rusqlite::Result<Vec<VersionInfo>> {
                    let db = Database::open(&path)?;
                    let pruned = db.prune_versions(days)?;
                    if pruned > 0 {
                        log::info!("{pruned} Fassungen jenseits der Aufbewahrungsdauer entfernt");
                    }
                    db.versions()
                })
                .await;
                if this.imp().list_serial.get() != serial {
                    return;
                }
                match result {
                    Ok(Ok(versions)) => this.set_versions(versions),
                    Ok(Err(err)) => log::warn!("Fassungen konnten nicht gelesen werden: {err}"),
                    Err(_) => log::warn!("Lesen der Fassungen wurde abgebrochen"),
                }
            }
        ));
    }

    fn set_versions(&self, all: Vec<VersionInfo>) {
        let imp = self.imp();
        let known_laws = {
            let mut laws: Vec<&str> = all.iter().map(|v| v.law.as_str()).collect();
            laws.sort_unstable();
            laws.dedup();
            laws.len()
        };
        let (shown, quiet) = versions::with_history(all);
        let entries: Vec<graph::Entry> = shown
            .iter()
            .map(|v| graph::Entry {
                law: v.law.clone(),
                act: v.act_key(),
                initial: v.initial,
            })
            .collect();
        let rows = graph::layout(&entries);
        let lanes = graph::lane_count(&rows);
        let colors: HashMap<String, usize> = shown
            .iter()
            .zip(&rows)
            .map(|(v, r)| (v.law.clone(), r.color))
            .collect();

        imp.rebuilding.set(true);
        imp.graph_list.remove_all();
        for (version, row) in shown.iter().zip(rows) {
            imp.graph_list
                .append(&build_version_row(version, row, lanes));
        }
        let days = Self::retention_days();
        let keep = if days == 0 {
            gettext("Änderungen werden unbegrenzt aufbewahrt.")
        } else {
            gettext("Änderungen werden {dauer} aufbewahrt.")
                .replace("{dauer}", &retention_label(days))
        };
        let footer = if quiet > 0 {
            let unchanged = ngettext(
                "{n} weiteres Gesetz ist seit dem Erstimport unverändert.",
                "{n} weitere Gesetze sind seit dem Erstimport unverändert.",
                quiet as u32,
            )
            .replace("{n}", &quiet.to_string());
            format!("{unchanged} {keep}")
        } else {
            keep.clone()
        };
        imp.footer_label.set_label(&footer);
        imp.empty_page.set_description(Some(&if known_laws == 0 {
            gettext("Laden Sie zuerst ein Gesetz herunter. Sobald später eine neue Fassung eingespielt wird, zeigt diese Ansicht, was sich geändert hat.")
        } else {
            format!(
                "{} {keep}",
                gettext("Sobald eine neue Fassung eines Gesetzes eingespielt wird, zeigt diese Ansicht Norm für Norm, was sich geändert hat.")
            )
        }));

        let previous = imp.selected.get();
        let index = previous
            .and_then(|id| shown.iter().position(|v| v.id == id))
            .or((!shown.is_empty()).then_some(0));
        imp.selected.set(index.map(|i| shown[i].id));
        imp.stack
            .set_visible_child_name(if shown.is_empty() { "empty" } else { "main" });
        imp.versions.replace(shown);
        imp.colors.replace(colors);
        if let Some(row) = index.and_then(|i| imp.graph_list.row_at_index(i as i32)) {
            imp.graph_list.select_row(Some(&row));
        }
        imp.rebuilding.set(false);
        self.load_diff();
    }

    fn selected_version(&self) -> Option<VersionInfo> {
        let id = self.imp().selected.get()?;
        self.imp()
            .versions
            .borrow()
            .iter()
            .find(|v| v.id == id)
            .cloned()
    }

    fn range_scope(&self) -> bool {
        self.imp().scope_group.active_name().as_deref() == Some("range")
    }

    // ------------------------------------------------------------------
    // Vergleich
    // ------------------------------------------------------------------

    fn clear_diff(&self) {
        let imp = self.imp();
        imp.pending.replace(None);
        imp.cards.borrow_mut().clear();
        while let Some(child) = imp.diff_box.first_child() {
            imp.diff_box.remove(&child);
        }
    }

    /// Lädt den Vergleich zur gewählten Fassung bzw. zum ganzen Zeitraum.
    fn load_diff(&self) {
        let imp = self.imp();
        let serial = imp.diff_serial.get() + 1;
        imp.diff_serial.set(serial);
        let Some(version) = self.selected_version() else {
            imp.diff_box.remove_css_class("loading");
            self.clear_diff();
            return;
        };
        let range = self.range_scope();
        // Bis der neue Vergleich da ist, steht noch der alte: abblenden, damit
        // er nicht für die gewählte Fassung gehalten wird.
        imp.diff_box.add_css_class("loading");
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let path = Database::default_path();
                let (id, law) = (version.id, version.law.clone());
                let result = gio::spawn_blocking(move || -> rusqlite::Result<Vec<FileDiff>> {
                    let db = Database::open(&path)?;
                    let changes = if range {
                        db.law_changes(&law)?
                    } else {
                        db.version_changes(id)?
                    };
                    // Der wortweise Vergleich läuft hier, nicht im Hauptthread.
                    Ok(changes.iter().map(|c| c.file_diff()).collect())
                })
                .await;
                if this.imp().diff_serial.get() != serial {
                    return;
                }
                this.imp().diff_box.remove_css_class("loading");
                match result {
                    Ok(Ok(files)) => this.render(&version, range, files),
                    Ok(Err(err)) => log::warn!("Vergleich konnte nicht gelesen werden: {err}"),
                    Err(_) => log::warn!("Lesen des Vergleichs wurde abgebrochen"),
                }
            }
        ));
    }

    fn render(&self, version: &VersionInfo, range: bool, files: Vec<FileDiff>) {
        let imp = self.imp();
        self.clear_diff();
        imp.diff_scroll.vadjustment().set_value(0.0);
        let summary = files.iter().fold(Summary::default(), |mut s, f| {
            match f.change.kind() {
                ChangeKind::Added => s.added += 1,
                ChangeKind::Removed => s.removed += 1,
                ChangeKind::Modified => s.modified += 1,
            }
            s.stat.insertions += f.stat.insertions;
            s.stat.deletions += f.stat.deletions;
            s
        });
        imp.diff_title.set_title(&version.abbrev);
        imp.diff_title.set_subtitle(&if range {
            gettext("Gesamter Zeitraum")
        } else {
            version_title(version)
        });
        imp.diff_box
            .append(&self.build_head(version, range, &summary));
        if files.is_empty() {
            let text = if version.initial && !range {
                gettext("Mit dieser Fassung beginnt die Aufzeichnung. Was sich danach geändert hat, zeigen die Fassungen darüber.")
            } else if range {
                gettext("Im aufbewahrten Zeitraum hat sich der Wortlaut dieses Gesetzes nicht geändert.")
            } else {
                gettext("Der Wortlaut der Normen ist unverändert; geändert hat sich nur der Stand-Vermerk.")
            };
            let note = gtk::Label::builder()
                .label(text)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .xalign(0.0)
                .build();
            note.add_css_class("dim-label");
            imp.diff_box.append(&note);
            self.update_nav_actions();
            return;
        }
        imp.diff_box.append(&self.build_file_list(&files));
        imp.pending.replace(Some(Pending {
            files: Rc::new(files),
            next: 0,
            law: version.law.clone(),
        }));
        self.build_cards(CARD_CHUNK);
        self.schedule_cards(imp.diff_serial.get());
        self.update_nav_actions();
    }

    fn update_nav_actions(&self) {
        let has_files = self.imp().pending.borrow().is_some();
        if let Some(group) = self.imp().actions.get() {
            for name in ["next", "prev"] {
                if let Some(action) = group
                    .lookup_action(name)
                    .and_downcast::<gio::SimpleAction>()
                {
                    action.set_enabled(has_files);
                }
            }
        }
    }

    /// Kopf des Vergleichs, angelehnt an den Kopf von `git show`.
    fn build_head(&self, version: &VersionInfo, range: bool, summary: &Summary) -> gtk::Widget {
        let imp = self.imp();
        let law_versions: Vec<VersionInfo> = imp
            .versions
            .borrow()
            .iter()
            .filter(|v| v.law == version.law)
            .cloned()
            .collect();
        let newest = law_versions.first().unwrap_or(version);
        let oldest = law_versions.last().unwrap_or(version);
        let color = imp.colors.borrow().get(&version.law).copied().unwrap_or(0);

        let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
        head.add_css_class("commit-head");

        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        top.append(&lane_chip(&version.abbrev, color));
        let reference = if range {
            format!("{}..{}", oldest.hash, newest.hash)
        } else {
            format!("commit {}", version.hash)
        };
        let hash = gtk::Label::builder().label(reference).xalign(0.0).build();
        hash.add_css_class("commit-hash");
        top.append(&hash);
        head.append(&top);

        let title_text = if range {
            gettext("Alle Änderungen seit dem {datum}")
                .replace("{datum}", &local_date(&oldest.recorded))
        } else {
            version_title(version)
        };
        let title = gtk::Label::builder()
            .label(title_text)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        title.add_css_class("title-2");
        head.append(&title);

        let mut meta = vec![version.title.clone()];
        if range {
            let n = law_versions.len();
            meta.push(
                ngettext("{n} Fassung", "{n} Fassungen", n as u32).replace("{n}", &n.to_string()),
            );
            if let Some(subject) = newest.subject() {
                meta.push(gettext("Stand: {stand}").replace("{stand}", &subject));
            }
        } else {
            meta.push(
                gettext("eingespielt am {datum}")
                    .replace("{datum}", &local_date(&version.recorded)),
            );
            if let Some(previous) = version.previous_stand.as_deref() {
                meta.push(
                    gettext("vorher: {stand}").replace("{stand}", &amendment_subject(previous)),
                );
            }
        }
        let meta_label = gtk::Label::builder()
            .label(meta.join(" \u{b7} "))
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        meta_label.add_css_class("dim-label");
        head.append(&meta_label);

        if summary.norms() > 0 {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            line.set_margin_top(6);
            let text = gtk::Label::builder()
                .label(summary_text(summary))
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .xalign(0.0)
                .hexpand(true)
                .build();
            line.append(&text);
            line.append(&stat_widget(summary.stat));
            head.append(&line);
        }
        head.upcast()
    }

    /// Übersicht der betroffenen Normen; ein Klick springt zur Karte.
    fn build_file_list(&self, files: &[FileDiff]) -> gtk::Widget {
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("boxed-list");
        let rows = files.iter().enumerate().map(|(index, file)| {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&file.change.label))
                .subtitle(glib::markup_escape_text(
                    file.change.title().unwrap_or_default(),
                ))
                .subtitle_lines(1)
                .activatable(true)
                .build();
            row.add_prefix(&kind_badge(file.change.kind()));
            row.add_suffix(&stat_widget(file.stat));
            row.connect_activated(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.scroll_to_card(index)
            ));
            row
        });
        if files.len() > FILE_LIST_COLLAPSE {
            let n = files.len();
            let expander = adw::ExpanderRow::builder()
                .title(
                    ngettext("{n} betroffene Norm", "{n} betroffene Normen", n as u32)
                        .replace("{n}", &n.to_string()),
                )
                .build();
            for row in rows {
                expander.add_row(&row);
            }
            list.append(&expander);
        } else {
            for row in rows {
                list.append(&row);
            }
        }
        list.upcast()
    }

    /// Baut die nächsten `count` Karten.
    fn build_cards(&self, count: usize) {
        let imp = self.imp();
        let (files, start, law) = match imp.pending.borrow().as_ref() {
            Some(p) => (p.files.clone(), p.next, p.law.clone()),
            None => return,
        };
        let end = (start + count).min(files.len());
        for file in &files[start..end] {
            let card = self.build_card(file, &law);
            imp.diff_box.append(&card);
            imp.cards.borrow_mut().push(card);
        }
        if let Some(pending) = imp.pending.borrow_mut().as_mut() {
            pending.next = end;
        }
    }

    /// Baut die übrigen Karten portionsweise, damit große Vergleiche die
    /// Oberfläche nicht anhalten.
    fn schedule_cards(&self, serial: u64) {
        let done = self
            .imp()
            .pending
            .borrow()
            .as_ref()
            .is_none_or(|p| p.next >= p.files.len());
        if done {
            return;
        }
        glib::idle_add_local_once(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move || {
                if this.imp().diff_serial.get() != serial {
                    return;
                }
                this.build_cards(CARD_CHUNK);
                this.schedule_cards(serial);
            }
        ));
    }

    /// Karte einer Norm, entspricht einer Datei in `git diff`.
    fn build_card(&self, file: &FileDiff, law: &str) -> gtk::Widget {
        let change = &file.change;
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("diff-file");
        card.set_overflow(gtk::Overflow::Hidden);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        header.add_css_class("diff-file-header");
        header.append(&kind_badge(change.kind()));
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.set_hexpand(true);
        let mut markup = format!("<b>{}</b>", glib::markup_escape_text(&change.label));
        if let Some(title) = change.title() {
            markup.push_str(&format!("  {}", glib::markup_escape_text(title)));
        }
        let name = gtk::Label::builder()
            .label(markup)
            .use_markup(true)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        names.append(&name);
        if !change.context.is_empty() {
            let context = gtk::Label::builder()
                .label(&change.context)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .xalign(0.0)
                .build();
            context.add_css_class("caption");
            context.add_css_class("dim-label");
            names.append(&context);
        }
        header.append(&names);
        header.append(&stat_widget(file.stat));
        if change.kind() != ChangeKind::Removed {
            let open = gtk::Button::builder()
                .icon_name("paragraph-symbolic")
                .tooltip_text(gettext("In der Leseansicht öffnen"))
                .valign(gtk::Align::Center)
                .build();
            open.add_css_class("flat");
            let (law, label) = (law.to_owned(), change.label.clone());
            open.connect_clicked(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_| {
                    if let Some(open) = this.imp().on_open.borrow().as_ref() {
                        open(&law, &label);
                    }
                }
            ));
            header.append(&open);
        }
        card.append(&header);

        if let Some(title) = &file.title {
            card.append(&hunk_header(&format!("@@ {} @@", gettext("Überschrift"))));
            if title.old.iter().any(|p| !p.text.is_empty()) {
                card.append(&line_row(
                    LineKind::Removed,
                    &pieces_markup(&title.old, WORD_REMOVED),
                ));
            }
            if title.new.iter().any(|p| !p.text.is_empty()) {
                card.append(&line_row(
                    LineKind::Added,
                    &pieces_markup(&title.new, WORD_ADDED),
                ));
            }
        }
        let empty = Vec::new();
        let old_lines = change.old.as_ref().map_or(&empty, |t| &t.lines);
        let new_lines = change.new.as_ref().map_or(&empty, |t| &t.lines);
        // Abschnitte des Normtexts, danach die der Fußnoten, je mit Kopfzeile.
        let modified = change.kind() == ChangeKind::Modified;
        let text_sections = file.hunks.iter().map(|hunk| {
            let mut header = hunk.header();
            // Bei ganz neuen oder entfallenen Normen sagt der Absatz nichts.
            let paragraph = modified
                .then(|| hunk_paragraph(hunk, old_lines, new_lines))
                .flatten();
            if let Some(paragraph) = paragraph {
                header.push_str("  ");
                header.push_str(&gettext("Absatz {n}").replace("{n}", &paragraph));
            }
            (header, hunk)
        });
        let note_sections = file
            .note_hunks
            .iter()
            .map(|hunk| (format!("{}  {}", hunk.header(), gettext("Fußnoten")), hunk));
        let total: usize = file
            .hunks
            .iter()
            .chain(&file.note_hunks)
            .map(|h| h.lines.len())
            .sum();
        let mut shown = 0usize;
        'hunks: for (header, hunk) in text_sections.chain(note_sections) {
            card.append(&hunk_header(&header));
            for line in &hunk.lines {
                if shown >= MAX_CARD_LINES {
                    let rest = total - shown;
                    card.append(&hunk_header(
                        &ngettext("… {n} weitere Zeile", "… {n} weitere Zeilen", rest as u32)
                            .replace("{n}", &rest.to_string()),
                    ));
                    break 'hunks;
                }
                shown += 1;
                card.append(&match line {
                    Line::Context { text, .. } => {
                        line_row(LineKind::Context, &glib::markup_escape_text(text))
                    }
                    Line::Removed { pieces, .. } => {
                        line_row(LineKind::Removed, &pieces_markup(pieces, WORD_REMOVED))
                    }
                    Line::Added { pieces, .. } => {
                        line_row(LineKind::Added, &pieces_markup(pieces, WORD_ADDED))
                    }
                });
            }
        }
        card.upcast()
    }

    // ------------------------------------------------------------------
    // Blättern durch die geänderten Normen
    // ------------------------------------------------------------------

    /// Obere Kante der Karte im Rollbereich.
    fn card_top(&self, card: &gtk::Widget) -> Option<f64> {
        card.compute_point(&*self.imp().diff_clamp, &graphene::Point::new(0.0, 0.0))
            .map(|p| f64::from(p.y()))
    }

    /// Rollt zur Karte `index`; fehlende Karten werden vorher gebaut.
    fn scroll_to_card(&self, index: usize) {
        let imp = self.imp();
        let built = imp.cards.borrow().len();
        if index >= built {
            self.build_cards(index + 1 - built);
        }
        let Some(card) = imp.cards.borrow().get(index).cloned() else {
            return;
        };
        // Frisch gebaute Karten haben erst nach dem nächsten Layout eine Lage
        // und eine Höhe; so lange von Bild zu Bild warten.
        let attempts = Cell::new(0u32);
        card.add_tick_callback(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move |card, _| {
                attempts.set(attempts.get() + 1);
                if card.height() == 0 && attempts.get() < 60 {
                    return glib::ControlFlow::Continue;
                }
                if let Some(top) = this.card_top(card.upcast_ref()) {
                    this.imp()
                        .diff_scroll
                        .vadjustment()
                        .set_value((top - 12.0).max(0.0));
                }
                glib::ControlFlow::Break
            }
        ));
    }

    /// Springt zur nächsten (`forward`) oder vorherigen geänderten Norm,
    /// gemessen an der aktuellen Rollposition.
    fn step(&self, forward: bool) {
        let imp = self.imp();
        let position = imp.diff_scroll.vadjustment().value();
        let tops: Vec<f64> = imp
            .cards
            .borrow()
            .iter()
            .filter_map(|c| self.card_top(c))
            .collect();
        let target = if forward {
            tops.iter().position(|top| *top - 12.0 > position + 4.0)
        } else {
            tops.iter().rposition(|top| *top - 12.0 < position - 4.0)
        };
        match target {
            Some(index) => self.scroll_to_card(index),
            None if forward => {
                // Hinter der letzten gebauten Karte können weitere warten.
                let next = tops.len();
                let more = imp
                    .pending
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| next < p.files.len());
                if more {
                    self.scroll_to_card(next);
                }
            }
            None => imp.diff_scroll.vadjustment().set_value(0.0),
        }
    }

    /// Nur für Tests: „select <Zeile>“, „scope version|range“, „next“,
    /// „prev“, „file <Nr>“, „show“ (Vergleich bei eingeklappter Ansicht).
    pub fn test_command(&self, command: &str) {
        let imp = self.imp();
        let mut parts = command.split_whitespace();
        let name = parts.next().unwrap_or_default();
        let arg = parts.next();
        let number = arg.and_then(|a| a.parse::<usize>().ok());
        match name {
            "select" => {
                if let Some(row) = number.and_then(|n| imp.graph_list.row_at_index(n as i32)) {
                    imp.graph_list.select_row(Some(&row));
                }
            }
            "scope" => {
                if let Some(scope) = arg.filter(|s| matches!(*s, "version" | "range")) {
                    imp.scope_group.set_active_name(Some(scope));
                }
            }
            "next" => self.step(true),
            "prev" => self.step(false),
            "file" => {
                if let Some(n) = number {
                    self.scroll_to_card(n);
                }
            }
            "show" => imp.split.set_show_content(true),
            "list" => imp.split.set_show_content(false),
            _ => log::warn!("Unbekannter Testbefehl für Änderungen: {command}"),
        }
    }
}

// ----------------------------------------------------------------------
// Bausteine
// ----------------------------------------------------------------------

/// Zeile einer Fassung: Graphzelle, Titel (das ändernde Gesetz), darunter
/// Gesetz, Datum und Umfang. Die neueste Fassung trägt den Zweignamen.
fn build_version_row(version: &VersionInfo, row: graph::Row, lanes: usize) -> gtk::ListBoxRow {
    let (head, color) = (row.head, row.color);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    content.append(&LexCommitGraph::new(row, lanes));

    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_valign(gtk::Align::Center);
    text.set_hexpand(true);
    text.set_margin_top(8);
    text.set_margin_bottom(8);
    text.set_margin_end(10);

    let first = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let title = gtk::Label::builder()
        .label(version_title(version))
        .ellipsize(pango::EllipsizeMode::End)
        .xalign(0.0)
        .hexpand(true)
        .build();
    title.add_css_class("commit-title");
    first.append(&title);
    if head {
        first.append(&lane_chip(&version.abbrev, color));
    }
    text.append(&first);

    let second = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let meta = gtk::Label::builder()
        .label(format!(
            "{} \u{b7} {}",
            version.abbrev,
            local_date(&version.recorded)
        ))
        .ellipsize(pango::EllipsizeMode::End)
        .xalign(0.0)
        .hexpand(true)
        .build();
    meta.add_css_class("caption");
    meta.add_css_class("dim-label");
    second.append(&meta);
    let stat = version.summary.stat;
    if stat.insertions > 0 {
        let plus = gtk::Label::new(Some(&format!("+{}", stat.insertions)));
        plus.add_css_class("diff-plus");
        plus.add_css_class("caption");
        second.append(&plus);
    }
    if stat.deletions > 0 {
        let minus = gtk::Label::new(Some(&format!("\u{2212}{}", stat.deletions)));
        minus.add_css_class("diff-minus");
        minus.add_css_class("caption");
        second.append(&minus);
    }
    text.append(&second);
    content.append(&text);

    let mut tooltip = vec![format!("{} \u{b7} {}", version.abbrev, version.title)];
    if let Some(stand) = version.stand.as_deref().filter(|s| !s.is_empty()) {
        tooltip.push(stand.to_owned());
    }
    tooltip.push(format!("commit {}", version.hash));
    let list_row = gtk::ListBoxRow::builder().child(&content).build();
    list_row.set_tooltip_text(Some(&tooltip.join("\n")));
    list_row
}

/// Titel einer Fassung in Liste und Kopf.
fn version_title(version: &VersionInfo) -> String {
    if version.initial {
        gettext("Ausgangsfassung")
    } else {
        version
            .subject()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| gettext("Neue Fassung"))
    }
}

/// Datum des Einspielens in Ortszeit.
fn local_date(recorded: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(recorded) {
        Ok(time) => time
            .with_timezone(&chrono::Local)
            .format("%d.%m.%Y")
            .to_string(),
        Err(_) => recorded.to_owned(),
    }
}

/// „3 Normen betroffen: 1 geändert, 1 neu, 1 entfallen“.
fn summary_text(summary: &Summary) -> String {
    let fill = |text: String, n: usize| text.replace("{n}", &n.to_string());
    let mut parts = Vec::new();
    if summary.modified > 0 {
        parts.push(fill(
            ngettext("{n} geändert", "{n} geändert", summary.modified as u32),
            summary.modified,
        ));
    }
    if summary.added > 0 {
        parts.push(fill(
            ngettext("{n} neu", "{n} neu", summary.added as u32),
            summary.added,
        ));
    }
    if summary.removed > 0 {
        parts.push(fill(
            ngettext("{n} entfallen", "{n} entfallen", summary.removed as u32),
            summary.removed,
        ));
    }
    let total = summary.norms();
    format!(
        "{}: {}",
        fill(
            ngettext("{n} Norm betroffen", "{n} Normen betroffen", total as u32),
            total
        ),
        parts.join(", ")
    )
}

/// Zweigname in der Farbe der Spur.
fn lane_chip(abbrev: &str, color: usize) -> gtk::Label {
    let chip = gtk::Label::new(Some(abbrev));
    chip.add_css_class("lane-chip");
    chip.add_css_class(&format!("lane-{}", color % LANE_COLORS.len()));
    chip.set_valign(gtk::Align::Center);
    chip
}

/// „+12 −3“ mit der Kästchenleiste der Git-Statistik.
fn stat_widget(stat: Stat) -> gtk::Box {
    let widget = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    widget.add_css_class("diff-stat");
    widget.set_valign(gtk::Align::Center);
    if stat.insertions > 0 {
        let plus = gtk::Label::new(Some(&format!("+{}", stat.insertions)));
        plus.add_css_class("diff-plus");
        widget.append(&plus);
    }
    if stat.deletions > 0 {
        let minus = gtk::Label::new(Some(&format!("\u{2212}{}", stat.deletions)));
        minus.add_css_class("diff-minus");
        widget.append(&minus);
    }
    let (added, removed) = stat.boxes(STAT_BOXES);
    let boxes = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    boxes.set_valign(gtk::Align::Center);
    for i in 0..STAT_BOXES {
        let square = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        square.add_css_class("stat-box");
        if i < added {
            square.add_css_class("add");
        } else if i < added + removed {
            square.add_css_class("del");
        }
        boxes.append(&square);
    }
    widget.append(&boxes);
    widget.set_tooltip_text(Some(
        &gettext("Eingefügte Wörter: {ins} · entfernte Wörter: {del}")
            .replace("{ins}", &stat.insertions.to_string())
            .replace("{del}", &stat.deletions.to_string()),
    ));
    widget
}

/// Kennzeichen der Änderungsart: Plus, Minus oder Punkt im farbigen Quadrat.
fn kind_badge(kind: ChangeKind) -> gtk::Label {
    let (text, class, tooltip) = match kind {
        ChangeKind::Added => ("+", "added", gettext("Neu eingefügt")),
        ChangeKind::Removed => ("\u{2212}", "removed", gettext("Entfallen")),
        ChangeKind::Modified => ("\u{2022}", "modified", gettext("Geändert")),
    };
    let badge = gtk::Label::new(Some(text));
    badge.add_css_class("diff-badge");
    badge.add_css_class(class);
    badge.set_valign(gtk::Align::Center);
    badge.set_tooltip_text(Some(&tooltip));
    badge
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Context,
    Removed,
    Added,
}

/// Kopfzeile eines Abschnitts („@@ −3 +3,2 @@ Absatz 2“).
fn hunk_header(text: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    label.add_css_class("diff-hunk");
    label
}

/// Eine Zeile des Vergleichs: Vorzeichen in der Randspalte, daneben der Text.
fn line_row(kind: LineKind, markup: &str) -> gtk::Box {
    let (sign, class) = match kind {
        LineKind::Context => (" ", "ctx"),
        LineKind::Removed => ("\u{2212}", "del"),
        LineKind::Added => ("+", "add"),
    };
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.add_css_class("diff-line");
    row.add_css_class(class);
    let sign_label = gtk::Label::new(Some(sign));
    sign_label.add_css_class("diff-sign");
    sign_label.set_valign(gtk::Align::Fill);
    sign_label.set_yalign(0.0);
    row.append(&sign_label);
    let text = gtk::Label::builder()
        .label(markup)
        .use_markup(true)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .wrap_mode(pango::WrapMode::WordChar)
        .xalign(0.0)
        .hexpand(true)
        .build();
    text.add_css_class("diff-text");
    if kind == LineKind::Context {
        // Unveränderte Absätze dienen nur der Orientierung.
        text.set_lines(2);
        text.set_ellipsize(pango::EllipsizeMode::End);
    } else {
        text.set_selectable(true);
    }
    row.append(&text);
    row
}

/// Pango-Markup einer Zeile; geänderte Wörter sind hinterlegt. Ist die
/// ganze Zeile neu oder entfernt, genügt die Zeilenfarbe.
fn pieces_markup(pieces: &[Piece], color: &str) -> String {
    let partial = pieces.iter().any(|p| !p.changed);
    let mut out = String::new();
    for piece in pieces {
        let text = glib::markup_escape_text(&piece.text);
        if piece.changed && partial {
            out.push_str(&format!(
                "<span bgcolor=\"{color}\" bgalpha=\"42%\">{text}</span>"
            ));
        } else {
            out.push_str(&text);
        }
    }
    out
}

/// Absatznummer, in der die erste Änderung des Abschnitts liegt – wie der
/// Funktionsname in der Kopfzeile eines Git-Abschnitts.
fn hunk_paragraph(
    hunk: &versions::diff::Hunk,
    old_lines: &[String],
    new_lines: &[String],
) -> Option<String> {
    let (lines, line_no) = hunk.lines.iter().find_map(|line| match line {
        Line::Added { new_no, .. } => Some((new_lines, *new_no)),
        Line::Removed { old_no, .. } => Some((old_lines, *old_no)),
        Line::Context { .. } => None,
    })?;
    lines[..line_no.min(lines.len())]
        .iter()
        .rev()
        .find_map(|line| paragraph_label(line))
        .map(|label| label.trim_matches(|c| c == '(' || c == ')').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::versions::diff::hunks;

    #[test]
    fn markup_highlights_only_partial_changes() {
        let piece = |text: &str, changed| Piece {
            text: text.into(),
            changed,
        };
        let partial = pieces_markup(&[piece("a < ", false), piece("b", true)], WORD_ADDED);
        assert_eq!(
            partial,
            "a &lt; <span bgcolor=\"#2ea043\" bgalpha=\"42%\">b</span>"
        );
        assert_eq!(
            pieces_markup(&[piece("ganz neu", true)], WORD_ADDED),
            "ganz neu"
        );
    }

    #[test]
    fn hunk_header_names_the_enclosing_paragraph() {
        let lines = |items: &[&str]| -> Vec<String> { items.iter().map(|s| (*s).into()).collect() };
        let old = lines(&["(1) Eins.", "(2) Zwei:", "1. alt,", "2. bleibt."]);
        let new = lines(&["(1) Eins.", "(2) Zwei:", "1. neu,", "2. bleibt."]);
        let hunks = hunks(&old, &new, 1);
        assert_eq!(hunk_paragraph(&hunks[0], &old, &new).as_deref(), Some("2"));
        let plain_old = lines(&["Ohne Absatznummer."]);
        let plain_new = lines(&["Ohne Absatzzählung."]);
        let hunks = super::versions::diff::hunks(&plain_old, &plain_new, 1);
        assert_eq!(hunk_paragraph(&hunks[0], &plain_old, &plain_new), None);
    }

    #[test]
    fn retention_choices_have_labels() {
        for days in RETENTION_CHOICES {
            assert!(!retention_label(days).is_empty());
        }
        assert!(RETENTION_CHOICES.contains(&versions::DEFAULT_RETENTION_DAYS));
    }

    #[test]
    fn dates_are_shown_in_local_time() {
        assert_eq!(local_date("kaputt"), "kaputt");
        assert_eq!(local_date("2026-07-01T12:00:00Z").len(), 10);
    }
}
