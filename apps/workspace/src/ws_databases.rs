//! The databases: the connections to databases a provider hosts (Azlin hosts none). What the screen holds of them
//! while it runs, and what its buttons do.
//!
//! The model is the core crate's (`databases`): this file only decides what is open and what the form holds, and it
//! calls the model's commands. A refusal of the model is words; they go to the notice and the sheet shows them. A
//! command that worked asks for a save.
//!
//! The screen reaches nothing but what [`Facts`] and the model give it (`screen`); what lies outside it is a [`Cmd`].

use std::convert::Infallible;

use azworkspace_core::{admin_model::Workspace, pages::PagesCtx};

use crate::screen::{self, Facts};

/// What lies over the page for a database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseSheet {
    /// The form that adds a database.
    Add,
    /// The question before a database is taken out of the list.
    Remove { id: String },
}

/// What the buttons of the databases do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatabasesAct {
    /// Opens a sheet with its form empty.
    Sheet(DatabaseSheet),
    /// A sheet is left.
    Back,
    /// "Add database" of the form.
    Add,
    /// "Remove database" of the question: the database with this id leaves the list.
    Remove(String),
    /// Enter in a field of the form.
    Enter,
}

/// The texts of the databases that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseField {
    /// The name of the database being added.
    Name,
    /// Where it is. Never a password: the model refuses an address that holds one.
    Address,
}

/// What the form of the databases holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DatabasesDrafts {
    pub(crate) name: String,
    pub(crate) address: String,
}

impl DatabasesDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: DatabaseField) -> &str {
        match field {
            DatabaseField::Name => &self.name,
            DatabaseField::Address => &self.address,
        }
    }

    pub(crate) fn set(&mut self, field: DatabaseField, text: &str) {
        match field {
            DatabaseField::Name => self.name = text.to_string(),
            DatabaseField::Address => self.address = text.to_string(),
        }
    }

    fn clear(&mut self) {
        self.name.clear();
        self.address.clear();
    }
}

/// What the databases screen holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DatabasesUi {
    pub(crate) drafts: DatabasesDrafts,
}

/// What the databases ask of their host: nothing that the other screens do not ask too.
pub(crate) type Cmd = screen::Cmd<DatabaseSheet, Infallible>;

/// The name a sheet of the databases has: for the state op.
pub(crate) fn name(sheet: &DatabaseSheet) -> &'static str {
    match sheet {
        DatabaseSheet::Add => "database-add",
        DatabaseSheet::Remove { .. } => "database-remove",
    }
}

fn ctx<'a>(f: &'a Facts<'_>) -> PagesCtx<'a> {
    PagesCtx { actor: f.actor, today: f.today, limits: f.limits }
}

/// Opens a sheet with its form empty. Who may not change the databases gets the words that say so, and no sheet.
fn open_sheet(st: &mut DatabasesUi, model: &Workspace, f: &Facts<'_>, sheet: DatabaseSheet, cmds: &mut Vec<Cmd>) {
    if let Err(words) = model.may_change_databases(&ctx(f)) {
        cmds.push(Cmd::Notice(Some(words)));
        return;
    }
    st.drafts.clear();
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Open(sheet));
}

/// "Add database" of the form: the database is in the list and the sheet closes. A refusal stays in the sheet with
/// what was typed.
fn add(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    match model.add_database(&ctx(f), &st.drafts.name, &st.drafts.address) {
        Ok(_) => {
            st.drafts.clear();
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Save);
            cmds.push(Cmd::Close);
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

/// What the buttons of the databases do. `sheet` is the sheet of the databases that lies open, if one does.
pub(crate) fn update(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DatabaseSheet>, msg: DatabasesAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match msg {
        DatabasesAct::Sheet(sheet) => open_sheet(st, model, f, sheet, &mut cmds),
        DatabasesAct::Back => cmds.push(Cmd::Close),
        DatabasesAct::Enter => {
            if sheet == Some(&DatabaseSheet::Add) {
                add(st, model, f, &mut cmds);
            }
        }
        DatabasesAct::Add => add(st, model, f, &mut cmds),
        DatabasesAct::Remove(id) => match model.remove_database(&ctx(f), &id) {
            Ok(_) => {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Save);
                cmds.push(Cmd::Close);
            }
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
    }
    cmds
}

#[cfg(test)]
#[path = "ws_databases_test.rs"]
mod ws_databases_test;
