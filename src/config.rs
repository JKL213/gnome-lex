// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Zur Build-Zeit festgelegte Konstanten (siehe `build.rs` und `src/meson.build`).

pub const APP_ID: &str = env!("APP_ID");
pub const VERSION: &str = env!("VERSION");
pub const PROFILE: &str = env!("GESETZE_PROFILE");
pub const LOCALEDIR: &str = env!("LOCALEDIR");
pub const GSCHEMA_DIR: &str = env!("GSCHEMA_DIR");
pub const GETTEXT_PACKAGE: &str = "gesetze";
pub const RESOURCE_PREFIX: &str = "/org/gnomelex/Gesetze";
pub const BASE_SCHEMA_ID: &str = "org.gnomelex.Gesetze";

/// Die App-ID ohne `.Devel`-Suffix; das GSettings-Schema trägt immer die Basis-ID.
pub fn is_development() -> bool {
    PROFILE == "development"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_matches_identity_and_version() {
        assert_eq!(VERSION, include_str!("../VERSION").trim());
        if is_development() {
            assert_eq!(APP_ID, "org.gnomelex.Gesetze.Devel");
        } else {
            assert_eq!(PROFILE, "default");
            assert_eq!(APP_ID, BASE_SCHEMA_ID);
        }
    }
}
