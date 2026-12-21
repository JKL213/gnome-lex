// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Auflösung von Normzitaten aus Anfragen („§ 433 Abs. 1 BGB“, „253 zpo“,
//! „Art. 5 GG“). Anders als die Schnellsuche wird nie auf einen ähnlichen
//! Treffer ausgewichen: Eine unbekannte Norm ist ein Fehler, damit ein
//! Agent nicht unbemerkt mit dem falschen Paragraphen arbeitet.

use std::sync::OnceLock;

use regex::Regex;

use crate::db::Database;
use crate::importer::{Source, SOURCES};
use crate::model::{LawInfo, NormInfo};
use crate::refs::JumpTarget;

/// Aufgelöstes Zitat.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub law: LawInfo,
    pub norm: NormInfo,
    pub target: JumpTarget,
}

impl Resolved {
    pub fn enbez(&self) -> &str {
        self.norm.enbez.as_deref().unwrap_or_default()
    }

    /// Zitierform, z. B. „§ 433 BGB“.
    pub fn label(&self) -> String {
        format!("{} {}", self.enbez(), self.law.jurabk)
    }
}

/// Alle Namen, unter denen ein Gesetz angesprochen werden kann, mit Slug.
fn law_names(laws: &[LawInfo]) -> Vec<(String, String)> {
    let installed = laws.iter().flat_map(|l| {
        [
            Some(&l.slug),
            Some(&l.jurabk),
            l.amtabk.as_ref(),
            Some(&l.title),
        ]
        .into_iter()
        .flatten()
        .map(|name| (normalize(name), l.slug.clone()))
    });
    let known = SOURCES
        .iter()
        .flat_map(|s| [s.slug, s.abbrev, s.name].map(|name| (normalize(name), s.slug.to_owned())));
    installed.chain(known).collect()
}

fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Slug zu Kürzel, Slug oder Titel eines installierten oder bekannten Gesetzes.
pub fn resolve_slug(laws: &[LawInfo], name: &str) -> Result<String, String> {
    let wanted = normalize(name);
    let mut slugs: Vec<String> = law_names(laws)
        .into_iter()
        .filter(|(n, _)| *n == wanted)
        .map(|(_, slug)| slug)
        .collect();
    slugs.sort();
    slugs.dedup();
    match slugs.as_slice() {
        [slug] => Ok(slug.clone()),
        [] => Err(format!(
            "Unbekanntes Gesetz „{name}“. list_laws zeigt die verfügbaren Gesetze."
        )),
        many => Err(format!(
            "„{name}“ ist mehrdeutig, bitte einen Slug angeben: {}",
            many.join(", ")
        )),
    }
}

/// Installiertes Gesetz zu einem Namen.
pub fn resolve_law(db: &Database, name: &str) -> Result<LawInfo, String> {
    let laws = db.laws().map_err(|e| e.to_string())?;
    installed(&laws, &resolve_slug(&laws, name)?)
}

fn installed(laws: &[LawInfo], slug: &str) -> Result<LawInfo, String> {
    laws.iter()
        .find(|l| l.slug == slug)
        .cloned()
        .ok_or_else(|| {
            let abbrev = Source::by_slug(slug).map_or(slug, |s| s.abbrev);
            format!(
                "{abbrev} ist nicht installiert. Mit update_law (law: \"{slug}\") herunterladen."
            )
        })
}

/// Löst ein Zitat auf. Das Gesetz steht im Zitat oder in `law`.
pub fn resolve(db: &Database, citation: &str, law: Option<&str>) -> Result<Resolved, String> {
    let laws = db.laws().map_err(|e| e.to_string())?;
    let (rest, cited) = split_law(citation, &law_names(&laws));
    let slug = match (cited, law) {
        (Some(name), Some(law)) => {
            let slug = resolve_slug(&laws, &name)?;
            if resolve_slug(&laws, law)? != slug {
                return Err(format!(
                    "Das Zitat „{citation}“ und law „{law}“ nennen verschiedene Gesetze."
                ));
            }
            slug
        }
        (Some(name), None) => resolve_slug(&laws, &name)?,
        (None, Some(name)) => resolve_slug(&laws, name)?,
        (None, None) => {
            return Err(format!(
                "In „{citation}“ fehlt ein bekanntes Gesetzeskürzel (z. B. „§ 433 BGB“)."
            ))
        }
    };
    let law = installed(&laws, &slug)?;
    let norms = db.norm_infos(law.id).map_err(|e| e.to_string())?;
    let (keys, target) = parse_norm(&rest)
        .ok_or_else(|| format!("„{citation}“ ist kein verständliches Normzitat."))?;
    for key in &keys {
        match find_norms(&norms, key).as_slice() {
            [] => {}
            [norm] => {
                let norm = (*norm).clone();
                return Ok(Resolved { law, norm, target });
            }
            _ => {
                return Err(format!(
                    "„{key}“ kommt in {} mehrfach vor und lässt sich so nicht eindeutig zitieren.",
                    law.jurabk
                ))
            }
        }
    }
    if let Some(norm) = keys.iter().find_map(|key| find_in_range(&norms, key)) {
        let norm = norm.clone();
        return Ok(Resolved { law, norm, target });
    }
    let hint = match related_sections(&norms, &keys).as_slice() {
        [] => String::new(),
        found => {
            let more = if found.len() > 5 { ", …" } else { "" };
            let shown = &found[..found.len().min(5)];
            format!(
                " Das Gesetz zählt Paragraphen innerhalb der Artikel, z. B. {}{more}.",
                shown.join(", ")
            )
        }
    };
    Err(format!(
        "{} enthält keine Norm „{}“ (Stand: {}).{hint}",
        law.jurabk,
        keys[0],
        law.stand.as_deref().unwrap_or("unbekannt")
    ))
}

/// Bezeichnungen wie „Art 229 § 6“, zu denen nur der Artikel oder nur der
/// Paragraph genannt wurde.
fn related_sections<'a>(norms: &'a [NormInfo], keys: &[String]) -> Vec<&'a str> {
    norms
        .iter()
        .filter_map(|n| n.enbez.as_deref())
        .filter(|enbez| {
            enbez_key(enbez)
                .split_once(" § ")
                .is_some_and(|(article, section)| {
                    keys.iter()
                        .any(|k| k == article || k.strip_prefix("§ ") == Some(section))
                })
        })
        .collect()
}

/// Trennt das Gesetz am Ende („§ 433 BGB“) oder Anfang („BGB 433“) ab.
fn split_law(citation: &str, names: &[(String, String)]) -> (String, Option<String>) {
    // Ein Satzpunkt am Ende („§ 433 BGB.“) gehört nicht zum Zitat.
    let text = normalize(citation).trim_end_matches('.').to_owned();
    let longest = |matches: &dyn Fn(&str) -> bool| {
        names
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| matches(name))
            .max_by_key(|name| name.len())
            .map(str::to_owned)
    };
    if let Some(name) = longest(&|name| {
        text.strip_suffix(name)
            .is_some_and(|before| before.is_empty() || before.ends_with(' '))
    }) {
        return (
            text[..text.len() - name.len()].trim().to_owned(),
            Some(name),
        );
    }
    if let Some(name) = longest(&|name| {
        text.strip_prefix(name)
            .is_some_and(|after| after.starts_with(' '))
    }) {
        return (text[name.len()..].trim().to_owned(), Some(name));
    }
    (text, None)
}

fn norm_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^(?:(?P<sign>§§?|artikel|art\.?)\s*)?(?P<num>\d+[a-z]{0,2})\b(?:\s*§\s*(?P<sub>\d+[a-z]{0,2})\b)?(?P<tail>.*)$",
        )
        .expect("regex")
    })
}

fn tail_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?x)^
            (?:[\s,]*(?:(?:absatz|abs\.?)\s*(?P<abs>\d+[a-z]?)
                |(?P<roman>[ivx]+)(?:\s+(?P<kurzsatz>\d+))?)\b)?
            (?:[\s,]*(?:satz|s\.?)\s*(?P<satz>\d+)\b)?
            (?:[\s,]*(?:nummer|nr\.?|ziff\.?)\s*(?P<nr>\d+[a-z]?)\b)?
            [\s,]*(?:ff?\.?)?\s*$",
        )
        .expect("regex")
    })
}

/// Liefert die möglichen Bezeichnungen und die Stelle in der Norm. Ohne
/// „§“ oder „Art.“ kommt beides in Betracht.
fn parse_norm(text: &str) -> Option<(Vec<String>, JumpTarget)> {
    if text.is_empty() {
        return None;
    }
    let Some(caps) = norm_regex().captures(text) else {
        // „Anlage 1“, „Eingangsformel“, „§§ 15 bis 20“.
        return Some((vec![enbez_key(text)], JumpTarget::default()));
    };
    let num = &caps["num"];
    let tail = &caps["tail"];
    let Some(inner) = tail_regex().captures(tail) else {
        // „§§ 15 bis 20“ und „Art 74a und 75“ sind eigene Bezeichnungen, alles
        // andere („Abs. 1, 2“) ist unklar.
        let tail = tail.trim_start();
        return (text.starts_with("§§") || tail.starts_with("bis ") || tail.starts_with("und "))
            .then(|| (vec![enbez_key(text)], JumpTarget::default()));
    };
    let get = |name: &str| inner.name(name).map(|m| m.as_str().to_owned());
    let paragraph = match (get("abs"), get("roman")) {
        (Some(abs), _) => Some(abs),
        (None, Some(roman)) => Some(roman_number(&roman)?.to_string()),
        (None, None) => None,
    };
    let target = JumpTarget {
        paragraph,
        // Ohne „Satz“ nur in der Kurzform „I 1“: „Abs. 1, 2“ meint Absätze.
        sentence: get("satz").or_else(|| get("kurzsatz")),
        number: get("nr"),
    };
    let sub = caps
        .name("sub")
        .map(|s| format!(" § {}", s.as_str()))
        .unwrap_or_default();
    let keys = match caps.name("sign").map(|s| s.as_str()) {
        Some(sign) if sign.starts_with('§') => {
            if !sub.is_empty() {
                return None;
            }
            vec![format!("§ {num}")]
        }
        Some(_) => vec![format!("art {num}{sub}")],
        None if !sub.is_empty() => vec![format!("art {num}{sub}")],
        None => vec![format!("§ {num}"), format!("art {num}")],
    };
    Some((keys, target))
}

fn roman_number(roman: &str) -> Option<u32> {
    let value = |c| match c {
        'i' => 1,
        'v' => 5,
        'x' => 10,
        _ => 0,
    };
    // Von rechts: Ein kleinerer Wert vor einem größeren wird abgezogen.
    let mut total = 0u32;
    let mut previous = 0;
    for digit in roman.chars().rev().map(value) {
        if digit < previous {
            total = total.checked_sub(digit)?;
        } else {
            total += digit;
            previous = digit;
        }
    }
    // „IIV“ oder „VX“ sind Tippfehler und keine Absatzangabe.
    let (tens, ones) = ((total / 10) as usize, (total % 10) as usize);
    let canonical =
        "x".repeat(tens) + ["", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix"][ones];
    (total > 0 && canonical == roman).then_some(total)
}

/// Vergleichsform einer Bezeichnung: klein, „Artikel“/„Art.“ als „art“.
fn enbez_key(enbez: &str) -> String {
    let text = normalize(enbez);
    for prefix in ["artikel ", "art. "] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return format!("art {rest}");
        }
    }
    text
}

fn find_norms<'a>(norms: &'a [NormInfo], key: &str) -> Vec<&'a NormInfo> {
    norms
        .iter()
        .filter(|n| n.enbez.as_deref().is_some_and(|e| enbez_key(e) == key))
        .collect()
}

/// Weggefallene Normen stehen gesammelt als „§§ 15 bis 20“ oder
/// „Art 74a und 75“ im Gesetz.
fn find_in_range<'a>(norms: &'a [NormInfo], key: &str) -> Option<&'a NormInfo> {
    let (prefix, number) = match key.strip_prefix("§ ") {
        Some(number) => ("§§ ", number),
        None => ("art ", key.strip_prefix("art ")?),
    };
    if number.contains('§') {
        return None;
    }
    let wanted = split_number(number)?;
    norms.iter().find(|n| {
        let enbez = n.enbez.as_deref().map(enbez_key).unwrap_or_default();
        let Some(range) = enbez.strip_prefix(prefix) else {
            return false;
        };
        if let Some((from, to)) = range.split_once(" bis ") {
            return matches!(
                (split_number(from), split_number(to)),
                (Some(from), Some(to)) if from <= wanted && wanted <= to
            );
        }
        range
            .split_once(" und ")
            .is_some_and(|(a, b)| [a, b].map(split_number).contains(&Some(wanted)))
    })
}

fn split_number(text: &str) -> Option<(u32, &str)> {
    let text = text.trim();
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    Some((text[..digits].parse().ok()?, &text[digits..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (Vec<String>, JumpTarget) {
        parse_norm(&normalize(text)).expect("Zitat")
    }

    #[test]
    fn citations_are_parsed() {
        assert_eq!(parse("§ 433").0, ["§ 433"]);
        assert_eq!(parse("§433").0, ["§ 433"]);
        assert_eq!(parse("312b").0, ["§ 312b", "art 312b"]);
        assert_eq!(parse("Art. 5").0, ["art 5"]);
        assert_eq!(parse("Artikel 229 § 6").0, ["art 229 § 6"]);
        assert_eq!(parse("Anlage 1").0, ["anlage 1"]);
        assert_eq!(parse("§§ 15 bis 20").0, ["§§ 15 bis 20"]);
        assert_eq!(parse("§ 280 ff.").0, ["§ 280"]);
        assert_eq!(parse("229 § 6").0, ["art 229 § 6"]);
        assert_eq!(parse("Art 74a und 75").0, ["art 74a und 75"]);
    }

    #[test]
    fn inner_positions_are_parsed() {
        let target = |abs: Option<&str>, satz: Option<&str>, nr: Option<&str>| JumpTarget {
            paragraph: abs.map(Into::into),
            sentence: satz.map(Into::into),
            number: nr.map(Into::into),
        };
        assert_eq!(
            parse("§ 433 Abs. 1 Satz 2").1,
            target(Some("1"), Some("2"), None)
        );
        assert_eq!(
            parse("§ 323 Abs. 2 Nr. 3").1,
            target(Some("2"), None, Some("3"))
        );
        assert_eq!(parse("§ 433 I 1").1, target(Some("1"), Some("1"), None));
        assert_eq!(
            parse("§ 433 Abs 1 S 2").1,
            target(Some("1"), Some("2"), None)
        );
        assert_eq!(parse("§ 651 IV").1, target(Some("4"), None, None));
        assert_eq!(parse("§ 437 Nr. 2").1, target(None, None, Some("2")));
    }

    #[test]
    fn unknown_remainder_is_rejected() {
        for text in [
            "§ 1 xyzg",
            "§ 433 abs. 1, 2",
            "§ 433 abs. 1 und 2",
            "§ 433 i, 2",
            "§ 437 nr. 2, 3",
            "§ 5 § 3",
            "§ 312a vx",
        ] {
            assert!(parse_norm(text).is_none(), "{text}");
        }
        assert!(parse_norm("").is_none());
    }

    #[test]
    fn roman_numbers() {
        for (roman, value) in [("i", 1), ("iv", 4), ("vi", 6), ("ix", 9), ("xii", 12)] {
            assert_eq!(roman_number(roman), Some(value), "{roman}");
        }
        for roman in ["iiv", "iiii", "vx", "vv"] {
            assert_eq!(roman_number(roman), None, "{roman}");
        }
    }

    #[test]
    fn law_is_split_off_at_either_end() {
        let names = law_names(&[]);
        assert_eq!(
            split_law("§ 433  BGB", &names),
            ("§ 433".into(), Some("bgb".into()))
        );
        assert_eq!(
            split_law("zpo 253", &names),
            ("253".into(), Some("zpo".into()))
        );
        assert_eq!(
            split_law("§ 5 SGB V", &names),
            ("§ 5".into(), Some("sgb v".into()))
        );
        assert_eq!(
            split_law("§ 8 GO NRW", &names),
            ("§ 8".into(), Some("go nrw".into()))
        );
        assert_eq!(
            split_law("§ 433 BGB.", &names),
            ("§ 433".into(), Some("bgb".into()))
        );
        assert_eq!(split_law("§ 433", &names), ("§ 433".into(), None));
    }

    #[test]
    fn repealed_ranges_contain_their_norms() {
        let norm = |enbez: &str| NormInfo {
            enbez: Some(enbez.into()),
            ..Default::default()
        };
        let norms = [
            norm("§ 14"),
            norm("§§ 15 bis 20"),
            norm("§§ 114 und 115"),
            norm("Art 74a und 75"),
        ];
        let find = |key| find_in_range(&norms, key).and_then(|n| n.enbez.clone());
        assert_eq!(find("§ 17").as_deref(), Some("§§ 15 bis 20"));
        assert_eq!(find("§ 115").as_deref(), Some("§§ 114 und 115"));
        assert_eq!(find("§ 21"), None);
        assert_eq!(find("art 75").as_deref(), Some("Art 74a und 75"));
        assert_eq!(find("art 17"), None);
        assert_eq!(find("§ 75"), None);
    }
}
