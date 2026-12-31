// SPDX-FileCopyrightText: 2026 Gnome Lex
// SPDX-License-Identifier: LGPL-3.0-or-later

//! Fernsteuerung der laufenden Anwendung über D-Bus.
//!
//! Der MCP-Server (`gesetze mcp`, siehe [`crate::mcp`]) ist ein eigener
//! Prozess. Er liest und schreibt die Datenbank selbst und bittet das
//! Fenster über diese Schnittstelle, Normen zu öffnen oder zu schließen und
//! geänderte Daten neu zu zeigen. Anfrage und Antwort sind JSON
//! ([`Request`]), damit beide Seiten dieselben Rust-Typen verwenden.

use gtk::prelude::*;
use gtk::{gio, glib};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::application::LexApplication;
use crate::config::APP_ID;
use crate::model::Annotation;
use crate::refs::JumpTarget;

const INTERFACE: &str = "org.gnomelex.Gesetze.Agent1";
const METHOD: &str = "Call";
const INTERFACE_XML: &str = r#"<node>
  <interface name="org.gnomelex.Gesetze.Agent1">
    <method name="Call">
      <arg type="s" name="request" direction="in"/>
      <arg type="s" name="response" direction="out"/>
    </method>
  </interface>
</node>"#;
/// D-Bus-Fehlername für fachliche Fehler (Meldung ist für Menschen lesbar).
const ERROR_NAME: &str = "org.gnomelex.Gesetze.Agent1.Error";
/// Der Kaltstart der Anwendung samt Laden der Tabs braucht einen Moment.
const TIMEOUT_MS: i32 = 30_000;

/// Wo eine Norm geöffnet wird.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenIn {
    /// Tab, der die Norm schon zeigt, sonst ein neuer Tab.
    #[default]
    Tab,
    /// Aktive Ansicht des ausgewählten Tabs.
    Current,
    /// Zweite Ansicht neben der aktiven.
    Split,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum Request {
    /// Norm öffnen; `law` ist der Slug, `norm` die Bezeichnung.
    Open {
        law: String,
        norm: String,
        target: JumpTarget,
        open_in: OpenIn,
    },
    /// Ansichten schließen: ohne Angaben den aktiven Tab, sonst alle
    /// Ansichten mit dem Gesetz bzw. der Norm.
    Close {
        law: Option<String>,
        norm: Option<String>,
    },
    /// Offene Tabs und Modus abfragen.
    State,
    /// Kartenstapel zum Lernen oder Durchblättern öffnen.
    Study {
        deck_id: i64,
        browse: bool,
    },
    /// Fenster schließen.
    Quit,
    /// Annotation wurde angelegt oder geändert.
    AnnotationChanged {
        annotation: Annotation,
    },
    AnnotationDeleted {
        id: i64,
    },
    /// Gesetz wurde neu importiert.
    LawImported {
        slug: String,
    },
    /// Kartenstapel wurden geändert.
    CardsChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteError {
    /// Die Anwendung läuft nicht.
    NotRunning,
    Failed(String),
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => write!(f, "Die Anwendung „Gesetze“ läuft nicht."),
            Self::Failed(message) => write!(f, "{message}"),
        }
    }
}

// ----------------------------------------------------------------------
// Anwendungsseite
// ----------------------------------------------------------------------

/// Meldet die Schnittstelle am Objekt der Anwendung an.
pub fn export(
    app: &LexApplication,
    connection: &gio::DBusConnection,
    object_path: &str,
) -> Result<(), glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(INTERFACE_XML)?;
    let interface = node
        .lookup_interface(INTERFACE)
        .expect("Schnittstelle steht im XML");
    let app = app.downgrade();
    connection
        .register_object(object_path, &interface)
        .method_call(move |_, _, _, _, _, parameters, invocation| {
            let app = app.clone();
            glib::spawn_future_local(async move {
                let result = match (app.upgrade(), parse_request(&parameters)) {
                    (Some(app), Ok(request)) => app.handle_remote(request).await,
                    (None, _) => Err("Die Anwendung wird gerade beendet.".to_owned()),
                    (_, Err(err)) => Err(err),
                };
                match result {
                    Ok(value) => {
                        invocation.return_value(Some(&(value.to_string(),).to_variant()));
                    }
                    Err(message) => invocation.return_dbus_error(ERROR_NAME, &message),
                }
            });
        })
        .build()?;
    Ok(())
}

fn parse_request(parameters: &glib::Variant) -> Result<Request, String> {
    let (json,) = parameters.get::<(String,)>().ok_or("Ungültige Parameter")?;
    serde_json::from_str(&json).map_err(|e| format!("Ungültige Anfrage: {e}"))
}

// ----------------------------------------------------------------------
// Serverseite (eigener Prozess)
// ----------------------------------------------------------------------

/// Objektpfad, den `GApplication` aus der App-ID ableitet.
fn object_path() -> String {
    format!("/{}", APP_ID.replace('.', "/").replace('-', "_"))
}

/// Schickt eine Anfrage an die laufende Anwendung; startet sie nicht.
pub fn call(request: &Request) -> Result<Value, RemoteError> {
    call_with_flags(request, gio::DBusCallFlags::NO_AUTO_START)
}

/// Wie [`call`], startet die Anwendung aber bei Bedarf: über die
/// D-Bus-Aktivierung, ohne installierte Service-Datei als Kindprozess.
pub fn call_or_start(request: &Request) -> Result<Value, RemoteError> {
    match call_with_flags(request, gio::DBusCallFlags::NONE) {
        Err(RemoteError::NotRunning) => {}
        result => return result,
    }
    spawn_app()?;
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        match call(request) {
            Err(RemoteError::NotRunning) => {}
            result => return result,
        }
    }
    Err(RemoteError::Failed(
        "Die Anwendung „Gesetze“ konnte nicht gestartet werden.".into(),
    ))
}

fn spawn_app() -> Result<(), RemoteError> {
    use std::process::{Command, Stdio};
    // Standardausgabe gehört dem MCP-Protokoll und darf nicht vererbt werden.
    let mut child = std::env::current_exe()
        .and_then(|exe| {
            Command::new(exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
        })
        .map_err(|e| RemoteError::Failed(format!("Start der Anwendung fehlgeschlagen: {e}")))?;
    // Beendetes Fenster einsammeln, damit kein Zombie-Prozess bleibt.
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn call_with_flags(request: &Request, flags: gio::DBusCallFlags) -> Result<Value, RemoteError> {
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| RemoteError::Failed(format!("Kein D-Bus-Sitzungsbus erreichbar: {e}")))?;
    let json = serde_json::to_string(request).map_err(|e| RemoteError::Failed(e.to_string()))?;
    let reply = connection
        .call_sync(
            Some(APP_ID),
            &object_path(),
            INTERFACE,
            METHOD,
            Some(&(json,).to_variant()),
            Some(glib::VariantTy::new("(s)").expect("Typ")),
            flags,
            TIMEOUT_MS,
            gio::Cancellable::NONE,
        )
        .map_err(|e| describe_error(&e))?;
    let (json,) = reply
        .get::<(String,)>()
        .ok_or_else(|| RemoteError::Failed("Unerwartete Antwort der Anwendung".into()))?;
    serde_json::from_str(&json).map_err(|e| RemoteError::Failed(e.to_string()))
}

fn describe_error(error: &glib::Error) -> RemoteError {
    match error.kind::<gio::DBusError>() {
        Some(gio::DBusError::ServiceUnknown | gio::DBusError::NameHasNoOwner) => {
            return RemoteError::NotRunning
        }
        Some(
            gio::DBusError::UnknownMethod
            | gio::DBusError::UnknownInterface
            | gio::DBusError::UnknownObject,
        ) => {
            return RemoteError::Failed(
                "Die laufende Anwendung ist älter als dieser MCP-Server und kennt die \
                 Fernsteuerung nicht. Bitte die Anwendung neu starten."
                    .into(),
            )
        }
        _ => {}
    }
    // GDBus stellt der Meldung „GDBus.Error:<Name>: “ voran.
    let message = error.message();
    let prefix = format!("GDBus.Error:{ERROR_NAME}: ");
    RemoteError::Failed(message.strip_prefix(&prefix).unwrap_or(message).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_xml_matches_constants() {
        let node = gio::DBusNodeInfo::for_xml(INTERFACE_XML).expect("XML");
        let interface = node.lookup_interface(INTERFACE).expect("Schnittstelle");
        assert!(interface.lookup_method(METHOD).is_some());
    }

    #[test]
    fn requests_roundtrip_as_json() {
        for request in [
            Request::State,
            Request::Open {
                law: "bgb".into(),
                norm: "§ 433".into(),
                target: JumpTarget {
                    paragraph: Some("1".into()),
                    ..Default::default()
                },
                open_in: OpenIn::Split,
            },
            Request::Close {
                law: Some("bgb".into()),
                norm: None,
            },
        ] {
            let json = serde_json::to_string(&request).expect("JSON");
            assert_eq!(
                serde_json::from_str::<Request>(&json).expect("Anfrage"),
                request
            );
        }
    }
}
