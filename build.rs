// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Kompiliert Blueprint-Dateien, GResources und das GSettings-Schema, damit
//! `cargo build` auch ohne Meson ein lauffähiges Programm liefert.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let data_dir = manifest_dir.join("data");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/gesetze.gresource.xml");
    println!("cargo:rerun-if-changed=data/style.css");
    println!("cargo:rerun-if-changed=data/org.gnomelex.Gesetze.gschema.xml");
    println!("cargo:rerun-if-changed=data/icons");
    println!("cargo:rerun-if-changed=data/ui");
    for var in [
        "APP_ID",
        "GESETZE_BASE_VERSION",
        "GESETZE_PROFILE",
        "GITHUB_SHA",
        "LOCALEDIR",
        "PKGDATADIR",
        "GSCHEMA_DIR",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    compile_blueprints(&data_dir.join("ui"), &out_dir.join("ui"));
    compile_resources(&data_dir, &out_dir);
    compile_schema(&data_dir, &out_dir);
    compile_translations(&manifest_dir.join("po"), &out_dir.join("locale"));
    export_config(&out_dir);
}

/// Übersetzt `po/<lang>.po` nach `<out>/<lang>/LC_MESSAGES/gesetze.mo`,
/// damit auch ein reiner Cargo-Build die Übersetzungen findet (LOCALEDIR
/// zeigt ohne Meson auf dieses Verzeichnis). Fehlt `msgfmt`, bleibt die
/// Oberfläche deutsch.
fn compile_translations(po_dir: &Path, locale_dir: &Path) {
    println!("cargo:rerun-if-changed=po");
    let Ok(entries) = fs::read_dir(po_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("po") {
            continue;
        }
        let Some(lang) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let dir = locale_dir.join(lang).join("LC_MESSAGES");
        fs::create_dir_all(&dir).expect("create locale dir");
        let status = Command::new("msgfmt")
            .arg("--check-format")
            .arg("-o")
            .arg(dir.join("gesetze.mo"))
            .arg(&path)
            .status();
        match status {
            Ok(s) if s.success() => {}
            Ok(_) => panic!("msgfmt ist für {} fehlgeschlagen", path.display()),
            Err(_) => {
                println!("cargo:warning=msgfmt nicht gefunden – Übersetzungen werden nicht gebaut");
                return;
            }
        }
    }
}

fn compile_blueprints(ui_dir: &Path, out_ui_dir: &Path) {
    fs::create_dir_all(out_ui_dir).expect("create ui out dir");
    let mut inputs: Vec<PathBuf> = fs::read_dir(ui_dir)
        .expect("read data/ui")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "blp"))
        .collect();
    inputs.sort();
    for p in &inputs {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    let compiler = env::var("BLUEPRINT_COMPILER").unwrap_or_else(|_| "blueprint-compiler".into());
    let status = Command::new(&compiler)
        .arg("batch-compile")
        .arg(out_ui_dir)
        .arg(ui_dir)
        .args(&inputs)
        .status()
        .unwrap_or_else(|e| {
            panic!("blueprint-compiler ({compiler}) konnte nicht gestartet werden: {e}")
        });
    assert!(status.success(), "blueprint-compiler ist fehlgeschlagen");
}

fn compile_resources(data_dir: &Path, out_dir: &Path) {
    // Quellverzeichnisse: data/ (CSS, Icons) und OUT_DIR (kompilierte .ui-Dateien).
    let data = data_dir.to_string_lossy().into_owned();
    let out = out_dir.to_string_lossy().into_owned();
    glib_build_tools::compile_resources(
        &[data.as_str(), out.as_str()],
        data_dir
            .join("gesetze.gresource.xml")
            .to_str()
            .expect("gresource path"),
        "gesetze.gresource",
    );
}

fn compile_schema(data_dir: &Path, out_dir: &Path) {
    let schema_dir = out_dir.join("schemas");
    fs::create_dir_all(&schema_dir).expect("create schema dir");
    let src = data_dir.join("org.gnomelex.Gesetze.gschema.xml");
    fs::copy(&src, schema_dir.join("org.gnomelex.Gesetze.gschema.xml")).expect("copy schema");
    let status = Command::new("glib-compile-schemas")
        .arg("--strict")
        .arg(&schema_dir)
        .status()
        .expect("glib-compile-schemas konnte nicht gestartet werden");
    assert!(status.success(), "glib-compile-schemas ist fehlgeschlagen");
    if env::var("GSCHEMA_DIR").is_err() {
        println!("cargo:rustc-env=GSCHEMA_DIR={}", schema_dir.display());
    }
}

/// Meson setzt diese Variablen; ohne Meson gelten Entwicklungs-Standardwerte.
fn export_config(out_dir: &Path) {
    let set = |name: &str, default: String| {
        let value = env::var(name).unwrap_or(default);
        println!("cargo:rustc-env={name}={value}");
    };
    set("APP_ID", "org.gnomelex.Gesetze.Devel".into());
    let base = env::var("CARGO_PKG_VERSION").unwrap();
    if let Ok(meson) = env::var("GESETZE_BASE_VERSION") {
        assert_eq!(meson, base, "Bitte Meson neu konfigurieren");
    }
    let profile = env::var("GESETZE_PROFILE").unwrap_or_else(|_| "development".into());
    let version = match profile.as_str() {
        "development" => match revision() {
            Some(sha) => format!("{base}-dev+{}", &sha[..7]),
            None => format!("{base}-dev"),
        },
        "default" => base,
        _ => panic!("Unbekanntes Anwendungsprofil: {profile}"),
    };
    println!("cargo:rustc-env=VERSION={version}");
    println!("cargo:rustc-env=GESETZE_PROFILE={profile}");
    set("LOCALEDIR", out_dir.join("locale").display().to_string());
    set("PKGDATADIR", out_dir.display().to_string());
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn revision() -> Option<String> {
    // Der Flatpak-Builder kopiert den Quellbaum ohne Git-Metadaten.
    let sha = env::var("GITHUB_SHA")
        .ok()
        .or_else(|| fs::read_to_string("build-aux/revision.txt").ok())
        .or_else(|| {
            if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
                println!("cargo:rerun-if-changed={head}");
            }
            if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
                if let Some(path) = git(&["rev-parse", "--git-path", &branch]) {
                    println!("cargo:rerun-if-changed={path}");
                }
            }
            git(&["rev-parse", "HEAD"])
        })?;
    let sha = sha.trim();
    (sha.len() >= 7 && sha.bytes().all(|c| c.is_ascii_hexdigit())).then(|| sha.to_owned())
}
