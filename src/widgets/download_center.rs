// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Download-Center: listet alle bekannten Gesetzesquellen, getrennt nach
//! installiert und verfügbar, mit Stand-Vermerk und einer Schaltfläche, die
//! `win.download` mit dem Slug auslöst. Gesetze, für die eine neue Fassung
//! gefunden wurde, stehen gesammelt oben unter „Neue Fassungen“ (mit „Alle
//! aktualisieren“). Das Fenster ruft nach jedem Import und jeder Prüfung
//! [`LexDownloadCenter::refresh`] auf.

use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::{glib, CompositeTemplate};

use crate::importer::{SourceFormat, SOURCES};

mod row {
    use super::*;
    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/org/gnomelex/Gesetze/ui/download_row.ui")]
    pub struct LexDownloadRow {
        #[template_child]
        pub download: TemplateChild<gtk::Button>,
        #[template_child]
        pub emblem: TemplateChild<gtk::Image>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for LexDownloadRow {
        const NAME: &'static str = "LexDownloadRow";
        type Type = super::LexDownloadRow;
        type ParentType = adw::ActionRow;
        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }
        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }
    impl ObjectImpl for LexDownloadRow {}
    impl WidgetImpl for LexDownloadRow {}
    impl ListBoxRowImpl for LexDownloadRow {}
    impl PreferencesRowImpl for LexDownloadRow {}
    impl ActionRowImpl for LexDownloadRow {}
}
glib::wrapper! {
 pub struct LexDownloadRow(ObjectSubclass<row::LexDownloadRow>)
 @extends gtk::Widget,gtk::ListBoxRow,adw::PreferencesRow,adw::ActionRow,
 @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Actionable;
}
enum Group {
    Installed(adw::PreferencesGroup),
    Available(adw::ExpanderRow),
}
struct Entry {
    group: Group,
    row: LexDownloadRow,
    keywords: String,
}

use crate::model::LawInfo;

/// Ein installiertes Gesetz, für das auf dem Server eine neue Fassung liegt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUpdate {
    pub slug: String,
    /// Stand-Vermerk bzw. Build-Datum der neuen Fassung.
    pub stand: String,
}

impl PendingUpdate {
    /// Form in GSettings `pending-updates`: `slug<Tab>stand`.
    pub fn to_setting(&self) -> String {
        format!("{}\t{}", self.slug, self.stand)
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        let (slug, stand) = value.split_once('\t').unwrap_or((value, ""));
        (!slug.is_empty()).then(|| Self {
            slug: slug.to_owned(),
            stand: stand.to_owned(),
        })
    }
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/org/gnomelex/Gesetze/ui/download_center.ui")]
    pub struct LexDownloadCenter {
        #[template_child]
        pub updates_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub installed_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub available_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub de_group: TemplateChild<adw::ExpanderRow>,
        #[template_child]
        pub by_group: TemplateChild<adw::ExpanderRow>,
        #[template_child]
        pub bb_group: TemplateChild<adw::ExpanderRow>,
        #[template_child]
        pub nw_group: TemplateChild<adw::ExpanderRow>,
        #[template_child]
        pub sn_group: TemplateChild<adw::ExpanderRow>,
        #[template_child]
        pub search: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub by_emblem: TemplateChild<gtk::Image>,
        #[template_child]
        pub bb_emblem: TemplateChild<gtk::Image>,
        #[template_child]
        pub nw_emblem: TemplateChild<gtk::Image>,
        #[template_child]
        pub sn_emblem: TemplateChild<gtk::Image>,

        pub(super) rows: RefCell<Vec<Entry>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LexDownloadCenter {
        const NAME: &'static str = "LexDownloadCenter";
        type Type = super::LexDownloadCenter;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for LexDownloadCenter {}
    impl WidgetImpl for LexDownloadCenter {}
    impl AdwDialogImpl for LexDownloadCenter {}
}

glib::wrapper! {
    pub struct LexDownloadCenter(ObjectSubclass<imp::LexDownloadCenter>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for LexDownloadCenter {
    fn default() -> Self {
        Self::new()
    }
}

impl LexDownloadCenter {
    pub fn new() -> Self {
        let dialog: Self = glib::Object::new();
        let imp = dialog.imp();
        for (code, group, image) in [
            ("BY", &imp.by_group, &imp.by_emblem),
            ("BB", &imp.bb_group, &imp.bb_emblem),
            ("NW", &imp.nw_group, &imp.nw_emblem),
            ("SN", &imp.sn_group, &imp.sn_emblem),
        ] {
            if !set_emblem(image, code) {
                group.remove(&**image);
            }
        }

        dialog.imp().search.connect_search_changed(glib::clone!(
            #[weak]
            dialog,
            move |_| dialog.filter()
        ));
        dialog
    }
    fn regions(&self) -> [(&'static str, &adw::ExpanderRow); 5] {
        let imp = self.imp();
        [
            ("DE", &imp.de_group),
            ("BY", &imp.by_group),
            ("BB", &imp.bb_group),
            ("NW", &imp.nw_group),
            ("SN", &imp.sn_group),
        ]
    }
    fn filter(&self) {
        let imp = self.imp();
        let query = imp.search.text().trim().to_lowercase();
        let rows = imp.rows.borrow();
        for e in rows.iter() {
            e.row.set_visible(
                query
                    .split_whitespace()
                    .all(|word| e.keywords.contains(word)),
            );
        }
        for group in [&*imp.updates_group, &*imp.installed_group] {
            group.set_visible(rows.iter().any(|e| {
                matches!(&e.group, Group::Installed(g) if g == group) && e.row.get_visible()
            }));
        }
        let mut available = false;
        for (_, region) in self.regions() {
            let show = rows.iter().any(|e| {
                matches!(&e.group, Group::Available(g) if g == region) && e.row.get_visible()
            });
            region.set_visible(show);
            if !query.is_empty() {
                region.set_expanded(show);
            }
            available |= show;
        }
        imp.available_group.set_visible(available);
    }

    /// Baut die Zeilen anhand der installierten Gesetze und der
    /// ausstehenden neuen Fassungen neu auf.
    pub fn refresh(&self, laws: &[LawInfo], pending: &[PendingUpdate]) {
        let imp = self.imp();
        for Entry { group, row, .. } in imp.rows.borrow_mut().drain(..) {
            match group {
                Group::Installed(g) => g.remove(&row),
                Group::Available(g) => g.remove(&row),
            }
        }
        let mut rows = Vec::new();
        for source in SOURCES {
            let installed = laws.iter().find(|l| l.slug == source.slug);
            let update = installed.and_then(|_| pending.iter().find(|p| p.slug == source.slug));
            let (subtitle, button_label) = match (installed, update) {
                (Some(law), Some(update)) => (
                    gettext("{abbrev} · neue Fassung: {stand}")
                        .replace("{abbrev}", &law.jurabk)
                        .replace("{stand}", &update.stand),
                    gettext("Aktualisieren"),
                ),
                (Some(law), None) => (installed_subtitle(law), gettext("Aktualisieren")),
                (None, _) => (
                    gettext("{abbrev} · nicht installiert").replace("{abbrev}", source.abbrev),
                    gettext("Herunterladen"),
                ),
            };
            let Some((_, region)) = self
                .regions()
                .into_iter()
                .find(|(code, _)| *code == source.jurisdiction)
            else {
                continue;
            };
            let row: LexDownloadRow = glib::Object::new();
            let button = &row.imp().download;
            button.set_label(&button_label);
            button.set_action_target_value(Some(&source.slug.to_variant()));
            let origin = match source.format {
                SourceFormat::FederalXmlZip => "gesetze-im-internet.de",
                SourceFormat::StateMarkdown { portal, .. } => portal,
            };
            button.set_tooltip_text(Some(
                &gettext("{abbrev} herunterladen · Textquelle: {source}")
                    .replace("{abbrev}", source.abbrev)
                    .replace("{source}", origin),
            ));
            if installed.is_none() || update.is_some() {
                button.add_css_class("suggested-action");
            }
            row.set_title(&glib::markup_escape_text(source.name));
            let subtitle = if installed.is_some() {
                format!("{subtitle} · {}", region.title())
            } else {
                subtitle
            };
            row.set_subtitle(&glib::markup_escape_text(&subtitle));
            if installed.is_none() || !set_emblem(&row.imp().emblem, source.jurisdiction) {
                row.remove(&*row.imp().emblem);
            }
            let group = if installed.is_some() {
                let group = if update.is_some() {
                    &*imp.updates_group
                } else {
                    &*imp.installed_group
                };

                group.add(&row);
                Group::Installed(group.clone())
            } else {
                region.add_row(&row);
                Group::Available(region.clone())
            };
            let keywords = format!(
                "{} {} {} {}",
                source.name,
                source.abbrev,
                source.jurisdiction,
                region.title()
            )
            .to_lowercase();
            rows.push(Entry {
                group,
                row,
                keywords,
            });
        }
        *imp.rows.borrow_mut() = rows;
        self.filter();
    }
}

// Nur für die Verwendung freigegebene amtliche SVGs ins GResource aufnehmen.
fn set_emblem(image: &gtk::Image, code: &str) -> bool {
    let path = format!("/org/gnomelex/Gesetze/emblems/{code}.svg");
    if gtk::gio::resources_get_info(&path, gtk::gio::ResourceLookupFlags::NONE).is_ok() {
        image.set_resource(Some(&path));
        image.set_visible(true);
        true
    } else {
        false
    }
}

/// Untertitel einer installierten Fassung: Kürzel, Stand und Importdatum.
fn installed_subtitle(law: &LawInfo) -> String {
    let mut parts = vec![law.jurabk.clone()];
    if let Some(stand) = &law.stand {
        parts.push(stand.clone());
    }
    if let Some(date) = law.imported_at.get(..10) {
        parts.push(gettext("importiert am {date}").replace("{date}", &format_iso_date(date)));
    }
    parts.join(" · ")
}

/// `JJJJ-MM-TT` → `TT.MM.JJJJ`, sonst unverändert.
fn format_iso_date(date: &str) -> String {
    match chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d") {
        Ok(d) => d.format("%d.%m.%Y").to_string(),
        Err(_) => date.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Benötigt eine grafische Sitzung"]
    fn download_dialog() {
        adw::init().unwrap();
        gtk::gio::resources_register_include!("gesetze.gresource").unwrap();
        let dialog = LexDownloadCenter::new();
        dialog.refresh(&[], &[]);
        let imp = dialog.imp();
        assert_eq!(imp.rows.borrow().len(), SOURCES.len());
        imp.search.set_text("BauO NRW");
        dialog.filter();
        assert!(imp.nw_group.is_expanded());
        assert_eq!(
            imp.rows
                .borrow()
                .iter()
                .filter(|e| e.row.get_visible())
                .count(),
            1
        );
        dialog.refresh(
            &[LawInfo {
                slug: "nw-32203".into(),
                ..Default::default()
            }],
            &[],
        );
        assert!(imp.installed_group.get_visible());
        assert!(!imp.nw_group.get_visible());
    }

    #[test]
    fn subtitle_lists_abbrev_stand_and_date() {
        let law = LawInfo {
            jurabk: "ZPO".into(),
            stand: Some("zuletzt geändert …".into()),
            imported_at: "2026-10-07T12:39:24".into(),
            ..Default::default()
        };
        assert_eq!(
            installed_subtitle(&law),
            "ZPO · zuletzt geändert … · importiert am 07.10.2026"
        );
        assert_eq!(format_iso_date("kaputt"), "kaputt");
    }

    #[test]
    fn pending_update_roundtrip() {
        let update = PendingUpdate {
            slug: "bgb".into(),
            stand: "zuletzt geändert durch Art. 1 G v. 1.1.2026".into(),
        };
        assert_eq!(
            PendingUpdate::from_setting(&update.to_setting()),
            Some(update)
        );
        assert_eq!(
            PendingUpdate::from_setting("zpo"),
            Some(PendingUpdate {
                slug: "zpo".into(),
                stand: String::new()
            })
        );
        assert_eq!(PendingUpdate::from_setting(""), None);
    }
}
