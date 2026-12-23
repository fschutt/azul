//! The networks of servers: the machines of the pages (azproxy) that serve the same sites, and the
//! machines of the runners (azci) that build together. What a screen holds of them while it runs,
//! and what its buttons do.
//!
//! The model is the core crate's (`networks`): this file only decides who acts, what is open and
//! what a form holds, and it calls the model's commands. A refusal of the model is words; they go
//! to the notice and the sheet shows them. A command that worked asks for a save, and for a
//! network of pages it also asks the machines to match ([`Out::Sync`]).
//!
//! While there is one network of a kind the screens do not show the word: the first server that
//! gets its program joins `main` (`ws_programs`), and that is all a person needs. From the second
//! network on, the section has a tab for them, built like the groups of the people sections: the
//! list of networks beside the open one, a bottom sheet on a phone.
//!
//! The screen reaches nothing but what [`Facts`] and the model give it (`screen`); what lies outside it is a [`Cmd`].

use azworkspace_core::{
    admin_model::{Id, Workspace},
    networks::{MemberChange, NetworkKind},
    pages::PagesCtx,
    words::Words,
};

use crate::screen::{self, Facts};

/// What lies over the page for a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NetworkSheet {
    /// One network (a phone shows it as a sheet, a desktop beside the list).
    Network { id: String },
    /// The form that makes a network.
    New { kind: NetworkKind },
    /// The servers that could join, and the ones that need their program first.
    AddServer { id: String },
    /// The question before a server leaves a network.
    RemoveServer { id: String, server: String },
}

/// What the buttons of the networks do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NetworksAct {
    Open(String),
    /// Opens a sheet with its form empty.
    Sheet(NetworkSheet),
    /// A sheet is left: a phone goes back to the network it was opened from.
    Back(Option<String>),
    /// "Create" of the form that makes a network.
    Create(NetworkKind),
    /// A server joins a network or leaves it.
    Member { id: String, server: String, on: bool },
    /// A page is served by a network or not any more.
    PageNetwork { page: String, network: String, on: bool },
    /// Enter in the field of the form.
    Enter,
}

/// The texts of the networks that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetworkField {
    /// The name of the network being made.
    Name,
}

/// What the form of the networks holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NetworksDrafts {
    pub(crate) name: String,
}

impl NetworksDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: NetworkField) -> &str {
        match field {
            NetworkField::Name => &self.name,
        }
    }

    pub(crate) fn set(&mut self, field: NetworkField, text: &str) {
        match field {
            NetworkField::Name => self.name = text.to_string(),
        }
    }
}

/// What the networks have open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NetworksUi {
    /// The network the tab shows.
    pub(crate) open: Option<String>,
    pub(crate) drafts: NetworksDrafts,
}

/// What only this screen asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    /// This change of a network (its id) goes to its machines, and they are looked at after it.
    Sync(String, MemberChange),
}

/// What the networks ask of their host.
pub(crate) type Cmd = screen::Cmd<NetworkSheet, Out>;

/// The network the tab shows: the one chosen if it is still there and of the kind, else the first of the kind.
pub(crate) fn open_network(st: &NetworksUi, model: &Workspace, kind: NetworkKind) -> Option<Id> {
    let chosen = st.open.clone().filter(|id| model.network(id).is_some_and(|n| n.kind == kind));
    chosen.or_else(|| model.networks_of_kind(kind).first().map(|n| n.id.clone()))
}

/// The network a sheet was opened from: only a phone's sheet of a network leads on to other sheets, and the sheet that is
/// done goes back to it.
fn behind(f: &Facts<'_>, sheet: Option<&NetworkSheet>) -> Option<String> {
    match sheet {
        Some(NetworkSheet::AddServer { id } | NetworkSheet::RemoveServer { id, .. }) if f.phone => Some(id.clone()),
        _ => None,
    }
}

/// Where the screen goes after a sheet is done: a phone back to the network, a desktop to the page.
fn back_to(f: &Facts<'_>, network: Option<&str>, cmds: &mut Vec<Cmd>) {
    match (f.phone, network) {
        (true, Some(id)) => cmds.push(Cmd::Open(NetworkSheet::Network { id: id.to_string() })),
        _ => cmds.push(Cmd::Close),
    }
}

/// Opens a sheet with its form empty.
fn open_sheet(st: &mut NetworksUi, model: &Workspace, f: &Facts<'_>, sheet: NetworkSheet, cmds: &mut Vec<Cmd>) {
    if !f.may_manage_servers(model) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-networks-not-allowed"))));
        return;
    }
    st.drafts.name.clear();
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Open(sheet));
}

/// The name a sheet of the networks has: for the state op.
pub(crate) fn name(sheet: &NetworkSheet) -> &'static str {
    match sheet {
        NetworkSheet::Network { .. } => "network",
        NetworkSheet::New { .. } => "network-new",
        NetworkSheet::AddServer { .. } => "network-add-server",
        NetworkSheet::RemoveServer { .. } => "network-remove-server",
    }
}

/// What the buttons of the networks do. `sheet` is the sheet of the networks that lies open, if one does.
pub(crate) fn update(st: &mut NetworksUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&NetworkSheet>, msg: NetworksAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match msg {
        NetworksAct::Open(id) => {
            st.open = Some(id.clone());
            if f.phone {
                cmds.push(Cmd::Open(NetworkSheet::Network { id }));
            }
        }
        NetworksAct::Sheet(sheet) => open_sheet(st, model, f, sheet, &mut cmds),
        NetworksAct::Back(network) => back_to(f, network.as_deref(), &mut cmds),
        NetworksAct::Enter => {
            if let Some(NetworkSheet::New { kind }) = sheet {
                create(st, model, f, *kind, &mut cmds);
            }
        }
        NetworksAct::Create(kind) => create(st, model, f, kind, &mut cmds),
        NetworksAct::Member { id, server, on } => {
            let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
            match model.set_network_member(&c, &id, &server, on) {
                Ok(changed) => {
                    cmds.push(Cmd::Notice(None));
                    if let Some(name) = changed {
                        cmds.push(Cmd::Save);
                        cmds.push(Cmd::Out(Out::Sync(id, if on { MemberChange::Joined(name) } else { MemberChange::Left(name) })));
                    }
                    let behind = behind(f, sheet);
                    back_to(f, behind.as_deref(), &mut cmds);
                }
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
        NetworksAct::PageNetwork { page, network, on } => {
            let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
            // the command that takes the site off the servers of the network, for the sentence that says they keep serving it
            let unserve = if on { None } else { model.plan_page_unserve(&c, &page, &network).ok().map(|site| site.remove_command()) };
            match model.set_page_network(&c, &page, &network, on) {
                Ok(()) => {
                    cmds.push(Cmd::Save);
                    cmds.push(Cmd::Notice(Some(match unserve {
                        Some(command) => Words::new("azworkspace-pages-network-removed").arg("command", command),
                        None => Words::new("azworkspace-pages-network-added"),
                    })));
                }
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
    }
    cmds
}

/// "Create" of the form: the network is made, the machines are asked to match, and it is the one that is open.
fn create(st: &mut NetworksUi, model: &mut Workspace, f: &Facts<'_>, kind: NetworkKind, cmds: &mut Vec<Cmd>) {
    let typed = st.drafts.name.clone();
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    match model.add_network(&c, &typed, kind) {
        Ok(added) => {
            cmds.push(Cmd::Notice(None));
            st.drafts.name.clear();
            st.open = Some(added.id.clone());
            cmds.push(Cmd::Save);
            cmds.push(Cmd::Out(Out::Sync(added.id.clone(), MemberChange::Made)));
            if f.phone {
                cmds.push(Cmd::Open(NetworkSheet::Network { id: added.id }));
            } else {
                cmds.push(Cmd::Close);
            }
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

#[cfg(test)]
#[path = "ws_networks_test.rs"]
mod ws_networks_test;
