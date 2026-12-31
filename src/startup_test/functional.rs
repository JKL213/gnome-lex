// SPDX-License-Identifier: LGPL-3.0-or-later

use std::{path::PathBuf, time::Duration};

use adw::prelude::*;
use gtk::{gio, glib, subclass::prelude::ObjectSubclassIsExt};

use crate::{cards, db::Database, importer, window::LexWindow};

const NOTE: &str = "Rechtsfähigkeit und Volljährigkeit unterscheiden.";

pub(super) async fn seed() {
    gio::spawn_blocking(|| {
        let home = PathBuf::from(std::env::var_os("GESETZE_TEST_HOME").unwrap());
        assert_eq!(glib::user_data_dir(), home.join("data"));
        let path = Database::default_path();
        let db = Database::open(&path).unwrap();
        assert!(db.laws().unwrap().is_empty());
        assert!(db.card_decks(cards::today()).unwrap().is_empty());
        drop(db);
        let xml = std::fs::read_to_string(home.join("gesetz.xml")).unwrap();
        let report = importer::import_xml(&path, "bgb", &xml).unwrap();
        assert_eq!(report.norms, 3); // Kopfdatensatz und zwei Paragrafen
        let db = Database::open(&path).unwrap();
        db.insert_annotation(&crate::model::Annotation {
            id: 0,
            law: "bgb".into(),
            norm: "§ 1".into(),
            paragraph: 0,
            start: 0,
            end: 3,
            quote: "Die".into(),
            kind: crate::model::AnnotationKind::Note,
            color: None,
            note: Some(NOTE.into()),
            target: None,
            created: String::new(),
            modified: String::new(),
            orphaned: false,
        })
        .unwrap();
        let summary = cards::import::import_package(
            &path,
            &home.join("Grundlagen.apkg"),
            &cards::import::media_root(),
            cards::today(),
        )
        .unwrap();
        assert_eq!((summary.decks, summary.added), (1, 2));
        println!("QA: XML, Inline-Notiz und Anki-Paket gespeichert");
    })
    .await
    .unwrap();
}

async fn wait_for(description: &str, ready: impl Fn() -> bool) {
    for _ in 0..150 {
        if ready() {
            return;
        }
        glib::timeout_future(Duration::from_millis(100)).await;
    }
    panic!("Zeitüberschreitung: {description}");
}

async fn capture(widget: &impl IsA<gtk::Widget>, name: &str) {
    let widget = widget.as_ref();

    let paintable = gtk::WidgetPaintable::new(Some(widget));
    widget.queue_draw();
    glib::timeout_future(Duration::from_millis(650)).await;
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, widget.width().into(), widget.height().into());
    let Some(node) = snapshot.to_node().or_else(|| {
        // Hintergrundfenster bekommen auf manchen Compositors keine weiteren Frames.
        widget.allocate(widget.width(), widget.height(), -1, None);
        let snapshot = gtk::Snapshot::new();
        let mut child = widget.first_child();
        while let Some(item) = child {
            widget.snapshot_child(&item, &snapshot);
            child = item.next_sibling();
        }
        snapshot.to_node()
    }) else {
        eprintln!("::warning::Keine GTK-Aufnahme für {name}");
        return;
    };
    let renderer = gtk::gsk::CairoRenderer::new();
    if let Err(err) = renderer.realize_for_display(&widget.display()) {
        eprintln!("::warning::Renderer für {name}: {err}");
        return;
    }
    let png = renderer.render_texture(&node, None).save_to_png_bytes();
    renderer.unrealize();
    let path = PathBuf::from(std::env::var_os("GESETZE_TEST_HOME").unwrap())
        .join("screenshots")
        .join(format!("{name}.png"));
    let result = gio::spawn_blocking(move || std::fs::write(path, png)).await;
    if !matches!(result, Ok(Ok(()))) {
        eprintln!("::warning::Aufnahme {name} konnte nicht gespeichert werden");
    }
}

pub(super) async fn verify(window: &LexWindow) {
    let (first, second) = gio::spawn_blocking(|| {
        let db = Database::open(&Database::default_path()).unwrap();
        let law = db.law_by_slug("bgb").unwrap().unwrap();
        let hits = db.search("Geburt", Some(law.id), 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].norm.enbez.as_deref(), Some("§ 1"));
        assert_eq!(
            db.annotations_for_norm("bgb", "§ 1").unwrap()[0]
                .note
                .as_deref(),
            Some(NOTE)
        );
        let decks = db.card_decks(cards::today()).unwrap();
        assert_eq!(decks.len(), 1);
        let cards = db.deck_cards(decks[0].id).unwrap();
        assert_eq!(cards.len(), 2);
        assert!(cards.iter().any(|c| c.back.contains("Geburt")));
        (
            hits[0].norm.id,
            db.norm_id_by_enbez(law.id, "§ 2").unwrap().unwrap(),
        )
    })
    .await
    .unwrap();
    let ui = window.imp();
    let settings = crate::settings::settings();
    settings.set_string("color-scheme", "light").unwrap();
    wait_for("Gesetz", || {
        ui.stack.visible_child_name().as_deref() == Some("law")
    })
    .await;
    window.show_norm_in_active(first);
    let reader = window.reader();
    wait_for("§ 1", || {
        reader.active_info().is_some_and(|p| p.norm.id == first)
    })
    .await;
    assert!(!adw::StyleManager::default().is_dark());
    capture(window, "02-norm-hell").await;
    settings.set_string("color-scheme", "dark").unwrap();
    wait_for("Dunkelmodus", || adw::StyleManager::default().is_dark()).await;
    capture(window, "03-norm-dunkel").await;
    settings.set_string("color-scheme", "light").unwrap();
    let bar = &ui.jump_bar;
    bar.set_query("Volljährigkeit");
    let popup = bar.imp().popover.get().unwrap();
    wait_for("Trefferliste", || {
        popup.is_mapped() && popup.imp().results.row_at_index(0).is_some()
    })
    .await;
    capture(popup, "04-suche").await;
    bar.jump_selected(true);
    wait_for("Geteilte Ansicht", || {
        reader.pane_info(0).is_some_and(|p| p.norm.id == first)
            && reader.pane_info(1).is_some_and(|p| p.norm.id == second)
    })
    .await;
    capture(window, "05-geteilt").await;
    gio::prelude::ActionGroupExt::activate_action(window, "mode", Some(&"cards".to_variant()));
    let deck = &ui.flashcards;
    wait_for("Kartenstapel", || {
        deck.is_mapped() && deck.imp().decks.borrow().len() == 1
    })
    .await;
    deck.test_command("open 0");
    wait_for("Lernmodus", || deck.is_studying()).await;
    capture(window, "06-karte").await;
    deck.test_command("flip");
    wait_for("Kartenrückseite", || deck.imp().flipped.get()).await;
    capture(window, "07-antwort").await;
    gio::prelude::ActionGroupExt::activate_action(
        &window.application().unwrap(),
        "preferences",
        None,
    );
    wait_for("Einstellungen", || window.visible_dialog().is_some()).await;
    let dialog = window.visible_dialog().unwrap();
    capture(&dialog, "08-einstellungen").await;
    println!("QA: Suche, Notiz, geteilte Ansicht, Lernkarten und Einstellungen geprüft");
}

pub(super) async fn empty(window: &LexWindow) {
    wait_for("Leeres Hauptfenster", || {
        window.imp().stack.visible_child_name().as_deref() == Some("empty")
    })
    .await;
    capture(window, "01-hauptfenster").await;
}

/// Das vollständige Archiv bleibt außerhalb des App-Bundles und der Nutzerdaten.
pub(super) async fn verify_bgb() {
    let home = PathBuf::from(std::env::var_os("GESETZE_TEST_HOME").unwrap());
    assert_eq!(glib::user_data_dir(), home.join("data"));
    let fixture = home.join("bgb.zip");
    let path = home.join("bgb-archiv.db");
    gio::spawn_blocking(move || {
        let bytes = std::fs::read(fixture).unwrap();
        let xml = importer::extract_xml(&bytes).unwrap();
        let report = importer::import_xml(&path, "bgb", &xml).unwrap();
        assert_eq!(report.builddate, "20261202215508");
        check_bgb(&path, report);
    })
    .await
    .unwrap();
    println!("BGB-Archivtest: vollständiges Original-ZIP importiert");
    if std::env::var("GESETZE_CHECK_BGB").as_deref() == Ok("1") {
        let path = home.join("bgb-live.db");
        let report = importer::install_law(path.clone(), "bgb", |_| {})
            .await
            .unwrap();
        gio::spawn_blocking(move || check_bgb(&path, report))
            .await
            .unwrap();
        println!("BGB-Livetest: HTTPS-Download und Import erfolgreich");
    }
}

fn check_bgb(path: &std::path::Path, report: importer::ImportReport) {
    let db = Database::open(path).unwrap();
    let law = db.law_by_slug("bgb").unwrap().unwrap();
    assert_eq!(law.doknr, "BJNR001950896");
    assert_eq!(law.jurabk, "BGB");
    assert!(report.norms > 2000, "Unvollständiges BGB");
    for paragraph in ["§ 1", "§ 433", "§ 2385"] {
        assert!(
            db.norm_id_by_enbez(law.id, paragraph).unwrap().is_some(),
            "{paragraph} fehlt"
        );
    }
    println!(
        "BGB: {} Normen, XML-Build {}",
        report.norms, report.builddate
    );
}
