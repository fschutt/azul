//! The Databases page and the sheets that go with it.
//!
//! A flat list: the name of each database, what speaks at its address and the host, and "Remove". While there is no
//! database the page is the guide's row: "Set up your first database" and the button that opens the form. Every
//! change is a model command; the page shows its words.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{admin_model::Workspace, databases::Database};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_databases::{DatabaseField, DatabaseSheet, DatabasesAct, DatabasesUi},
    ws_group_sheets::said_words,
    ws_groups_ui::gbutton,
    ws_guide::Step,
    ws_look::{button, controls, danger, field, frame_page, idle_button, muted, plain, primary},
    ws_overview::CARD,
};

/// Why a button is off for a person who may not change the databases.
const NOT_ALLOWED: &str = "azworkspace-databases-not-allowed";

/// The key the look layer gives a field of the form.
fn key(field: DatabaseField) -> Field {
    Field::Databases(field)
}

/// A button of the databases as an `Act`.
pub(crate) fn act(a: DatabasesAct) -> Act {
    Act::Databases(a)
}

// ---- the page ----

/// One database: its name, its engine and its host, and the button that takes it out of the list.
fn row(app: &RefAny, database: &Database, index: usize, may: bool) -> Dom {
    let remove = act(DatabasesAct::Sheet(DatabaseSheet::Remove { id: database.id.clone() }));
    let cells = vec![
        pieces::column(
            "gap: 1px; flex-grow: 1; min-width: 120px;",
            vec![
                pieces::block("font-weight: bold; font-size: 14px;", pieces::text(database.name.as_str())),
                muted(&format!("{}, {}", database.engine.label(), database.host())),
            ],
        ),
        controls(vec![gbutton(app, "azworkspace-databases-remove", &format!("workspace-database-remove-{index}"), remove, may, NOT_ALLOWED)]),
    ];
    pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", cells)
        .with_id(format!("workspace-database-row-{index}").as_str())
}

/// The Databases page: the list, or the guide's row while the list is empty.
pub(crate) fn page(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let add = act(DatabasesAct::Sheet(DatabaseSheet::Add));
    let list = &model.databases.list;
    if list.is_empty() {
        let start = if may {
            primary(app, "azworkspace-guide-start", "workspace-databases-start", add)
        } else {
            idle_button(app, "azworkspace-guide-start", "workspace-databases-start", add, NOT_ALLOWED)
        };
        let guide = pieces::column(CARD, vec![pieces::block("font-weight: bold;", pieces::text(t(Step::Database.title()))), start]).with_id("workspace-databases-empty");
        return frame_page("workspace-page-databases", vec![guide]);
    }
    let rows: Vec<Dom> = list.iter().enumerate().map(|(index, database)| row(app, database, index, may)).collect();
    let children = vec![
        controls(vec![gbutton(app, "azworkspace-databases-add", "workspace-database-add", add, may, NOT_ALLOWED)]),
        pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-databases"),
    ];
    frame_page("workspace-page-databases", children)
}

// ---- the sheets ----

/// "Cancel" and the buttons after it.
fn foot(app: &RefAny, buttons: Vec<Dom>) -> Dom {
    let mut row = vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DatabasesAct::Back))];
    row.extend(buttons);
    controls(row)
}

/// The title (a key) and the content of a sheet of the databases.
pub(crate) fn sheet(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DatabaseSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        DatabaseSheet::Add => ("azworkspace-databases-add", add_form(st, f, app)),
        DatabaseSheet::Remove { id } => ("azworkspace-databases-remove", remove_ask(model, f, app, id)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// The form that adds a database: its name and its address.
fn add_form(st: &DatabasesUi, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(field(app, key(DatabaseField::Name), &st.drafts.name, "azworkspace-databases-name", "azworkspace-databases-name-ph", "workspace-database-name", "gap: 3px;"));
    rows.push(field(
        app,
        key(DatabaseField::Address),
        &st.drafts.address,
        "azworkspace-databases-address",
        "azworkspace-databases-address-ph",
        "workspace-database-address",
        "gap: 3px;",
    ));
    rows.push(foot(app, vec![primary(app, "azworkspace-databases-add", "workspace-database-add-go", act(DatabasesAct::Add))]));
    rows
}

/// The question before a database leaves the list. Its provider keeps it.
fn remove_ask(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let name = model.database(id).map(|d| d.name.clone()).unwrap_or_default();
    let mut rows = vec![plain(&t_args("azworkspace-databases-remove-ask", &[("name", Arg::from(name.as_str()))]))];
    rows.extend(said_words(f.notice));
    rows.push(foot(app, vec![danger(app, "azworkspace-databases-remove", "workspace-database-remove-go", act(DatabasesAct::Remove(id.to_string())))]));
    rows
}
