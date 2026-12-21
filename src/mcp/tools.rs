// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Werkzeuge des MCP-Servers: Beschreibung für den Agenten
//! ([`definitions`]) und Ausführung ([`Tools::call`]).

use std::path::PathBuf;

use gtk::glib;
use regex::Regex;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::citation::{self, Resolved};
use crate::cards::{self, html, DeckInfo, PAPER_COLORS};
use crate::db::Database;
use crate::importer::{self, UpdateCheck, SOURCES};
use crate::model::text::{block_search_text, flatten_blocks, paragraph_label, Block};
use crate::model::{Annotation, AnnotationKind, HIGHLIGHT_COLORS};
use crate::refs::{find_references, sentence_range, JumpTarget, LawRef};
use crate::remote::{self, OpenIn, RemoteError, Request};

type ToolResult = Result<Value, String>;

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 200;
/// Herkunftsangabe selbst angelegter Kartenstapel (steht im Tooltip).
const CARD_SOURCE: &str = "MCP";

// ----------------------------------------------------------------------
// Beschreibung
// ----------------------------------------------------------------------

/// Wirkung eines Werkzeugs; Clients leiten daraus Rückfragen ab.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Read,
    /// Legt an oder steuert die Oberfläche.
    Write,
    /// Überschreibt oder löscht Vorhandenes.
    Destructive,
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    effect: Effect,
    properties: Value,
    required: &[&str],
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "readOnlyHint": effect == Effect::Read,
            "destructiveHint": effect == Effect::Destructive,
            "openWorldHint": name == "update_law",
        },
    })
}

/// Liste aller Werkzeuge im Format von `tools/list`.
pub fn definitions() -> Vec<Value> {
    let citation = json!({
        "type": "string",
        "description": "Normzitat, z. B. „§ 433 Abs. 1 BGB“, „Art. 5 GG“, „253 ZPO“"
    });
    let law = json!({
        "type": "string",
        "description": "Gesetz als Kürzel oder Slug, z. B. „BGB“; entbehrlich, wenn es im Zitat steht"
    });
    let law_name = json!({
        "type": "string", "description": "Gesetz als Kürzel oder Slug, z. B. „BGB“"
    });
    let limit = json!({ "type": "integer", "minimum": 1, "maximum": MAX_LIMIT });
    let offset = json!({ "type": "integer", "minimum": 0 });
    let id = json!({ "type": "integer" });
    let colors: Vec<&str> = HIGHLIGHT_COLORS.iter().map(|c| c.0).collect();
    let color = json!({ "type": "string", "enum": colors });
    let deck = json!({
        "type": "string",
        "description": "Name des Stapels; Unterstapel mit „::“, z. B. „Zivilrecht::Kaufrecht“"
    });
    let quote = json!({
        "type": "string",
        "description": "Wörtliche Textstelle innerhalb eines Absatzes, an der angeheftet wird"
    });
    vec![
        tool(
            "list_laws",
            "Gesetze auflisten",
            "Zeigt installierte Gesetze mit Stand und Importdatum sowie herunterladbare Gesetze.",
            Effect::Read,
            json!({
                "query": { "type": "string", "description": "Filter auf Kürzel oder Titel" },
                "installed_only": { "type": "boolean", "default": false },
            }),
            &[],
        ),
        tool(
            "update_law",
            "Gesetz herunterladen oder aktualisieren",
            "Vergleicht ein Gesetz mit der amtlichen Quelle und spielt die neueste Fassung ein; \
             ein fehlendes Gesetz wird installiert. Notizen bleiben an ihrem Wortlaut verankert.",
            Effect::Write,
            json!({
                "law": law_name,
                "check_only": {
                    "type": "boolean", "default": false,
                    "description": "Nur mit der Quelle vergleichen, die installierte Fassung nicht ändern"
                },
            }),
            &["law"],
        ),
        tool(
            "search_norms",
            "Gesetzestext durchsuchen",
            "Volltextsuche in den installierten Gesetzen. Alle Begriffe müssen vorkommen \
             (Wortanfänge genügen), Phrasen in Anführungszeichen.",
            Effect::Read,
            json!({ "query": { "type": "string" }, "law": law_name, "limit": limit }),
            &["query"],
        ),
        tool(
            "get_norm",
            "Norm lesen",
            "Liefert den Wortlaut einer Norm mit Überschrift, Gliederung, Stand, Fußnoten, \
             Verweisen und vorhandenen Notizen. Nennt das Zitat einen Absatz, nur diesen.",
            Effect::Read,
            json!({ "citation": citation, "law": law }),
            &["citation"],
        ),
        tool(
            "get_outline",
            "Gliederung eines Gesetzes",
            "Ohne unit_id die Gliederungseinheiten (Bücher, Abschnitte, Titel) mit IDs, mit \
             unit_id die Normen dieser Einheit samt Untereinheiten.",
            Effect::Read,
            json!({ "law": law_name, "unit_id": id }),
            &["law"],
        ),
        tool(
            "open_norm",
            "Norm in der Anwendung öffnen",
            "Öffnet ein Gesetz oder eine Norm im Fenster und startet die Anwendung bei Bedarf. \
             Nennt das Zitat Absatz, Satz oder Nummer, wird die Stelle hervorgehoben. Nur mit \
             law wird die erste Norm des Gesetzes geöffnet.",
            Effect::Write,
            json!({
                "citation": citation,
                "law": law,
                "open_in": {
                    "type": "string", "enum": ["tab", "current", "split"], "default": "tab",
                    "description": "tab: eigener Tab, current: aktive Ansicht ersetzen, \
                                    split: daneben in der geteilten Ansicht"
                },
            }),
            &[],
        ),
        tool(
            "close_norm",
            "Norm oder Gesetz schließen",
            "Schließt Ansichten: ohne Angaben den aktiven Tab, mit law alle Ansichten dieses \
             Gesetzes, mit citation alle Ansichten dieser Norm. Ist nichts mehr offen, zeigt \
             die Anwendung wieder die erste Norm eines Gesetzes.",
            Effect::Write,
            json!({ "citation": citation, "law": law }),
            &[],
        ),
        tool(
            "get_open_norms",
            "Offene Normen anzeigen",
            "Zeigt, ob die Anwendung läuft und welche Normen in welchen Tabs offen sind.",
            Effect::Read,
            json!({}),
            &[],
        ),
        tool(
            "close_app",
            "Anwendung schließen",
            "Schließt das Fenster der Anwendung; offene Tabs werden gemerkt.",
            Effect::Write,
            json!({}),
            &[],
        ),
        tool(
            "list_notes",
            "Notizen und Markierungen lesen",
            "Listet Notizen, Markierungen und Favoriten mit Textstelle, auch gefiltert; ein \
             Zitat mit Absatz zeigt nur, was an diesem Absatz hängt. \
             orphaned bedeutet, dass die Textstelle nach einer Gesetzesänderung fehlt.",
            Effect::Read,
            json!({
                "citation": citation,
                "law": law,
                "kind": { "type": "string", "enum": ["note", "highlight", "bookmark"] },
                "query": { "type": "string", "description": "Suchwort in Notiz oder Textstelle" },
                "limit": limit,
                "offset": offset,
            }),
            &[],
        ),
        tool(
            "create_note",
            "Notiz oder Markierung anlegen",
            "Heftet eine Notiz an eine Textstelle. Ohne quote hängt sie am ersten Satz des \
             zitierten Absatzes bzw. der Norm, bei einem Zitat mit Satz oder Nummer an dieser \
             Stelle. Ohne text entsteht nur eine farbige Markierung.",
            Effect::Write,
            json!({
                "citation": citation,
                "law": law,
                "text": { "type": "string", "description": "Notiztext" },
                "quote": quote,
                "color": color,
            }),
            &["citation"],
        ),
        tool(
            "update_note",
            "Notiz ändern",
            "Ersetzt den Text oder die Farbe einer Notiz bzw. die Farbe einer Markierung.",
            Effect::Destructive,
            json!({ "id": id, "text": { "type": "string" }, "color": color }),
            &["id"],
        ),
        tool(
            "delete_note",
            "Notiz löschen",
            "Löscht eine Notiz oder Markierung endgültig.",
            Effect::Destructive,
            json!({ "id": id }),
            &["id"],
        ),
        tool(
            "list_decks",
            "Kartenstapel auflisten",
            "Zeigt alle Karteikartenstapel mit Kartenzahl, Fälligkeit und Fächern.",
            Effect::Read,
            json!({}),
            &[],
        ),
        tool(
            "list_flashcards",
            "Karteikarten lesen",
            "Liest die Karten eines Stapels mit Vorder- und Rückseite und Lernstand.",
            Effect::Read,
            json!({
                "deck": deck,
                "due_only": { "type": "boolean", "default": false },
                "limit": limit,
                "offset": offset,
            }),
            &["deck"],
        ),
        tool(
            "create_flashcards",
            "Karteikarten anlegen",
            "Legt Karten in einem Stapel an; ein neuer Stapel wird erzeugt. Reiner Text mit \
             Zeilenumbrüchen, **fett** für Hervorhebungen, kein HTML. Normzitate wie \
             „§ 433 BGB“ werden auf der Karte anklickbar. Eine Karte fragt einen Gedanken ab.",
            Effect::Write,
            json!({
                "deck": deck,
                "cards": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "front": { "type": "string", "description": "Frage" },
                            "back": { "type": "string", "description": "Antwort" },
                            "tags": { "type": "array", "items": { "type": "string" } },
                        },
                        "required": ["front", "back"],
                        "additionalProperties": false,
                    },
                },
                "color": {
                    "type": "string", "enum": PAPER_COLORS,
                    "description": "Papierfarbe eines neuen Stapels"
                },
            }),
            &["deck", "cards"],
        ),
        tool(
            "update_flashcard",
            "Karteikarte ändern",
            "Ersetzt Vorder- oder Rückseite einer Karte; der Lernstand bleibt erhalten.",
            Effect::Destructive,
            json!({
                "id": id,
                "front": { "type": "string" },
                "back": { "type": "string" },
            }),
            &["id"],
        ),
        tool(
            "delete_flashcard",
            "Karteikarte löschen",
            "Löscht eine einzelne Karte endgültig.",
            Effect::Destructive,
            json!({ "id": id }),
            &["id"],
        ),
        tool(
            "study_deck",
            "Stapel in der Anwendung öffnen",
            "Öffnet einen Kartenstapel im Fenster zum Lernen der fälligen Karten oder zum \
             Durchblättern aller Karten.",
            Effect::Write,
            json!({ "deck": deck, "browse": { "type": "boolean", "default": false } }),
            &["deck"],
        ),
    ]
}

// ----------------------------------------------------------------------
// Parameter
// ----------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListLaws {
    query: Option<String>,
    #[serde(default)]
    installed_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateLaw {
    law: String,
    #[serde(default)]
    check_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchNorms {
    query: String,
    law: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetNorm {
    citation: String,
    law: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetOutline {
    law: String,
    unit_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenNorm {
    citation: Option<String>,
    law: Option<String>,
    #[serde(default)]
    open_in: OpenIn,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CloseNorm {
    citation: Option<String>,
    law: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListNotes {
    citation: Option<String>,
    law: Option<String>,
    kind: Option<AnnotationKind>,
    query: Option<String>,
    limit: Option<usize>,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateNote {
    citation: String,
    law: Option<String>,
    text: Option<String>,
    quote: Option<String>,
    color: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateNote {
    id: i64,
    text: Option<String>,
    color: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ById {
    id: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListFlashcards {
    deck: String,
    #[serde(default)]
    due_only: bool,
    limit: Option<usize>,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewFlashcard {
    front: String,
    back: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateFlashcards {
    deck: String,
    cards: Vec<NewFlashcard>,
    color: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateFlashcard {
    id: i64,
    front: Option<String>,
    back: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StudyDeck {
    deck: String,
    #[serde(default)]
    browse: bool,
}

fn args<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| format!("Ungültige Parameter: {e}"))
}

fn limit(value: Option<usize>) -> usize {
    value.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

// ----------------------------------------------------------------------
// Ausführung
// ----------------------------------------------------------------------

pub struct Tools {
    db_path: PathBuf,
}

impl Tools {
    pub fn new(db_path: PathBuf) -> Self {
        Self { db_path }
    }

    /// Führt ein Werkzeug aus; `None`, wenn es den Namen nicht gibt.
    pub fn call(&mut self, name: &str, value: Value) -> Option<ToolResult> {
        Some(match name {
            "list_laws" => args(value).and_then(|a| self.list_laws(a)),
            "update_law" => args(value).and_then(|a| self.update_law(a)),
            "search_norms" => args(value).and_then(|a| self.search_norms(a)),
            "get_norm" => args(value).and_then(|a| self.get_norm(a)),
            "get_outline" => args(value).and_then(|a| self.get_outline(a)),
            "open_norm" => args(value).and_then(|a| self.open_norm(a)),
            "close_norm" => args(value).and_then(|a| self.close_norm(a)),
            "get_open_norms" => {
                args::<NoArgs>(value).and_then(|_| call_if_running(&Request::State))
            }
            "close_app" => args::<NoArgs>(value).and_then(|_| call_if_running(&Request::Quit)),
            "list_notes" => args(value).and_then(|a| self.list_notes(a)),
            "create_note" => args(value).and_then(|a| self.create_note(a)),
            "update_note" => args(value).and_then(|a| self.update_note(a)),
            "delete_note" => args(value).and_then(|a| self.delete_note(a)),
            "list_decks" => args::<NoArgs>(value).and_then(|_| self.list_decks()),
            "list_flashcards" => args(value).and_then(|a| self.list_flashcards(a)),
            "create_flashcards" => args(value).and_then(|a| self.create_flashcards(a)),
            "update_flashcard" => args(value).and_then(|a| self.update_flashcard(a)),
            "delete_flashcard" => args(value).and_then(|a| self.delete_flashcard(a)),
            "study_deck" => args(value).and_then(|a| self.study_deck(a)),
            _ => return None,
        })
    }

    fn db(&self) -> Result<Database, String> {
        Database::open(&self.db_path).map_err(db_error)
    }

    // --- Gesetze -------------------------------------------------------

    fn list_laws(&self, a: ListLaws) -> ToolResult {
        let laws = self.db()?.laws().map_err(db_error)?;
        let needle = a.query.unwrap_or_default().trim().to_lowercase();
        let matches = |names: &[&str]| names.iter().any(|n| n.to_lowercase().contains(&needle));
        let installed: Vec<Value> = laws
            .iter()
            .filter(|l| {
                let source = importer::Source::by_slug(&l.slug);
                let known = source.map_or(["", ""], |s| [s.abbrev, s.name]);
                matches(&[&l.slug, &l.jurabk, &l.title, known[0], known[1]])
            })
            .map(|l| {
                json!({
                    "slug": l.slug, "abbrev": l.jurabk, "title": l.title,
                    "stand": l.stand, "imported_at": l.imported_at,
                })
            })
            .collect();
        let mut result = json!({ "installed": installed });
        if !a.installed_only {
            let available: Vec<Value> = SOURCES
                .iter()
                .filter(|s| laws.iter().all(|l| l.slug != s.slug))
                .filter(|s| matches(&[s.slug, s.abbrev, s.name]))
                .map(|s| {
                    json!({
                        "slug": s.slug, "abbrev": s.abbrev, "title": s.name,
                        "jurisdiction": s.jurisdiction,
                    })
                })
                .collect();
            result["available"] = available.into();
        }
        Ok(result)
    }

    fn update_law(&self, a: UpdateLaw) -> ToolResult {
        let laws = self.db()?.laws().map_err(db_error)?;
        let slug = citation::resolve_slug(&laws, &a.law)?;
        let context = glib::MainContext::default();
        let check = context
            .block_on(importer::check_update(self.db_path.clone(), &slug, |_| {}))
            .map_err(|e| e.to_string())?;
        let (status, previous) = match check {
            UpdateCheck::UpToDate(law) => {
                return Ok(json!({ "slug": slug, "status": "up_to_date", "stand": law.stand }))
            }
            UpdateCheck::Available { installed, remote } if a.check_only => {
                return Ok(json!({
                    "slug": slug, "status": "update_available",
                    "stand": installed.stand, "new_stand": remote.stand,
                }))
            }
            UpdateCheck::NotInstalled if a.check_only => {
                return Ok(json!({ "slug": slug, "status": "not_installed" }))
            }
            UpdateCheck::Available { installed, .. } => ("updated", installed.stand),
            UpdateCheck::NotInstalled => ("installed", None),
        };
        let report = context
            .block_on(importer::install_law(self.db_path.clone(), &slug, |_| {}))
            .map_err(|e| e.to_string())?;
        notify(&Request::LawImported { slug: slug.clone() });
        Ok(json!({
            "slug": slug, "status": status, "title": report.title, "norms": report.norms,
            "stand": report.stand, "previous_stand": previous,
            "notes_moved": report.reanchored.moved,
            "notes_orphaned": report.reanchored.orphaned,
        }))
    }

    fn search_norms(&self, a: SearchNorms) -> ToolResult {
        let db = self.db()?;
        let law_id = match &a.law {
            Some(law) => Some(citation::resolve_law(&db, law)?.id),
            None => None,
        };
        let hits = db
            .search(&a.query, law_id, limit(a.limit))
            .map_err(db_error)?;
        let hits: Vec<Value> = hits
            .iter()
            .map(|hit| {
                json!({
                    "citation": label(hit.norm.enbez.as_deref(), &hit.law_abbrev),
                    "title": hit.norm.titel,
                    "snippet": hit.snippet,
                })
            })
            .collect();
        Ok(json!({ "hits": hits }))
    }

    fn get_norm(&self, a: GetNorm) -> ToolResult {
        let db = self.db()?;
        let found = citation::resolve(&db, &a.citation, a.law.as_deref())?;
        let norm = db
            .norm(found.norm.id)
            .map_err(db_error)?
            .ok_or("Die Norm wurde gerade ersetzt, bitte erneut versuchen.")?;
        check_position(&db.paragraphs(found.norm.id).map_err(db_error)?, &found)?;
        let mut paragraphs = group_paragraphs(&norm.blocks);
        if let Some(wanted) = &found.target.paragraph {
            paragraphs.retain(|(number, _)| number.as_ref() == Some(wanted));
        }
        let text: String = paragraphs.iter().map(|(_, t)| t.as_str()).collect();
        let mut references: Vec<String> = Vec::new();
        for reference in find_references(&text, &found.law.jurabk) {
            // Verweise innerhalb der Norm („Absatz 1“) führen nirgendwohin.
            let mut reference_label = reference.target.label();
            if reference.target.law == LawRef::Unknown {
                reference_label.push_str(" (anderes Gesetz)");
            }
            if reference.target.norm.is_some() && !references.contains(&reference_label) {
                references.push(reference_label);
            }
        }
        let units: Vec<String> = db
            .unit_path(norm.info.unit_id)
            .map_err(db_error)?
            .iter()
            .map(|u| heading(&u.bez, u.titel.as_deref()))
            .collect();
        let notes: Vec<Value> = db
            .annotations_for_norm(&found.law.slug, found.enbez())
            .map_err(db_error)?
            .iter()
            .filter(|n| n.kind != AnnotationKind::Bookmark)
            .map(|n| self.note_json(n, &found.law.jurabk))
            .collect();
        let footnotes: Vec<String> = norm
            .footnotes
            .iter()
            .map(|f| format!("{} {}", f.mark, blocks_text(&f.blocks).trim()))
            .chain(
                norm.fussnoten
                    .iter()
                    .map(|b| block_text(b).trim().to_owned()),
            )
            .filter(|t| !t.trim().is_empty())
            .collect();
        Ok(json!({
            "citation": found.label(),
            "title": norm.info.titel,
            "law": found.law.title,
            "stand": found.law.stand,
            "imported_at": found.law.imported_at,
            "outline": units,
            "paragraphs": paragraphs.iter().map(|(number, text)| {
                json!({ "paragraph": number, "text": text.trim_end() })
            }).collect::<Vec<_>>(),
            "footnotes": footnotes,
            "references": references,
            "notes": notes,
        }))
    }

    fn get_outline(&self, a: GetOutline) -> ToolResult {
        let db = self.db()?;
        let law = citation::resolve_law(&db, &a.law)?;
        let units = db.units(law.id).map_err(db_error)?;
        let norms = db.norm_infos(law.id).map_err(db_error)?;
        let norm_json = |n: &crate::model::NormInfo| json!({ "norm": n.enbez, "title": n.titel });
        let Some(unit_id) = a.unit_id else {
            let units_json: Vec<Value> = units
                .iter()
                .map(|u| {
                    json!({
                        "id": u.id, "depth": u.depth,
                        "title": heading(&u.bez, u.titel.as_deref()),
                    })
                })
                .collect();
            // Kleine Gesetze ohne Gliederung bestehen nur aus Normen.
            let loose: Vec<Value> = norms
                .iter()
                .filter(|n| n.unit_id.is_none() && n.enbez.is_some())
                .map(norm_json)
                .collect();
            return Ok(json!({ "law": law.jurabk, "units": units_json, "norms": loose }));
        };
        if units.iter().all(|u| u.id != unit_id) {
            return Err(format!(
                "{} hat keine Gliederungseinheit {unit_id}. IDs ändern sich mit jeder \
                 Aktualisierung; get_outline ohne unit_id liefert die aktuellen.",
                law.jurabk
            ));
        }
        // Einheiten stehen in Dokumentreihenfolge, Eltern also vor Kindern.
        let mut included = vec![unit_id];
        for unit in &units {
            if unit.parent_id.is_some_and(|p| included.contains(&p)) {
                included.push(unit.id);
            }
        }
        let norms: Vec<Value> = norms
            .iter()
            .filter(|n| n.unit_id.is_some_and(|u| included.contains(&u)) && n.enbez.is_some())
            .map(norm_json)
            .collect();
        Ok(json!({ "law": law.jurabk, "norms": norms }))
    }

    // --- Oberfläche ----------------------------------------------------

    fn open_norm(&self, a: OpenNorm) -> ToolResult {
        let db = self.db()?;
        let (law, norm, target) = match (&a.citation, &a.law) {
            (Some(citation), law) => {
                let found = citation::resolve(&db, citation, law.as_deref())?;
                check_position(&db.paragraphs(found.norm.id).map_err(db_error)?, &found)?;
                let norm = found.enbez().to_owned();
                (found.law.slug, norm, found.target)
            }
            (None, Some(law)) => {
                let law = citation::resolve_law(&db, law)?;
                let norm = match db.first_norm_id(law.id).map_err(db_error)? {
                    Some(id) => db.norm(id).map_err(db_error)?,
                    None => None,
                }
                .and_then(|n| n.info.enbez)
                .ok_or_else(|| format!("{} enthält keine Normen.", law.jurabk))?;
                (law.slug, norm, JumpTarget::default())
            }
            (None, None) => return Err("citation oder law angeben.".into()),
        };
        remote::call_or_start(&Request::Open {
            law,
            norm,
            target,
            open_in: a.open_in,
        })
        .map_err(|e| e.to_string())
    }

    fn close_norm(&self, a: CloseNorm) -> ToolResult {
        let db = self.db()?;
        let (law, norm) = match (&a.citation, &a.law) {
            (Some(citation), law) => {
                let found = citation::resolve(&db, citation, law.as_deref())?;
                let norm = found.enbez().to_owned();
                (Some(found.law.slug), Some(norm))
            }
            (None, Some(law)) => (Some(citation::resolve_law(&db, law)?.slug), None),
            (None, None) => (None, None),
        };
        call_if_running(&Request::Close { law, norm })
    }

    // --- Notizen -------------------------------------------------------

    fn note_json(&self, a: &Annotation, abbrev: &str) -> Value {
        let mut out = Map::new();
        out.insert("id".into(), a.id.into());
        out.insert("kind".into(), a.kind.as_str().into());
        out.insert("citation".into(), format!("{} {abbrev}", a.norm).into());
        if let Some(text) = a.note.as_deref().filter(|t| !t.is_empty()) {
            out.insert("text".into(), text.into());
        }
        if !a.quote.is_empty() {
            out.insert("quote".into(), a.quote.as_str().into());
        }
        if let Some(color) = &a.color {
            out.insert("color".into(), color.as_str().into());
        }
        if a.orphaned {
            out.insert("orphaned".into(), true.into());
        }
        out.insert("modified".into(), a.modified.as_str().into());
        Value::Object(out)
    }

    fn list_notes(&self, a: ListNotes) -> ToolResult {
        let db = self.db()?;
        let laws = db.laws().map_err(db_error)?;
        // Blöcke des zitierten Absatzes; ohne Absatzangabe die ganze Norm.
        let mut blocks: Option<Vec<i64>> = None;
        let (slug, norm) = match (&a.citation, &a.law) {
            (Some(citation), law) => {
                let found = citation::resolve(&db, citation, law.as_deref())?;
                if found.target.paragraph.is_some() {
                    let paragraphs = db.paragraphs(found.norm.id).map_err(db_error)?;
                    check_position(&paragraphs, &found)?;
                    let cited = cited_blocks(&paragraphs, &found);
                    blocks = Some(cited.iter().map(|b| b.0).collect());
                }
                let norm = found.enbez().to_owned();
                (Some(found.law.slug), Some(norm))
            }
            (None, Some(law)) => (Some(citation::resolve_slug(&laws, law)?), None),
            (None, None) => (None, None),
        };
        let needle = a.query.unwrap_or_default().to_lowercase();
        let all: Vec<Annotation> = db
            .annotations_by_kind(a.kind)
            .map_err(db_error)?
            .into_iter()
            .filter(|n| slug.as_ref().is_none_or(|s| n.law == *s))
            .filter(|n| norm.as_ref().is_none_or(|e| n.norm == *e))
            .filter(|n| blocks.as_ref().is_none_or(|b| b.contains(&n.paragraph)))
            .filter(|n| {
                [n.note.as_deref().unwrap_or_default(), &n.quote]
                    .iter()
                    .any(|t| t.to_lowercase().contains(&needle))
            })
            .collect();
        let notes: Vec<Value> = all
            .iter()
            .skip(a.offset)
            .take(limit(a.limit))
            .map(|n| {
                let abbrev = laws
                    .iter()
                    .find(|l| l.slug == n.law)
                    .map_or(n.law.as_str(), |l| l.jurabk.as_str());
                self.note_json(n, abbrev)
            })
            .collect();
        Ok(json!({ "total": all.len(), "notes": notes }))
    }

    fn create_note(&self, a: CreateNote) -> ToolResult {
        let color = check_color(a.color)?.unwrap_or_else(|| HIGHLIGHT_COLORS[0].0.to_owned());
        let db = self.db()?;
        let found = citation::resolve(&db, &a.citation, a.law.as_deref())?;
        let paragraphs = db.paragraphs(found.norm.id).map_err(db_error)?;
        let anchor = find_anchor(&paragraphs, &found, a.quote.as_deref())?;
        let text = a.text.filter(|t| !t.trim().is_empty());
        let mut annotation = Annotation {
            id: 0,
            law: found.law.slug.clone(),
            norm: found.enbez().to_owned(),
            paragraph: anchor.paragraph,
            start: anchor.start as i64,
            end: (anchor.start + anchor.quote.chars().count()) as i64,
            quote: anchor.quote,
            kind: if text.is_some() {
                AnnotationKind::Note
            } else {
                AnnotationKind::Highlight
            },
            color: Some(color),
            note: text,
            target: None,
            created: Annotation::now(),
            modified: Annotation::now(),
            orphaned: false,
        };
        annotation.id = db.insert_annotation(&annotation).map_err(db_error)?;
        let result = self.note_json(&annotation, &found.law.jurabk);
        notify(&Request::AnnotationChanged { annotation });
        Ok(result)
    }

    /// Notiz oder Markierung zu einer ID; Favoriten sind hier tabu.
    fn editable_note(&self, db: &Database, id: i64) -> Result<Annotation, String> {
        db.annotation(id)
            .map_err(db_error)?
            .filter(|n| matches!(n.kind, AnnotationKind::Note | AnnotationKind::Highlight))
            .ok_or_else(|| format!("Es gibt keine Notiz oder Markierung mit der ID {id}."))
    }

    fn update_note(&self, a: UpdateNote) -> ToolResult {
        let color = check_color(a.color)?;
        let db = self.db()?;
        let mut note = self.editable_note(&db, a.id)?;
        if a.text.is_none() && color.is_none() {
            return Err("text oder color angeben.".into());
        }
        if let Some(text) = a.text {
            if note.kind != AnnotationKind::Note {
                return Err("Eine Markierung hat keinen Text; dafür eine Notiz anlegen.".into());
            }
            if text.trim().is_empty() {
                return Err("Der Notiztext ist leer; zum Entfernen delete_note nutzen.".into());
            }
            note.note = Some(text);
        }
        if color.is_some() {
            if note.paragraph == 0 {
                return Err("Eine Notiz zur ganzen Norm hat keine Farbe.".into());
            }
            note.color = color;
        }
        note.modified = Annotation::now();
        db.update_annotation(&note).map_err(db_error)?;
        let laws = db.laws().map_err(db_error)?;
        let abbrev = laws
            .iter()
            .find(|l| l.slug == note.law)
            .map_or(note.law.as_str(), |l| l.jurabk.as_str());
        let result = self.note_json(&note, abbrev);
        notify(&Request::AnnotationChanged { annotation: note });
        Ok(result)
    }

    fn delete_note(&self, a: ById) -> ToolResult {
        let db = self.db()?;
        let note = self.editable_note(&db, a.id)?;
        db.delete_annotation(note.id).map_err(db_error)?;
        notify(&Request::AnnotationDeleted { id: note.id });
        Ok(json!({ "deleted": note.id }))
    }

    // --- Karteikarten --------------------------------------------------

    fn list_decks(&self) -> ToolResult {
        let decks = self.db()?.card_decks(cards::today()).map_err(db_error)?;
        let decks: Vec<Value> = decks
            .iter()
            .map(|d| {
                json!({
                    "name": d.name, "cards": d.total, "due": d.due,
                    "boxes": d.boxes, "color": d.color,
                })
            })
            .collect();
        Ok(json!({ "decks": decks }))
    }

    fn list_flashcards(&self, a: ListFlashcards) -> ToolResult {
        let db = self.db()?;
        let today = cards::today();
        let deck = find_deck(db.card_decks(today).map_err(db_error)?, &a.deck)?;
        let all = if a.due_only {
            db.due_cards(deck.id, today)
        } else {
            db.deck_cards(deck.id)
        }
        .map_err(db_error)?;
        let cards: Vec<Value> = all
            .iter()
            .skip(a.offset)
            .take(limit(a.limit))
            .map(|c| {
                json!({
                    "id": c.id,
                    "front": html::plain_text(&c.front),
                    "back": html::plain_text(&c.back),
                    "tags": c.tags, "box": c.box_no, "due": c.due,
                    "reviews": c.reviews, "lapses": c.lapses,
                })
            })
            .collect();
        Ok(json!({ "deck": deck.name, "total": all.len(), "cards": cards }))
    }

    fn create_flashcards(&self, a: CreateFlashcards) -> ToolResult {
        let name = deck_name(&a.deck)?;
        if let Some(color) = &a.color {
            if !PAPER_COLORS.contains(&color.as_str()) {
                return Err(format!("Unbekannte Farbe „{color}“."));
            }
        }
        if a.cards.is_empty() {
            return Err("Mindestens eine Karte angeben.".into());
        }
        let mut new_cards = Vec::with_capacity(a.cards.len());
        for (index, card) in a.cards.iter().enumerate() {
            if card.front.trim().is_empty() || card.back.trim().is_empty() {
                return Err(format!("Karte {} hat eine leere Seite.", index + 1));
            }
            // Schlagwörter stehen wie bei Anki durch Leerzeichen getrennt.
            let tags: Vec<String> = card
                .tags
                .iter()
                .map(|t| t.split_whitespace().collect::<Vec<_>>().join("_"))
                .collect();
            new_cards.push((
                text_to_html(&card.front),
                text_to_html(&card.back),
                tags.join(" "),
            ));
        }
        let ids = self
            .db()?
            .add_cards(
                &name,
                CARD_SOURCE,
                a.color.as_deref(),
                &new_cards,
                cards::today(),
            )
            .map_err(db_error)?;
        notify(&Request::CardsChanged);
        Ok(json!({ "deck": name, "created": ids.len(), "ids": ids }))
    }

    fn update_flashcard(&self, a: UpdateFlashcard) -> ToolResult {
        let sides = [&a.front, &a.back];
        if sides.iter().all(|s| s.is_none()) {
            return Err("front oder back angeben.".into());
        }
        if sides
            .iter()
            .any(|s| s.as_ref().is_some_and(|t| t.trim().is_empty()))
        {
            return Err("Eine Kartenseite darf nicht leer sein.".into());
        }
        let changed = self
            .db()?
            .update_card(
                a.id,
                a.front.as_deref().map(text_to_html).as_deref(),
                a.back.as_deref().map(text_to_html).as_deref(),
            )
            .map_err(db_error)?;
        if !changed {
            return Err(format!("Es gibt keine Karte mit der ID {}.", a.id));
        }
        notify(&Request::CardsChanged);
        Ok(json!({ "updated": a.id }))
    }

    fn delete_flashcard(&self, a: ById) -> ToolResult {
        if !self.db()?.delete_card(a.id).map_err(db_error)? {
            return Err(format!("Es gibt keine Karte mit der ID {}.", a.id));
        }
        notify(&Request::CardsChanged);
        Ok(json!({ "deleted": a.id }))
    }

    fn study_deck(&self, a: StudyDeck) -> ToolResult {
        let decks = self.db()?.card_decks(cards::today()).map_err(db_error)?;
        let deck = find_deck(decks, &a.deck)?;
        if deck.total == 0 {
            return Err(format!("Der Stapel „{}“ enthält keine Karten.", deck.name));
        }
        remote::call_or_start(&Request::Study {
            deck_id: deck.id,
            browse: a.browse,
        })
        .map_err(|e| e.to_string())
    }
}

// ----------------------------------------------------------------------
// Hilfsfunktionen
// ----------------------------------------------------------------------

fn db_error(error: rusqlite::Error) -> String {
    format!("Datenbankfehler: {error}")
}

/// Meldet eine Datenänderung an das Fenster. Die Änderung ist bereits
/// gespeichert; ohne laufende Anwendung ist nichts zu tun.
fn notify(request: &Request) {
    // Tests dürfen keine laufende Anwendung der Entwicklungsumgebung berühren.
    if cfg!(test) {
        return;
    }
    if let Err(RemoteError::Failed(err)) = remote::call(request) {
        log::warn!("Anwendung konnte nicht aktualisiert werden: {err}");
    }
}

fn call_if_running(request: &Request) -> ToolResult {
    match remote::call(request) {
        Ok(value) => Ok(value),
        Err(RemoteError::NotRunning) => Ok(json!({ "running": false })),
        Err(err) => Err(err.to_string()),
    }
}

fn label(enbez: Option<&str>, abbrev: &str) -> String {
    format!("{} {abbrev}", enbez.unwrap_or_default())
        .trim()
        .to_owned()
}

fn heading(bez: &str, titel: Option<&str>) -> String {
    format!("{bez} {}", titel.unwrap_or_default())
        .trim()
        .to_owned()
}

fn check_color(color: Option<String>) -> Result<Option<String>, String> {
    match color {
        Some(color) if HIGHLIGHT_COLORS.iter().all(|c| c.0 != color) => {
            Err(format!("Unbekannte Farbe „{color}“."))
        }
        color => Ok(color),
    }
}

/// Text eines Blocks; Tabellen zeilenweise mit „ | “ statt des Platzhalters.
fn block_text(block: &Block) -> String {
    let Block::Table { title, rows, .. } = block else {
        let text = flatten_blocks(std::slice::from_ref(block)).text();
        // Tabellen innerhalb einer Liste: Reihenfolge wahren, Raster aufgeben.
        return if text.contains('\u{fffc}') {
            block_search_text(block)
        } else {
            text
        };
    };
    let mut out = String::new();
    if let Some(title) = title {
        out.push_str(title);
        out.push('\n');
    }
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .map(|cell| {
                blocks_text(&cell.blocks)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        out.push_str(&cells.join(" | "));
        out.push('\n');
    }
    out
}

fn blocks_text(blocks: &[Block]) -> String {
    blocks.iter().map(block_text).collect()
}

/// Fasst Blöcke zu nummerierten Absätzen zusammen: Aufzählungen und
/// Nachsätze gehören zum vorangehenden Absatz.
fn group_paragraphs(blocks: &[Block]) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    for block in blocks {
        let text = block_text(block);
        if text.trim().is_empty() {
            continue;
        }
        let number = paragraph_label(&text).map(|l| l.trim_matches(['(', ')']).to_owned());
        match out.last_mut() {
            Some((_, last)) if number.is_none() => last.push_str(&text),
            _ => out.push((number, text)),
        }
    }
    out
}

struct NoteAnchor {
    paragraph: i64,
    /// Zeichenoffset im Absatztext.
    start: usize,
    quote: String,
}

/// Block einer Norm aus der Datenbank: Nummer, Absatzbezeichner, Text.
type DbBlock = (i64, Option<String>, String);

/// Blöcke des zitierten Absatzes, ohne Absatzangabe alle. Ein nummerierter
/// Absatz kann aus mehreren Blöcken bestehen (Einleitung, Aufzählung, Nachsatz).
fn cited_blocks<'a>(paragraphs: &'a [DbBlock], found: &Resolved) -> Vec<&'a DbBlock> {
    let wanted = found.target.paragraph.as_deref();
    let mut current = None;
    paragraphs
        .iter()
        .filter(|(_, number, _)| {
            if number.is_some() {
                current = number.as_deref().map(|l| l.trim_matches(['(', ')']));
            }
            wanted.is_none() || wanted == current
        })
        .collect()
}

/// Zeichenbereich (Beginn, Text) des Satzes `n` in einem Block, gezählt
/// hinter der Absatznummer „(1)“.
fn sentence_in((_, number, text): &DbBlock, n: usize) -> Option<(usize, String)> {
    let label_len = number.as_ref().map_or(0, |l| {
        text.chars().take_while(|c| c.is_whitespace()).count() + l.chars().count()
    });
    let body: String = text.chars().skip(label_len).collect();
    let (from, to) = sentence_range(&body, n)?;
    let sentence: String = body.chars().skip(from).take(to - from).collect();
    Some((label_len + from, sentence.trim_end().to_owned()))
}

/// Alle Listeneinträge mit der Nummer `n`: Block, Zeichenbeginn, Zeile.
fn numbered_lines(blocks: &[&DbBlock], n: &str) -> Vec<NoteAnchor> {
    let mut found = Vec::new();
    for (idx, _, text) in blocks {
        let mut start = 0;
        for line in text.split('\n') {
            if let Some((label, _)) = line.split_once('\t') {
                if label.trim().trim_end_matches(['.', ')']) == n {
                    found.push(NoteAnchor {
                        paragraph: *idx,
                        start,
                        quote: line.trim_end().to_owned(),
                    });
                }
            }
            start += line.chars().count() + 1;
        }
    }
    found
}

/// Lehnt Zitate ab, deren Absatz, Satz oder Nummer es in der Norm nicht gibt.
fn check_position(paragraphs: &[DbBlock], found: &Resolved) -> Result<(), String> {
    let blocks = cited_blocks(paragraphs, found);
    let place = match &found.target.paragraph {
        Some(number) if blocks.is_empty() => {
            return Err(format!("{} hat keinen Absatz {number}.", found.label()))
        }
        Some(number) => format!("{} Abs. {number}", found.label()),
        None => found.label(),
    };
    if let Some(number) = &found.target.number {
        if numbered_lines(&blocks, number).is_empty() {
            return Err(format!("{place} hat keine Nummer {number}."));
        }
    }
    if let Some(sentence) = &found.target.sentence {
        // Sätze nach einer Aufzählung lassen sich nicht sicher zählen; nur ein
        // Absatz aus einem einzigen Block erlaubt eine Aussage.
        let n = sentence.parse().unwrap_or(0);
        let texts: Vec<_> = blocks
            .iter()
            .filter(|b| b.2.chars().any(char::is_alphabetic))
            .collect();
        if n == 0 || matches!(texts.as_slice(), [only] if sentence_in(only, n).is_none()) {
            return Err(format!("{place} hat keinen Satz {sentence}."));
        }
    }
    Ok(())
}

/// Bestimmt die Textstelle einer neuen Notiz im Wortlaut der Datenbank.
fn find_anchor(
    paragraphs: &[DbBlock],
    found: &Resolved,
    quote: Option<&str>,
) -> Result<NoteAnchor, String> {
    check_position(paragraphs, found)?;
    let mut candidates = cited_blocks(paragraphs, found);
    // Zeilen, die nur aus einem Fußnotenzeichen bestehen, sind kein Anker.
    candidates.retain(|(_, _, text)| text.chars().any(char::is_alphabetic));
    let Some(first) = candidates.first() else {
        return Err(format!("{} hat keinen Text zum Anheften.", found.label()));
    };
    let words: Vec<String> = quote
        .unwrap_or_default()
        .split_whitespace()
        .map(regex::escape)
        .collect();
    if words.is_empty() {
        if let Some(number) = &found.target.number {
            let mut lines = numbered_lines(&candidates, number);
            return match (lines.pop(), lines.is_empty()) {
                (Some(line), true) => Ok(line),
                _ => Err(format!(
                    "Nummer {number} kommt mehrfach vor; bitte den Absatz nennen oder mit \
                     quote die Textstelle angeben."
                )),
            };
        }
        let sentence = found.target.sentence.as_deref();
        let n = sentence.map_or(1, |s| s.parse().unwrap_or(0));
        let (start, quote) = sentence_in(first, n).ok_or_else(|| {
            format!(
                "Satz {n} ist nicht eindeutig bestimmbar; bitte die Textstelle mit quote angeben."
            )
        })?;
        return Ok(NoteAnchor {
            paragraph: first.0,
            start,
            quote,
        });
    }
    // Leerraum ist unerheblich: Agenten geben Umbrüche als Leerzeichen wieder.
    let pattern = Regex::new(&words.join(r"\s+")).map_err(|e| e.to_string())?;
    let mut matches = candidates.iter().flat_map(|(paragraph, _, text)| {
        pattern.find_iter(text).map(move |m| NoteAnchor {
            paragraph: *paragraph,
            start: text[..m.start()].chars().count(),
            quote: m.as_str().to_owned(),
        })
    });
    let anchor = matches.next().ok_or_else(|| {
        format!(
            "Die Textstelle steht nicht wörtlich in einem Absatz von {}. \
             get_norm liefert den Wortlaut.",
            found.label()
        )
    })?;
    if matches.next().is_some() {
        return Err(
            "Die Textstelle kommt mehrfach vor; bitte länger zitieren oder den Absatz nennen."
                .into(),
        );
    }
    Ok(anchor)
}

fn deck_name(name: &str) -> Result<String, String> {
    let parts: Vec<&str> = name.split(cards::DECK_SEPARATOR).map(str::trim).collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err("Der Stapelname ist leer oder unvollständig.".into());
    }
    Ok(parts.join(cards::DECK_SEPARATOR))
}

/// Stapel nach vollständigem Namen, sonst nach eindeutigem Titel.
fn find_deck(decks: Vec<DeckInfo>, name: &str) -> Result<DeckInfo, String> {
    let wanted = name.trim().to_lowercase();
    if let Some(deck) = decks.iter().find(|d| d.name.to_lowercase() == wanted) {
        return Ok(deck.clone());
    }
    let mut by_title = decks
        .into_iter()
        .filter(|d| d.title().to_lowercase() == wanted);
    match (by_title.next(), by_title.next()) {
        (Some(deck), None) => Ok(deck),
        (Some(_), Some(_)) => Err(format!(
            "Mehrere Stapel heißen „{name}“; bitte den vollständigen Namen aus list_decks nutzen."
        )),
        _ => Err(format!(
            "Es gibt keinen Stapel „{name}“. list_decks zeigt alle Stapel."
        )),
    }
}

/// Karten werden als HTML gespeichert; Agenten liefern reinen Text.
fn text_to_html(text: &str) -> String {
    let mut out = String::new();
    // Ungerade Teile stehen zwischen „**“; ein unpaariges „**“ bleibt stehen.
    let escaped = html::escape(text.trim());
    let parts: Vec<&str> = escaped.split("**").collect();
    let paired = parts.len() - (parts.len() + 1) % 2;
    for (i, part) in parts.iter().enumerate() {
        if i >= paired {
            out.push_str("**");
            out.push_str(part);
        } else if i % 2 == 1 {
            out.push_str(&format!("<b>{part}</b>"));
        } else {
            out.push_str(part);
        }
    }
    out.replace("\r\n", "\n").replace('\n', "<br>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::anki::tests::TestDir;

    const XML: &str = r#"<dokumente builddate="1" doknr="BJNR1"><norm doknr="BJNR1"><metadaten><jurabk>BGB</jurabk><langue>Bürgerliches Gesetzbuch</langue><standangabe><standtyp>Stand</standtyp><standkommentar>zuletzt geändert 2026</standkommentar></standangabe></metadaten><textdaten/></norm>
<norm doknr="BJNR1BJNG1"><metadaten><jurabk>BGB</jurabk><gliederungseinheit><gliederungskennzahl>010</gliederungskennzahl><gliederungsbez>Buch 2</gliederungsbez><gliederungstitel>Schuldrecht</gliederungstitel></gliederungseinheit></metadaten><textdaten><text format="XML"><Content><P/></Content></text></textdaten></norm>
<norm doknr="BJNR1BJNG2"><metadaten><jurabk>BGB</jurabk><gliederungseinheit><gliederungskennzahl>010010</gliederungskennzahl><gliederungsbez>Titel 1</gliederungsbez><gliederungstitel>Kauf</gliederungstitel></gliederungseinheit></metadaten><textdaten><text format="XML"><Content><P/></Content></text></textdaten></norm>
<norm doknr="BJNR1BJNE1"><metadaten><jurabk>BGB</jurabk><enbez>§ 433</enbez><titel format="XML">Kaufvertrag</titel></metadaten><textdaten><text format="XML"><Content><P>(1) Durch den Kaufvertrag wird der Verkäufer verpflichtet, die Sache zu übergeben. Der Verkäufer hat die Sache nach § 434 frei von Mängeln zu verschaffen, <DL Type="arabic"><DT>1.</DT><DD><LA>frei von Sachmängeln,</LA></DD><DT>2.</DT><DD><LA>frei von Rechtsmängeln.</LA></DD></DL></P><P>(2) Der Käufer ist verpflichtet, den Kaufpreis zu zahlen.</P><table><tgroup cols="2"><tbody><row><entry>Kopf A</entry><entry>Kopf B</entry></row></tbody></tgroup></table></Content></text></textdaten></norm>
</dokumente>"#;

    /// Werkzeuge auf einer eigenen Datenbank; der Ordner lebt mit.
    struct Fixture {
        tools: Tools,
        _dir: TestDir,
    }

    impl Fixture {
        fn new(label: &str) -> Self {
            let dir = TestDir::new(label);
            let path = dir.0.join("gesetze.db");
            importer::import_xml(&path, "bgb", XML).expect("Import");
            Self {
                tools: Tools::new(path),
                _dir: dir,
            }
        }

        fn result(&mut self, name: &str, arguments: Value) -> ToolResult {
            self.tools.call(name, arguments).expect("Werkzeug")
        }

        fn ok(&mut self, name: &str, arguments: Value) -> Value {
            self.result(name, arguments).expect(name)
        }

        fn err(&mut self, name: &str, arguments: Value) -> String {
            self.result(name, arguments).expect_err(name)
        }
    }

    /// Jedes beschriebene Werkzeug existiert und lehnt Unbekanntes ab. So
    /// laufen auch die Werkzeuge der Oberfläche nicht über D-Bus.
    #[test]
    fn definitions_match_dispatch() {
        let mut f = Fixture::new("mcp-werkzeuge");
        for tool in definitions() {
            let name = tool["name"].as_str().expect("Name");
            let err = f.err(name, json!({ "gibt_es_nicht": 1 }));
            assert!(err.starts_with("Ungültige Parameter"), "{name}: {err}");
            // Alle beschriebenen Parameter kennt auch die Struktur dahinter.
            for property in tool["inputSchema"]["properties"]
                .as_object()
                .expect("Parameter")
                .keys()
            {
                assert!(err.contains(&format!("`{property}`")), "{name}: {property}");
            }
        }
        assert!(f.tools.call("gibt_es_nicht", json!({})).is_none());
    }

    #[test]
    fn norm_text_keeps_lists_and_tables() {
        let mut f = Fixture::new("mcp-norm");
        let norm = f.ok("get_norm", json!({ "citation": "§ 433 BGB" }));
        assert_eq!(norm["citation"], "§ 433 BGB");
        assert_eq!(norm["stand"], "zuletzt geändert 2026");
        assert_eq!(
            norm["outline"],
            json!(["Buch 2 Schuldrecht", "Titel 1 Kauf"])
        );
        assert_eq!(norm["references"], json!(["§ 434"]));
        let paragraphs = norm["paragraphs"].as_array().expect("Absätze");
        assert_eq!(paragraphs.len(), 2);
        let first = paragraphs[0]["text"].as_str().expect("Text");
        assert!(first.contains("2.\tfrei von Rechtsmängeln."), "{first}");
        let second = paragraphs[1]["text"].as_str().expect("Text");
        assert!(second.ends_with("Kopf A | Kopf B"), "{second}");

        let one = f.ok("get_norm", json!({ "citation": "433 II", "law": "bgb" }));
        assert_eq!(one["paragraphs"].as_array().expect("Absätze").len(), 1);
        assert_eq!(one["paragraphs"][0]["paragraph"], "2");
    }

    #[test]
    fn wrong_citations_are_errors_not_near_misses() {
        let mut f = Fixture::new("mcp-zitate");
        assert!(f
            .err("get_norm", json!({ "citation": "§ 43 BGB" }))
            .contains("keine Norm"));
        assert!(f
            .err("get_norm", json!({ "citation": "§ 433 Abs. 9 BGB" }))
            .contains("keinen Absatz"));
        assert!(f
            .err("get_norm", json!({ "citation": "§ 1 ZPO" }))
            .contains("nicht installiert"));
        assert!(f
            .err("get_norm", json!({ "citation": "§ 433" }))
            .contains("Gesetzeskürzel"));
    }

    #[test]
    fn search_and_outline() {
        let mut f = Fixture::new("mcp-suche");
        let hits = f.ok("search_norms", json!({ "query": "Kaufpreis zahlen" }));
        assert_eq!(hits["hits"][0]["citation"], "§ 433 BGB");
        let snippet = hits["hits"][0]["snippet"].as_str().expect("Ausschnitt");
        assert!(snippet.contains("**Kaufpreis**"), "{snippet}");
        let none = f.ok("search_norms", json!({ "query": "Kaufpreis Mond" }));
        assert_eq!(none["hits"], json!([]));

        let outline = f.ok("get_outline", json!({ "law": "BGB" }));
        let book = &outline["units"][0];
        assert_eq!(book["title"], "Buch 2 Schuldrecht");
        let unit = f.ok(
            "get_outline",
            json!({ "law": "BGB", "unit_id": book["id"] }),
        );
        assert_eq!(unit["norms"][0]["norm"], "§ 433");
    }

    #[test]
    fn notes_are_anchored_to_the_stored_wording() {
        let mut f = Fixture::new("mcp-notizen");
        // Ohne Textstelle: erster Satz des Absatzes, ohne Absatznummer.
        let first = f.ok(
            "create_note",
            json!({ "citation": "§ 433 Abs. 2 BGB", "text": "Hauptpflicht" }),
        );
        assert_eq!(
            first["quote"],
            "Der Käufer ist verpflichtet, den Kaufpreis zu zahlen."
        );
        // Leerraum der Textstelle ist unerheblich, der Wortlaut zählt.
        f.ok(
            "create_note",
            json!({ "citation": "§ 433 BGB", "quote": "2. frei von\nRechtsmängeln", "color": "blue" }),
        );
        let db = f.tools.db().expect("Datenbank");
        let law = db.law_by_slug("bgb").expect("Gesetz").expect("BGB");
        let id = db
            .norm_id_by_enbez(law.id, "§ 433")
            .expect("Norm")
            .expect("§ 433");
        let paragraphs = db.paragraphs(id).expect("Absätze");
        let notes = db.annotations_for_norm("bgb", "§ 433").expect("Notizen");
        assert_eq!(notes.len(), 2);
        assert!(notes.iter().any(|n| n.kind == AnnotationKind::Highlight));
        for note in &notes {
            let text = &paragraphs
                .iter()
                .find(|p| p.0 == note.paragraph)
                .expect("Absatz")
                .2;
            let slice: String = text
                .chars()
                .skip(note.start as usize)
                .take((note.end - note.start) as usize)
                .collect();
            assert_eq!(slice, note.quote);
        }
        // Mehrdeutige und fremde Textstellen werden abgelehnt.
        assert!(f
            .err(
                "create_note",
                json!({ "citation": "§ 433 BGB", "quote": "frei von", "text": "x" })
            )
            .contains("mehrfach"));
        assert!(f
            .err(
                "create_note",
                json!({ "citation": "§ 433 BGB", "quote": "Mond", "text": "x" })
            )
            .contains("wörtlich"));
    }

    #[test]
    fn notes_follow_sentence_and_number() {
        let mut f = Fixture::new("mcp-notizstelle");
        let mut quote = |citation: &str| {
            f.ok("create_note", json!({ "citation": citation, "text": "x" }))["quote"].clone()
        };
        assert!(quote("§ 433 Abs. 1 Satz 2 BGB")
            .as_str()
            .is_some_and(|q| q.starts_with("Der Verkäufer hat")));
        assert_eq!(
            quote("§ 433 Abs. 1 Nr. 2 BGB"),
            "2.\tfrei von Rechtsmängeln."
        );
        let total = |f: &mut Fixture, citation: &str| {
            f.ok("list_notes", json!({ "citation": citation }))["total"].clone()
        };
        assert_eq!(total(&mut f, "§ 433 BGB"), 2);
        assert_eq!(total(&mut f, "§ 433 Abs. 1 BGB"), 2);
        assert_eq!(total(&mut f, "§ 433 Abs. 2 BGB"), 0);
    }

    #[test]
    fn missing_positions_and_contradicting_laws_are_errors() {
        let mut f = Fixture::new("mcp-stelle");
        for (citation, message) in [
            ("§ 433 Abs. 9 BGB", "keinen Absatz"),
            ("§ 433 Abs. 2 Satz 9 BGB", "keinen Satz"),
            ("§ 433 Abs. 1 Nr. 9 BGB", "keine Nummer"),
            ("§ 433 Abs. 1, 2 BGB", "kein verständliches"),
        ] {
            for name in ["get_norm", "open_norm", "create_note", "list_notes"] {
                if name == "list_notes" && !citation.contains("Abs. 9") {
                    continue;
                }
                let err = f.err(name, json!({ "citation": citation }));
                assert!(err.contains(message), "{name} {citation}: {err}");
            }
        }
        assert!(f
            .err("get_norm", json!({ "citation": "§ 433 BGB", "law": "ZPO" }))
            .contains("verschiedene Gesetze"));
    }

    #[test]
    fn notes_can_be_reviewed_changed_and_deleted() {
        let mut f = Fixture::new("mcp-notizpflege");
        let id = f.ok(
            "create_note",
            json!({ "citation": "§ 433 BGB", "text": "Alt" }),
        )["id"]
            .clone();
        f.ok(
            "update_note",
            json!({ "id": id, "text": "Neu", "color": "green" }),
        );
        let notes = f.ok("list_notes", json!({ "law": "BGB", "query": "neu" }));
        assert_eq!(notes["total"], 1);
        assert_eq!(notes["notes"][0]["color"], "green");
        assert_eq!(notes["notes"][0]["citation"], "§ 433 BGB");
        assert!(f
            .err("update_note", json!({ "id": id, "color": "beige" }))
            .contains("Farbe"));
        f.ok("delete_note", json!({ "id": id }));
        assert!(f
            .err("delete_note", json!({ "id": id }))
            .contains("keine Notiz"));
    }

    #[test]
    fn flashcards_from_plain_text() {
        let mut f = Fixture::new("mcp-karten");
        let created = f.ok(
            "create_flashcards",
            json!({ "deck": "Zivilrecht :: Kauf", "cards": [
                { "front": "Pflichten nach § 433 BGB?", "back": "**Übergabe**\nx < y", "tags": ["BGB BT"] },
                { "front": "F2", "back": "A2" },
            ]}),
        );
        assert_eq!(created["deck"], "Zivilrecht::Kauf");
        assert_eq!(created["created"], 2);
        // Weitere Karten kommen in denselben Stapel; der Titel genügt zum Lesen.
        f.ok(
            "create_flashcards",
            json!({ "deck": "Zivilrecht::Kauf", "cards": [{ "front": "F3", "back": "A3" }] }),
        );
        let list = f.ok("list_flashcards", json!({ "deck": "Kauf" }));
        assert_eq!(list["total"], 3);
        assert_eq!(list["cards"][0]["back"], "**Übergabe**\nx < y");
        assert_eq!(list["cards"][0]["tags"], "BGB_BT");
        assert_eq!(list["cards"][2]["front"], "F3");

        let id = list["cards"][1]["id"].clone();
        f.ok("update_flashcard", json!({ "id": id, "back": "Neu" }));
        let list = f.ok(
            "list_flashcards",
            json!({ "deck": "Kauf", "offset": 1, "limit": 1 }),
        );
        assert_eq!(list["cards"][0]["front"], "F2");
        assert_eq!(list["cards"][0]["back"], "Neu");
        f.ok("delete_flashcard", json!({ "id": id }));
        assert!(f
            .err("delete_flashcard", json!({ "id": id }))
            .contains("keine Karte"));
        assert_eq!(f.ok("list_decks", json!({}))["decks"][0]["cards"], 2);
        assert!(f
            .err(
                "create_flashcards",
                json!({ "deck": "A::", "cards": [{ "front": "F", "back": "A" }] })
            )
            .contains("Stapelname"));
    }

    #[test]
    fn plain_text_becomes_card_html() {
        assert_eq!(text_to_html("a **b** c"), "a <b>b</b> c");
        assert_eq!(text_to_html("**b**"), "<b>b</b>");
        assert_eq!(text_to_html("2 ** 3"), "2 ** 3");
        assert_eq!(text_to_html("**a** ** b"), "<b>a</b> ** b");
        assert_eq!(text_to_html("a\nb & <i>"), "a<br>b &amp; &lt;i&gt;");
    }
}
