// SPDX-License-Identifier: LGPL-3.0-or-later

//! Ressourcen relativ zur ausführbaren Datei, unabhängig vom Arbeitsverzeichnis.
pub mod shortcuts;

use std::path::{Path, PathBuf};

use crate::config::{GSCHEMA_DIR, LOCALEDIR};

fn bundle_resources(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    if macos.ends_with("MacOS") && contents.ends_with("Contents") {
        Some(contents.join("Resources"))
    } else {
        None
    }
}

fn resource_dir() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    bundle_resources(&std::env::current_exe().ok()?)
}

/// Vor dem ersten GIO-Zugriff und vor dem Start weiterer Threads aufrufen.
pub fn init() {
    // Ohne Sitzungsbus braucht macOS ein dauerhaftes Backend. Explizite
    // Vorgaben (z. B. memory für Tests) haben Vorrang.
    if cfg!(target_os = "macos") && std::env::var_os("GSETTINGS_BACKEND").is_none() {
        std::env::set_var("GSETTINGS_BACKEND", "keyfile");
    }
    if let Some(resources) = resource_dir() {
        let modules = resources.parent().unwrap().join("Frameworks/gio");
        if modules.is_dir() {
            std::env::set_var("GIO_MODULE_DIR", modules);
        }
        let share = resources.join("share");
        let schemas = share.join("glib-2.0/schemas");
        if schemas.join("gschemas.compiled").is_file() {
            std::env::set_var("GSETTINGS_SCHEMA_DIR", schemas);
        }
        let mut dirs = vec![share];
        if let Some(existing) = std::env::var_os("XDG_DATA_DIRS") {
            dirs.extend(std::env::split_paths(&existing));
        }
        if let Ok(paths) = std::env::join_paths(dirs) {
            std::env::set_var("XDG_DATA_DIRS", paths);
        }
    }
}

fn candidates(
    bundle: Option<PathBuf>,
    configured: &Path,
    exe: Option<&Path>,
    relative: &str,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(resources) = bundle {
        dirs.push(resources.join("share").join(relative));
    }
    dirs.push(configured.to_owned());
    if let Some(prefix) = exe.and_then(Path::parent).and_then(Path::parent) {
        dirs.push(prefix.join("share").join(relative));
    }
    dirs
}

pub fn locale_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(prefix) = crate::windows::bundle_prefix() {
        return prefix.join("share/locale");
    }
    candidates(
        resource_dir(),
        Path::new(LOCALEDIR),
        std::env::current_exe().ok().as_deref(),
        "locale",
    )
    .into_iter()
    .find(|dir| dir.is_dir())
    .unwrap_or_else(|| LOCALEDIR.into())
}

pub fn schema_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<_> = std::env::var_os("GSETTINGS_SCHEMA_DIR")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    dirs.extend(candidates(
        resource_dir(),
        Path::new(GSCHEMA_DIR),
        std::env::current_exe().ok().as_deref(),
        "glib-2.0/schemas",
    ));
    dirs.dedup();
    dirs
}

/// Die gebündelte GnuTLS-Bibliothek kennt sonst nur den Zertifikatspfad
/// des Build-Rechners. Die Vertrauensanker einmal außerhalb des UI-Threads laden.
pub async fn prepare_tls() -> Result<(), gtk::glib::Error> {
    use gtk::{gio, prelude::*};
    static READY: std::sync::OnceLock<Result<(), gtk::glib::Error>> = std::sync::OnceLock::new();
    let Some(resources) = resource_dir() else {
        return Ok(());
    };
    if let Some(result) = READY.get() {
        return result.clone();
    }
    gio::spawn_blocking(move || {
        READY
            .get_or_init(|| {
                let database = gio::TlsFileDatabase::new(resources.join("cacert.pem"))?;
                gio::TlsBackend::default().set_default_database(Some(&database));
                Ok(())
            })
            .clone()
    })
    .await
    .expect("TLS-Initialisierung abgebrochen")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_bundle_precedes_build_paths() {
        let exe = Path::new("Meine Programme/Gesätze.app/Contents/MacOS/gesetze");
        let dirs = candidates(
            bundle_resources(exe),
            Path::new("build"),
            Some(exe),
            "locale",
        );
        assert_eq!(
            dirs[0],
            Path::new("Meine Programme/Gesätze.app/Contents/Resources/share/locale")
        );
        assert_eq!(dirs[1], Path::new("build"));
    }

    #[test]
    fn regular_install_keeps_configured_and_relative_paths() {
        let exe = Path::new("prefix/bin/gesetze");
        assert!(bundle_resources(exe).is_none());
        let dirs = candidates(None, Path::new("build"), Some(exe), "glib-2.0/schemas");
        assert_eq!(
            dirs,
            [
                Path::new("build"),
                Path::new("prefix/share/glib-2.0/schemas")
            ]
        );
    }
}
