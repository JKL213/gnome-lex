// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Anordnung der Fassungen als Graph nach Art von `git log --graph`: Jedes
//! Gesetz läuft wie ein Zweig in einer eigenen Spur, jede Fassung ist ein
//! Punkt darauf. Hat derselbe Rechtsakt zwei Gesetze geändert und stehen die
//! Fassungen untereinander, verbindet sie ein Bogen.

/// Eine Fassung, wie sie der Graph braucht. Die Liste ist nach Zeit
/// absteigend sortiert (neueste zuerst).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Slug des Gesetzes (Zweig).
    pub law: String,
    /// Schlüssel des ändernden Rechtsakts, falls erkannt.
    pub act: Option<String>,
    /// Ausgangsfassung (Erstimport).
    pub initial: bool,
}

/// Spur mit Farbindex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lane {
    pub index: usize,
    pub color: usize,
}

/// Was in der Zeile einer Fassung zu zeichnen ist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// Spur des Punkts.
    pub lane: usize,
    /// Farbe des Zweigs.
    pub color: usize,
    /// Neueste Fassung des Gesetzes: Hier beginnt der Zweig (Zweigname).
    pub head: bool,
    /// Ausgangsfassung: als Ring gezeichnet.
    pub initial: bool,
    /// Linie vom Punkt nach oben (es gibt eine neuere Fassung).
    pub up: bool,
    /// Linie vom Punkt nach unten (es gibt eine ältere Fassung).
    pub down: bool,
    /// Älteste bekannte Fassung, aber kein Erstimport: Die Vorgeschichte ist
    /// nicht mehr aufbewahrt, die Linie läuft gestrichelt aus.
    pub fade: bool,
    /// Durchlaufende Spuren anderer Gesetze.
    pub through: Vec<Lane>,
    /// Bogen zur Fassung in der Zeile darüber (derselbe Rechtsakt).
    pub link_up: Option<Lane>,
    /// Die Zeile darunter knüpft mit einem Bogen an diese Fassung an.
    pub link_down: bool,
}

/// Berechnet Spuren und Verbindungen. Die Spur eines Gesetzes wird mit
/// seiner neuesten Fassung belegt und nach der ältesten wieder frei.
pub fn layout(entries: &[Entry]) -> Vec<Row> {
    // Belegung der Spuren: Slug und Farbe.
    let mut lanes: Vec<Option<(String, usize)>> = Vec::new();
    let mut next_color = 0usize;
    let mut rows: Vec<Row> = Vec::with_capacity(entries.len());
    for (i, entry) in entries.iter().enumerate() {
        let existing = lanes
            .iter()
            .position(|l| l.as_ref().is_some_and(|(law, _)| *law == entry.law));
        let through: Vec<Lane> = lanes
            .iter()
            .enumerate()
            .filter_map(|(index, l)| {
                let (law, color) = l.as_ref()?;
                (*law != entry.law).then_some(Lane {
                    index,
                    color: *color,
                })
            })
            .collect();
        let (lane, color, head) = match existing {
            Some(index) => (index, lanes[index].as_ref().map_or(0, |l| l.1), false),
            None => {
                let index = lanes.iter().position(Option::is_none).unwrap_or_else(|| {
                    lanes.push(None);
                    lanes.len() - 1
                });
                let color = next_color;
                next_color += 1;
                lanes[index] = Some((entry.law.clone(), color));
                (index, color, true)
            }
        };
        let oldest = !entries[i + 1..].iter().any(|e| e.law == entry.law);
        let link_up = (i > 0)
            .then(|| &entries[i - 1])
            .filter(|prev| prev.law != entry.law && entry.act.is_some() && prev.act == entry.act)
            .map(|_| Lane {
                index: rows[i - 1].lane,
                color: rows[i - 1].color,
            });
        if link_up.is_some() {
            rows[i - 1].link_down = true;
        }
        rows.push(Row {
            lane,
            color,
            head,
            initial: entry.initial,
            up: !head,
            down: !oldest,
            fade: oldest && !entry.initial,
            through,
            link_up,
            link_down: false,
        });
        if oldest {
            lanes[lane] = None;
        }
    }
    rows
}

/// Zahl der Spuren, die der Graph höchstens nebeneinander braucht.
pub fn lane_count(rows: &[Row]) -> usize {
    rows.iter()
        .flat_map(|r| {
            std::iter::once(r.lane)
                .chain(r.through.iter().map(|l| l.index))
                .chain(r.link_up.iter().map(|l| l.index))
        })
        .max()
        .map_or(0, |max| max + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(law: &str, act: Option<&str>, initial: bool) -> Entry {
        Entry {
            law: law.into(),
            act: act.map(str::to_owned),
            initial,
        }
    }

    #[test]
    fn single_law_runs_in_one_lane() {
        let rows = layout(&[
            entry("bgb", Some("G 2"), false),
            entry("bgb", Some("G 1"), false),
            entry("bgb", None, true),
        ]);
        assert_eq!(lane_count(&rows), 1);
        assert!(rows[0].head && !rows[0].up && rows[0].down);
        assert!(!rows[1].head && rows[1].up && rows[1].down);
        assert!(rows[2].initial && rows[2].up && !rows[2].down && !rows[2].fade);
        assert!(rows.iter().all(|r| r.lane == 0 && r.through.is_empty()));
    }

    #[test]
    fn laws_get_own_lanes_and_free_them_after_the_oldest_version() {
        let rows = layout(&[
            entry("bgb", Some("G 3"), false),
            entry("zpo", Some("G 2"), false),
            entry("bgb", None, true),
            entry("zpo", None, true),
            entry("stgb", Some("G 0"), false),
        ]);
        assert_eq!((rows[0].lane, rows[1].lane), (0, 1));
        assert_ne!(rows[0].color, rows[1].color);
        assert_eq!(rows[1].through, vec![Lane { index: 0, color: 0 }]);
        assert_eq!(rows[2].through, vec![Lane { index: 1, color: 1 }]);
        assert!(rows[3].through.is_empty(), "Spur des BGB ist frei");
        // Die frei gewordene Spur wird neu belegt, mit eigener Farbe.
        assert_eq!(rows[4].lane, 0);
        assert_eq!(rows[4].color, 2);
        assert!(rows[4].head && rows[4].fade && !rows[4].down);
        assert_eq!(lane_count(&rows), 2);
    }

    #[test]
    fn same_act_in_adjacent_rows_is_linked() {
        let rows = layout(&[
            entry("bgb", Some("G v. 1.2.2026 I Nr. 5"), false),
            entry("zpo", Some("G v. 1.2.2026 I Nr. 5"), false),
            entry("zpo", None, true),
            entry("bgb", None, true),
        ]);
        assert_eq!(rows[1].link_up, Some(Lane { index: 0, color: 0 }));
        assert!(rows[0].link_down);
        assert_eq!(rows[2].link_up, None);
        assert!(!rows[1].link_down);
    }

    #[test]
    fn initial_versions_are_never_linked() {
        let rows = layout(&[entry("bgb", None, true), entry("zpo", None, true)]);
        assert!(rows.iter().all(|r| r.link_up.is_none() && !r.link_down));
    }
}
