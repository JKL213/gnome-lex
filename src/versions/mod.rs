// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Fassungsvergleich: Jede eingespielte Fassung eines Gesetzes wird wie ein
//! Commit festgehalten. Gespeichert werden nur die Normen, deren Text sich
//! gegenüber der vorherigen Fassung geändert hat (alter und neuer Wortlaut).
//! Daraus entstehen der Vergleich einer Fassung ([`diff`]), der Vergleich
//! über den ganzen aufbewahrten Zeitraum ([`compose`]) und der Graph der
//! Fassungen ([`graph`]). Ohne GTK, damit alles testbar bleibt.

pub mod diff;
pub mod graph;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::model::text::{spans_text, Block, Footnote};

/// So lange werden Änderungen ohne andere Einstellung aufbewahrt.
pub const DEFAULT_RETENTION_DAYS: u32 = 365;

/// Unveränderte Zeilen, die vor und nach einer Änderung gezeigt werden.
pub const CONTEXT_LINES: usize = 1;

/// Wortlaut einer Norm: amtliche Überschrift und Textzeilen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormText {
    pub title: Option<String>,
    pub lines: Vec<String>,
    /// Zeilen der Fußnoten und amtlichen Hinweise zur Norm.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Eine Norm in einer Fassung des Gesetzes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormSnapshot {
    /// Schlüssel über Fassungen hinweg (Bezeichnung, bei Dubletten gezählt).
    pub key: String,
    /// Bezeichnung wie „§ 433“.
    pub label: String,
    /// Stelle im Gesetz (Dokumentreihenfolge).
    pub position: i64,
    /// Gliederungspfad, z. B. „Buch 2 › Abschnitt 8 › Titel 1“.
    pub context: String,
    pub text: NormText,
}

/// Art einer Änderung, in der Darstellung wie bei Git: neu, entfernt, geändert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Modified,
}

/// Geänderte Norm mit altem und neuem Wortlaut.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormChange {
    pub key: String,
    pub label: String,
    /// Sortierschlüssel in Dokumentreihenfolge der neuen Fassung; entfernte
    /// Normen stehen hinter ihrer letzten erhaltenen Vorgängerin.
    pub position: i64,
    pub context: String,
    /// Bei entfallenen Normen: Schlüssel der letzten Norm davor, die es in
    /// der neuen Fassung noch gibt (`None` am Gesetzesanfang). Daran wird die
    /// Norm einsortiert, wenn sich die Zählung später verschiebt.
    pub anchor: Option<String>,
    /// `None`: Die Norm gab es vorher nicht.
    pub old: Option<NormText>,
    /// `None`: Die Norm ist entfallen.
    pub new: Option<NormText>,
}

impl NormChange {
    pub fn kind(&self) -> ChangeKind {
        match (&self.old, &self.new) {
            (None, _) => ChangeKind::Added,
            (_, None) => ChangeKind::Removed,
            _ => ChangeKind::Modified,
        }
    }

    /// Überschrift der Norm, bevorzugt die neue.
    pub fn title(&self) -> Option<&str> {
        self.new
            .as_ref()
            .and_then(|t| t.title.as_deref())
            .or_else(|| self.old.as_ref().and_then(|t| t.title.as_deref()))
    }

    /// Hat sich die Überschrift geändert (nur bei geänderten Normen)?
    pub fn title_changed(&self) -> bool {
        matches!((&self.old, &self.new), (Some(o), Some(n)) if o.title != n.title)
    }

    /// Änderungsbereiche des Normtexts.
    pub fn hunks(&self) -> Vec<diff::Hunk> {
        let empty = Vec::new();
        let old = self.old.as_ref().map_or(&empty, |t| &t.lines);
        let new = self.new.as_ref().map_or(&empty, |t| &t.lines);
        diff::hunks(old, new, CONTEXT_LINES)
    }

    /// Änderungsbereiche der Fußnoten.
    pub fn note_hunks(&self) -> Vec<diff::Hunk> {
        let empty = Vec::new();
        let old = self.old.as_ref().map_or(&empty, |t| &t.notes);
        let new = self.new.as_ref().map_or(&empty, |t| &t.notes);
        diff::hunks(old, new, CONTEXT_LINES)
    }

    /// Vergleich von Überschrift und Text samt Umfang, fertig zur Anzeige.
    pub fn file_diff(&self) -> FileDiff {
        let mut stat = Stat::default();
        let title = self.title_changed().then(|| {
            let old = self.old.as_ref().and_then(|t| t.title.as_deref());
            let new = self.new.as_ref().and_then(|t| t.title.as_deref());
            diff::word_diff(old.unwrap_or(""), new.unwrap_or(""))
        });
        if let Some(wd) = &title {
            stat.deletions += diff::changed_words(&wd.old);
            stat.insertions += diff::changed_words(&wd.new);
        }
        let hunks = self.hunks();
        let note_hunks = self.note_hunks();
        for hunk in hunks.iter().chain(&note_hunks) {
            for line in &hunk.lines {
                match line {
                    diff::Line::Removed { pieces, .. } => {
                        stat.deletions += diff::changed_words(pieces)
                    }
                    diff::Line::Added { pieces, .. } => {
                        stat.insertions += diff::changed_words(pieces)
                    }
                    diff::Line::Context { .. } => {}
                }
            }
        }
        FileDiff {
            change: self.clone(),
            title,
            hunks,
            note_hunks,
            stat,
        }
    }

    /// Eingefügte und entfernte Wörter (Überschrift und Text).
    pub fn stat(&self) -> Stat {
        self.file_diff().stat
    }
}

/// Aufbereiteter Vergleich einer Norm, entspricht einer Datei in `git diff`.
#[derive(Debug, Clone, PartialEq)]
pub struct FileDiff {
    pub change: NormChange,
    /// Wortweiser Vergleich der Überschrift, wenn sie sich geändert hat.
    pub title: Option<diff::WordDiff>,
    pub hunks: Vec<diff::Hunk>,
    /// Änderungsbereiche der Fußnoten.
    pub note_hunks: Vec<diff::Hunk>,
    pub stat: Stat,
}

/// Umfang einer Änderung in Wörtern.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stat {
    pub insertions: usize,
    pub deletions: usize,
}

impl Stat {
    /// Verteilt `slots` Kästchen wie die Statistikzeile von Git auf
    /// Einfügungen und Löschungen; der Rest bleibt neutral. Jede vorhandene
    /// Seite bekommt mindestens ein Kästchen.
    pub fn boxes(&self, slots: usize) -> (usize, usize) {
        let total = self.insertions + self.deletions;
        if total == 0 || slots == 0 {
            return (0, 0);
        }
        // Kleine Änderungen füllen die Leiste nicht.
        let filled = slots
            .min(total.div_ceil(4).max(1))
            .max(usize::from(self.insertions > 0) + usize::from(self.deletions > 0));
        let filled = filled.min(slots);
        let mut add = (self.insertions * filled + total / 2) / total;
        if self.insertions > 0 {
            add = add.max(1);
        }
        if self.deletions > 0 {
            add = add.min(filled.saturating_sub(1));
        }
        (add, filled - add)
    }
}

/// Zusammenfassung einer Fassung: Zahl der betroffenen Normen und Umfang.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub modified: usize,
    pub added: usize,
    pub removed: usize,
    pub stat: Stat,
}

impl Summary {
    pub fn of(changes: &[NormChange]) -> Self {
        let mut s = Self::default();
        for change in changes {
            match change.kind() {
                ChangeKind::Added => s.added += 1,
                ChangeKind::Removed => s.removed += 1,
                ChangeKind::Modified => s.modified += 1,
            }
            let stat = change.stat();
            s.stat.insertions += stat.insertions;
            s.stat.deletions += stat.deletions;
        }
        s
    }

    pub fn norms(&self) -> usize {
        self.modified + self.added + self.removed
    }
}

/// Eine festgehaltene Fassung eines Gesetzes (entspricht einem Commit).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VersionInfo {
    pub id: i64,
    /// Slug des Gesetzes.
    pub law: String,
    pub abbrev: String,
    pub title: String,
    /// Stand-Vermerk der Fassung („zuletzt geändert durch …“).
    pub stand: Option<String>,
    /// Stand-Vermerk der Fassung davor.
    pub previous_stand: Option<String>,
    pub builddate: String,
    /// Zeitpunkt des Einspielens (UTC, RFC 3339).
    pub recorded: String,
    /// Ausgangsfassung ohne Vergleichsgrundlage (Erstimport).
    pub initial: bool,
    /// Kurzkennung wie bei einem Commit.
    pub hash: String,
    pub summary: Summary,
}

impl VersionInfo {
    /// Überschrift des Eintrags: das ändernde Gesetz aus dem Stand-Vermerk.
    pub fn subject(&self) -> Option<String> {
        self.stand.as_deref().map(amendment_subject)
    }

    /// Schlüssel des ändernden Gesetzes; gleiche Schlüssel bei verschiedenen
    /// Gesetzen bedeuten, dass derselbe Rechtsakt beide geändert hat.
    pub fn act_key(&self) -> Option<String> {
        if self.initial {
            return None;
        }
        self.stand.as_deref().and_then(act_key)
    }
}

/// Trennt die Fassungen, die der Graph zeigt, von den Gesetzen ohne
/// Geschichte: Ein Gesetz, von dem nur die Ausgangsfassung bekannt ist,
/// bekäme einen Zweig mit einem einzigen Punkt. Liefert die übrigen
/// Fassungen (Reihenfolge bleibt) und die Zahl der ausgelassenen Gesetze.
pub fn with_history(all: Vec<VersionInfo>) -> (Vec<VersionInfo>, usize) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for version in &all {
        *counts.entry(version.law.clone()).or_insert(0) += 1;
    }
    let lone = |v: &VersionInfo| v.initial && counts.get(&v.law) == Some(&1);
    let quiet = all.iter().filter(|v| lone(v)).count();
    let shown = all.iter().filter(|v| !lone(v)).cloned().collect();
    (shown, quiet)
}

/// Kürzt den Stand-Vermerk auf das ändernde Gesetz: aus „zuletzt geändert
/// durch Art. 6 G v. 23.7.2026 I Nr. 226“ wird „Art. 6 G v. 23.7.2026 I Nr. 226“.
pub fn amendment_subject(stand: &str) -> String {
    let trimmed = stand.trim();
    let lower = trimmed.to_lowercase();
    for prefix in [
        "zuletzt geändert durch ",
        "geändert durch ",
        "zuletzt geändert ",
    ] {
        if lower.starts_with(prefix) {
            let rest: String = trimmed.chars().skip(prefix.chars().count()).collect();
            return rest.trim().to_owned();
        }
    }
    trimmed.to_owned()
}

/// Rechtsakt hinter einem Stand-Vermerk ohne den Artikel, der gerade dieses
/// Gesetz ändert: „G v. 23.7.2026 I Nr. 226“.
pub fn act_key(stand: &str) -> Option<String> {
    let subject = amendment_subject(stand);
    let re =
        regex::Regex::new(r"\b(G|V|Bek\.?|VO)\s+v\.\s*\d{1,2}\.\s*\d{1,2}\.\s*\d{4}.*$").ok()?;
    let m = re.find(&subject)?;
    Some(m.as_str().split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Kurzkennung einer Fassung (sieben Hex-Zeichen, FNV-1a über die Angaben).
pub fn short_hash(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.bytes().chain(std::iter::once(0)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{:07x}", hash & 0x0fff_ffff)
}

/// Textzeilen einer Norm für den Vergleich: je Absatz, Listeneintrag und
/// Tabellenzeile eine Zeile, auch in verschachtelten Listen und Tabellen.
pub fn norm_lines(blocks: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    for block in blocks {
        push_block_lines(block, &mut out);
    }
    out
}

fn push_line(text: &str, out: &mut Vec<String>) {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !line.is_empty() {
        out.push(line);
    }
}

fn push_block_lines(block: &Block, out: &mut Vec<String>) {
    match block {
        Block::Paragraph { spans } | Block::Heading { spans, .. } => {
            push_line(&spans_text(spans), out)
        }
        Block::Pre { text } => {
            for line in text.split('\n') {
                push_line(line, out);
            }
        }
        Block::List { items, .. } => {
            for item in items {
                let label = spans_text(&item.label);
                // Der erste Absatz steht in der Zeile des Bezeichners.
                match item.blocks.split_first() {
                    Some((Block::Paragraph { spans }, rest)) => {
                        push_line(&format!("{label} {}", spans_text(spans)), out);
                        for block in rest {
                            push_block_lines(block, out);
                        }
                    }
                    _ => {
                        push_line(&label, out);
                        for block in &item.blocks {
                            push_block_lines(block, out);
                        }
                    }
                }
            }
        }
        Block::Table { title, rows, .. } => {
            if let Some(title) = title {
                push_line(title, out);
            }
            for row in rows {
                let cells: Vec<String> = row
                    .iter()
                    .map(|cell| {
                        let mut lines = Vec::new();
                        for block in &cell.blocks {
                            push_block_lines(block, &mut lines);
                        }
                        lines.join(" ")
                    })
                    .collect();
                if cells.iter().any(|c| !c.is_empty()) {
                    out.push(cells.join(" | "));
                }
            }
        }
    }
}

/// Zeilen der Fußnoten einer Norm: erst die im Text verankerten (mit ihrem
/// Zeichen), dann die amtlichen Hinweise zur ganzen Norm.
pub fn note_lines(footnotes: &[Footnote], notes: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    for footnote in footnotes {
        let mut lines = norm_lines(&footnote.blocks);
        if let Some(first) = lines.first_mut() {
            *first = format!("{} {first}", footnote.mark).trim().to_owned();
        }
        out.extend(lines);
    }
    out.extend(norm_lines(notes));
    out
}

/// Vergibt Schlüssel für Normen eines Gesetzes: die Bezeichnung, bei
/// mehrfach vorkommender Bezeichnung mit laufender Nummer.
pub fn assign_keys(labels: &[String]) -> Vec<String> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    labels
        .iter()
        .map(|label| {
            let n = seen.entry(label.as_str()).or_insert(0);
            *n += 1;
            if *n == 1 {
                label.clone()
            } else {
                format!("{label}#{n}")
            }
        })
        .collect()
}

/// Abstand der Sortierschlüssel zweier aufeinanderfolgender Normen; dazwischen
/// finden entfernte Normen Platz.
const POSITION_STEP: i64 = 1024;

/// Vergleicht zwei Fassungen eines Gesetzes (jeweils in Dokumentreihenfolge)
/// und liefert die geänderten Normen in Leserichtung.
pub fn compare(old: &[NormSnapshot], new: &[NormSnapshot]) -> Vec<NormChange> {
    let old_by_key: HashMap<&str, &NormSnapshot> =
        old.iter().map(|n| (n.key.as_str(), n)).collect();
    let new_index: HashMap<&str, usize> = new
        .iter()
        .enumerate()
        .map(|(i, n)| (n.key.as_str(), i))
        .collect();
    let mut changes = Vec::new();
    for (i, norm) in new.iter().enumerate() {
        let position = (i as i64 + 1) * POSITION_STEP;
        match old_by_key.get(norm.key.as_str()) {
            None => changes.push(NormChange {
                key: norm.key.clone(),
                label: norm.label.clone(),
                position,
                context: norm.context.clone(),
                anchor: None,
                old: None,
                new: Some(norm.text.clone()),
            }),
            Some(before) if before.text != norm.text => changes.push(NormChange {
                key: norm.key.clone(),
                label: norm.label.clone(),
                position,
                context: norm.context.clone(),
                anchor: None,
                old: Some(before.text.clone()),
                new: Some(norm.text.clone()),
            }),
            Some(_) => {}
        }
    }
    // Entfernte Normen hinter die letzte Vorgängerin setzen, die es noch gibt.
    let mut anchor: i64 = 0;
    let mut anchor_key: Option<&str> = None;
    let mut offset: i64 = 0;
    for norm in old {
        if let Some(&i) = new_index.get(norm.key.as_str()) {
            anchor = (i as i64 + 1) * POSITION_STEP;
            anchor_key = Some(norm.key.as_str());
            offset = 0;
        } else {
            offset = (offset + 1).min(POSITION_STEP - 1);
            changes.push(NormChange {
                key: norm.key.clone(),
                label: norm.label.clone(),
                position: anchor + offset,
                context: norm.context.clone(),
                anchor: anchor_key.map(str::to_owned),
                old: Some(norm.text.clone()),
                new: None,
            });
        }
    }
    changes.sort_by_key(|c| c.position);
    changes
}

/// Fasst die Änderungen mehrerer aufeinanderfolgender Fassungen (älteste
/// zuerst) zu einem Vergleich „Anfang gegen Ende“ zusammen. Normen, die am
/// Ende wieder den alten Wortlaut haben, entfallen.
pub fn compose(versions: &[Vec<NormChange>]) -> Vec<NormChange> {
    let mut merged: Vec<NormChange> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for changes in versions {
        for change in changes {
            match index.get(&change.key) {
                Some(&i) => {
                    let entry = &mut merged[i];
                    entry.new = change.new.clone();
                    entry.label = change.label.clone();
                    entry.position = change.position;
                    entry.context = change.context.clone();
                    entry.anchor = change.anchor.clone();
                }
                None => {
                    index.insert(change.key.clone(), merged.len());
                    merged.push(change.clone());
                }
            }
        }
    }
    merged.retain(|c| c.old != c.new);
    merged.sort_by_key(|c| c.position);
    merged
}

/// Ordnet zusammengefasste Änderungen in die Reihenfolge des Gesetzes, wie
/// es heute ist (`current`: Schlüssel in Dokumentreihenfolge). Die
/// gespeicherten Positionen stammen aus verschiedenen Fassungen und sind
/// nach eingefügten Normen nicht mehr vergleichbar. Entfallene Normen
/// folgen ihrem Anker; ist auch der entfallen, dessen Anker.
pub fn reorder(mut changes: Vec<NormChange>, current: &[String]) -> Vec<NormChange> {
    let index: HashMap<&str, usize> = current
        .iter()
        .enumerate()
        .map(|(i, key)| (key.as_str(), i + 1))
        .collect();
    let anchors: HashMap<String, Option<String>> = changes
        .iter()
        .map(|c| (c.key.clone(), c.anchor.clone()))
        .collect();
    let rank = |change: &NormChange| -> (usize, bool) {
        if let Some(&i) = index.get(change.key.as_str()) {
            return (i, false);
        }
        let mut anchor = change.anchor.clone();
        // Ankerketten sind kurz; die Schranke schützt vor Zyklen.
        for _ in 0..64 {
            let Some(key) = anchor else {
                break;
            };
            if let Some(&i) = index.get(key.as_str()) {
                return (i, true);
            }
            anchor = anchors.get(&key).cloned().flatten();
        }
        (0, true)
    };
    let mut ranked: Vec<((usize, bool), NormChange)> =
        changes.drain(..).map(|c| (rank(&c), c)).collect();
    ranked.sort_by_key(|(rank, change)| (*rank, change.position));
    ranked
        .into_iter()
        .enumerate()
        .map(|(i, (_, mut change))| {
            change.position = (i as i64 + 1) * POSITION_STEP;
            change
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::text::{Cell, ListItem, Span};

    fn snap(key: &str, position: i64, lines: &[&str]) -> NormSnapshot {
        NormSnapshot {
            key: key.into(),
            label: key.into(),
            position,
            context: "Buch 1".into(),
            text: NormText {
                title: Some(format!("Titel {key}")),
                lines: lines.iter().map(|s| (*s).to_owned()).collect(),
                notes: Vec::new(),
            },
        }
    }

    fn para(text: &str) -> Block {
        Block::Paragraph {
            spans: vec![Span::plain(text)],
        }
    }

    #[test]
    fn compare_reports_modified_added_and_removed_in_reading_order() {
        let old = vec![
            snap("§ 1", 0, &["(1) alt"]),
            snap("§ 2", 1, &["bleibt"]),
            snap("§ 3", 2, &["entfällt"]),
            snap("§ 4", 3, &["bleibt auch"]),
        ];
        let new = vec![
            snap("§ 1", 0, &["(1) neu"]),
            snap("§ 1a", 1, &["eingefügt"]),
            snap("§ 2", 2, &["bleibt"]),
            snap("§ 4", 3, &["bleibt auch"]),
        ];
        let changes = compare(&old, &new);
        let got: Vec<(&str, ChangeKind)> =
            changes.iter().map(|c| (c.key.as_str(), c.kind())).collect();
        assert_eq!(
            got,
            vec![
                ("§ 1", ChangeKind::Modified),
                ("§ 1a", ChangeKind::Added),
                ("§ 3", ChangeKind::Removed),
            ]
        );
        assert!(compare(&old, &old).is_empty());
    }

    #[test]
    fn title_change_counts_as_modification() {
        let old = vec![snap("§ 1", 0, &["Text"])];
        let mut new = old.clone();
        new[0].text.title = Some("Neue Überschrift".into());
        let changes = compare(&old, &new);
        assert_eq!(changes.len(), 1);
        assert!(changes[0].title_changed());
        assert!(changes[0].hunks().is_empty());
        let stat = changes[0].stat();
        assert!(stat.insertions > 0 && stat.deletions > 0);
    }

    #[test]
    fn compose_joins_versions_and_drops_reverted_norms() {
        let v1 = vec![snap("§ 1", 0, &["a"]), snap("§ 2", 1, &["x"])];
        let v2 = vec![snap("§ 1", 0, &["b"]), snap("§ 2", 1, &["y"])];
        let v3 = vec![
            snap("§ 1", 0, &["c"]),
            snap("§ 2", 1, &["x"]),
            snap("§ 3", 2, &["neu"]),
        ];
        let composed = compose(&[compare(&v1, &v2), compare(&v2, &v3)]);
        assert_eq!(composed.len(), 2, "§ 2 ist wieder wie am Anfang");
        assert_eq!(composed[0].key, "§ 1");
        assert_eq!(composed[0].old.as_ref().unwrap().lines, vec!["a"]);
        assert_eq!(composed[0].new.as_ref().unwrap().lines, vec!["c"]);
        assert_eq!(composed[1].kind(), ChangeKind::Added);
        // Eingefügt und wieder gestrichen: keine Änderung über den Zeitraum.
        let back = compose(&[compare(&v2, &v3), compare(&v3, &v2)]);
        assert!(back.is_empty());
    }

    #[test]
    fn reorder_follows_the_current_law_after_insertions() {
        // v1 → v2 ändert § 500 (weit hinten), v2 → v3 fügt vorn Normen ein
        // und ändert § 480, das dadurch eine höhere Position bekommt.
        let v1 = vec![
            snap("§ 480", 0, &["a"]),
            snap("§ 490", 1, &["x"]),
            snap("§ 500", 2, &["a"]),
        ];
        let v2 = vec![
            snap("§ 480", 0, &["a"]),
            snap("§ 490", 1, &["x"]),
            snap("§ 500", 2, &["b"]),
        ];
        let v3 = vec![
            snap("§ 1", 0, &["neu"]),
            snap("§ 2", 1, &["neu"]),
            snap("§ 3", 2, &["neu"]),
            snap("§ 480", 3, &["b"]),
            snap("§ 500", 4, &["b"]),
        ];
        let composed = compose(&[compare(&v1, &v2), compare(&v2, &v3)]);
        let current: Vec<String> = v3.iter().map(|n| n.key.clone()).collect();
        let keys: Vec<String> = reorder(composed, &current)
            .into_iter()
            .map(|c| c.key)
            .collect();
        assert_eq!(keys, vec!["§ 1", "§ 2", "§ 3", "§ 480", "§ 490", "§ 500"]);
    }

    #[test]
    fn removed_norms_follow_their_anchor_chain() {
        let v1 = vec![
            snap("§ 1", 0, &["a"]),
            snap("§ 2", 1, &["a"]),
            snap("§ 3", 2, &["a"]),
        ];
        let v2 = vec![snap("§ 1", 0, &["a"]), snap("§ 2", 1, &["a"])];
        let v3 = vec![snap("§ 1", 0, &["a"])];
        let first = compare(&v1, &v2);
        assert_eq!(first[0].anchor.as_deref(), Some("§ 2"));
        let composed = compose(&[first, compare(&v2, &v3)]);
        let keys: Vec<String> = reorder(composed, &["§ 1".to_owned()])
            .into_iter()
            .map(|c| c.key)
            .collect();
        assert_eq!(keys, vec!["§ 2", "§ 3"], "§ 3 hängt über § 2 an § 1");
    }

    #[test]
    fn nested_tables_and_lists_contribute_lines() {
        let cell = |text: &str| Cell {
            blocks: vec![para(text)],
            colspan: 1,
            rowspan: 1,
        };
        let table = |text: &str| Block::Table {
            title: None,
            header_rows: 0,
            rows: vec![vec![cell("Stufe"), cell(text)]],
        };
        let norm = |text: &str| {
            vec![Block::List {
                kind: "arabic".into(),
                items: vec![ListItem {
                    label: vec![Span::plain("1.")],
                    blocks: vec![para("Gebühren:"), table(text)],
                }],
            }]
        };
        assert_eq!(
            norm_lines(&norm("10 Euro")),
            vec!["1. Gebühren:", "Stufe | 10 Euro"]
        );
        assert_ne!(norm_lines(&norm("10 Euro")), norm_lines(&norm("12 Euro")));
    }

    #[test]
    fn footnote_changes_are_part_of_the_comparison() {
        let old = vec![snap("§ 115", 0, &["Text"])];
        let mut new = old.clone();
        new[0].text.notes = vec!["Freibetrag 619 Euro".into()];
        let mut newer = new.clone();
        newer[0].text.notes = vec!["Freibetrag 643 Euro".into()];
        let changes = compare(&new, &newer);
        assert_eq!(changes.len(), 1);
        let file = changes[0].file_diff();
        assert!(file.hunks.is_empty());
        assert_eq!(file.note_hunks.len(), 1);
        assert_eq!((file.stat.insertions, file.stat.deletions), (1, 1));
        // Ältere Einträge ohne Fußnoten bleiben lesbar.
        let text: NormText = serde_json::from_str(r#"{"title":null,"lines":["a"]}"#).unwrap();
        assert!(text.notes.is_empty());
        let footnote = Footnote {
            id: "F1".into(),
            mark: "*".into(),
            blocks: vec![para("Amtlicher Hinweis")],
        };
        assert_eq!(
            note_lines(&[footnote], &[para("(+++ Hinweis +++)")]),
            vec!["* Amtlicher Hinweis", "(+++ Hinweis +++)"]
        );
    }

    #[test]
    fn lines_split_lists_and_tables() {
        let blocks = vec![
            para("(1) Einleitung:"),
            Block::List {
                kind: "arabic".into(),
                items: vec![
                    ListItem {
                        label: vec![Span::plain("1.")],
                        blocks: vec![para("erstens,")],
                    },
                    ListItem {
                        label: vec![Span::plain("2.")],
                        blocks: vec![para("zweitens.")],
                    },
                ],
            },
            Block::Table {
                title: None,
                header_rows: 0,
                rows: vec![vec![
                    Cell {
                        blocks: vec![para("A")],
                        colspan: 1,
                        rowspan: 1,
                    },
                    Cell {
                        blocks: vec![para("B")],
                        colspan: 1,
                        rowspan: 1,
                    },
                ]],
            },
        ];
        assert_eq!(
            norm_lines(&blocks),
            vec!["(1) Einleitung:", "1. erstens,", "2. zweitens.", "A | B"]
        );
    }

    #[test]
    fn duplicate_labels_get_numbered_keys() {
        let labels: Vec<String> = ["§ 1", "§ 2", "§ 1"].iter().map(|s| (*s).into()).collect();
        assert_eq!(assign_keys(&labels), vec!["§ 1", "§ 2", "§ 1#2"]);
    }

    #[test]
    fn stand_is_shortened_and_keyed_by_act() {
        let stand = "zuletzt geändert durch Art. 6 G v. 23.7.2026 I Nr. 226";
        assert_eq!(amendment_subject(stand), "Art. 6 G v. 23.7.2026 I Nr. 226");
        assert_eq!(act_key(stand).as_deref(), Some("G v. 23.7.2026 I Nr. 226"));
        assert_eq!(
            act_key("Zuletzt geändert durch Art. 2 G v. 23.7.2026 I Nr. 226"),
            act_key(stand)
        );
        assert_eq!(act_key("heute"), None);
        assert_eq!(amendment_subject("Stand 2026"), "Stand 2026");
        // Die Quelle lässt das „durch“ gelegentlich weg.
        assert_eq!(
            amendment_subject("zuletzt geändert Art. 2 G v. 22.12.2025 I Nr. 349"),
            "Art. 2 G v. 22.12.2025 I Nr. 349"
        );
    }

    #[test]
    fn laws_with_only_an_initial_version_stay_out_of_the_graph() {
        let version = |id: i64, law: &str, initial: bool| VersionInfo {
            id,
            law: law.into(),
            initial,
            ..Default::default()
        };
        let (shown, quiet) = with_history(vec![
            version(4, "bgb", false),
            version(3, "zpo", true),
            version(2, "stgb", false),
            version(1, "bgb", true),
        ]);
        let ids: Vec<i64> = shown.iter().map(|v| v.id).collect();
        assert_eq!(ids, vec![4, 2, 1], "ZPO hat keine Geschichte");
        assert_eq!(quiet, 1);
    }

    #[test]
    fn stat_boxes_follow_proportions() {
        let stat = |insertions, deletions| Stat {
            insertions,
            deletions,
        };
        assert_eq!(stat(0, 0).boxes(5), (0, 0));
        assert_eq!(stat(1, 0).boxes(5), (1, 0));
        assert_eq!(stat(100, 100).boxes(5), (3, 2));
        assert_eq!(stat(200, 1).boxes(5), (4, 1));
        assert_eq!(stat(1, 200).boxes(5), (1, 4));
        assert_eq!(stat(2, 2).boxes(5), (1, 1));
    }

    #[test]
    fn short_hash_is_stable_and_short() {
        let a = short_hash(&["bgb", "Stand", "2026"]);
        assert_eq!(a.len(), 7);
        assert_eq!(a, short_hash(&["bgb", "Stand", "2026"]));
        assert_ne!(a, short_hash(&["bgb", "Stand", "2027"]));
    }
}
