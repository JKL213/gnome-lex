// SPDX-License-Identifier: LGPL-3.0-or-later

//! Strukturierte Landesrecht-Exporte. Nur explizite Markierungen eröffnen Normen.
use super::{
    xml::{ParsedLaw, ParsedNorm, ParsedUnit},
    ImportError::{self, StateFormat},
    Source, SourceFormat,
};
use crate::model::text::{Block, Cell, ListItem, Span};
use gtk::glib;
use std::collections::HashSet;

fn clean(s: &str) -> String {
    s.trim()
        .replace("**", "")
        .replace("\\.", ".")
        .replace("\\)", ")")
        .replace("<br>", "\n")
        .replace("\\|", "|")
}
fn paragraph(s: &str) -> Block {
    Block::Paragraph {
        spans: vec![Span::plain(clean(s))],
    }
}

fn blocks(lines: &[&str], depth: usize) -> Vec<Block> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        i += 1;
        if line.is_empty() {
            continue;
        }
        if line.starts_with('|') && line.ends_with('|') && line.len() > 1 {
            let mut rows = Vec::new();
            let mut header_rows = 0;
            i -= 1;
            while let Some(row) = lines
                .get(i)
                .map(|s| s.trim())
                .filter(|s| s.starts_with('|') && s.ends_with('|') && s.len() > 1)
            {
                i += 1;
                if row.chars().all(|c| "|-: ".contains(c)) {
                    header_rows = rows.len();
                    continue;
                }
                rows.push(
                    row[1..row.len() - 1]
                        .replace("\\|", "\0")
                        .split('|')
                        .map(|s| Cell {
                            blocks: vec![paragraph(&s.replace('\0', "|"))],
                            colspan: 1,
                            rowspan: 1,
                        })
                        .collect(),
                );
            }
            if !rows.is_empty() {
                out.push(Block::Table {
                    title: None,
                    header_rows,
                    rows,
                })
            }
        } else if line.starts_with("- ") && depth < 16 {
            i -= 1;
            let indent = lines[i].len() - line.len();
            let mut items = Vec::new();
            while let Some(item) = lines
                .get(i)
                .and_then(|s| s.get(indent..))
                .and_then(|s| s.strip_prefix("- "))
            {
                i += 1;
                let start = i;
                while i < lines.len()
                    && (lines[i].trim().is_empty()
                        || lines[i].len() - lines[i].trim_start().len() > indent)
                {
                    i += 1
                }
                let (label, text) = item
                    .split_once(' ')
                    .filter(|(l, _)| l.ends_with("\\.") || l.ends_with(')'))
                    .unwrap_or(("•", item));
                let mut body = vec![paragraph(text)];
                body.extend(blocks(&lines[start..i], depth + 1));
                items.push(ListItem {
                    label: vec![Span::plain(clean(label))],
                    blocks: body,
                });
            }
            out.push(Block::List {
                kind: "DL".into(),
                items,
            });
        } else {
            out.push(paragraph(line))
        }
    }
    out
}

pub(super) fn parse(source: &Source, bytes: &[u8]) -> Result<ParsedLaw, ImportError> {
    let SourceFormat::StateMarkdown {
        portal,
        minimum_norms,
    } = source.format
    else {
        return Err(StateFormat);
    };
    let text = std::str::from_utf8(bytes).map_err(|_| StateFormat)?;
    let (header, body) = text
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .ok_or(StateFormat)?;
    let field = |key: &str| {
        header
            .lines()
            .find_map(|s| s.strip_prefix(key))
            .map(|s| s.trim().trim_matches('\''))
            .filter(|s| !s.is_empty())
            .ok_or(StateFormat)
    };
    let url = field("quelle:")?;
    if field("land:")? != source.jurisdiction
        || !url.starts_with(&format!("https://{portal}/"))
        || !text.ends_with('\n')
    {
        return Err(StateFormat);
    }
    let mut law = ParsedLaw::default();
    let m = &mut law.meta;
    m.doknr = source.slug.into();
    m.title = field("titel:")?.into();
    m.jurabk = source.abbrev.into();
    let expected = match source.slug {
        "by-bayverf" => "BayVerf",
        "bb-212792" => "212792",
        "nw-26486" => "26486",
        "nw-32203" => "BauO NRW 2018",
        "sn-3975" => "Verfassung",
        _ => source.abbrev,
    };
    if field("abkuerzung:")? != expected {
        return Err(StateFormat);
    }
    m.amtabk = field("abkuerzung:")
        .ok()
        .filter(|a| *a != source.abbrev && *a != "Verfassung" && a.chars().any(char::is_alphabetic))
        .map(str::to_owned);
    m.stand = Some(field("stand:")?.into());
    m.source_url = Some(url.into());
    m.content_hash = Some(
        glib::compute_checksum_for_data(glib::ChecksumType::Sha256, bytes)
            .ok_or(StateFormat)?
            .to_string(),
    );
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut seen = HashSet::new();
    let mut unit_notes = Vec::new();
    let number =
        regex::Regex::new(r"^((?:Artikel|Art\.|§)\s*\d+)(?:\s*([a-z])\b)?(?:\s+|$)(.*)").unwrap();
    for section in body.split("\n<!-- ").skip(1) {
        let (marker, rest) = section.split_once(" -->\n").ok_or(StateFormat)?;
        let (kind, attrs) = marker.split_once(" id=\"").ok_or(StateFormat)?;
        let (id, extra) = attrs.split_once('"').ok_or(StateFormat)?;
        if id.is_empty() || !seen.insert((kind, id)) {
            return Err(StateFormat);
        }
        let doknr = format!("{}:{id}", source.slug);
        let mut lines = rest.lines();
        let heading = lines
            .next()
            .filter(|s| s.starts_with("##"))
            .map(|s| s.trim_start_matches('#').trim())
            .filter(|s| !s.is_empty())
            .ok_or(StateFormat)?;
        if kind == "gliederung" {
            let level: usize = extra
                .strip_prefix(" ebene=\"")
                .and_then(|s| s.strip_suffix('"'))
                .and_then(|s| s.parse().ok())
                .ok_or(StateFormat)?;
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            let parent = stack.last().map(|x| x.1);
            law.units.push(ParsedUnit {
                doknr,
                kennzahl: id.into(),
                bez: clean(heading),
                titel: None,
                parent,
                depth: stack.len(),
            });
            stack.push((level, law.units.len() - 1));
            unit_notes.extend(
                lines
                    .filter_map(|l| l.strip_prefix("> "))
                    .filter(|n| *n != "**Fußnote**"),
            );
            continue;
        }
        if kind != "norm" {
            return Err(StateFormat);
        }
        let (enbez, titel) = number.captures(heading).map_or_else(
            || {
                let mut name = clean(heading);
                if let Some(index) = id.strip_prefix("ohnebezeichnung-") {
                    name.push_str(&format!(" ({index})"));
                }
                (name, None)
            },
            |c| {
                (
                    format!("{}{}", clean(&c[1]), c.get(2).map_or("", |m| m.as_str())),
                    (!c[3].is_empty()).then(|| clean(&c[3])),
                )
            },
        );
        let (mut notes, mut content) = (std::mem::take(&mut unit_notes), Vec::new());
        for line in lines {
            if let Some(note) = line.strip_prefix('>') {
                if !note.trim().is_empty() && note.trim() != "**Fußnote**" {
                    notes.push(note)
                }
            } else {
                content.push(line)
            }
        }
        law.norms.push(ParsedNorm {
            doknr,
            enbez: Some(enbez),
            titel,
            unit: stack.last().map(|x| x.1),
            blocks: blocks(&content, 0),
            fussnoten: blocks(&notes, 0),
            ..Default::default()
        });
    }
    if law.norms.len() < minimum_norms || !law.norms.iter().any(|n| !n.blocks.is_empty()) {
        return Err(StateFormat);
    }
    Ok(law)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_structure() {
        let sample = "---\nland: BY\nabkuerzung: T\ntitel: Test\nquelle: https://example.org/a\nstand: heute\n---\n\n<!-- gliederung id=\"a\" ebene=\"1\" -->\n## Teil A\n\n<!-- norm id=\"art1\" -->\n### Art. 1 Test\n(1) Text\n- 1\\. Punkt\n  - a) Unterpunkt\n| A | B |\n|---|---|\n| 1 | 2 |\n> **Fußnote**\n> Hinweis\n";
        let src = super::super::state("by-test", "T", "Test", "BY", "example.org", 1);
        let law = parse(&src, sample.as_bytes()).unwrap();
        let n = &law.norms[0];
        let revised = parse(
            &src,
            sample
                .replace("Art. 1 Test", "Artikel 29 a Test")
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(revised.norms[0].enbez.as_deref(), Some("Artikel 29a"));
        assert_ne!(law.meta.content_hash, revised.meta.content_hash);
        assert_eq!(law.meta.stand, revised.meta.stand);
        assert_eq!(n.enbez.as_deref(), Some("Art. 1"));
        assert_eq!(n.unit, Some(0));
        assert!(
            matches!(&n.blocks[1],Block::List{items,..} if matches!(items[0].blocks[1],Block::List{..}))
        );
        assert!(matches!(&n.blocks[2], Block::Table { header_rows: 1, .. }));
        assert_eq!(n.fussnoten.len(), 1);
        for bad in [
            sample.replace("BY", "NW"),
            sample.replace("abkuerzung: T", "abkuerzung: U"),
            sample.replace("norm id", "broken id"),
            sample.trim_end().to_owned(),
        ] {
            assert!(parse(&src, bad.as_bytes()).is_err())
        }
    }
    #[test]
    #[ignore = "Lädt die 16 aktuellen Landesgesetze aus dem Netz"]
    fn import_catalog() {
        use super::super::{check_update, install_law, UpdateCheck, SOURCES};
        use crate::db::Database;
        let dir = std::env::temp_dir().join(glib::uuid_string_random().as_str());
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("laws.db");
        glib::MainContext::default().block_on(async {
            let db = Database::open(&path).unwrap();
            for s in SOURCES.iter().filter(|s| s.jurisdiction != "DE") {
                let report = install_law(path.clone(), s.slug, |_| {})
                    .await
                    .unwrap_or_else(|e| panic!("{}: {e}", s.slug));
                let id = db.first_norm_id(report.law_id).unwrap().unwrap();
                let first = db.norm(id).unwrap().unwrap().info.enbez.unwrap();
                assert!(
                    !db.quick_search(s.abbrev, None, 1).unwrap().is_empty(),
                    "{}",
                    s.slug
                );
                let a = crate::db::legacy_note(s.slug, &first);
                let note_id = db.insert_annotation(&a).unwrap();
                assert!(matches!(
                    check_update(path.clone(), s.slug, |_| {}).await.unwrap(),
                    UpdateCheck::UpToDate(_)
                ));
                if s.slug == "nw-26486" {
                    assert!(db
                        .norm_by_enbez(report.law_id, "Artikel 29a")
                        .unwrap()
                        .is_some());
                    install_law(path.clone(), s.slug, |_| {}).await.unwrap();
                    assert_eq!(db.annotation(note_id).unwrap().unwrap().note, a.note);
                }
            }
            assert_eq!(db.laws().unwrap().len(), 16);
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
