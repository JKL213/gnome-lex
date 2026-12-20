// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! GObject-Datenobjekt für die Gliederung.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp_outline {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::OutlineItem)]
    pub struct OutlineItem {
        #[property(get, set)]
        pub id: Cell<i64>,
        #[property(get, set)]
        pub is_unit: Cell<bool>,
        #[property(get, set)]
        pub label: RefCell<String>,
        #[property(get, set)]
        pub title: RefCell<String>,
        #[property(get, set)]
        pub depth: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OutlineItem {
        const NAME: &'static str = "LexOutlineItem";
        type Type = super::OutlineItem;
    }

    #[glib::derived_properties]
    impl ObjectImpl for OutlineItem {}
}

glib::wrapper! {
    pub struct OutlineItem(ObjectSubclass<imp_outline::OutlineItem>);
}

impl OutlineItem {
    pub fn new(id: i64, is_unit: bool, label: &str, title: &str, depth: u32) -> Self {
        glib::Object::builder()
            .property("id", id)
            .property("is-unit", is_unit)
            .property("label", label)
            .property("title", title)
            .property("depth", depth)
            .build()
    }
}
