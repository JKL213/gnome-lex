// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Textvergleich nach Art von `git diff`: Zeilen (Absätze, Listenzeilen,
//! Tabellenzeilen) werden über die längste gemeinsame Teilfolge verglichen,
//! geänderte Zeilen zusätzlich wortweise.

/// Schritt eines Vergleichs zweier Folgen `a` und `b`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// `a[.0]` und `b[.1]` sind gleich.
    Equal(usize, usize),
    /// `a[.0]` fehlt in `b`.
    Delete(usize),
    /// `b[.0]` ist neu.
    Insert(usize),
}

/// Oberhalb dieser Tabellengröße wird der Mittelteil nicht mehr fein
/// verglichen, sondern als „alles entfernt, alles neu“ gemeldet.
const MAX_CELLS: usize = 6_000_000;

/// Vergleicht zwei Folgen. Gemeinsamer Anfang und gemeinsames Ende werden
/// vorab abgetrennt; der Rest läuft über die längste gemeinsame Teilfolge.
pub fn diff<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Op> {
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let (ma, mb) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let mut ops: Vec<Op> = (0..prefix).map(|i| Op::Equal(i, i)).collect();
    let (n, m) = (ma.len(), mb.len());
    if n == 0 || m == 0 || n.saturating_mul(m) > MAX_CELLS {
        ops.extend((0..n).map(|i| Op::Delete(prefix + i)));
        ops.extend((0..m).map(|j| Op::Insert(prefix + j)));
    } else {
        // lcs[i][j]: Länge der längsten gemeinsamen Teilfolge von ma[i..], mb[j..].
        let width = m + 1;
        let mut lcs = vec![0u32; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i * width + j] = if ma[i] == mb[j] {
                    lcs[(i + 1) * width + j + 1] + 1
                } else {
                    lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if ma[i] == mb[j] {
                ops.push(Op::Equal(prefix + i, prefix + j));
                i += 1;
                j += 1;
            } else if lcs[(i + 1) * width + j] >= lcs[i * width + j + 1] {
                ops.push(Op::Delete(prefix + i));
                i += 1;
            } else {
                ops.push(Op::Insert(prefix + j));
                j += 1;
            }
        }
        ops.extend((i..n).map(|i| Op::Delete(prefix + i)));
        ops.extend((j..m).map(|j| Op::Insert(prefix + j)));
    }
    ops.extend((0..suffix).map(|k| Op::Equal(a.len() - suffix + k, b.len() - suffix + k)));
    ops
}

/// Textstück einer Zeile; `changed` markiert, was gegenüber der anderen
/// Fassung entfernt bzw. eingefügt wurde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub changed: bool,
}

/// Zerlegt Text in Wörter, Leerraum und einzelne Satzzeichen.
fn tokens(text: &str) -> Vec<&str> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut current: Option<Class> = None;
    for (idx, c) in text.char_indices() {
        let cl = class(c);
        if let Some(prev) = current {
            if prev != cl || cl == Class::Other {
                out.push(&text[start..idx]);
                start = idx;
            }
        }
        current = Some(cl);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn is_word(token: &str) -> bool {
    token.chars().next().is_some_and(char::is_alphanumeric)
}

fn is_space(token: &str) -> bool {
    token.chars().all(char::is_whitespace)
}

/// Zahl der Wörter in den geänderten Stücken.
pub fn changed_words(pieces: &[Piece]) -> usize {
    pieces
        .iter()
        .filter(|p| p.changed)
        .map(|p| tokens(&p.text).into_iter().filter(|t| is_word(t)).count())
        .sum()
}

fn push_piece(pieces: &mut Vec<Piece>, text: &str, changed: bool) {
    match pieces.last_mut() {
        Some(last) if last.changed == changed => last.text.push_str(text),
        _ => pieces.push(Piece {
            text: text.to_owned(),
            changed,
        }),
    }
}

/// Leerraum zwischen zwei geänderten Stücken gehört optisch zur Änderung.
fn join_changes(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    for (i, piece) in pieces.iter().enumerate() {
        let bridge = !piece.changed
            && is_space(&piece.text)
            && i > 0
            && pieces[i - 1].changed
            && pieces.get(i + 1).is_some_and(|next| next.changed);
        push_piece(&mut out, &piece.text, piece.changed || bridge);
    }
    out
}

/// Wortweiser Vergleich zweier Zeilen.
#[derive(Debug, Clone, PartialEq)]
pub struct WordDiff {
    pub old: Vec<Piece>,
    pub new: Vec<Piece>,
    /// Anteil gemeinsamer Wörter und Zeichen (0 = nichts, 1 = identisch).
    pub similarity: f64,
}

pub fn word_diff(old: &str, new: &str) -> WordDiff {
    let (a, b) = (tokens(old), tokens(new));
    let ops = diff(&a, &b);
    let (mut old_pieces, mut new_pieces) = (Vec::new(), Vec::new());
    let mut common = 0usize;
    for op in ops {
        match op {
            Op::Equal(i, j) => {
                if !is_space(a[i]) {
                    common += 1;
                }
                push_piece(&mut old_pieces, a[i], false);
                push_piece(&mut new_pieces, b[j], false);
            }
            Op::Delete(i) => push_piece(&mut old_pieces, a[i], true),
            Op::Insert(j) => push_piece(&mut new_pieces, b[j], true),
        }
    }
    let total =
        a.iter().filter(|t| !is_space(t)).count() + b.iter().filter(|t| !is_space(t)).count();
    let similarity = if total == 0 {
        1.0
    } else {
        2.0 * common as f64 / total as f64
    };
    WordDiff {
        old: join_changes(old_pieces),
        new: join_changes(new_pieces),
        similarity,
    }
}

/// Zeile eines Abschnitts (Hunk) mit Zeilennummern ab 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Context {
        old_no: usize,
        new_no: usize,
        text: String,
    },
    Removed {
        old_no: usize,
        pieces: Vec<Piece>,
    },
    Added {
        new_no: usize,
        pieces: Vec<Piece>,
    },
}

/// Zusammenhängender Änderungsbereich mit Kontextzeilen, entspricht einem
/// Abschnitt „@@ -a,b +c,d @@“ in `git diff`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    pub old_len: usize,
    pub new_start: usize,
    pub new_len: usize,
    pub lines: Vec<Line>,
}

impl Hunk {
    /// Kopfzeile in Git-Schreibweise.
    pub fn header(&self) -> String {
        // Wie bei Git: Eine leere Seite beginnt vor der ersten Zeile („0,0“).
        let range = |start: usize, len: usize| match len {
            0 => format!("{},0", start.saturating_sub(1)),
            1 => start.to_string(),
            _ => format!("{start},{len}"),
        };
        format!(
            "@@ \u{2212}{} +{} @@",
            range(self.old_start, self.old_len),
            range(self.new_start, self.new_len)
        )
    }
}

/// Ab dieser Ähnlichkeit gelten zwei Zeilen als alte und neue Fassung
/// derselben Zeile und werden wortweise verglichen.
const PAIR_SIMILARITY: f64 = 0.35;
/// Größere Änderungsblöcke werden nur noch der Reihe nach gepaart.
const MAX_PAIR_SEARCH: usize = 64;

fn whole(text: &str) -> Vec<Piece> {
    vec![Piece {
        text: text.to_owned(),
        changed: true,
    }]
}

/// Ordnet in einem Änderungsblock entfernte und neue Zeilen einander zu
/// (Reihenfolge bleibt erhalten) und gibt sie in Leserichtung aus: neue
/// Zeilen vor einer zugeordneten Zeile zuerst, dann alt und neu als Paar.
fn emit_block(old: &[String], new: &[String], dels: &[usize], ins: &[usize], out: &mut Vec<Line>) {
    let search = dels.len() * ins.len() <= MAX_PAIR_SEARCH;
    let mut next_ins = 0;
    for &d in dels {
        let mut best: Option<(usize, WordDiff)> = None;
        let candidates = if search {
            next_ins..ins.len()
        } else {
            next_ins..ins.len().min(next_ins + 1)
        };
        for k in candidates {
            let wd = word_diff(&old[d], &new[ins[k]]);
            if wd.similarity >= PAIR_SIMILARITY
                && best
                    .as_ref()
                    .is_none_or(|(_, b)| wd.similarity > b.similarity)
            {
                best = Some((k, wd));
            }
        }
        match best {
            Some((k, wd)) => {
                for &j in &ins[next_ins..k] {
                    out.push(Line::Added {
                        new_no: j + 1,
                        pieces: whole(&new[j]),
                    });
                }
                out.push(Line::Removed {
                    old_no: d + 1,
                    pieces: wd.old,
                });
                out.push(Line::Added {
                    new_no: ins[k] + 1,
                    pieces: wd.new,
                });
                next_ins = k + 1;
            }
            None => out.push(Line::Removed {
                old_no: d + 1,
                pieces: whole(&old[d]),
            }),
        }
    }
    for &j in &ins[next_ins..] {
        out.push(Line::Added {
            new_no: j + 1,
            pieces: whole(&new[j]),
        });
    }
}

/// Vergleicht die Zeilen zweier Fassungen und liefert die Änderungsbereiche
/// mit je `context` unveränderten Zeilen davor und danach.
pub fn hunks(old: &[String], new: &[String], context: usize) -> Vec<Hunk> {
    let ops = diff(old, new);
    // Erst alle Zeilen in Ausgabereihenfolge, dann in Abschnitte schneiden.
    let mut lines: Vec<Line> = Vec::with_capacity(ops.len());
    let (mut dels, mut ins): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    for op in ops {
        match op {
            Op::Delete(i) => dels.push(i),
            Op::Insert(j) => ins.push(j),
            Op::Equal(i, j) => {
                if !dels.is_empty() || !ins.is_empty() {
                    emit_block(old, new, &dels, &ins, &mut lines);
                    dels.clear();
                    ins.clear();
                }
                lines.push(Line::Context {
                    old_no: i + 1,
                    new_no: j + 1,
                    text: old[i].clone(),
                });
            }
        }
    }
    if !dels.is_empty() || !ins.is_empty() {
        emit_block(old, new, &dels, &ins, &mut lines);
    }

    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !matches!(l, Line::Context { .. }))
        .map(|(i, _)| i)
        .collect();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &i in &changed {
        let start = i.saturating_sub(context);
        let end = (i + context + 1).min(lines.len());
        match ranges.last_mut() {
            Some(last) if start <= last.1 => last.1 = end,
            _ => ranges.push((start, end)),
        }
    }
    ranges
        .into_iter()
        .map(|(start, end)| {
            let slice = &lines[start..end];
            // Zeilennummern, an denen der Abschnitt in beiden Fassungen beginnt.
            let (mut old_at, mut new_at) = (1, 1);
            for line in &lines[..start] {
                match line {
                    Line::Context { .. } => {
                        old_at += 1;
                        new_at += 1;
                    }
                    Line::Removed { .. } => old_at += 1,
                    Line::Added { .. } => new_at += 1,
                }
            }
            let old_len = slice
                .iter()
                .filter(|l| !matches!(l, Line::Added { .. }))
                .count();
            let new_len = slice
                .iter()
                .filter(|l| !matches!(l, Line::Removed { .. }))
                .count();
            Hunk {
                old_start: old_at,
                old_len,
                new_start: new_at,
                new_len,
                lines: slice.to_vec(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn diff_finds_insert_delete_and_keeps_order() {
        let a = ["a", "b", "c", "d"];
        let b = ["a", "c", "x", "d"];
        assert_eq!(
            diff(&a, &b),
            vec![
                Op::Equal(0, 0),
                Op::Delete(1),
                Op::Equal(2, 1),
                Op::Insert(2),
                Op::Equal(3, 3),
            ]
        );
        assert_eq!(diff::<&str>(&[], &[]), vec![]);
        assert_eq!(diff(&[], &["x"]), vec![Op::Insert(0)]);
        assert_eq!(diff(&["x"], &[]), vec![Op::Delete(0)]);
    }

    #[test]
    fn word_diff_marks_replaced_words() {
        let wd = word_diff(
            "Der Verkäufer hat die Sache binnen zwei Wochen zu übergeben.",
            "Der Verkäufer hat die Sache binnen eines Monats zu übergeben.",
        );
        let changed = |pieces: &[Piece]| -> Vec<String> {
            pieces
                .iter()
                .filter(|p| p.changed)
                .map(|p| p.text.clone())
                .collect()
        };
        assert_eq!(changed(&wd.old), vec!["zwei Wochen"]);
        assert_eq!(changed(&wd.new), vec!["eines Monats"]);
        assert!(wd.similarity > 0.7);
        let joined: String = wd.new.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(
            joined,
            "Der Verkäufer hat die Sache binnen eines Monats zu übergeben."
        );
        assert_eq!(changed_words(&wd.old), 2);
    }

    #[test]
    fn unrelated_lines_are_not_paired() {
        let wd = word_diff("Die Vorschrift ist aufgehoben.", "Verbraucher im Sinne");
        assert!(wd.similarity < PAIR_SIMILARITY);
    }

    #[test]
    fn hunks_pair_modified_lines_and_number_them() {
        let old = lines(&[
            "(1) Erster Absatz bleibt.",
            "(2) Die Frist beträgt zwei Wochen.",
            "(3) Dritter Absatz bleibt.",
            "(4) Vierter Absatz bleibt.",
            "(5) Fünfter Absatz bleibt.",
            "(6) Wird gestrichen.",
        ]);
        let new = lines(&[
            "(1) Erster Absatz bleibt.",
            "(2) Die Frist beträgt einen Monat.",
            "(3) Dritter Absatz bleibt.",
            "(4) Vierter Absatz bleibt.",
            "(5) Fünfter Absatz bleibt.",
        ]);
        let hunks = hunks(&old, &new, 1);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].header(), "@@ \u{2212}1,3 +1,3 @@");
        assert!(matches!(
            hunks[0].lines[0],
            Line::Context {
                old_no: 1,
                new_no: 1,
                ..
            }
        ));
        assert!(matches!(hunks[0].lines[1], Line::Removed { old_no: 2, .. }));
        assert!(matches!(hunks[0].lines[2], Line::Added { new_no: 2, .. }));
        match &hunks[0].lines[2] {
            Line::Added { pieces, .. } => {
                assert!(pieces.iter().any(|p| !p.changed), "wortweise verglichen")
            }
            _ => unreachable!(),
        }
        assert_eq!(hunks[1].header(), "@@ \u{2212}5,2 +5 @@");
        assert!(matches!(hunks[1].lines[1], Line::Removed { old_no: 6, .. }));
    }

    #[test]
    fn inserted_line_before_modified_one_keeps_the_pair() {
        let old = lines(&["(1) Der Käufer kann Nacherfüllung verlangen."]);
        let new = lines(&[
            "(1) Dieser Absatz ist vollkommen neu eingefügt worden.",
            "(2) Der Käufer kann Nacherfüllung oder Minderung verlangen.",
        ]);
        let hunks = hunks(&old, &new, 1);
        assert_eq!(hunks.len(), 1);
        let kinds: Vec<&str> = hunks[0]
            .lines
            .iter()
            .map(|l| match l {
                Line::Context { .. } => " ",
                Line::Removed { .. } => "-",
                Line::Added { .. } => "+",
            })
            .collect();
        assert_eq!(kinds, vec!["+", "-", "+"]);
        assert_eq!(hunks[0].header(), "@@ \u{2212}1 +1,2 @@");
    }

    #[test]
    fn new_and_removed_texts_use_git_ranges() {
        let text = lines(&["a", "b"]);
        assert_eq!(hunks(&[], &text, 1)[0].header(), "@@ \u{2212}0,0 +1,2 @@");
        assert_eq!(hunks(&text, &[], 1)[0].header(), "@@ \u{2212}1,2 +0,0 @@");
    }

    #[test]
    fn identical_texts_have_no_hunks() {
        let text = lines(&["a", "b"]);
        assert!(hunks(&text, &text, 1).is_empty());
    }
}
