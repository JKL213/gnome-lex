// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! SQLite-Datenhaltung: Gesetze, Gliederung, Normen, Absätze, Volltextindex
//! (FTS5), Annotationen, Karteikarten (Untermodul `cards`) und die Fassungen
//! der Gesetze für den Vergleich (Untermodul `versions`).
// Wird ab den folgenden Stufen von der Oberfläche genutzt.

mod cards;
mod versions;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::importer::xml::ParsedLaw;
use crate::model::text::{block_search_text, flatten_blocks, paragraph_label, Block, Footnote};
use crate::model::{Annotation, AnnotationKind, LawInfo, LinkTarget, Norm, NormInfo, UnitInfo};

pub type Result<T> = std::result::Result<T, rusqlite::Error>;

const SCHEMA_VERSION: i64 = 4;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS laws (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    jurabk TEXT NOT NULL,
    amtabk TEXT,
    title TEXT NOT NULL,
    doknr TEXT NOT NULL,
    builddate TEXT NOT NULL,
    stand TEXT,
    neufassung TEXT,
    ausfertigung_datum TEXT,
    fundstelle TEXT,
    imported_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS units (
    id INTEGER PRIMARY KEY,
    law_id INTEGER NOT NULL REFERENCES laws(id) ON DELETE CASCADE,
    parent_id INTEGER REFERENCES units(id) ON DELETE CASCADE,
    doknr TEXT,
    kennzahl TEXT NOT NULL,
    bez TEXT NOT NULL,
    titel TEXT,
    depth INTEGER NOT NULL,
    position INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS units_law ON units(law_id, position);
CREATE TABLE IF NOT EXISTS norms (
    id INTEGER PRIMARY KEY,
    law_id INTEGER NOT NULL REFERENCES laws(id) ON DELETE CASCADE,
    unit_id INTEGER REFERENCES units(id) ON DELETE SET NULL,
    doknr TEXT NOT NULL,
    enbez TEXT,
    titel TEXT,
    position INTEGER NOT NULL,
    blocks TEXT NOT NULL,
    footnotes TEXT NOT NULL,
    fussnoten TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS norms_law ON norms(law_id, position);
CREATE INDEX IF NOT EXISTS norms_enbez ON norms(law_id, enbez);
CREATE TABLE IF NOT EXISTS paragraphs (
    id INTEGER PRIMARY KEY,
    norm_id INTEGER NOT NULL REFERENCES norms(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    label TEXT,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS paragraphs_norm ON paragraphs(norm_id, idx);
CREATE VIRTUAL TABLE IF NOT EXISTS norms_fts USING fts5(
    enbez, titel, body, norm_id UNINDEXED, law_id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TABLE IF NOT EXISTS annotations (
    id INTEGER PRIMARY KEY,
    law TEXT NOT NULL,
    norm TEXT NOT NULL,
    paragraph INTEGER NOT NULL DEFAULT 0,
    start INTEGER NOT NULL DEFAULT 0,
    end INTEGER NOT NULL DEFAULT 0,
    quote TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL,
    color TEXT,
    note TEXT,
    target TEXT,
    created TEXT NOT NULL,
    modified TEXT NOT NULL,
    orphaned INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS annotations_norm ON annotations(law, norm);
-- Der frühere Verweisindex wird nicht mehr genutzt.
DROP TABLE IF EXISTS norm_refs;
"#;

/// Treffer der Schnellsuche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickHit {
    pub norm: NormInfo,
    pub law_abbrev: String,
}

/// Treffer der Volltextsuche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub norm: NormInfo,
    pub law_abbrev: String,
    /// Textausschnitt um die Fundstelle, Treffer in „**“.
    pub snippet: String,
}

/// Zerlegte Eingabe der Schnellsuche (siehe [`parse_quick_query`]).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct QuickQuery {
    /// Erkanntes Gesetzeskürzel in Kleinschreibung.
    law: Option<String>,
    /// Beginn der Normbezeichnung, z. B. „§ 433“ oder „Art 5“.
    enbez: Option<String>,
    /// Übrige Wörter für die Volltextsuche.
    words: Vec<String>,
}

/// Ergebnis der Neuverankerung von Annotationen nach einem Update.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReanchorReport {
    pub unchanged: usize,
    pub moved: usize,
    pub orphaned: usize,
    pub recovered: usize,
}

pub struct Database {
    conn: Connection,
}

impl Database {
    /// Standardpfad: `<user_data_dir>/gesetze/gesetze.db`.
    pub fn default_path() -> PathBuf {
        glib::user_data_dir().join("gesetze").join("gesetze.db")
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
                    Some(format!("{}: {e}", parent.display())),
                )
            })?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        // Fenster und Karteikarten öffnen die neue Datei parallel. Der Wechsel
        // zu WAL benötigt eine exklusive Sperre und kann ohne Busy-Handler
        // scheitern. Nur die Initialisierung serialisieren, nicht die Nutzung.
        static INIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = INIT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.execute_batch(cards::SCHEMA)?;
        tx.execute_batch(versions::SCHEMA)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 2 {
            tx.execute_batch(
                "ALTER TABLE laws ADD COLUMN jurisdiction TEXT NOT NULL DEFAULT 'DE';
                 ALTER TABLE laws ADD COLUMN source_url TEXT;
                 ALTER TABLE laws ADD COLUMN content_hash TEXT;",
            )?;
        }
        if version < 3 {
            migrate_section_names(&tx)?;
        }
        if version < 4 {
            versions::record_existing_laws(&tx)?;
        }
        if version < SCHEMA_VERSION {
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
        Ok(Self { conn })
    }

    // ------------------------------------------------------------------
    // Gesetze
    // ------------------------------------------------------------------

    pub fn laws(&self) -> Result<Vec<LawInfo>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, slug, jurabk, amtabk, title, doknr, builddate, stand, neufassung,
                    ausfertigung_datum, fundstelle, imported_at FROM laws ORDER BY title",
        )?;
        let rows = stmt.query_map([], row_to_law)?;
        rows.collect()
    }

    pub fn law_by_slug(&self, slug: &str) -> Result<Option<LawInfo>> {
        self.conn
            .query_row(
                "SELECT id, slug, jurabk, amtabk, title, doknr, builddate, stand, neufassung,
                        ausfertigung_datum, fundstelle, imported_at FROM laws WHERE slug = ?1",
                [slug],
                row_to_law,
            )
            .optional()
    }

    pub fn law_by_id(&self, id: i64) -> Result<Option<LawInfo>> {
        self.conn
            .query_row(
                "SELECT id, slug, jurabk, amtabk, title, doknr, builddate, stand, neufassung,
                        ausfertigung_datum, fundstelle, imported_at FROM laws WHERE id = ?1",
                [id],
                row_to_law,
            )
            .optional()
    }

    pub fn content_hash(&self, slug: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT content_hash FROM laws WHERE slug=?1", [slug], |r| {
                r.get(0)
            })
    }

    pub fn law_by_abbrev(&self, abbrev: &str) -> Result<Option<LawInfo>> {
        self.conn
            .query_row(
                "SELECT id, slug, jurabk, amtabk, title, doknr, builddate, stand, neufassung,
                        ausfertigung_datum, fundstelle, imported_at FROM laws
                 WHERE jurabk = ?1 COLLATE NOCASE OR amtabk = ?1 COLLATE NOCASE OR slug = ?1 COLLATE NOCASE",
                [abbrev],
                row_to_law,
            )
            .optional()
    }

    /// Gesetz, Volltextindex und Anker bilden gemeinsam eine Fassung.
    pub fn replace_law(&mut self, slug: &str, parsed: &ParsedLaw) -> Result<(i64, ReanchorReport)> {
        // Die Lese- und Schreibmethoden zur Neuverankerung nutzen dieselbe Verbindung.
        // Sofort die Schreibsperre nehmen: Zwischen dem ersten Lesen und dem
        // ersten Schreiben liegt der Fassungsvergleich. Schriebe in dieser
        // Zeit jemand anderes, scheiterte der spätere Wechsel zur
        // Schreibsperre ohne Wartezeit.
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        // Wortlaut vor dem Import, für den Fassungsvergleich.
        let before = versions::law_state(&tx, slug)?;
        let old_texts = {
            let mut stmt = tx.prepare(
                "SELECT a.id, p.text FROM annotations a
                 JOIN laws l ON l.slug = a.law
                 JOIN norms n ON n.law_id = l.id AND n.enbez = a.norm
                 JOIN paragraphs p ON p.norm_id = n.id AND p.idx = a.paragraph
                 WHERE a.law = ?1 AND a.quote <> '' AND a.orphaned = 0",
            )?;
            let rows = stmt.query_map([slug], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<HashMap<i64, String>>>()?
        };
        if let Some(old_id) = tx
            .query_row("SELECT id FROM laws WHERE slug = ?1", [slug], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        {
            tx.execute("DELETE FROM norms_fts WHERE law_id = ?1", [old_id])?;
            tx.execute("DELETE FROM laws WHERE id = ?1", [old_id])?;
        }
        let m = &parsed.meta;
        tx.execute(
            "INSERT INTO laws (slug, jurabk, amtabk, title, doknr, builddate, stand, neufassung,
                               ausfertigung_datum, fundstelle, imported_at,
                               jurisdiction, source_url, content_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                slug,
                m.jurabk,
                m.amtabk,
                m.title,
                m.doknr,
                m.builddate,
                m.stand,
                m.neufassung,
                m.ausfertigung_datum,
                m.fundstelle,
                Annotation::now(),
                crate::importer::Source::by_slug(slug).map_or("DE", |s| s.jurisdiction),
                m.source_url,
                m.content_hash,
            ],
        )?;
        let law_id = tx.last_insert_rowid();
        apply_common_abbrev(&tx, law_id)?;

        let mut unit_ids: Vec<i64> = Vec::with_capacity(parsed.units.len());
        {
            let mut stmt = tx.prepare(
                "INSERT INTO units (law_id, parent_id, doknr, kennzahl, bez, titel, depth, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for (i, u) in parsed.units.iter().enumerate() {
                let parent_id = u.parent.map(|p| unit_ids[p]);
                stmt.execute(params![
                    law_id,
                    parent_id,
                    u.doknr,
                    u.kennzahl,
                    u.bez,
                    u.titel,
                    u.depth as i64,
                    i as i64
                ])?;
                unit_ids.push(tx.last_insert_rowid());
            }
        }
        {
            let mut norm_stmt = tx.prepare(
                "INSERT INTO norms (law_id, unit_id, doknr, enbez, titel, position, blocks, footnotes, fussnoten)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            let mut para_stmt = tx.prepare(
                "INSERT INTO paragraphs (norm_id, idx, label, text) VALUES (?1, ?2, ?3, ?4)",
            )?;
            let mut fts_stmt = tx.prepare(
                "INSERT INTO norms_fts (enbez, titel, body, norm_id, law_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (i, n) in parsed.norms.iter().enumerate() {
                let blocks = serde_json::to_string(&n.blocks).unwrap_or_else(|_| "[]".into());
                let footnotes = serde_json::to_string(&n.footnotes).unwrap_or_else(|_| "[]".into());
                let fussnoten = serde_json::to_string(&n.fussnoten).unwrap_or_else(|_| "[]".into());
                norm_stmt.execute(params![
                    law_id,
                    n.unit.map(|u| unit_ids[u]),
                    n.doknr,
                    n.enbez,
                    n.titel,
                    i as i64,
                    blocks,
                    footnotes,
                    fussnoten
                ])?;
                let norm_id = tx.last_insert_rowid();
                let mut body = String::new();
                for (idx, block) in n.blocks.iter().enumerate() {
                    let text = flatten_blocks(std::slice::from_ref(block)).text();
                    para_stmt.execute(params![
                        norm_id,
                        idx as i64 + 1,
                        paragraph_label(&text),
                        text
                    ])?;
                    body.push_str(&block_search_text(block));
                }
                fts_stmt.execute(params![n.enbez, n.titel, body, norm_id, law_id])?;
            }
        }
        qualify_sections(&tx, law_id)?;
        versions::record_version(&tx, slug, before)?;
        let report = self.reanchor_law(slug, &old_texts)?;
        tx.commit()?;
        Ok((law_id, report))
    }

    // ------------------------------------------------------------------
    // Gliederung und Normen
    // ------------------------------------------------------------------

    pub fn units(&self, law_id: i64) -> Result<Vec<UnitInfo>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, law_id, parent_id, kennzahl, bez, titel, depth, position
             FROM units WHERE law_id = ?1 ORDER BY position",
        )?;
        let rows = stmt.query_map([law_id], |r| {
            Ok(UnitInfo {
                id: r.get(0)?,
                law_id: r.get(1)?,
                parent_id: r.get(2)?,
                kennzahl: r.get(3)?,
                bez: r.get(4)?,
                titel: r.get(5)?,
                depth: r.get(6)?,
                position: r.get(7)?,
            })
        })?;
        rows.collect()
    }

    pub fn norm_infos(&self, law_id: i64) -> Result<Vec<NormInfo>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, law_id, unit_id, doknr, enbez, titel, position
             FROM norms WHERE law_id = ?1 ORDER BY position",
        )?;
        let rows = stmt.query_map([law_id], row_to_norm_info)?;
        rows.collect()
    }

    pub fn norm(&self, id: i64) -> Result<Option<Norm>> {
        self.conn
            .query_row(
                "SELECT id, law_id, unit_id, doknr, enbez, titel, position, blocks, footnotes, fussnoten
                 FROM norms WHERE id = ?1",
                [id],
                row_to_norm,
            )
            .optional()
    }

    #[cfg(test)]
    pub fn norm_by_enbez(&self, law_id: i64, enbez: &str) -> Result<Option<Norm>> {
        self.conn
            .query_row(
                "SELECT id, law_id, unit_id, doknr, enbez, titel, position, blocks, footnotes, fussnoten
                 FROM norms WHERE law_id = ?1 AND enbez = ?2 COLLATE NOCASE",
                params![law_id, enbez],
                row_to_norm,
            )
            .optional()
    }

    pub fn norm_id_by_enbez(&self, law_id: i64, enbez: &str) -> Result<Option<i64>> {
        self.conn
            .query_row(
                "SELECT id FROM norms WHERE law_id = ?1 AND enbez = ?2 COLLATE NOCASE",
                params![law_id, enbez],
                |r| r.get(0),
            )
            .optional()
    }

    /// Amtliche Überschrift der Norm `enbez` im Gesetz mit dem Kürzel
    /// `abbrev`; `None`, wenn Gesetz oder Norm fehlen oder die Norm keine
    /// Überschrift trägt.
    pub fn norm_title(&self, abbrev: &str, enbez: &str) -> Result<Option<String>> {
        let title: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT n.titel FROM norms n JOIN laws l ON l.id = n.law_id
                 WHERE (l.jurabk = ?1 COLLATE NOCASE OR l.amtabk = ?1 COLLATE NOCASE)
                   AND n.enbez = ?2 COLLATE NOCASE
                 ORDER BY n.position LIMIT 1",
                params![abbrev, enbez],
                |r| r.get(0),
            )
            .optional()?;
        Ok(title.flatten().filter(|t| !t.trim().is_empty()))
    }

    /// Erster Paragraph oder Artikel (Einstieg beim Öffnen).
    pub fn first_norm_id(&self, law_id: i64) -> Result<Option<i64>> {
        self.conn
            .query_row(
                "SELECT id FROM norms WHERE law_id = ?1 AND (enbez LIKE '§%' OR enbez LIKE 'Art %' OR enbez LIKE 'Art. %' OR enbez LIKE 'Artikel %') ORDER BY position LIMIT 1",
                [law_id],
                |r| r.get(0),
            )
            .optional()
    }

    /// Vorherige (`-1`) oder nächste (`+1`) lesbare Norm in Dokumentreihenfolge
    /// (Rahmennorm und Inhaltsübersicht werden übersprungen).
    pub fn neighbor_norm(&self, id: i64, direction: i64) -> Result<Option<i64>> {
        let sql = if direction < 0 {
            "SELECT n2.id FROM norms n1 JOIN norms n2 ON n2.law_id = n1.law_id
             WHERE n1.id = ?1 AND n2.position < n1.position
               AND n2.enbez IS NOT NULL AND n2.enbez <> 'Inhaltsübersicht'
             ORDER BY n2.position DESC LIMIT 1"
        } else {
            "SELECT n2.id FROM norms n1 JOIN norms n2 ON n2.law_id = n1.law_id
             WHERE n1.id = ?1 AND n2.position > n1.position
               AND n2.enbez IS NOT NULL AND n2.enbez <> 'Inhaltsübersicht'
             ORDER BY n2.position ASC LIMIT 1"
        };
        self.conn.query_row(sql, [id], |r| r.get(0)).optional()
    }

    /// Gliederungspfad einer Einheit von der Wurzel bis zur Einheit selbst.
    pub fn unit_path(&self, unit_id: Option<i64>) -> Result<Vec<UnitInfo>> {
        let mut path = Vec::new();
        let mut next = unit_id;
        while let Some(id) = next {
            let unit = self
                .conn
                .query_row(
                    "SELECT id, law_id, parent_id, kennzahl, bez, titel, depth, position
                     FROM units WHERE id = ?1",
                    [id],
                    |r| {
                        Ok(UnitInfo {
                            id: r.get(0)?,
                            law_id: r.get(1)?,
                            parent_id: r.get(2)?,
                            kennzahl: r.get(3)?,
                            bez: r.get(4)?,
                            titel: r.get(5)?,
                            depth: r.get(6)?,
                            position: r.get(7)?,
                        })
                    },
                )
                .optional()?;
            let Some(unit) = unit else {
                break;
            };
            next = unit.parent_id;
            path.push(unit);
            if path.len() > 16 {
                break;
            }
        }
        path.reverse();
        Ok(path)
    }

    /// Absatztexte einer Norm (1-basiert, in Reihenfolge).
    pub fn paragraphs(&self, norm_id: i64) -> Result<Vec<(i64, Option<String>, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT idx, label, text FROM paragraphs WHERE norm_id = ?1 ORDER BY idx")?;
        let rows = stmt.query_map([norm_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    }

    // ------------------------------------------------------------------
    // Suche
    // ------------------------------------------------------------------

    /// Schnellsuche: Gesetzeskürzel, Normnummer und Stichwörter in
    /// beliebiger Reihenfolge („433“, „zpo 253“, „§ 55a bgb“, „Kaufvertrag“).
    /// Treffer im Gesetz `preferred_law` stehen bei gleicher Güte vorn.
    pub fn quick_search(
        &self,
        input: &str,
        preferred_law: Option<i64>,
        limit: usize,
    ) -> Result<Vec<QuickHit>> {
        let laws = self.laws()?;
        let abbrevs: Vec<String> = laws
            .iter()
            .flat_map(|l| {
                [
                    Some(l.jurabk.clone()),
                    l.amtabk.clone(),
                    Some(l.slug.clone()),
                ]
                .into_iter()
                .flatten()
                .map(|a| a.to_lowercase())
            })
            .collect();
        let query = parse_quick_query(input, &abbrevs);
        let law_id = query.law.as_deref().and_then(|abbrev| {
            laws.iter()
                .find(|l| {
                    l.jurabk.to_lowercase() == abbrev
                        || l.slug.eq_ignore_ascii_case(abbrev)
                        || l.amtabk
                            .as_deref()
                            .is_some_and(|a| a.to_lowercase() == abbrev)
                })
                .map(|l| l.id)
        });
        const COLUMNS: &str =
            "n.id, n.law_id, n.unit_id, n.doknr, n.enbez, n.titel, n.position, l.jurabk";
        let map = |r: &rusqlite::Row| -> Result<QuickHit> {
            Ok(QuickHit {
                norm: row_to_norm_info(r)?,
                law_abbrev: r.get(7)?,
            })
        };
        if let Some(enbez) = &query.enbez {
            let pattern = format!("{}%", enbez.replace(['%', '_'], ""));
            let mut stmt = self.conn.prepare(&format!(
                "SELECT {COLUMNS} FROM norms n JOIN laws l ON l.id = n.law_id
                 WHERE (?1 IS NULL OR n.law_id = ?1) AND replace(replace(n.enbez,'Artikel ','Art '),'Art. ','Art ') LIKE ?2
                   AND n.enbez <> 'Inhaltsübersicht'
                 ORDER BY (n.enbez = ?3 COLLATE NOCASE) DESC, (n.law_id = ?4) DESC,
                          length(n.enbez), l.title, n.position
                 LIMIT ?5"
            ))?;
            let rows = stmt.query_map(
                params![law_id, pattern, enbez, preferred_law, limit as i64],
                map,
            )?;
            return rows.collect();
        }
        if !query.words.is_empty() {
            let Some(fts) = build_fts_query(&query.words.join(" ")) else {
                return Ok(Vec::new());
            };
            let mut stmt = self.conn.prepare(&format!(
                "SELECT {COLUMNS} FROM norms_fts
                 JOIN norms n ON n.id = norms_fts.norm_id JOIN laws l ON l.id = n.law_id
                 WHERE norms_fts MATCH ?1 AND (?2 IS NULL OR norms_fts.law_id = ?2)
                   AND n.enbez IS NOT NULL AND n.enbez <> 'Inhaltsübersicht'
                 ORDER BY bm25(norms_fts, 5.0, 10.0, 1.0), (n.law_id = ?3) DESC
                 LIMIT ?4"
            ))?;
            let rows = stmt.query_map(params![fts, law_id, preferred_law, limit as i64], map)?;
            return rows.collect();
        }
        if let Some(law_id) = law_id {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT {COLUMNS} FROM norms n JOIN laws l ON l.id = n.law_id
                 WHERE n.law_id = ?1 AND (n.enbez LIKE '§%' OR n.enbez LIKE 'Art %' OR n.enbez LIKE 'Art. %' OR n.enbez LIKE 'Artikel %') ORDER BY n.position LIMIT ?2"
            ))?;
            let rows = stmt.query_map(params![law_id, limit as i64], map)?;
            return rows.collect();
        }
        Ok(Vec::new())
    }

    /// Volltextsuche über Bezeichnung, Überschrift und Normtext (Syntax
    /// siehe [`build_fts_query`]), beste Treffer zuerst.
    pub fn search(&self, query: &str, law_id: Option<i64>, limit: usize) -> Result<Vec<SearchHit>> {
        let Some(fts) = build_fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT n.id, n.law_id, n.unit_id, n.doknr, n.enbez, n.titel, n.position, l.jurabk,
                    snippet(norms_fts, 2, '**', '**', '…', 32)
             FROM norms_fts
             JOIN norms n ON n.id = norms_fts.norm_id JOIN laws l ON l.id = n.law_id
             WHERE norms_fts MATCH ?1 AND (?2 IS NULL OR norms_fts.law_id = ?2)
               AND n.enbez IS NOT NULL AND n.enbez <> 'Inhaltsübersicht'
               -- Überschriften mit Fußnote stehen als Pseudonorm im Gesetz.
               AND n.doknr NOT LIKE '%BJNG%'
             ORDER BY bm25(norms_fts, 5.0, 10.0, 1.0) LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![fts, law_id, limit as i64], |r| {
            Ok(SearchHit {
                norm: row_to_norm_info(r)?,
                law_abbrev: r.get(7)?,
                snippet: r.get(8)?,
            })
        })?;
        rows.collect()
    }

    // ------------------------------------------------------------------
    // Annotationen
    // ------------------------------------------------------------------

    pub fn annotations_for_norm(&self, law: &str, norm: &str) -> Result<Vec<Annotation>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, law, norm, paragraph, start, end, quote, kind, color, note, target,
                    created, modified, orphaned
             FROM annotations WHERE law = ?1 AND norm = ?2 ORDER BY paragraph, start",
        )?;
        let rows = stmt.query_map(params![law, norm], row_to_annotation)?;
        rows.collect()
    }

    fn annotations_for_law(&self, law: &str) -> Result<Vec<Annotation>> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.law, a.norm, a.paragraph, a.start, a.end, a.quote, a.kind, a.color,
                    a.note, a.target, a.created, a.modified, a.orphaned
             FROM annotations a
             LEFT JOIN laws l ON l.slug = a.law
             LEFT JOIN norms n ON n.law_id = l.id AND n.enbez = a.norm
             WHERE a.law = ?1 ORDER BY COALESCE(n.position, 1000000), a.paragraph, a.start",
        )?;
        let rows = stmt.query_map([law], row_to_annotation)?;
        rows.collect()
    }

    pub fn annotations_by_kind(&self, kind: Option<AnnotationKind>) -> Result<Vec<Annotation>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, law, norm, paragraph, start, end, quote, kind, color, note, target,
                    created, modified, orphaned FROM annotations
             WHERE (?1 IS NULL OR kind = ?1) ORDER BY law, norm, paragraph, start",
        )?;
        let rows = stmt.query_map([kind.map(AnnotationKind::as_str)], row_to_annotation)?;
        rows.collect()
    }

    pub fn annotation(&self, id: i64) -> Result<Option<Annotation>> {
        self.conn
            .query_row(
                "SELECT id, law, norm, paragraph, start, end, quote, kind, color, note, target,
                        created, modified, orphaned FROM annotations WHERE id = ?1",
                [id],
                row_to_annotation,
            )
            .optional()
    }

    pub fn insert_annotation(&self, a: &Annotation) -> Result<i64> {
        insert_annotation_row(&self.conn, a)
    }

    pub fn update_annotation(&self, a: &Annotation) -> Result<()> {
        self.conn.execute(
            "UPDATE annotations SET law = ?2, norm = ?3, paragraph = ?4, start = ?5, end = ?6,
                    quote = ?7, kind = ?8, color = ?9, note = ?10, target = ?11, modified = ?12,
                    orphaned = ?13 WHERE id = ?1",
            params![
                a.id,
                a.law,
                a.norm,
                a.paragraph,
                a.start,
                a.end,
                a.quote,
                a.kind.as_str(),
                a.color,
                a.note,
                a.target
                    .as_ref()
                    .map(|t| serde_json::to_string(t).unwrap_or_default()),
                Annotation::now(),
                a.orphaned as i64,
            ],
        )?;
        Ok(())
    }

    pub fn delete_annotation(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM annotations WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Exportiert alle Annotationen als JSON.
    #[cfg(test)]
    pub fn export_annotations_json(&self) -> Result<String> {
        let all = self.annotations_by_kind(None)?;
        Ok(serde_json::to_string_pretty(&AnnotationExport {
            format: "org.gnomelex.Gesetze.annotations".into(),
            version: 1,
            exported: Annotation::now(),
            annotations: all,
        })
        .unwrap_or_default())
    }

    /// Importiert Annotationen aus JSON; identische Einträge (gleicher Anker
    /// und Inhalt) werden übersprungen. Liefert die Zahl neuer Einträge.
    #[cfg(test)]
    pub fn import_annotations_json(&mut self, json: &str) -> std::result::Result<usize, String> {
        let export: AnnotationExport = serde_json::from_str(json)
            .or_else(|_| {
                serde_json::from_str::<Vec<Annotation>>(json).map(|annotations| AnnotationExport {
                    format: String::new(),
                    version: 1,
                    exported: String::new(),
                    annotations,
                })
            })
            .map_err(|e| format!("Ungültiges JSON: {e}"))?;
        let mut seen = self.annotations_by_kind(None).map_err(|e| e.to_string())?;
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut count = 0;
        for a in export.annotations {
            if seen.iter().any(|e| same_annotation(e, &a)) {
                continue;
            }
            insert_annotation_row(&tx, &a).map_err(|e| e.to_string())?;
            seen.push(a);
            count += 1;
        }
        tx.commit().map_err(|e| e.to_string())?;
        if count > 0 {
            // Importierte Anker gegen den aktuellen Text prüfen.
            let _ = self.reanchor_all();
        }
        Ok(count)
    }

    /// Verankert alle Annotationen eines Gesetzes neu, z. B. nach einem Update.
    fn reanchor_law(
        &self,
        law_slug: &str,
        old_texts: &HashMap<i64, String>,
    ) -> Result<ReanchorReport> {
        let Some(law) = self.law_by_slug(law_slug)? else {
            return Ok(ReanchorReport::default());
        };
        let annotations = self.annotations_for_law(law_slug)?;
        let mut report = ReanchorReport::default();
        for mut a in annotations {
            let was_orphaned = a.orphaned;
            let outcome =
                self.reanchor_one(law.id, old_texts.get(&a.id).map(String::as_str), &mut a)?;
            match outcome {
                Anchor::Unchanged => {
                    if was_orphaned {
                        report.recovered += 1;
                        a.orphaned = false;
                        self.update_annotation(&a)?;
                    } else {
                        report.unchanged += 1;
                    }
                }
                Anchor::Moved => {
                    if was_orphaned {
                        report.recovered += 1;
                    } else {
                        report.moved += 1;
                    }
                    a.orphaned = false;
                    self.update_annotation(&a)?;
                }
                Anchor::Orphaned => {
                    report.orphaned += 1;
                    if !was_orphaned {
                        a.orphaned = true;
                        self.update_annotation(&a)?;
                    }
                }
            }
        }
        Ok(report)
    }

    #[cfg(test)]
    pub fn reanchor_all(&mut self) -> Result<ReanchorReport> {
        let mut total = ReanchorReport::default();
        for law in self.laws()? {
            let r = self.reanchor_law(&law.slug, &HashMap::new())?;
            total.unchanged += r.unchanged;
            total.moved += r.moved;
            total.orphaned += r.orphaned;
            total.recovered += r.recovered;
        }
        Ok(total)
    }

    fn reanchor_one(&self, law_id: i64, old: Option<&str>, a: &mut Annotation) -> Result<Anchor> {
        let Some(norm_id) = self.norm_id_by_enbez(law_id, &a.norm)? else {
            return Ok(Anchor::Orphaned);
        };
        // Lesezeichen und Anker ohne Wortlaut hängen nur an der Norm.
        if a.quote.is_empty() {
            return Ok(Anchor::Unchanged);
        }
        let paragraphs = self.paragraphs(norm_id)?;
        let quote = a.quote.as_str();

        let old = old.filter(|text| char_slice(text, a.start, a.end) == Some(quote));
        let current = paragraphs
            .iter()
            .find(|p| p.0 == a.paragraph)
            .map(|p| p.2.as_str());
        if let Some(text) = current {
            if old.is_none_or(|before| before == text)
                && !a.orphaned
                && char_slice(text, a.start, a.end) == Some(quote)
            {
                return Ok(Anchor::Unchanged);
            }
        }

        // Bei mehreren Treffern muss der bisherige Kontext das Zitat eindeutig
        // bestimmen. Auch eine Einfügung vor dem Zitat kann dessen Offset ändern.
        let mut matches = paragraphs
            .iter()
            .flat_map(|(idx, _, text)| quote_positions(text, quote).map(move |pos| (*idx, pos)));
        let Some(first) = matches.next() else {
            return Ok(Anchor::Orphaned);
        };
        let (paragraph, pos) = if matches.next().is_none()
            && old.is_none_or(|text| quote_positions(text, quote).nth(1).is_none())
        {
            first
        } else {
            let Some((before, after)) = old.zip(current) else {
                return Ok(Anchor::Orphaned);
            };
            let Some(pos) = contextual_position(before, after, a.start as usize, quote) else {
                return Ok(Anchor::Orphaned);
            };
            (a.paragraph, pos)
        };
        if (paragraph, pos as i64) == (a.paragraph, a.start) {
            return Ok(Anchor::Unchanged);
        }
        a.paragraph = paragraph;
        a.start = pos as i64;
        a.end = a.start + quote.chars().count() as i64;
        Ok(Anchor::Moved)
    }
}

enum Anchor {
    Unchanged,
    Moved,
    Orphaned,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[cfg(test)]
struct AnnotationExport {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: u32,
    #[serde(default)]
    exported: String,
    annotations: Vec<Annotation>,
}

#[cfg(test)]
fn same_annotation(a: &Annotation, b: &Annotation) -> bool {
    a.law == b.law
        && a.norm == b.norm
        && a.paragraph == b.paragraph
        && a.start == b.start
        && a.end == b.end
        && a.quote == b.quote
        && a.kind == b.kind
        && a.color == b.color
        && a.note == b.note
        && a.target == b.target
}

/// Übernimmt das übliche Kürzel, wenn die Quelle nur ein anderes nennt
/// („BGBEG“ statt „EGBGB“). Sonst fänden Verweise und Suche das Gesetz nicht.
fn apply_common_abbrev(conn: &Connection, law_id: i64) -> Result<()> {
    let (slug, jurabk, amtabk): (String, String, Option<String>) = conn.query_row(
        "SELECT slug, jurabk, amtabk FROM laws WHERE id = ?1",
        [law_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let Some(source) = crate::importer::Source::by_slug(&slug) else {
        return Ok(());
    };
    let known = [Some(&jurabk), amtabk.as_ref()]
        .into_iter()
        .flatten()
        .any(|a| a.eq_ignore_ascii_case(source.abbrev));
    if !known {
        conn.execute(
            "UPDATE laws SET jurabk = ?1 WHERE id = ?2",
            params![source.abbrev, law_id],
        )?;
    }
    Ok(())
}

/// Macht Paragraphen eindeutig, die ein Gesetz in jedem Artikel neu zählt:
/// Aus „§ 6“ im Artikel 229 wird „Art 229 § 6“. Notizen, Tabs und Zitate
/// hängen an der Bezeichnung und träfen sonst den ersten gleichnamigen
/// Paragraphen. Gesetze mit durchgehender Zählung bleiben unverändert.
fn qualify_sections(conn: &Connection, law_id: i64) -> Result<bool> {
    let ambiguous: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM norms n JOIN units u ON u.id = n.unit_id
             WHERE n.law_id = ?1 AND n.enbez LIKE '§%' AND u.bez LIKE 'Art%'
             GROUP BY n.enbez HAVING count(*) > 1)",
        [law_id],
        |r| r.get(0),
    )?;
    if ambiguous {
        conn.execute(
            "UPDATE norms SET enbez =
                 (SELECT u.bez FROM units u WHERE u.id = norms.unit_id) || ' ' || enbez
             WHERE law_id = ?1 AND enbez LIKE '§%'
               AND unit_id IN (SELECT id FROM units WHERE bez LIKE 'Art%')",
            [law_id],
        )?;
        conn.execute(
            "UPDATE norms_fts SET enbez = (SELECT enbez FROM norms WHERE id = norms_fts.norm_id)
             WHERE law_id = ?1",
            [law_id],
        )?;
    }
    Ok(ambiguous)
}

/// Schema 3: übliche Kürzel und eindeutige Paragraphen für vorhandene Gesetze.
fn migrate_section_names(conn: &Connection) -> Result<()> {
    let laws: Vec<(i64, String)> = conn
        .prepare("SELECT id, slug FROM laws")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_>>()?;
    for (law_id, slug) in laws {
        apply_common_abbrev(conn, law_id)?;
        if qualify_sections(conn, law_id)? {
            requalify_annotations(conn, law_id, &slug)?;
        }
    }
    Ok(())
}

/// Ordnet Notizen von „§ 6“ dem richtigen „Art 229 § 6“ zu: über den Wortlaut
/// an der gespeicherten Stelle, bei Favoriten über die Überschrift. Bleibt das
/// offen, gilt die erste gleichnamige Norm, bei der sie auch bisher erschien.
fn requalify_annotations(conn: &Connection, law_id: i64, slug: &str) -> Result<()> {
    conn.execute(
        "WITH matches AS (
             SELECT a.id AS annotation, n.enbez,
                    row_number() OVER (PARTITION BY a.id ORDER BY
                        (a.quote <> '' AND EXISTS (
                            SELECT 1 FROM paragraphs p
                            WHERE p.norm_id = n.id AND p.idx = a.paragraph
                              AND substr(p.text, a.start + 1, a.end - a.start) = a.quote)) DESC,
                        (a.kind = 'bookmark' AND a.note = n.titel) DESC,
                        n.position) AS rank
             FROM annotations a
             JOIN norms n ON n.law_id = ?1 AND n.enbez LIKE 'Art% ' || a.norm
             WHERE a.law = ?2 AND a.norm LIKE '§%')
         UPDATE annotations SET norm =
             (SELECT enbez FROM matches WHERE annotation = annotations.id AND rank = 1)
         WHERE id IN (SELECT annotation FROM matches)",
        params![law_id, slug],
    )?;
    Ok(())
}

fn insert_annotation_row(conn: &Connection, a: &Annotation) -> Result<i64> {
    let now = Annotation::now();
    conn.execute(
        "INSERT INTO annotations (law, norm, paragraph, start, end, quote, kind, color, note,
                                  target, created, modified, orphaned)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            a.law,
            a.norm,
            a.paragraph,
            a.start,
            a.end,
            a.quote,
            a.kind.as_str(),
            a.color,
            a.note,
            a.target
                .as_ref()
                .map(|t| serde_json::to_string(t).unwrap_or_default()),
            if a.created.is_empty() {
                now.clone()
            } else {
                a.created.clone()
            },
            now,
            a.orphaned as i64,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn char_slice(text: &str, start: i64, end: i64) -> Option<&str> {
    if start < 0 || end < start {
        return None;
    }
    let mut indices = text.char_indices().map(|(i, _)| i);
    let s = indices.by_ref().nth(start as usize)?;
    let len = (end - start) as usize;
    let e = if len == 0 {
        s
    } else {
        indices.nth(len - 1).unwrap_or(text.len())
    };
    text.get(s..e)
}

// Auch überlappende Treffer zählen, Offsets sind Zeichen statt Bytes.
fn quote_positions<'a>(text: &'a str, quote: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.char_indices()
        .enumerate()
        .filter_map(move |(pos, (byte, _))| text[byte..].starts_with(quote).then_some(pos))
}

fn contextual_position(old: &str, new: &str, start: usize, quote: &str) -> Option<usize> {
    let byte = old.char_indices().nth(start)?.0;
    let prefix = &old[..byte + quote.len()];
    let suffix = &old[byte..];
    // Unveränderter Absatzanfang bzw. unverändertes Absatzende. Wenn beide
    // auf verschiedene Vorkommen deuten, ist die Zuordnung unsicher.
    let left = new.starts_with(prefix).then_some(start);
    let right = new.strip_suffix(suffix).map(|s| s.chars().count());
    match (left, right) {
        (Some(l), Some(r)) if l != r => None,
        _ => left.or(right),
    }
}

/// Zerlegt die Eingabe der Schnellsuche. `abbrevs` sind die bekannten
/// Gesetzeskürzel in Kleinschreibung (auch mehrteilige wie „sgb v“).
/// „§“, „§§“ und „Art.“ werden als Präfix der Normbezeichnung verstanden,
/// Zahlen (auch „55a“) als Nummer, alles andere als Stichwort.
fn parse_quick_query(input: &str, abbrevs: &[String]) -> QuickQuery {
    let mut query = QuickQuery::default();
    let mut article = false;
    let spaced = input.replace('§', " § ");
    let tokens: Vec<(&str, String)> = spaced
        .split_whitespace()
        .filter_map(|token| {
            let lower = token
                .trim_matches(|c: char| c == ',' || c == ';' || c == '.')
                .to_lowercase();
            (!lower.is_empty()).then_some((token, lower))
        })
        .collect();
    let mut i = 0;
    while i < tokens.len() {
        let (token, lower) = &tokens[i];
        if lower == "§" || lower == "§§" {
            i += 1;
            continue;
        }
        if matches!(lower.as_str(), "art" | "artikel") {
            article = true;
            i += 1;
            continue;
        }
        if query.law.is_none() {
            if let Some((len, matched)) = match_abbrev(&tokens[i..], abbrevs) {
                if len > 1 || query.enbez.is_some() || !is_norm_number(lower) {
                    query.law = Some(matched.to_lowercase());
                    i += len;
                    continue;
                }
            }
        }
        if query.enbez.is_none() && is_norm_number(lower) {
            let prefix = if article { "Art" } else { "§" };
            query.enbez = Some(format!("{prefix} {lower}"));
            i += 1;
            continue;
        }
        // „Art. 229 § 6 EGBGB“: Paragraph innerhalb eines Artikels.
        if article && i > 0 && tokens[i - 1].1 == "§" && is_norm_number(lower) {
            if let Some(enbez) = query.enbez.as_mut().filter(|e| !e.contains('§')) {
                enbez.push_str(&format!(" § {lower}"));
                i += 1;
                continue;
            }
        }
        query.words.push((*token).to_owned());
        i += 1;
    }
    query
}

/// Sucht das längste bekannte Gesetzeskürzel am Anfang von `tokens`
/// (ein- oder mehrteilig, z. B. „bgb“, „sgb v“).
fn match_abbrev<'a>(tokens: &[(&str, String)], abbrevs: &'a [String]) -> Option<(usize, &'a str)> {
    let mut best: Option<(usize, &'a str)> = None;
    for abbrev in abbrevs {
        let parts: Vec<String> = abbrev
            .split_whitespace()
            .map(|p| {
                p.trim_matches(|c: char| c == ',' || c == ';' || c == '.')
                    .to_lowercase()
            })
            .filter(|p| !p.is_empty())
            .collect();
        if parts.is_empty() || parts.len() > tokens.len() {
            continue;
        }
        if parts
            .iter()
            .zip(tokens)
            .all(|(part, (_, lower))| lower == part)
            && best.is_none_or(|(best_len, _)| parts.len() > best_len)
        {
            best = Some((parts.len(), abbrev.as_str()));
        }
    }
    best
}

/// Ziffern mit höchstens zwei angehängten Buchstaben („433“, „55a“, „312b“).
fn is_norm_number(token: &str) -> bool {
    let digits = token.chars().take_while(|c| c.is_ascii_digit()).count();
    let rest = &token[digits..];
    digits > 0 && rest.len() <= 2 && rest.chars().all(|c| c.is_ascii_lowercase())
}

/// Baut eine FTS5-Abfrage aus freier Eingabe: jeder Term als Präfixsuche,
/// Anführungszeichen als Phrase.
fn build_fts_query(input: &str) -> Option<String> {
    let mut terms = Vec::new();
    let mut in_phrase = false;
    let mut phrase = String::new();
    for token in input.split_whitespace() {
        let mut t = token.to_string();
        if !in_phrase && t.starts_with('"') {
            in_phrase = true;
            t.remove(0);
            phrase.clear();
        }
        if in_phrase {
            let closing = t.ends_with('"');
            if closing {
                t.pop();
            }
            let clean: String = t.chars().filter(|c| c.is_alphanumeric()).collect();
            if !clean.is_empty() {
                if !phrase.is_empty() {
                    phrase.push(' ');
                }
                phrase.push_str(&clean);
            }
            if closing {
                in_phrase = false;
                if !phrase.is_empty() {
                    terms.push(format!("\"{phrase}\""));
                }
            }
            continue;
        }
        // Der Index kennt kein „§“; „§ 433“ sucht deshalb nach „433“.
        let clean: String = t.chars().filter(|c| c.is_alphanumeric()).collect();
        if clean.is_empty() {
            continue;
        }
        terms.push(format!("\"{clean}\"*"));
    }
    if in_phrase && !phrase.is_empty() {
        terms.push(format!("\"{phrase}\""));
    }
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" AND "))
    }
}

fn row_to_law(r: &rusqlite::Row<'_>) -> Result<LawInfo> {
    Ok(LawInfo {
        id: r.get(0)?,
        slug: r.get(1)?,
        jurabk: r.get(2)?,
        amtabk: r.get(3)?,
        title: r.get(4)?,
        doknr: r.get(5)?,
        builddate: r.get(6)?,
        stand: r.get(7)?,
        neufassung: r.get(8)?,
        ausfertigung_datum: r.get(9)?,
        fundstelle: r.get(10)?,
        imported_at: r.get(11)?,
    })
}

fn row_to_norm_info(r: &rusqlite::Row<'_>) -> Result<NormInfo> {
    Ok(NormInfo {
        id: r.get(0)?,
        law_id: r.get(1)?,
        unit_id: r.get(2)?,
        doknr: r.get(3)?,
        enbez: r.get(4)?,
        titel: r.get(5)?,
        position: r.get(6)?,
    })
}

fn row_to_norm(r: &rusqlite::Row<'_>) -> Result<Norm> {
    let info = row_to_norm_info(r)?;
    let blocks: String = r.get(7)?;
    let footnotes: String = r.get(8)?;
    let fussnoten: String = r.get(9)?;
    Ok(Norm {
        info,
        blocks: serde_json::from_str::<Vec<Block>>(&blocks).unwrap_or_default(),
        footnotes: serde_json::from_str::<Vec<Footnote>>(&footnotes).unwrap_or_default(),
        fussnoten: serde_json::from_str::<Vec<Block>>(&fussnoten).unwrap_or_default(),
    })
}

fn row_to_annotation(r: &rusqlite::Row<'_>) -> Result<Annotation> {
    let kind: String = r.get(7)?;
    let target: Option<String> = r.get(10)?;
    Ok(Annotation {
        id: r.get(0)?,
        law: r.get(1)?,
        norm: r.get(2)?,
        paragraph: r.get(3)?,
        start: r.get(4)?,
        end: r.get(5)?,
        quote: r.get(6)?,
        kind: AnnotationKind::parse(&kind).unwrap_or(AnnotationKind::Note),
        color: r.get(8)?,
        note: r.get(9)?,
        target: target.and_then(|t| serde_json::from_str::<LinkTarget>(&t).ok()),
        created: r.get(11)?,
        modified: r.get(12)?,
        orphaned: r.get::<_, i64>(13)? != 0,
    })
}

#[cfg(test)]
pub(crate) fn legacy_note(law: &str, norm: &str) -> Annotation {
    Annotation {
        id: 0,
        law: law.to_owned(),
        norm: norm.to_owned(),
        paragraph: 0,
        start: 0,
        end: 0,
        quote: String::new(),
        kind: AnnotationKind::Note,
        color: None,
        note: Some("Notiz".to_owned()),
        target: None,
        created: String::new(),
        modified: String::new(),
        orphaned: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::xml::{ParsedLawMeta, ParsedNorm, ParsedUnit};
    use crate::model::text::Span;

    #[test]
    fn concurrent_first_open_initializes_laws_and_cards() {
        let dir = std::env::temp_dir().join(glib::uuid_string_random().as_str());
        let path = dir.join("gesetze.db");
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    let db = Database::open(&path).unwrap();
                    assert!(db.laws().unwrap().is_empty());
                    assert!(db.card_decks(chrono::NaiveDate::MIN).unwrap().is_empty());
                });
            }
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    pub(super) fn sample_law(text_433: &str) -> ParsedLaw {
        ParsedLaw {
            meta: ParsedLawMeta {
                doknr: "BJNR001950896".into(),
                builddate: "20260910".into(),
                jurabk: "BGB".into(),
                amtabk: Some("BGB".into()),
                title: "Bürgerliches Gesetzbuch".into(),
                stand: Some("Stand A".into()),
                ..Default::default()
            },
            units: vec![
                ParsedUnit {
                    kennzahl: "010".into(),
                    bez: "Buch 1".into(),
                    titel: Some("Allgemeiner Teil".into()),
                    ..Default::default()
                },
                ParsedUnit {
                    kennzahl: "010010".into(),
                    bez: "Abschnitt 1".into(),
                    parent: Some(0),
                    depth: 1,
                    ..Default::default()
                },
            ],
            norms: vec![
                ParsedNorm {
                    doknr: "X1".into(),
                    enbez: Some("§ 1".into()),
                    titel: Some("Beginn der Rechtsfähigkeit".into()),
                    unit: Some(1),
                    blocks: vec![Block::Paragraph {
                        spans: vec![Span::plain("Die Rechtsfähigkeit beginnt mit der Geburt.")],
                    }],
                    ..Default::default()
                },
                ParsedNorm {
                    doknr: "X433".into(),
                    enbez: Some("§ 433".into()),
                    titel: Some("Vertragstypische Pflichten".into()),
                    unit: Some(1),
                    blocks: vec![
                        Block::Paragraph {
                            spans: vec![Span::plain("(1) Der Veräußerer verpflichtet sich.")],
                        },
                        Block::Paragraph {
                            spans: vec![Span::plain(text_433)],
                        },
                    ],
                    ..Default::default()
                },
            ],
        }
    }

    /// Zweites Gesetz für Tests mit mehreren Gesetzen.
    pub(super) fn second_law() -> ParsedLaw {
        let mut law = sample_law("(2) Egal.");
        law.meta.jurabk = "ZPO".into();
        law.meta.amtabk = Some("ZPO".into());
        law.meta.title = "Zivilprozessordnung".into();
        law.meta.doknr = "BJNR005330950".into();
        law.norms[1].enbez = Some("§ 43".into());
        law.norms[1].titel = Some("Verlust des Ablehnungsrechts".into());
        law.norms[1].doknr = "Z43".into();
        law
    }

    #[test]
    fn migrate_existing_law() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute_batch("PRAGMA user_version=1; INSERT INTO laws(slug,jurabk,title,doknr,builddate,imported_at) VALUES('bgb','BGB','Test','id','20261201','2026-12-01');").unwrap();
        let db = Database::init(conn).unwrap();
        assert_eq!(
            db.conn
                .query_row("SELECT jurisdiction FROM laws", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "DE"
        );
        assert_eq!(db.content_hash("bgb").unwrap(), None);
    }

    #[test]
    fn quick_query_parsing() {
        let abbrevs = vec!["bgb".to_string(), "zpo".to_string()];
        let q = parse_quick_query("433", &abbrevs);
        assert_eq!(q.enbez.as_deref(), Some("§ 433"));
        assert!(q.law.is_none() && q.words.is_empty());
        let q = parse_quick_query("zpo §55a", &abbrevs);
        assert_eq!(q.law.as_deref(), Some("zpo"));
        assert_eq!(q.enbez.as_deref(), Some("§ 55a"));
        let q = parse_quick_query("§ 253 ZPO", &abbrevs);
        assert_eq!(q.law.as_deref(), Some("zpo"));
        assert_eq!(q.enbez.as_deref(), Some("§ 253"));
        let q = parse_quick_query("Art. 5 BGB", &abbrevs);
        assert_eq!(q.enbez.as_deref(), Some("Art 5"));
        let q = parse_quick_query("Kaufvertrag Pflichten", &abbrevs);
        assert!(q.enbez.is_none());
        assert_eq!(q.words, vec!["Kaufvertrag", "Pflichten"]);
        let q = parse_quick_query("bgb", &abbrevs);
        assert_eq!(q.law.as_deref(), Some("bgb"));
        assert!(q.enbez.is_none() && q.words.is_empty());
    }

    /// Zwei Artikel, die ihre Paragraphen jeweils neu zählen (wie das EGBGB).
    fn law_with_sections_per_article() -> ParsedLaw {
        let mut law = sample_law("(2) Egal.");
        law.meta.jurabk = "BGBEG".into();
        law.meta.amtabk = None;
        law.norms.clear();
        for (unit, article) in ["Art 224", "Art 229"].into_iter().enumerate() {
            law.units[unit].bez = article.into();
            for number in 1..=2 {
                law.norms.push(ParsedNorm {
                    doknr: format!("E{unit}{number}"),
                    enbez: Some(format!("§ {number}")),
                    titel: Some(format!("Titel {article}/{number}")),
                    unit: Some(unit),
                    blocks: vec![Block::Paragraph {
                        spans: vec![Span::plain(format!("Text {article} Nummer {number}."))],
                    }],
                    ..Default::default()
                });
            }
        }
        law
    }

    #[test]
    fn sections_counted_per_article_become_unique() {
        let mut db = Database::open_in_memory().unwrap();
        let law = law_with_sections_per_article();
        let (id, _) = db.replace_law("bgbeg", &law).unwrap();
        assert_eq!(db.law_by_id(id).unwrap().unwrap().jurabk, "EGBGB");
        assert!(db.norm_id_by_enbez(id, "§ 2").unwrap().is_none());
        let hits = db.quick_search("Art. 229 § 2 EGBGB", None, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].norm.titel.as_deref(), Some("Titel Art 229/2"));
        assert_eq!(
            db.search("§ 229", None, 10).unwrap().len(),
            2,
            "die neue Bezeichnung steht im Volltextindex"
        );
        // Durchgehend gezählte Gesetze behalten ihre Bezeichnungen.
        let (bgb, _) = db.replace_law("bgb", &sample_law("(2) Egal.")).unwrap();
        assert!(db.norm_id_by_enbez(bgb, "§ 433").unwrap().is_some());
    }

    #[test]
    fn migration_moves_notes_to_the_right_article() {
        let mut db = Database::open_in_memory().unwrap();
        let (id, _) = db
            .replace_law("bgbeg", &law_with_sections_per_article())
            .unwrap();
        // Stand vor Schema 3 herstellen.
        db.conn
            .execute_batch(
                "UPDATE norms SET enbez = substr(enbez, 9); UPDATE laws SET jurabk = 'BGBEG';",
            )
            .unwrap();
        let note = |kind, quote: &str, note: &str| Annotation {
            id: 0,
            law: "bgbeg".into(),
            norm: "§ 2".into(),
            paragraph: i64::from(!quote.is_empty()),
            start: 0,
            end: quote.chars().count() as i64,
            quote: quote.into(),
            kind,
            color: None,
            note: Some(note.into()),
            target: None,
            created: String::new(),
            modified: String::new(),
            orphaned: false,
        };
        for a in [
            note(AnnotationKind::Note, "Text Art 229", "x"),
            note(AnnotationKind::Bookmark, "", "Titel Art 229/2"),
            note(AnnotationKind::Note, "", "Schema"),
        ] {
            db.insert_annotation(&a).unwrap();
        }
        migrate_section_names(&db.conn).unwrap();
        assert_eq!(db.law_by_id(id).unwrap().unwrap().jurabk, "EGBGB");
        let mut norms: Vec<(i64, String)> = db
            .annotations_by_kind(None)
            .unwrap()
            .into_iter()
            .map(|a| (a.id, a.norm))
            .collect();
        norms.sort();
        let norms: Vec<&str> = norms.iter().map(|n| n.1.as_str()).collect();
        assert_eq!(norms, ["Art 229 § 2", "Art 229 § 2", "Art 224 § 2"]);
    }

    #[test]
    fn quick_search_across_laws() {
        let mut db = Database::open_in_memory().unwrap();
        let (bgb, _) = db
            .replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let (zpo, _) = db.replace_law("zpo", &second_law()).unwrap();

        // Nummer ohne Gesetz: exakter Treffer zuerst, bevorzugtes Gesetz vorn.
        let hits = db.quick_search("43", Some(zpo), 10).unwrap();
        assert_eq!(hits[0].norm.enbez.as_deref(), Some("§ 43"));
        assert_eq!(hits[0].law_abbrev, "ZPO");
        assert_eq!(hits[1].norm.enbez.as_deref(), Some("§ 433"));
        assert_eq!(hits[1].norm.law_id, bgb);

        // Gesetz eingrenzen.
        let hits = db.quick_search("bgb 1", Some(zpo), 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].norm.law_id, bgb);

        // Stichwort über beide Gesetze.
        let hits = db.quick_search("ablehnungsrecht", None, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].norm.enbez.as_deref(), Some("§ 43"));

        // Nur ein Gesetz: dessen erste Norm.
        let hits = db.quick_search("ZPO", None, 10).unwrap();
        assert_eq!(hits[0].norm.law_id, zpo);
        assert_eq!(hits[0].norm.enbez.as_deref(), Some("§ 1"));

        assert!(db.quick_search("", None, 10).unwrap().is_empty());
    }

    #[test]
    fn unit_path_and_norm_title() {
        let mut db = Database::open_in_memory().unwrap();
        let (law_id, _) = db.replace_law("bgb", &sample_law("(2) Egal.")).unwrap();
        let norm = db.norm_by_enbez(law_id, "§ 1").unwrap().unwrap();
        let path = db.unit_path(norm.info.unit_id).unwrap();
        let labels: Vec<&str> = path.iter().map(|u| u.bez.as_str()).collect();
        assert_eq!(labels, ["Buch 1", "Abschnitt 1"]);
        assert!(db.unit_path(None).unwrap().is_empty());

        assert_eq!(
            db.norm_title("bgb", "§ 433").unwrap().as_deref(),
            Some("Vertragstypische Pflichten")
        );
        assert!(db.norm_title("BGB", "§ 999").unwrap().is_none());
        assert!(db.norm_title("ZPO", "§ 433").unwrap().is_none());
    }

    #[test]
    fn import_and_query() {
        let mut db = Database::open_in_memory().unwrap();
        let (law_id, _) = db
            .replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let law = db.law_by_slug("bgb").unwrap().unwrap();
        assert_eq!(law.id, law_id);
        assert_eq!(law.jurabk, "BGB");
        assert!(db.law_by_abbrev("bgb").unwrap().is_some());

        let units = db.units(law_id).unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[1].parent_id, Some(units[0].id));

        let norms = db.norm_infos(law_id).unwrap();
        assert_eq!(norms.len(), 2);
        assert_eq!(norms[1].display_name(), "§ 433 Vertragstypische Pflichten");

        let n = db.norm_by_enbez(law_id, "§ 433").unwrap().unwrap();
        assert_eq!(n.blocks.len(), 2);
        let paras = db.paragraphs(n.info.id).unwrap();
        assert_eq!(paras[0].1.as_deref(), Some("(1)"));
        assert_eq!(paras[1].2, "(2) Der Käufer zahlt.\n");

        assert_eq!(db.neighbor_norm(n.info.id, -1).unwrap(), Some(norms[0].id));
        assert_eq!(db.neighbor_norm(n.info.id, 1).unwrap(), None);
        assert_eq!(db.first_norm_id(law_id).unwrap(), Some(norms[0].id));
    }

    #[test]
    fn fulltext_search() {
        let mut db = Database::open_in_memory().unwrap();
        let (law_id, _) = db
            .replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let hits = db.quick_search("käufer", Some(law_id), 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].norm.enbez.as_deref(), Some("§ 433"));
        let hits = db.quick_search("rechtsf", Some(law_id), 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(db.quick_search("", Some(law_id), 10).unwrap().is_empty());
        assert!(
            db.quick_search("\"Veräußerer verpflichtet\"", Some(law_id), 10)
                .unwrap()
                .len()
                == 1
        );
        assert!(
            db.quick_search("verpflichtet )(", Some(law_id), 10)
                .unwrap()
                .len()
                == 1
        );
    }

    fn buyer_highlight(start: i64) -> Annotation {
        Annotation {
            id: 0,
            law: "bgb".into(),
            norm: "§ 433".into(),
            paragraph: 2,
            start,
            end: start + 6,
            quote: "Käufer".into(),
            kind: AnnotationKind::Highlight,
            color: Some("yellow".into()),
            note: None,
            target: None,
            created: String::new(),
            modified: String::new(),
            orphaned: false,
        }
    }

    #[test]
    fn inline_edits_preserve_legacy_note() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let legacy = legacy_note("bgb", "§ 433");
        let legacy_id = db.insert_annotation(&legacy).unwrap();
        let mut inline = Annotation {
            kind: AnnotationKind::Note,
            note: Some("Inline".into()),
            ..buyer_highlight(8)
        };
        inline.id = db.insert_annotation(&inline).unwrap();
        inline.note = Some("Bearbeitet".into());
        db.update_annotation(&inline).unwrap();
        assert_eq!(db.annotation(inline.id).unwrap().unwrap().note, inline.note);
        db.delete_annotation(inline.id).unwrap();
        let remaining = db.annotations_for_norm("bgb", "§ 433").unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, legacy_id);
        assert_eq!(remaining[0].note, legacy.note);
    }

    #[test]
    fn repeated_quote_tracks_the_original_context() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Käufer, Käufer zahlt."))
            .unwrap();
        let id = db.insert_annotation(&buyer_highlight(12)).unwrap();
        let (_, report) = db
            .replace_law("bgb", &sample_law("(2) Nun Käufer, Käufer zahlt."))
            .unwrap();
        assert_eq!(report.moved, 1);
        let moved = db.annotation(id).unwrap().unwrap();
        assert_eq!((moved.start, moved.end), (16, 22));
        assert!(!moved.orphaned);
    }

    #[test]
    fn conflicting_contexts_leave_quote_orphaned() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let id = db.insert_annotation(&buyer_highlight(8)).unwrap();
        let (_, report) = db
            .replace_law("bgb", &sample_law("(2) Der Käufer und der Käufer zahlt."))
            .unwrap();
        assert_eq!(report.orphaned, 1);
        assert!(db.annotation(id).unwrap().unwrap().orphaned);
    }

    #[test]
    fn failed_second_anchor_rolls_back_law_index_and_first_anchor() {
        let mut db = Database::open_in_memory().unwrap();
        let (law, _) = db
            .replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let norm = db.norm_id_by_enbez(law, "§ 433").unwrap().unwrap();
        let original = db.paragraphs(norm).unwrap();
        let first = db.insert_annotation(&buyer_highlight(8)).unwrap();
        let second = db
            .insert_annotation(&Annotation {
                start: 15,
                end: 20,
                quote: "zahlt".into(),
                ..buyer_highlight(8)
            })
            .unwrap();
        db.conn
            .execute_batch(
                "CREATE TRIGGER fail_second BEFORE UPDATE ON annotations
            WHEN OLD.quote = 'zahlt' AND EXISTS (SELECT 1 FROM annotations WHERE start = 12)
            BEGIN SELECT RAISE(ABORT, 'second anchor'); END;",
            )
            .unwrap();
        let mut new_law = sample_law("(2) Nun der Käufer zahlt.");
        new_law.meta.stand = Some("Stand B".into());
        let err = db.replace_law("bgb", &new_law).unwrap_err();
        assert!(err.to_string().contains("second anchor"));
        assert_eq!(
            db.law_by_slug("bgb").unwrap().unwrap().stand.as_deref(),
            Some("Stand A")
        );
        assert_eq!(db.paragraphs(norm).unwrap(), original);
        assert!(db.quick_search("Nun", Some(law), 10).unwrap().is_empty());
        assert_eq!(db.quick_search("Käufer", Some(law), 10).unwrap().len(), 1);
        assert_eq!(db.annotation(first).unwrap().unwrap().start, 8);
        assert_eq!(db.annotation(second).unwrap().unwrap().start, 15);
    }

    #[test]
    fn annotations_roundtrip_and_reanchor() {
        let mut db = Database::open_in_memory().unwrap();
        db.replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        let a = buyer_highlight(8);
        let id = db.insert_annotation(&a).unwrap();
        let bookmark = Annotation {
            kind: AnnotationKind::Bookmark,
            quote: String::new(),
            start: 0,
            end: 0,
            paragraph: 0,
            color: None,
            ..a.clone()
        };
        let bookmark_id = db.insert_annotation(&bookmark).unwrap();
        let bookmarks = db
            .annotations_by_kind(Some(AnnotationKind::Bookmark))
            .unwrap();
        assert_eq!(bookmarks.len(), 1);
        assert_eq!(bookmarks[0].id, bookmark_id);
        assert_eq!(db.annotations_for_norm("bgb", "§ 433").unwrap().len(), 2);

        // Text verschiebt sich: Wortlaut wird wiedergefunden.
        let (_, report) = db
            .replace_law("bgb", &sample_law("(2) Nun zahlt der Käufer."))
            .unwrap();
        assert_eq!(report.moved, 1);
        assert_eq!(report.unchanged, 1);
        let moved = db.annotation(id).unwrap().unwrap();
        assert_eq!(moved.start, 18);
        assert_eq!(moved.end, 24);
        assert!(!moved.orphaned);

        // Wortlaut verschwindet: verwaist.
        let (_, report) = db
            .replace_law("bgb", &sample_law("(2) Der Erwerber zahlt."))
            .unwrap();
        assert_eq!(report.orphaned, 1);
        assert!(db.annotation(id).unwrap().unwrap().orphaned);

        // Wortlaut kehrt zurück: wiederhergestellt.
        let (_, report) = db
            .replace_law("bgb", &sample_law("(2) Der Käufer zahlt."))
            .unwrap();
        assert_eq!(report.recovered, 1);

        // Export / Import
        let json = db.export_annotations_json().unwrap();
        assert!(json.contains("\"kind\": \"highlight\""));
        assert_eq!(db.import_annotations_json(&json).unwrap(), 0);
        db.delete_annotation(id).unwrap();
        assert_eq!(db.import_annotations_json(&json).unwrap(), 1);
        assert_eq!(db.annotations_by_kind(None).unwrap().len(), 2);
        assert!(db.import_annotations_json("kaputt").is_err());
    }

    #[test]
    fn quick_query_multiword_law_abbrevs() {
        let abbrevs = vec![
            "bgb".to_string(),
            "sgb".to_string(),
            "sgb v".to_string(),
            "sgb 5".to_string(),
        ];
        // Kürzel vor der Normnummer.
        let q = parse_quick_query("SGB V § 5", &abbrevs);
        assert_eq!(q.law.as_deref(), Some("sgb v"));
        assert_eq!(q.enbez.as_deref(), Some("§ 5"));
        assert!(q.words.is_empty());

        // Kürzel nach der Normnummer.
        let q = parse_quick_query("§ 5 SGB V", &abbrevs);
        assert_eq!(q.law.as_deref(), Some("sgb v"));
        assert_eq!(q.enbez.as_deref(), Some("§ 5"));
        assert!(q.words.is_empty());

        // Ohne Paragrafzeichen und mit arabischer Buchziffer.
        let q = parse_quick_query("SGB 5 § 5", &abbrevs);
        assert_eq!(q.law.as_deref(), Some("sgb 5"));
        assert_eq!(q.enbez.as_deref(), Some("§ 5"));
        let q = parse_quick_query("5 SGB V", &abbrevs);
        assert_eq!(q.law.as_deref(), Some("sgb v"));
        assert_eq!(q.enbez.as_deref(), Some("§ 5"));
    }

    #[test]
    fn quick_search_limits_hits_for_multiword_abbrev() {
        let mut db = Database::open_in_memory().unwrap();
        let mut bgb_law = sample_law("(2) Der Käufer zahlt.");
        bgb_law.norms.push(ParsedNorm {
            doknr: "X5".into(),
            enbez: Some("§ 5".into()),
            titel: Some("Andere Norm im BGB".into()),
            unit: Some(1),
            blocks: vec![Block::Paragraph {
                spans: vec![Span::plain("BGB Text.")],
            }],
            ..Default::default()
        });
        db.replace_law("bgb", &bgb_law).unwrap();

        let mut sgb_law = sample_law("(2) Versicherungspflicht.");
        sgb_law.meta.jurabk = "SGB 5".into();
        sgb_law.meta.amtabk = Some("SGB V".into());
        sgb_law.meta.title = "Sozialgesetzbuch Fünftes Buch".into();
        sgb_law.meta.doknr = "BJNR024820988".into();
        sgb_law.norms[1].enbez = Some("§ 5".into());
        sgb_law.norms[1].titel = Some("Versicherungspflicht".into());
        sgb_law.norms[1].doknr = "SGB5_5".into();
        db.replace_law("sgb_5", &sgb_law).unwrap();
        let sgb_id = db.law_by_slug("sgb_5").unwrap().unwrap().id;

        for input in ["SGB V § 5", "§ 5 SGB V"] {
            let hits = db.quick_search(input, None, 10).unwrap();
            assert_eq!(hits.len(), 1, "Eingabe {input:?}");
            assert_eq!(hits[0].norm.law_id, sgb_id, "Eingabe {input:?}");
            assert_eq!(hits[0].norm.enbez.as_deref(), Some("§ 5"));
        }
    }

    #[test]
    fn import_annotations_json_deduplicates_within_file_and_checks_quote_and_target() {
        let mut db = Database::open_in_memory().unwrap();
        let base = Annotation {
            id: 0,
            law: "bgb".into(),
            norm: "§ 433".into(),
            paragraph: 2,
            start: 8,
            end: 14,
            quote: "Käufer".into(),
            kind: AnnotationKind::Highlight,
            color: Some("yellow".into()),
            note: None,
            target: None,
            created: String::new(),
            modified: String::new(),
            orphaned: false,
        };

        // Zwei identische Einträge in derselben Datei -> nur einmal importiert.
        let dup_json = serde_json::to_string(&vec![base.clone(), base.clone()]).unwrap();
        assert_eq!(db.import_annotations_json(&dup_json).unwrap(), 1);
        assert_eq!(db.annotations_by_kind(None).unwrap().len(), 1);
        // Erneuter Import derselben Datei legt nichts doppelt an.
        assert_eq!(db.import_annotations_json(&dup_json).unwrap(), 0);

        // Unterschiedliches Zitat am selben Bereich gilt nicht als Dublette.
        let other_quote = Annotation {
            quote: "zahlt".into(),
            ..base.clone()
        };
        let quote_json = serde_json::to_string(&vec![base.clone(), other_quote.clone()]).unwrap();
        assert_eq!(db.import_annotations_json(&quote_json).unwrap(), 1);
        assert_eq!(db.annotations_by_kind(None).unwrap().len(), 2);
        assert_eq!(db.import_annotations_json(&quote_json).unwrap(), 0);

        // Unterschiedliches Verweisziel bei manuellem Verweis gilt nicht als Dublette.
        let link_a = Annotation {
            kind: AnnotationKind::Link,
            color: None,
            target: Some(LinkTarget {
                law: "bgb".into(),
                norm: "§ 1".into(),
                paragraph: 1,
                offset: 0,
            }),
            ..base.clone()
        };
        let link_b = Annotation {
            target: Some(LinkTarget {
                law: "bgb".into(),
                norm: "§ 433".into(),
                paragraph: 1,
                offset: 0,
            }),
            ..link_a.clone()
        };
        let links_json = serde_json::to_string(&vec![link_a.clone(), link_a, link_b]).unwrap();
        assert_eq!(db.import_annotations_json(&links_json).unwrap(), 2);
        assert_eq!(db.annotations_by_kind(None).unwrap().len(), 4);
        assert_eq!(db.import_annotations_json(&links_json).unwrap(), 0);
    }

    #[test]
    fn fts_query_building() {
        assert_eq!(build_fts_query("  "), None);
        assert_eq!(
            build_fts_query("Kauf vertrag"),
            Some("\"Kauf\"* AND \"vertrag\"*".into())
        );
        assert_eq!(
            build_fts_query("\"guter Glaube\""),
            Some("\"guter Glaube\"".into())
        );
        assert_eq!(
            build_fts_query("a) OR (b"),
            Some("\"a\"* AND \"OR\"* AND \"b\"*".into())
        );
    }

    #[test]
    fn char_slice_handles_umlauts() {
        assert_eq!(char_slice("Käufer zahlt", 0, 6), Some("Käufer"));
        assert_eq!(char_slice("Käufer zahlt", 7, 12), Some("zahlt"));
        assert_eq!(char_slice("abc", 2, 5), Some("c"));
        assert_eq!(char_slice("abc", 5, 6), None);
        assert_eq!(quote_positions("Käufer zahlt", "zahlt").next(), Some(7));
    }
}
