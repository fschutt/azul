//! The scene of AzERP: the whole window as one versioned JSON text (`azul_appkit::app_state`), for
//! the scenarios of the e2e runner and the website's pictures (design sections 11 and 14.5). The
//! scene type is L0's (`azul_erp_core::ErpScene`); this file says how the root state `Erp` is written
//! as one and made from one.
//!
//! - [`SceneState::to_scene`] writes the company, who is signed in (the email and the role, no
//!   password and no hash), every table row for row, and what the window shows.
//! - [`SceneState::from_scene`] makes an `Erp` of a scene: the kit over [`KitWorld::sandbox`] with a
//!   folder of the run's own (no user folder, no keyring), a database in memory (`MemDb`) with the
//!   scene's tables loaded in one transaction, and the gate the scene says: a session signs in WITHOUT
//!   a password check, no session and no user shows the first-run set-up, no session with users
//!   shows the login. The counts of the sidebar and the rows of the page are read at once (no thread
//!   is started: the window is not up yet).
//!
//! The runtime parts are not data: the database thread, the idle timer, the window. A scene
//! replaces the state of a window that is already up and has started them.

use std::{path::PathBuf, sync::Arc};

use azul_appkit::{
    app_state::SceneState,
    args::AppArgs,
    ui::{create_kit_in, KitWorld},
};
use azul_erp_core::{
    dump_tables, load_tables, CompanyScene, ErpDb, ErpScene, ListQuery, MemDb, SessionScene, TableMap, UiScene,
    SCENE_KIND, SCENE_VERSION,
};
use azul_storage::scratch::Scratch;
use serde_json::{Map, Value};

use crate::{
    access::Gate,
    app::State,
    auth,
    model::parse_date,
    ui::{
        jobs::{GenericPage, ListStatus},
        Erp,
    },
    views::generic::{self, PAGE_ROWS},
};

/// What a scene says when the books have no name yet (the window before the set-up).
const NO_COMPANY: &str = "AzERP";
/// The currency of the books when the settings name none.
const DEFAULT_CURRENCY: &str = "EUR";
/// The prefix of the scene's open question: "delete this record?".
const DELETE_DIALOG: &str = "delete:";
/// The window of a scene, until the first layout pass measures the real one.
const WINDOW: (f32, f32) = (1280.0, 800.0);

/// A setting of the books, or `fallback`.
fn setting_or(db: Option<&Arc<dyn ErpDb>>, key: &str, fallback: &str) -> String {
    db.and_then(|db| auth::setting(db.as_ref(), key).ok().flatten())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

impl SceneState for Erp {
    const KIND: &'static str = SCENE_KIND;
    const VERSION: u32 = SCENE_VERSION;
    type Scene = ErpScene;

    fn to_scene(&self) -> ErpScene {
        let access = &self.access;
        let mut tables = match &self.db {
            Some(db) => dump_tables(db.as_ref()).unwrap_or_else(|e| {
                eprintln!("[AzERP] the tables are not in the scene: {e}");
                TableMap::new()
            }),
            None => TableMap::new(),
        };
        scrub(&mut tables);
        let language = if access.language.is_empty() { "en".to_string() } else { access.language.clone() };
        let company = CompanyScene {
            name: if access.company.is_empty() { NO_COMPANY.to_string() } else { access.company.clone() },
            language,
            today: self.state.today.format("%Y-%m-%d").to_string(),
            currency: setting_or(self.db.as_ref(), "currency", DEFAULT_CURRENCY),
        };
        let session = access
            .session
            .as_ref()
            .map(|session| SessionScene { email: access.email.clone(), role: session.role_id.clone() });
        let form = self.state.form.as_ref().map(|draft| {
            draft
                .values
                .iter()
                .map(|(name, text)| (name.clone(), Value::String(text.clone())))
                .collect::<Map<String, Value>>()
        });
        let ui = UiScene {
            route: self.state.page.clone(),
            selection: self.state.selected.as_ref().map(|s| s.id.clone()),
            form,
            dialog: self.state.confirm_delete.as_ref().map(|id| format!("{DELETE_DIALOG}{id}")),
            scroll: 0.0,
            filter: self.filter.clone(),
        };
        ErpScene { company, session, tables, ui }
    }

    fn from_scene(scene: ErpScene, _version: u32) -> Result<Erp, String> {
        let registry = crate::erp_data::registry()?;
        let db = MemDb::new(registry).map_err(|e| e.to_string())?;
        build(scene, Arc::new(db), |db, tables| load_tables(db, tables).map_err(|e| e.to_string()))
    }
}

/// The scene carries no hash: the password record of every user is emptied. (A scene signs in
/// without a password check, so it needs none; the column stays so that the rows load again.)
pub(crate) fn scrub(tables: &mut TableMap) {
    for row in tables.get_mut("users").into_iter().flatten() {
        if let Some(hash) = row.get_mut("password_hash") {
            *hash = Value::String(String::new());
        }
    }
}

/// The folder of the run's own the kit keeps its data root in (made, private to this user).
fn run_folder() -> Result<PathBuf, String> {
    Scratch::new("scene")
        .checked_dir()
        .map_err(|e| format!("the private folder of the scene could not be made: {e}"))
}

/// An `Erp` of `scene` over `db`, once `load` has put the scene's tables into it. The loader is a
/// parameter so that a test can stand a small database in.
///
/// # Errors
///
/// The reason, as a sentence, when the scene does not make a window.
pub(crate) fn build(
    scene: ErpScene,
    db: Arc<dyn ErpDb>,
    load: impl FnOnce(&dyn ErpDb, &TableMap) -> Result<(), String>,
) -> Result<Erp, String> {
    scene.check()?;
    let today = parse_date(&scene.company.today)
        .ok_or_else(|| format!("`today` is not a date: {}", scene.company.today))?;
    load(db.as_ref(), &scene.tables)?;

    let kit = create_kit_in(
        crate::SPEC,
        crate::ABOUT,
        &crate::SHORTCUTS,
        &crate::APP_CATEGORIES,
        AppArgs { data_dir: Some(run_folder()?), ..AppArgs::default() },
        &KitWorld::sandbox(),
    );
    let mut erp = Erp::new(kit, State::new(today), false, WINDOW);
    // the asset records of a scene are the rows of its asset tables: the register shows what the
    // database holds. A scene without any is an empty register, and nothing is being read.
    erp.state.loaded = true;
    if crate::asset_db::TABLES.iter().any(|table| scene.tables.contains_key(*table)) {
        let (book, skipped) = crate::asset_db::load_book(db.as_ref()).map_err(|e| e.to_string())?;
        erp.state.attach(Arc::clone(&db), false);
        erp.state.load_book(book, skipped);
    }
    let all = erp.state.catalog.all_permissions();
    let now = chrono::Utc::now().naive_utc();
    erp.db = Some(Arc::clone(&db));
    erp.access.company = scene.company.name.clone();
    erp.access.language = scene.company.language.clone();

    // who is at the window
    match &scene.session {
        Some(session) => {
            let email = session.email.trim().to_lowercase();
            let opened = auth::open_for_scene(db.as_ref(), &email, &session.role, &all, now).map_err(|e| e.to_string())?;
            erp.access.signed_in(opened);
        }
        None => {
            let none = auth::needs_setup(db.as_ref()).map_err(|e| e.to_string())?;
            erp.access.gate = if none { Gate::SetUp } else { Gate::Login };
        }
    }

    // what it shows
    let ui = &scene.ui;
    if ui.route != "/" {
        if erp.state.views.route(&ui.route).is_none() {
            return Err(format!("the route {} is not a page of the views", ui.route));
        }
        erp.state.open(&ui.route);
    }
    if let Some(id) = &ui.selection {
        let kind = erp.state.route().and_then(|r| r.view.kind_of_records());
        if let Some(kind) = kind {
            erp.state.select(kind, id);
        }
    }
    if let (Some(values), Some(draft)) = (&ui.form, erp.state.form.as_mut()) {
        for (name, value) in values {
            if let Value::String(text) = value {
                draft.values.insert(name.clone(), text.clone());
            }
        }
    }
    if let Some(id) = ui.dialog.as_deref().and_then(|d| d.strip_prefix(DELETE_DIALOG)) {
        erp.state.confirm_delete = Some(id.to_string());
    }
    erp.filter = ui.filter.chars().take(crate::nav::FILTER_CHARS).collect();

    // what the sidebar counts and the page lists: read now, the window is not up yet
    if erp.access.gate == Gate::Open {
        read_now(&mut erp, db.as_ref());
    }
    Ok(erp)
}

/// The counts of the sidebar and the rows of a table page, read on this thread.
fn read_now(erp: &mut Erp, db: &dyn ErpDb) {
    for table in crate::ui::jobs::count_tables(erp) {
        if let Ok(n) = generic::count(db, &table) {
            erp.counts.insert(table, n);
        }
    }
    let Some(view) = erp.state.route().map(|r| r.view.clone()) else {
        return;
    };
    if view.kind != crate::views::ViewKind::Table || view.kind_of_records().is_some() || erp.state.form.is_some() {
        return;
    }
    let page = erp.state.page.clone();
    let status = match generic::source(&erp.state.catalog, &view) {
        None => ListStatus::Failed(azul_appkit::l10n::t("azerp-list-no-source")),
        Some(source) => {
            let query = ListQuery { filters: Vec::new(), sort: None, limit: PAGE_ROWS, offset: 0 };
            match generic::list(db, &source, &query) {
                Ok(rows) => ListStatus::Ready(rows),
                Err(e) => ListStatus::Failed(e.to_string()),
            }
        }
    };
    erp.generic = GenericPage { page, status };
}

#[cfg(test)]
#[path = "scene_test.rs"]
mod scene_test;
