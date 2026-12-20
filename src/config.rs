// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Zur Build-Zeit festgelegte Konstanten (siehe `build.rs` und `src/meson.build`).

pub const APP_ID: &str = env!("APP_ID");
pub const VERSION: &str = env!("VERSION");
pub const PROFILE: &str = env!("GESETZE_PROFILE");
pub const LOCALEDIR: &str = env!("LOCALEDIR");
#[allow(dead_code)]
pub const PKGDATADIR: &str = env!("PKGDATADIR");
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
        let base = env!("CARGO_PKG_VERSION");
        if is_development() {
            assert_eq!(APP_ID, "org.gnomelex.Gesetze.Devel");
            assert!(
                VERSION == format!("{base}-dev") || VERSION.starts_with(&format!("{base}-dev+"))
            );
        } else {
            assert_eq!(PROFILE, "default");
            assert_eq!(APP_ID, BASE_SCHEMA_ID);
            assert_eq!(VERSION, base);
        }
    }
}
