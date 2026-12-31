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
        "VERSION",
        "GESETZE_PROFILE",
        "LOCALEDIR",
        "GSCHEMA_DIR",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    export_version();
    compile_blueprints(&data_dir.join("ui"), &out_dir.join("ui"));
    compile_resources(&data_dir, &out_dir);
    compile_schema(&data_dir, &out_dir);
    compile_translations(&manifest_dir.join("po"), &out_dir.join("locale"));
    export_config(&out_dir);
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources(&data_dir, &out_dir);
    }
}

/// Bettet Programmsymbol und Versionsangaben in die Windows-EXE ein. Die
/// Vorlage `data/windows/gesetze.rc.in` wird mit Version und absolutem
/// Symbolpfad nach OUT_DIR geschrieben; so braucht der Ressourcencompiler
/// (GNU windres, llvm-windres oder rc.exe) keine Makros mit Anführungszeichen.
fn embed_windows_resources(data_dir: &Path, out_dir: &Path) {
    println!("cargo:rerun-if-changed=data/windows");
    let [major, minor, patch] = ["MAJOR", "MINOR", "PATCH"].map(|part| {
        env::var(format!("CARGO_PKG_VERSION_{part}"))
            .expect("Paketversion")
            .parse::<u16>()
            .expect("Versionsnummer")
    });
    let version = fs::read_to_string("VERSION").expect("VERSION lesen");
    let icon = data_dir.join("windows").join("gesetze.ico");
    let template =
        fs::read_to_string(data_dir.join("windows").join("gesetze.rc.in")).expect("RC-Vorlage");
    let rc = template
        .replace("@VERSION_BINARY@", &format!("{major},{minor},{patch},0"))
        .replace("@VERSION@", version.trim())
        .replace("@ICON@", &icon.display().to_string().replace('\\', "/"));
    let rc_path = out_dir.join("gesetze.rc");
    fs::write(&rc_path, rc).expect("RC-Datei schreiben");
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_required()
        .expect("Windows-Ressourcen konnten nicht übersetzt werden");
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
    let status = blueprint_command(&compiler)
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

/// Aufruf des Blueprint-Compilers. Unter Windows (MSYS2) ist er ein
/// Python-Skript ohne `.exe`, das der Prozessstart von Windows nicht
/// ausführen kann; dort wird das Skript im Suchpfad gesucht und an
/// `python3` (im UTF-8-Modus) übergeben.
fn blueprint_command(compiler: &str) -> Command {
    if cfg!(windows) {
        let script = env::var_os("PATH").and_then(|path| {
            env::split_paths(&path)
                .map(|dir| dir.join(compiler))
                .find(|candidate| candidate.is_file())
        });
        if let Some(script) = script {
            let mut command = Command::new("python3");
            // Sonst liest Python die Blueprint-Dateien in der ANSI-Codepage
            // statt als UTF-8 und scheitert an Umlauten.
            command.env("PYTHONUTF8", "1").arg(script);
            return command;
        }
    }
    Command::new(compiler)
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

fn export_version() {
    println!("cargo:rerun-if-changed=VERSION");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let file = include_str!("VERSION");
    let version = file
        .strip_suffix("\r\n")
        .or_else(|| file.strip_suffix('\n'))
        .unwrap_or(file);
    let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u64>().unwrap();
    let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u64>().unwrap();
    let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u64>().unwrap();
    assert!(
        major < 10 && minor < 100 && patch < 10000,
        "Version außerhalb von vX.XX.XXXX-dev"
    );
    assert_eq!(
        env!("CARGO_PKG_VERSION"),
        format!("{major}.{minor}.{patch}-dev")
    );
    assert_eq!(
        version,
        format!("v{major}.{minor:02}.{patch:04}-dev"),
        "VERSION und Cargo.toml müssen übereinstimmen"
    );
    if let Some(value) = env::var_os("VERSION") {
        assert_eq!(value, version, "Abweichende Build-Version");
    }
    println!("cargo:rustc-env=VERSION={version}");
}

/// Meson setzt diese Variablen; ohne Meson gelten Entwicklungs-Standardwerte.
fn export_config(out_dir: &Path) {
    let set = |name: &str, default: String| {
        let value = env::var(name).unwrap_or(default);
        println!("cargo:rustc-env={name}={value}");
    };
    set("APP_ID", "org.gnomelex.Gesetze.Devel".into());
    set("GESETZE_PROFILE", "development".into());
    set("LOCALEDIR", out_dir.join("locale").display().to_string());
}
