// SPDX-License-Identifier: LGPL-3.0-or-later

use gtk::gdk::ModifierType;

pub fn primary_modifier() -> ModifierType {
    if cfg!(target_os = "macos") {
        ModifierType::META_MASK
    } else {
        ModifierType::CONTROL_MASK
    }
}

pub fn primary_label() -> String {
    if cfg!(target_os = "macos") {
        "⌘".into()
    } else {
        gettextrs::gettext("Strg")
    }
}

// Nur als <Primary> markierte Kombinationen wechseln auf Command.
// Ctrl+Tab bleibt auch unter macOS ein Tabwechsel.
pub const ACTIONS: &[(&str, &[&str])] = &[
    ("app.quit", &["<Primary>q"]),
    ("app.preferences", &["<Primary>comma"]),
    ("app.shortcuts", &["<Primary>question"]),
    ("win.mode::laws", &["<Alt>1"]),
    ("win.mode::cards", &["<Alt>2"]),
    ("win.toggle-notes", &["<Primary><Shift>n"]),
    ("win.new-tab", &["<Primary>t"]),
    ("win.close-tab", &["<Primary>w"]),
    ("win.next-tab", &["<Control>Page_Down", "<Control>Tab"]),
    (
        "win.prev-tab",
        &[
            "<Control>Page_Up",
            "<Control><Shift>Tab",
            "<Control>ISO_Left_Tab",
        ],
    ),
    ("win.tab-overview", &["<Primary><Shift>o"]),
    ("win.split", &["<Primary><Shift>d"]),
    ("win.switch-pane", &["F6"]),
    ("win.toggle-favorite", &["<Primary>d"]),
    ("win.quick-search", &["<Super>k", "<Primary>k"]),
    ("win.prev-norm", &["<Alt>Page_Up"]),
    ("win.next-norm", &["<Alt>Page_Down"]),
    (
        "win.zoom-in",
        &["<Primary>plus", "<Primary>equal", "<Primary>KP_Add"],
    ),
    ("win.zoom-out", &["<Primary>minus", "<Primary>KP_Subtract"]),
    ("win.zoom-reset", &["<Primary>0", "<Primary>KP_0"]),
];

fn expand(keys: &[&str], mac: bool) -> Vec<String> {
    keys.iter()
        .filter(|key| !mac || !key.starts_with("<Super>"))
        .map(|key| key.replace("<Primary>", if mac { "<Meta>" } else { "<Control>" }))
        .collect()
}

pub fn accelerators(action: &str) -> Vec<String> {
    let (_, keys) = ACTIONS
        .iter()
        .find(|(name, _)| *name == action)
        .expect("Unbekannte Aktion");
    expand(keys, cfg!(target_os = "macos"))
}

pub fn label(action: &str) -> gtk::glib::GString {
    let (key, modifiers) = gtk::accelerator_parse(&accelerators(action)[0]).expect("Tastenkürzel");
    gtk::accelerator_get_label(key, modifiers)
}

pub fn overview(item: &str) -> String {
    if !item.starts_with("app.") && !item.starts_with("win.") {
        return item.to_owned();
    }
    let mut keys = accelerators(item);
    match item {
        "win.quick-search" => keys.push("slash".into()),
        "win.next-tab" => {
            keys.extend(accelerators("win.prev-tab"));
            keys.retain(|key| !key.contains("ISO_Left_Tab"));
        }
        _ => keys.truncate(1),
    }
    keys.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_and_tab_switching_are_distinct() {
        for mac in [false, true] {
            let keys = |action| {
                let (_, keys) = ACTIONS.iter().find(|(name, _)| *name == action).unwrap();
                expand(keys, mac)
            };
            assert_eq!(
                keys("win.new-tab"),
                [if mac { "<Meta>t" } else { "<Control>t" }]
            );
            assert!(keys("win.next-tab").contains(&"<Control>Tab".to_owned()));
            if mac {
                assert_eq!(keys("win.quick-search"), ["<Meta>k"]);
            } else {
                assert_eq!(keys("win.quick-search"), ["<Super>k", "<Control>k"]);
            }
            let mut used = std::collections::HashSet::new();
            for (action, _) in ACTIONS {
                for key in keys(*action) {
                    assert!(used.insert(key), "Doppeltes Kürzel bei {action}");
                }
            }
        }
    }
}
