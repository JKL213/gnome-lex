// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Fassungen der Gesetze in der Datenbank: Bei jedem Import wird die neue
//! Fassung mit der vorherigen verglichen; festgehalten werden die Fassung
//! (Tabelle `law_versions`) und der alte und neue Wortlaut der geänderten
//! Normen (`norm_changes`), jeweils samt Fußnoten. Der vollständige Text
//! früherer Fassungen wird nicht aufbewahrt.

use std::collections::HashMap;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use super::{Database, Result};
use crate::model::text::{Block, Footnote};
use crate::versions::{
    assign_keys, compare, compose, norm_lines, note_lines, reorder, short_hash, NormChange,
    NormSnapshot, NormText, Stat, Summary, VersionInfo,
};

pub(super) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS law_versions (
    id INTEGER PRIMARY KEY,
    law TEXT NOT NULL,
    abbrev TEXT NOT NULL,
    title TEXT NOT NULL,
    stand TEXT,
    previous_stand TEXT,
    builddate TEXT NOT NULL,
    recorded TEXT NOT NULL,
    initial INTEGER NOT NULL DEFAULT 0,
    hash TEXT NOT NULL,
    modified INTEGER NOT NULL DEFAULT 0,
    added INTEGER NOT NULL DEFAULT 0,
    removed INTEGER NOT NULL DEFAULT 0,
    insertions INTEGER NOT NULL DEFAULT 0,
    deletions INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS law_versions_law ON law_versions(law, recorded);
CREATE TABLE IF NOT EXISTS norm_changes (
    id INTEGER PRIMARY KEY,
    version_id INTEGER NOT NULL REFERENCES law_versions(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    label TEXT NOT NULL,
    position INTEGER NOT NULL,
    context TEXT NOT NULL,
    anchor TEXT,
    old_text TEXT,
    new_text TEXT
);
CREATE INDEX IF NOT EXISTS norm_changes_version ON norm_changes(version_id, position);
"#;

const VERSION_COLUMNS: &str = "id, law, abbrev, title, stand, previous_stand, builddate, recorded,
     initial, hash, modified, added, removed, insertions, deletions";

/// Zeitstempel in UTC; als Text sortierbar.
const TIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

fn utc_now() -> String {
    Utc::now().format(TIME_FORMAT).to_string()
}

/// Rechnet einen Importzeitpunkt (RFC 3339 mit Zeitzone oder nur Datum) in
/// die sortierbare UTC-Schreibweise um.
fn to_utc(stamp: &str) -> String {
    if let Ok(time) = DateTime::parse_from_rfc3339(stamp) {
        return time.with_timezone(&Utc).format(TIME_FORMAT).to_string();
    }
    if let Ok(date) = NaiveDate::parse_from_str(stamp, "%Y-%m-%d") {
        return format!("{date}T00:00:00Z");
    }
    utc_now()
}

/// Angaben und Wortlaut eines Gesetzes, wie es gerade in der Datenbank steht.
pub(super) struct LawState {
    abbrev: String,
    title: String,
    stand: Option<String>,
    builddate: String,
    /// Prüfsumme der Quelle, wo der Importer eine liefert (Landesrecht).
    content_hash: Option<String>,
    imported_at: String,
    norms: Vec<NormSnapshot>,
}

impl LawState {
    /// Stammt `other` aus derselben Quelldatei? Dann kann ein abweichender
    /// Text nur von einer geänderten Aufbereitung im Importer herrühren.
    fn same_source(&self, other: &LawState) -> bool {
        self.stand == other.stand
            && self.builddate == other.builddate
            && self.content_hash == other.content_hash
    }
}

/// Angaben des Gesetzes `slug` ohne Normtext, dazu seine ID.
fn law_meta(conn: &Connection, slug: &str) -> Result<Option<(i64, LawState)>> {
    conn.query_row(
        "SELECT id, jurabk, title, stand, builddate, imported_at, content_hash
         FROM laws WHERE slug = ?1",
        [slug],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                LawState {
                    abbrev: r.get(1)?,
                    title: r.get(2)?,
                    stand: r.get(3)?,
                    builddate: r.get(4)?,
                    imported_at: r.get(5)?,
                    content_hash: r.get(6)?,
                    norms: Vec::new(),
                },
            ))
        },
    )
    .optional()
}

/// Liest das Gesetz `slug` für den späteren Vergleich; `None`, wenn es noch
/// nicht installiert ist.
pub(super) fn law_state(conn: &Connection, slug: &str) -> Result<Option<LawState>> {
    let Some((law_id, mut state)) = law_meta(conn, slug)? else {
        return Ok(None);
    };
    state.norms = snapshots(conn, law_id)?;
    Ok(Some(state))
}

/// Lesbare Normen eines Gesetzes mit Gliederungspfad und Textzeilen.
/// Rahmennorm und Inhaltsübersicht bleiben außen vor: Die Übersicht ändert
/// sich mit jeder eingefügten Norm und sagt nichts über den Wortlaut.
fn snapshots(conn: &Connection, law_id: i64) -> Result<Vec<NormSnapshot>> {
    let units: HashMap<i64, (Option<i64>, String)> = conn
        .prepare("SELECT id, parent_id, bez FROM units WHERE law_id = ?1")?
        .query_map([law_id], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<Result<_>>()?;
    let path = |unit: Option<i64>| -> String {
        let mut parts: Vec<&str> = Vec::new();
        let mut current = unit;
        // Die Tiefe ist begrenzt; die Schranke schützt vor Zyklen in defekten Daten.
        for _ in 0..16 {
            let Some((parent, bez)) = current.and_then(|id| units.get(&id)) else {
                break;
            };
            if !bez.trim().is_empty() {
                parts.push(bez.trim());
            }
            current = *parent;
        }
        parts.reverse();
        parts.join(" \u{203a} ")
    };
    struct Row {
        label: String,
        title: Option<String>,
        position: i64,
        unit: Option<i64>,
        blocks: String,
        footnotes: String,
        notes: String,
    }
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT enbez, titel, position, unit_id, blocks, footnotes, fussnoten FROM norms
             WHERE law_id = ?1 AND enbez IS NOT NULL AND enbez <> 'Inhaltsübersicht'
             ORDER BY position",
        )?
        .query_map([law_id], |r| {
            Ok(Row {
                label: r.get(0)?,
                title: r.get(1)?,
                position: r.get(2)?,
                unit: r.get(3)?,
                blocks: r.get(4)?,
                footnotes: r.get(5)?,
                notes: r.get(6)?,
            })
        })?
        .collect::<Result<_>>()?;
    let labels: Vec<String> = rows.iter().map(|r| r.label.clone()).collect();
    let keys = assign_keys(&labels);
    Ok(rows
        .into_iter()
        .zip(keys)
        .map(|(row, key)| {
            let blocks: Vec<Block> = serde_json::from_str(&row.blocks).unwrap_or_default();
            let footnotes: Vec<Footnote> = serde_json::from_str(&row.footnotes).unwrap_or_default();
            let notes: Vec<Block> = serde_json::from_str(&row.notes).unwrap_or_default();
            NormSnapshot {
                key,
                label: row.label,
                position: row.position,
                context: path(row.unit),
                text: NormText {
                    title: row
                        .title
                        .map(|t| t.trim().to_owned())
                        .filter(|t| !t.is_empty()),
                    lines: norm_lines(&blocks),
                    notes: note_lines(&footnotes, &notes),
                },
            }
        })
        .collect())
}

struct NewVersion<'a> {
    law: &'a str,
    abbrev: &'a str,
    title: &'a str,
    stand: Option<&'a str>,
    previous_stand: Option<&'a str>,
    builddate: &'a str,
    recorded: &'a str,
    initial: bool,
    changes: &'a [NormChange],
}

fn insert_version(conn: &Connection, v: &NewVersion<'_>) -> Result<i64> {
    let summary = Summary::of(v.changes);
    let hash = short_hash(&[v.law, v.stand.unwrap_or(""), v.builddate, v.recorded]);
    conn.execute(
        "INSERT INTO law_versions (law, abbrev, title, stand, previous_stand, builddate, recorded,
                                   initial, hash, modified, added, removed, insertions, deletions)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            v.law,
            v.abbrev,
            v.title,
            v.stand,
            v.previous_stand,
            v.builddate,
            v.recorded,
            v.initial,
            hash,
            summary.modified as i64,
            summary.added as i64,
            summary.removed as i64,
            summary.stat.insertions as i64,
            summary.stat.deletions as i64,
        ],
    )?;
    let version_id = conn.last_insert_rowid();
    let mut stmt = conn.prepare(
        "INSERT INTO norm_changes
             (version_id, key, label, position, context, anchor, old_text, new_text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    let json = |text: &Option<NormText>| {
        text.as_ref()
            .map(|t| serde_json::to_string(t).unwrap_or_else(|_| "{}".into()))
    };
    for change in v.changes {
        stmt.execute(params![
            version_id,
            change.key,
            change.label,
            change.position,
            change.context,
            change.anchor,
            json(&change.old),
            json(&change.new),
        ])?;
    }
    Ok(version_id)
}

fn has_versions(conn: &Connection, slug: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM law_versions WHERE law = ?1)",
        [slug],
        |r| r.get(0),
    )
}

/// Hält die gerade importierte Fassung von `slug` fest. `before` ist der
/// Zustand vor dem Import (siehe [`law_state`]).
///
/// Der Erstimport wird zur Ausgangsfassung. Spätere Importe ergeben nur dann
/// eine neue Fassung, wenn sich Normtext oder Stand-Vermerk geändert haben;
/// ein bloßer Neuaufbau der Quelldatei bleibt unsichtbar, ebenso der
/// erneute Import derselben Quelldatei.
pub(super) fn record_version(
    conn: &Connection,
    slug: &str,
    before: Option<LawState>,
) -> Result<()> {
    let Some(after) = law_state(conn, slug)? else {
        return Ok(());
    };
    let known = has_versions(conn, slug)?;
    let now = utc_now();
    let Some(before) = before else {
        if !known {
            insert_version(
                conn,
                &NewVersion {
                    law: slug,
                    abbrev: &after.abbrev,
                    title: &after.title,
                    stand: after.stand.as_deref(),
                    previous_stand: None,
                    builddate: &after.builddate,
                    recorded: &now,
                    initial: true,
                    changes: &[],
                },
            )?;
        }
        return Ok(());
    };
    if !known {
        // Gesetz aus der Zeit vor dem Fassungsvergleich: Ausgangsfassung nachtragen.
        insert_version(
            conn,
            &NewVersion {
                law: slug,
                abbrev: &before.abbrev,
                title: &before.title,
                stand: before.stand.as_deref(),
                previous_stand: None,
                builddate: &before.builddate,
                recorded: &to_utc(&before.imported_at),
                initial: true,
                changes: &[],
            },
        )?;
    }
    // Dieselbe Quelle noch einmal importiert (etwa nach einer Korrektur am
    // Importer): keine neue Fassung, sonst erschiene die geänderte
    // Aufbereitung als Gesetzesänderung.
    if before.same_source(&after) {
        return Ok(());
    }
    let changes = compare(&before.norms, &after.norms);
    if changes.is_empty() && before.stand == after.stand {
        return Ok(());
    }
    insert_version(
        conn,
        &NewVersion {
            law: slug,
            abbrev: &after.abbrev,
            title: &after.title,
            stand: after.stand.as_deref(),
            previous_stand: before.stand.as_deref(),
            builddate: &after.builddate,
            recorded: &now,
            initial: false,
            changes: &changes,
        },
    )?;
    Ok(())
}

/// Schema 4: Bereits installierte Gesetze bekommen ihre Ausgangsfassung, damit
/// die nächste Aktualisierung einen Vergleich ergibt.
pub(super) fn record_existing_laws(conn: &Connection) -> Result<()> {
    let slugs: Vec<String> = conn
        .prepare("SELECT slug FROM laws WHERE slug NOT IN (SELECT law FROM law_versions)")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_>>()?;
    for slug in slugs {
        // Der Normtext wird hier nicht gebraucht.
        let Some((_, law)) = law_meta(conn, &slug)? else {
            continue;
        };
        insert_version(
            conn,
            &NewVersion {
                law: &slug,
                abbrev: &law.abbrev,
                title: &law.title,
                stand: law.stand.as_deref(),
                previous_stand: None,
                builddate: &law.builddate,
                recorded: &to_utc(&law.imported_at),
                initial: true,
                changes: &[],
            },
        )?;
    }
    Ok(())
}

fn row_to_version(r: &rusqlite::Row<'_>) -> Result<VersionInfo> {
    let count = |i: usize| -> Result<usize> { Ok(r.get::<_, i64>(i)?.max(0) as usize) };
    Ok(VersionInfo {
        id: r.get(0)?,
        law: r.get(1)?,
        abbrev: r.get(2)?,
        title: r.get(3)?,
        stand: r.get(4)?,
        previous_stand: r.get(5)?,
        builddate: r.get(6)?,
        recorded: r.get(7)?,
        initial: r.get(8)?,
        hash: r.get(9)?,
        summary: Summary {
            modified: count(10)?,
            added: count(11)?,
            removed: count(12)?,
            stat: Stat {
                insertions: count(13)?,
                deletions: count(14)?,
            },
        },
    })
}

fn row_to_change(r: &rusqlite::Row<'_>) -> Result<NormChange> {
    let text = |i: usize| -> Result<Option<NormText>> {
        Ok(r.get::<_, Option<String>>(i)?
            .map(|json| serde_json::from_str(&json).unwrap_or_default()))
    };
    Ok(NormChange {
        key: r.get(0)?,
        label: r.get(1)?,
        position: r.get(2)?,
        context: r.get(3)?,
        anchor: r.get(4)?,
        old: text(5)?,
        new: text(6)?,
    })
}

impl Database {
    /// Alle festgehaltenen Fassungen, neueste zuerst.
    pub fn versions(&self) -> Result<Vec<VersionInfo>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {VERSION_COLUMNS} FROM law_versions ORDER BY recorded DESC, id DESC"
        ))?;
        let rows = stmt.query_map([], row_to_version)?;
        rows.collect()
    }

    /// Geänderte Normen einer Fassung in Leserichtung.
    pub fn version_changes(&self, version_id: i64) -> Result<Vec<NormChange>> {
        let mut stmt = self.conn.prepare(
            "SELECT key, label, position, context, anchor, old_text, new_text FROM norm_changes
             WHERE version_id = ?1 ORDER BY position, id",
        )?;
        let rows = stmt.query_map([version_id], row_to_change)?;
        rows.collect()
    }

    /// Alle Änderungen des Gesetzes `slug` über den aufbewahrten Zeitraum als
    /// ein Vergleich: älteste bekannte Fassung gegen die aktuelle.
    pub fn law_changes(&self, slug: &str) -> Result<Vec<NormChange>> {
        let ids: Vec<i64> = self
            .conn
            .prepare("SELECT id FROM law_versions WHERE law = ?1 ORDER BY recorded, id")?
            .query_map([slug], |r| r.get(0))?
            .collect::<Result<_>>()?;
        let mut per_version = Vec::with_capacity(ids.len());
        for id in ids {
            per_version.push(self.version_changes(id)?);
        }
        // In die Reihenfolge des Gesetzes bringen, wie es heute installiert ist.
        let labels: Vec<String> = self
            .conn
            .prepare(
                "SELECT n.enbez FROM norms n JOIN laws l ON l.id = n.law_id
                 WHERE l.slug = ?1 AND n.enbez IS NOT NULL AND n.enbez <> 'Inhaltsübersicht'
                 ORDER BY n.position",
            )?
            .query_map([slug], |r| r.get(0))?
            .collect::<Result<_>>()?;
        Ok(reorder(compose(&per_version), &assign_keys(&labels)))
    }

    /// Entfernt Fassungen, die älter als `days` Tage sind (0 = unbegrenzt
    /// aufbewahren). Die neueste Fassung jedes Gesetzes bleibt stets erhalten.
    /// Liefert die Zahl der entfernten Fassungen.
    pub fn prune_versions(&self, days: u32) -> Result<usize> {
        if days == 0 {
            return Ok(0);
        }
        let cutoff = (Utc::now() - Duration::days(i64::from(days)))
            .format(TIME_FORMAT)
            .to_string();
        self.conn.execute(
            "DELETE FROM law_versions
             WHERE recorded < ?1
               AND id NOT IN (
                   SELECT v.id FROM law_versions v
                   WHERE NOT EXISTS (
                       SELECT 1 FROM law_versions newer
                       WHERE newer.law = v.law
                         AND (newer.recorded > v.recorded
                              OR (newer.recorded = v.recorded AND newer.id > v.id))))",
            [cutoff],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{sample_law, second_law};
    use crate::importer::xml::ParsedLaw;
    use crate::versions::ChangeKind;

    /// Beispielgesetz, wie es die Quelle nach einem Neuaufbau am Tag `day`
    /// lieferte (eigenes Build-Datum, sonst gälte es als dieselbe Datei).
    fn revision(text_433: &str, day: u32) -> ParsedLaw {
        let mut law = sample_law(text_433);
        law.meta.builddate = format!("202701{day:02}");
        law
    }

    fn age_version(db: &Database, id: i64, days: i64) {
        let stamp = (Utc::now() - Duration::days(days))
            .format(TIME_FORMAT)
            .to_string();
        db.conn
            .execute(
                "UPDATE law_versions SET recorded = ?1 WHERE id = ?2",
                params![stamp, id],
            )
            .unwrap();
    }

    #[test]
    fn first_import_is_the_initial_version() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let versions = db.versions().unwrap();
        assert_eq!(versions.len(), 1);
        let v = &versions[0];
        assert!(v.initial);
        assert_eq!((v.law.as_str(), v.abbrev.as_str()), ("bgb", "BGB"));
        assert_eq!(v.hash.len(), 7);
        assert_eq!(v.summary.norms(), 0);
        assert!(db.version_changes(v.id).unwrap().is_empty());
    }

    #[test]
    fn update_records_changed_norms_with_old_and_new_text() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Der Käufer zahlt den Preis."))
            .unwrap();
        let mut updated = sample_law("(2) Der Käufer zahlt den vereinbarten Kaufpreis.");
        updated.meta.stand = Some("zuletzt geändert durch Art. 1 G v. 1.2.2027 I Nr. 5".into());
        db.replace_law("bgb", &updated).unwrap();

        let versions = db.versions().unwrap();
        assert_eq!(versions.len(), 2);
        let v = &versions[0];
        assert!(!v.initial && versions[1].initial);
        assert_eq!(v.previous_stand.as_deref(), Some("Stand A"));
        assert_eq!(v.subject().as_deref(), Some("Art. 1 G v. 1.2.2027 I Nr. 5"));
        assert_eq!(
            (v.summary.modified, v.summary.added, v.summary.removed),
            (1, 0, 0)
        );
        assert_eq!(v.summary.stat.insertions, 2);
        assert_eq!(v.summary.stat.deletions, 1);

        let changes = db.version_changes(v.id).unwrap();
        assert_eq!(changes.len(), 1);
        let c = &changes[0];
        assert_eq!(c.label, "§ 433");
        assert_eq!(c.kind(), ChangeKind::Modified);
        assert_eq!(c.context, "Buch 1 \u{203a} Abschnitt 1");
        assert_eq!(c.title(), Some("Vertragstypische Pflichten"));
        assert_eq!(
            c.old.as_ref().unwrap().lines[1],
            "(2) Der Käufer zahlt den Preis."
        );
        assert_eq!(
            c.new.as_ref().unwrap().lines[1],
            "(2) Der Käufer zahlt den vereinbarten Kaufpreis."
        );
        let hunks = c.hunks();
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].header(), "@@ \u{2212}1,2 +1,2 @@");
    }

    #[test]
    fn reimport_without_changes_adds_no_version() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Gleich.")).unwrap();
        let mut rebuilt = sample_law("(2) Gleich.");
        rebuilt.meta.builddate = "20270101".into();
        db.replace_law("bgb", &rebuilt).unwrap();
        assert_eq!(db.versions().unwrap().len(), 1);
        // Neuer Stand-Vermerk ohne Textänderung ist eine eigene Fassung.
        rebuilt.meta.stand = Some("Stand B".into());
        db.replace_law("bgb", &rebuilt).unwrap();
        let versions = db.versions().unwrap();
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].summary.norms(), 0);
    }

    #[test]
    fn reimport_of_the_same_source_is_not_a_legal_change() {
        // Gleiche Quelldatei, anderer Text: Das kann nur eine geänderte
        // Aufbereitung im Importer sein und darf nicht als Fassung erscheinen.
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Alte Aufbereitung."))
            .unwrap();
        db.replace_law("bgb", &sample_law("(2) Neue Aufbereitung."))
            .unwrap();
        assert_eq!(db.versions().unwrap().len(), 1);
        // Die nächste echte Fassung vergleicht gegen den neu aufbereiteten Text.
        db.replace_law("bgb", &revision("(2) Neue Aufbereitung, geändert.", 1))
            .unwrap();
        let versions = db.versions().unwrap();
        assert_eq!(versions.len(), 2);
        let changes = db.version_changes(versions[0].id).unwrap();
        assert_eq!(
            changes[0].old.as_ref().unwrap().lines[1],
            "(2) Neue Aufbereitung."
        );
    }

    #[test]
    fn whole_period_follows_the_order_of_the_installed_law() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Eins.")).unwrap();
        // Erst ändert sich § 433 (hinten) …
        db.replace_law("bgb", &revision("(2) Zwei.", 1)).unwrap();
        // … dann kommt vorn eine Norm hinzu und § 1 ändert sich.
        let mut third = revision("(2) Zwei.", 2);
        let mut inserted = third.norms[0].clone();
        inserted.enbez = Some("§ 0".into());
        inserted.doknr = "X0".into();
        third.norms.insert(0, inserted);
        third.norms[1].titel = Some("Neue Überschrift".into());
        db.replace_law("bgb", &third).unwrap();
        let labels: Vec<String> = db
            .law_changes("bgb")
            .unwrap()
            .into_iter()
            .map(|c| c.label)
            .collect();
        assert_eq!(labels, vec!["§ 0", "§ 1", "§ 433"]);
    }

    #[test]
    fn added_and_removed_norms_are_recorded() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Text.")).unwrap();
        let mut updated = revision("(2) Text.", 1);
        updated.norms[0].enbez = Some("§ 1a".into());
        db.replace_law("bgb", &updated).unwrap();
        let v = &db.versions().unwrap()[0];
        assert_eq!((v.summary.added, v.summary.removed), (1, 1));
        let kinds: Vec<(String, ChangeKind)> = db
            .version_changes(v.id)
            .unwrap()
            .into_iter()
            .map(|c| (c.label.clone(), c.kind()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("§ 1".to_owned(), ChangeKind::Removed),
                ("§ 1a".to_owned(), ChangeKind::Added),
            ]
        );
    }

    #[test]
    fn law_changes_span_all_versions() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Erste Fassung."))
            .unwrap();
        db.replace_law("bgb", &revision("(2) Zweite Fassung.", 1))
            .unwrap();
        db.replace_law("bgb", &revision("(2) Dritte Fassung.", 2))
            .unwrap();
        db.replace_law("zpo", &second_law()).unwrap();
        assert_eq!(db.versions().unwrap().len(), 4);
        let changes = db.law_changes("bgb").unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(
            changes[0].old.as_ref().unwrap().lines[1],
            "(2) Erste Fassung."
        );
        assert_eq!(
            changes[0].new.as_ref().unwrap().lines[1],
            "(2) Dritte Fassung."
        );
        assert!(db.law_changes("zpo").unwrap().is_empty());
    }

    #[test]
    fn prune_drops_old_versions_but_keeps_the_newest_of_each_law() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Eins.")).unwrap();
        db.replace_law("bgb", &revision("(2) Zwei.", 1)).unwrap();
        db.replace_law("bgb", &revision("(2) Drei.", 2)).unwrap();
        db.replace_law("zpo", &second_law()).unwrap();
        let versions = db.versions().unwrap();
        let bgb: Vec<i64> = versions
            .iter()
            .filter(|v| v.law == "bgb")
            .map(|v| v.id)
            .collect();
        let zpo = versions.iter().find(|v| v.law == "zpo").unwrap().id;
        // bgb: [neueste, mittlere, Ausgangsfassung]
        age_version(&db, bgb[2], 800);
        age_version(&db, bgb[1], 500);
        age_version(&db, bgb[0], 30);
        age_version(&db, zpo, 900);

        assert_eq!(db.prune_versions(0).unwrap(), 0, "0 = unbegrenzt");
        assert_eq!(db.prune_versions(365).unwrap(), 2);
        let left = db.versions().unwrap();
        let ids: Vec<i64> = left.iter().map(|v| v.id).collect();
        assert_eq!(ids, vec![bgb[0], zpo]);
        // Die Änderungen der verbliebenen Fassung sind noch da, die der
        // entfernten sind mit ihr gelöscht.
        assert_eq!(db.version_changes(bgb[0]).unwrap().len(), 1);
        assert!(db.version_changes(bgb[1]).unwrap().is_empty());
        let orphans: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM norm_changes
                 WHERE version_id NOT IN (SELECT id FROM law_versions)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(orphans, 0);
    }

    #[test]
    fn existing_laws_get_an_initial_version_on_migration() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(super::super::SCHEMA).unwrap();
        conn.execute_batch(
            "PRAGMA user_version=3;
             ALTER TABLE laws ADD COLUMN jurisdiction TEXT NOT NULL DEFAULT 'DE';
             ALTER TABLE laws ADD COLUMN source_url TEXT;
             ALTER TABLE laws ADD COLUMN content_hash TEXT;
             INSERT INTO laws(slug,jurabk,title,doknr,builddate,stand,imported_at)
             VALUES('bgb','BGB','Test','id','20261201','Stand A','2026-12-01T10:00:00+01:00');",
        )
        .unwrap();
        let db = Database::init(conn).unwrap();
        let versions = db.versions().unwrap();
        assert_eq!(versions.len(), 1);
        assert!(versions[0].initial);
        assert_eq!(versions[0].recorded, "2026-12-01T09:00:00Z");
        assert_eq!(versions[0].stand.as_deref(), Some("Stand A"));
    }

    #[test]
    fn timestamps_are_normalized_to_utc() {
        assert_eq!(to_utc("2026-07-01T12:00:00+02:00"), "2026-07-01T10:00:00Z");
        assert_eq!(to_utc("2026-12-01"), "2026-12-01T00:00:00Z");
    }
}
