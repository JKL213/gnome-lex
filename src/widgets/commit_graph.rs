// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Graphzelle einer Fassung in der Liste der Änderungen: zeichnet die
//! Spuren der Gesetze, den Punkt der Fassung und Bögen zwischen Fassungen
//! desselben Rechtsakts – wie die linke Spalte von `git log --graph`. Die
//! Zelle füllt die ganze Zeilenhöhe, damit die Linien benachbarter Zeilen
//! nahtlos aneinander anschließen.

use std::cell::{Cell, RefCell};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use crate::versions::graph::Row;

/// Farben der Zweige. Die Reihenfolge entspricht den Klassen `.lane-0` bis
/// `.lane-7` in `style.css` (Zweignamen); beide müssen zusammenpassen.
pub const LANE_COLORS: [&str; 8] = [
    "#3584e4", "#33b86b", "#e66100", "#a45bc8", "#e0434b", "#2a9db5", "#d19a00", "#d56199",
];

/// Breite einer Spur und linker Rand in Pixeln.
const LANE_WIDTH: f32 = 18.0;
const PAD: f32 = 14.0;
const LINE_WIDTH: f32 = 2.0;
const DOT_RADIUS: f32 = 5.0;
/// Mindesthöhe einer Zeile.
const MIN_HEIGHT: i32 = 52;

pub fn lane_color(color: usize) -> gdk::RGBA {
    gdk::RGBA::parse(LANE_COLORS[color % LANE_COLORS.len()]).unwrap_or(gdk::RGBA::BLUE)
}

fn lane_x(lane: usize) -> f32 {
    PAD + lane as f32 * LANE_WIDTH
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LexCommitGraph {
        pub row: RefCell<Row>,
        pub lanes: Cell<usize>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LexCommitGraph {
        const NAME: &'static str = "LexCommitGraph";
        type Type = super::LexCommitGraph;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("commit-graph");
        }
    }

    impl ObjectImpl for LexCommitGraph {}

    impl WidgetImpl for LexCommitGraph {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => {
                    let lanes = self.lanes.get().max(1) as f32;
                    let width = (PAD + (lanes - 1.0) * LANE_WIDTH + PAD).ceil() as i32;
                    (width, width, -1, -1)
                }
                _ => (MIN_HEIGHT, MIN_HEIGHT, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let h = widget.height() as f32;
            let cy = (h / 2.0).round();
            let row = self.row.borrow();
            let x = lane_x(row.lane);
            let color = lane_color(row.color);
            let stroke = gsk::Stroke::new(LINE_WIDTH);
            stroke.set_line_cap(gsk::LineCap::Round);
            let line = |x1: f32, y1: f32, x2: f32, y2: f32| {
                let builder = gsk::PathBuilder::new();
                builder.move_to(x1, y1);
                builder.line_to(x2, y2);
                builder.to_path()
            };

            for lane in &row.through {
                let lx = lane_x(lane.index);
                snapshot.append_stroke(&line(lx, 0.0, lx, h), &stroke, &lane_color(lane.color));
            }
            // Ausgangsfassungen sind Ringe; die Linien enden an ihrem Rand.
            let gap = if row.initial { DOT_RADIUS } else { 0.0 };
            if row.up {
                snapshot.append_stroke(&line(x, 0.0, x, cy - gap), &stroke, &color);
            }
            if row.down || row.link_down {
                snapshot.append_stroke(&line(x, cy + gap, x, h), &stroke, &color);
            } else if row.fade {
                // Die Vorgeschichte ist nicht mehr aufbewahrt.
                let dashed = gsk::Stroke::new(LINE_WIDTH);
                dashed.set_dash(&[2.0, 4.0]);
                let mut faded = color;
                faded.set_alpha(0.55);
                snapshot.append_stroke(&line(x, cy + gap, x, h), &dashed, &faded);
            }
            if let Some(partner) = row.link_up {
                let px = lane_x(partner.index);
                let builder = gsk::PathBuilder::new();
                builder.move_to(px, 0.0);
                builder.cubic_to(px, cy * 0.75, px + (x - px) * 0.25, cy, x, cy);
                snapshot.append_stroke(&builder.to_path(), &stroke, &color);
            }

            let radius = if row.head {
                DOT_RADIUS + 1.0
            } else {
                DOT_RADIUS
            };
            let builder = gsk::PathBuilder::new();
            builder.add_circle(&graphene::Point::new(x, cy), radius);
            let dot = builder.to_path();
            if row.initial {
                let builder = gsk::PathBuilder::new();
                builder.add_circle(&graphene::Point::new(x, cy), DOT_RADIUS - 1.0);
                snapshot.append_stroke(&builder.to_path(), &gsk::Stroke::new(LINE_WIDTH), &color);
            } else {
                snapshot.append_fill(&dot, gsk::FillRule::Winding, &color);
            }
        }
    }
}

glib::wrapper! {
    pub struct LexCommitGraph(ObjectSubclass<imp::LexCommitGraph>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl LexCommitGraph {
    /// Zelle für die Zeile `row`; `lanes` ist die Breite des ganzen Graphen
    /// in Spuren, damit alle Zeilen gleich breit sind.
    pub fn new(row: Row, lanes: usize) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().row.replace(row);
        obj.imp().lanes.set(lanes);
        obj
    }
}
