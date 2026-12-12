//! The scene: the whole state of AzERP as one versioned JSON text, in the APPSTATE pattern.
//!
//! ```json
//! { "kind": "azerp", "version": 1,
//!   "state": {
//!     "company": { "name": "Mustermann GmbH", "language": "en", "today": "2026-10-03", "currency": "EUR" },
//!     "session": { "email": "admin@example.test", "role": "administrator" },
//!     "tables":  { "<table>": [ { "<column>": <value>, ... }, ... ] },
//!     "ui":      { "route": "/sales/invoices/inv-1", "selection": "inv-1", "form": null,
//!                  "dialog": null, "scroll": 0, "filter": "" } } }
//! ```
//!
//! The scene is the database, row for row: money is an integer in minor units, a date is an ISO
//! text, a flag is 0 or 1. It carries no password, no hash and no key. A scene is a test fixture:
//! reading it signs the session in without a password check, and builds the runtime parts (the
//! window, the kit, the thread) from fixtures.
//!
//! Every type says `#[serde(deny_unknown_fields)]`: a field this build does not know is a failure
//! with its name. The text is capped at [`crate::limits::MAX_SCENE_BYTES`] (16 MiB) before it is
//! parsed. The envelope, the versions and the cap are `azul-appkit`'s `app_state`.
//!
//! The scene types are plain data, so they live here and a test reads and writes them without a
//! window. The root state of the app (`Erp`, in `azul-erp`) implements `SceneState` with
//! `type Scene = ErpScene`, and its `from_scene` makes the in-memory database, loads
//! [`ErpScene::tables`] with [`crate::scene_tables::load_tables`] and checks the books.
//!
//! lane L2: owns the app side (`examples/azul-erp/src/scene.rs`). This file is L0's; a change of a
//! field goes through main, because L5's scene files and L2's state both read it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::limits;

/// The kind of the envelope: a state of another app is refused by this name.
pub const SCENE_KIND: &str = "azerp";
/// The version of the scene this build writes and reads.
pub const SCENE_VERSION: u32 = 1;

/// The tables of a scene: for each table, its rows as JSON objects (column name to value).
pub type TableMap = BTreeMap<String, Vec<Map<String, Value>>>;

/// The company the scene is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanyScene {
    /// The name of the company.
    pub name: String,
    /// The language of the screens (`en`, `de`).
    pub language: String,
    /// "Today" for the run, as `YYYY-MM-DD`. The tests fix it, so no scene depends on the day it runs.
    pub today: String,
    /// The currency of the books, as an ISO 4217 code (`EUR`).
    pub currency: String,
}

/// Who is signed in. No password, no hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionScene {
    /// The email address of the user.
    pub email: String,
    /// The role of the user (`administrator`, `accountant`, `viewer`, ...).
    pub role: String,
}

/// What the window shows: the page and its small state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiScene {
    /// The route of the page (`/sales/invoices/inv-1`).
    #[serde(default = "root_route")]
    pub route: String,
    /// The id of the selected row, if one.
    #[serde(default)]
    pub selection: Option<String>,
    /// The texts of an open form by field name, if a form is open.
    #[serde(default)]
    pub form: Option<Map<String, Value>>,
    /// The id of an open dialog, if one.
    #[serde(default)]
    pub dialog: Option<String>,
    /// How far the page is scrolled, in pixels.
    #[serde(default)]
    pub scroll: f64,
    /// The text in the filter box.
    #[serde(default)]
    pub filter: String,
}

fn root_route() -> String {
    "/".to_string()
}

impl Default for UiScene {
    fn default() -> Self {
        UiScene { route: root_route(), selection: None, form: None, dialog: None, scroll: 0.0, filter: String::new() }
    }
}

/// The whole state of AzERP as data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErpScene {
    /// The company.
    pub company: CompanyScene,
    /// Who is signed in, or `null` for the login screen.
    #[serde(default)]
    pub session: Option<SessionScene>,
    /// The rows of every table, the database row for row.
    #[serde(default)]
    pub tables: TableMap,
    /// What the window shows.
    #[serde(default)]
    pub ui: UiScene,
}

impl ErpScene {
    /// A scene of this company: nobody signed in, no rows, the root page.
    #[must_use]
    pub fn new(company: CompanyScene) -> ErpScene {
        ErpScene { company, session: None, tables: TableMap::new(), ui: UiScene::default() }
    }

    /// Whether the parts of the scene that are not tables fit: the shape of the date and the
    /// currency, the sizes of the names. The tables are the loader's to check against the registry
    /// (an unknown table or column fails with its name), and the books are `check_invariants`'.
    ///
    /// # Errors
    ///
    /// The reason, as a sentence.
    pub fn check(&self) -> Result<(), String> {
        let company = &self.company;
        if company.name.trim().is_empty() {
            return Err("the company needs a name".to_string());
        }
        if company.name.chars().count() > limits::MAX_NAME_CHARS {
            return Err(format!("the company name is over {} characters", limits::MAX_NAME_CHARS));
        }
        if company.language.trim().is_empty() {
            return Err("the company needs a language".to_string());
        }
        if !is_iso_date(&company.today) {
            return Err("`today` is not a date of the form YYYY-MM-DD".to_string());
        }
        if company.currency.len() != 3 || !company.currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err("the currency is a code of three capital letters".to_string());
        }
        if let Some(session) = &self.session {
            if session.email.trim().is_empty() || session.email.chars().count() > limits::MAX_EMAIL_CHARS {
                return Err(format!("the email of the session is empty or over {} characters", limits::MAX_EMAIL_CHARS));
            }
            if session.role.trim().is_empty() {
                return Err("the session needs a role".to_string());
            }
        }
        Ok(())
    }
}

/// `YYYY-MM-DD` with a month of 1 to 12 and a day of 1 to 31 (the calendar is the loader's).
fn is_iso_date(text: &str) -> bool {
    let shape = text.len() == 10
        && text.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() });
    if !shape {
        return false;
    }
    let month = text.get(5..7).and_then(|m| m.parse::<u32>().ok()).unwrap_or(0);
    let day = text.get(8..10).and_then(|d| d.parse::<u32>().ok()).unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn check_scene(scene: &mut ErpScene) -> Result<(), String> {
    scene.check()
}

// The scene is plain data: its own scene type, written and read as it is. `rebuild` is the shape
// check, so a scene that does not fit is refused with the reason when it is read.
azul_appkit::plain_app_state!(ErpScene, kind = SCENE_KIND, version = SCENE_VERSION, rebuild = check_scene);

#[cfg(test)]
#[path = "scene_test.rs"]
mod scene_test;
