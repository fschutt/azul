//! The pages: what the window holds of them while it runs, and what its buttons do.
//!
//! The model is the core crate's (`pages`, `page_link`): this file only decides who acts, what is
//! open and what a form holds, and it calls the model's commands. A refusal of the model is words;
//! they go to the notice and the sheet shows them. A command that worked asks for a save. The
//! person who acts is the one of the people sections (`Ws::actor`).
//!
//! A share link is read at once. What the workspace keeps of it is the part that does not open the
//! page. The part that does goes to the key store in a job of its own, and the text the person
//! typed is cleared whether the link was taken or refused.
//!
//! The form that adds a page is atomic: it is tried on a copy of the workspace, and the workspace
//! changes only when every step worked.

use azworkspace_core::{
    admin_model::{Action, Id, ServerRole, Workspace},
    checks::Level,
    dns_records::zone_text,
    page_link::{share_store_name, SharePart},
    networks::NetworkKind,
    pages::{PageMode, PagesCtx},
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::Effect,
    ws_jobs::WsJob,
    ws_lines::{Line, Place},
    ws_nav::{Section, View},
    ws_runners::done,
};

/// What lies over the page in the Pages section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PageSheet {
    /// One page (a phone shows it as a sheet, a desktop beside the list).
    Page { id: String },
    /// The form that adds a page.
    Add,
    /// The name of a page.
    Rename { id: String },
    /// The address of a Proxy page.
    Address { id: String },
    /// A share link to paste, for a Link page.
    Link { id: String },
    /// The versions of a page.
    Versions { id: String },
    /// Take a page out of the list: asked once.
    Remove { id: String },
}

/// What the buttons of the Pages section do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PagesAct {
    OpenPage(String),
    /// Opens a sheet with its form empty (or with what the sheet is about).
    Sheet(PageSheet),
    /// A sheet is left: a phone goes back to the page it was opened from.
    Back(Option<String>),
    /// The form that adds a server, for a Pages VM.
    AddVm,
    /// A Pages VM is opened where the servers are looked after.
    OpenVm(String),
    /// The mode the form of a new page holds.
    DraftMode(PageMode),
    /// A Pages VM the form of a new page has ticked or not.
    DraftVm(String),
    /// A network the form of a new page has ticked or not (the form asks from the second network on).
    DraftNetwork(String),
    SavePage,
    /// Enter in a field of a sheet: the button of that sheet.
    Enter,
    Mode { page: String, mode: PageMode },
    Vm { page: String, vm: String, on: bool },
    SaveName,
    SaveAddress,
    SaveLink,
    ClearLink(String),
    Pause { page: String, on: bool },
    RollBack(String),
    SetLive { page: String, label: String },
    /// Copies the DNS lines of a Proxy page.
    CopyLines(String),
    RemovePage(String),
}

/// What the Pages section has open and what its form holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PagesUi {
    /// The page the Pages tab shows.
    pub(crate) page: Option<String>,
    /// The mode of the page the form is making.
    pub(crate) mode: PageMode,
    /// The Pages VMs the form has ticked.
    pub(crate) vms: Vec<Id>,
    /// The networks the form has ticked.
    pub(crate) networks: Vec<Id>,
}

impl Default for PagesUi {
    fn default() -> PagesUi {
        PagesUi { page: None, mode: PageMode::Link, vms: Vec::new(), networks: Vec::new() }
    }
}

impl Ws {
    /// Whether the person who acts may change the pages (what the model asks of them).
    pub(crate) fn may_change_pages(&self) -> bool {
        self.actor_role().is_some_and(|role| role.allows(Action::ManageServers))
    }
}

/// The page the window shows: the one chosen if it is still a page, else the first.
pub(crate) fn open_page(ws: &Ws) -> Option<String> {
    ws.pages_ui.page.clone().filter(|id| ws.workspace.page(id).is_some()).or_else(|| ws.workspace.pages.list.first().map(|p| p.id.clone()))
}

/// The page a sheet was opened from: only a phone's sheet of a page leads on to other sheets, and
/// the sheet that is done goes back to it.
pub(crate) fn page_behind(ws: &Ws) -> Option<String> {
    if ws.phone && ws.view() == View::Pages { open_page(ws) } else { None }
}

/// The name of a page, or what stands for one that is gone.
pub(crate) fn page_name(ws: &Ws, id: &str) -> String {
    ws.workspace.page(id).map_or_else(|| id.to_string(), |p| p.name.clone())
}

/// Where the window goes after a sheet is done: a phone back to the page, a desktop to the list.
fn back_to(ws: &mut Ws, page: Option<&str>) {
    ws.sheet = match (ws.phone, page) {
        (true, Some(page)) => Sheet::Pages(PageSheet::Page { id: page.to_string() }),
        _ => Sheet::None,
    };
}

/// Opens a sheet with its form empty (or with what the sheet is about).
fn open_sheet(ws: &mut Ws, sheet: PageSheet) {
    ws.drafts.page_file.clear();
    ws.drafts.page_name.clear();
    ws.drafts.page_address.clear();
    ws.drafts.page_link.clear();
    ws.field = Field::None;
    match &sheet {
        PageSheet::Add => {
            ws.pages_ui.mode = PageMode::Link;
            ws.pages_ui.vms.clear();
            ws.pages_ui.networks.clear();
        }
        PageSheet::Rename { id } => ws.drafts.page_name = page_name(ws, id),
        PageSheet::Address { id } => ws.drafts.page_address = ws.workspace.page(id).map(|p| p.address.clone()).unwrap_or_default(),
        _ => {}
    }
    ws.notice = None;
    ws.sheet = Sheet::Pages(sheet);
}

/// The model's words for a refusal, or its first note.
fn first(notes: Vec<Words>) -> Option<Words> {
    notes.into_iter().next()
}

/// Asks the key store to keep the part of a share link that opens the page (`Some`), or to forget
/// what it kept (`None`).
fn keep_share(ws: &Ws, page: &str, part: Option<SharePart>, out: &mut Vec<Effect>) {
    let keyring = ws.services.keyring_for_jobs();
    out.push(Effect::Job(Box::new(WsJob::KeepShare { name: share_store_name(page), part, keyring })));
}

/// The lines of the pages that need a look: a page that does not answer, a certificate that ends,
/// a page that waits for something. A paused page is paused on purpose and says nothing here.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    ws.workspace
        .page_rows(ws.today())
        .into_iter()
        .filter(|row| row.level != Level::Ok && !row.paused)
        .map(|row| Line { id: format!("page:{}", row.id), level: row.level, source: row.name, words: row.state, fix: None, place: Place::Page(row.id) })
        .collect()
}

/// What the buttons of the Pages section do.
pub(crate) fn reduce(ws: &mut Ws, act: PagesAct, out: &mut Vec<Effect>) {
    let actor = ws.actor();
    let today = ws.today();
    match act {
        PagesAct::OpenPage(id) => {
            ws.pages_ui.page = Some(id.clone());
            if ws.phone {
                ws.sheet = Sheet::Pages(PageSheet::Page { id });
            }
        }
        PagesAct::Sheet(sheet) => open_sheet(ws, sheet),
        PagesAct::Back(page) => {
            ws.drafts.page_link.clear();
            back_to(ws, page.as_deref());
        }
        PagesAct::AddVm => {
            if !ws.may_change_pages() {
                ws.notice = Some(Words::new("azworkspace-pages-not-allowed"));
                return;
            }
            if ws.workspace.servers.len() >= ws.limits.servers {
                ws.notice = Some(Words::new("azworkspace-limit-servers").arg("max", ws.limits.servers));
                return;
            }
            ws.drafts.server_role = Some(ServerRole::Pages);
            crate::ws_actions::open_server_form(ws);
        }
        PagesAct::OpenVm(id) => {
            ws.open_section(Section::Servers);
            ws.server_open = Some(id);
        }
        PagesAct::DraftMode(mode) => ws.pages_ui.mode = mode,
        PagesAct::DraftVm(id) => {
            if let Some(at) = ws.pages_ui.vms.iter().position(|v| *v == id) {
                ws.pages_ui.vms.remove(at);
            } else {
                ws.pages_ui.vms.push(id);
            }
        }
        PagesAct::DraftNetwork(id) => {
            if let Some(at) = ws.pages_ui.networks.iter().position(|n| *n == id) {
                ws.pages_ui.networks.remove(at);
            } else {
                ws.pages_ui.networks.push(id);
            }
        }
        PagesAct::SavePage => save_page(ws, &actor, today, out),
        PagesAct::Enter => match ws.sheet.clone() {
            Sheet::Pages(PageSheet::Add) => save_page(ws, &actor, today, out),
            Sheet::Pages(PageSheet::Rename { .. }) => save_name(ws, &actor, today, out),
            Sheet::Pages(PageSheet::Address { .. }) => save_address(ws, &actor, today, out),
            Sheet::Pages(PageSheet::Link { .. }) => save_link(ws, &actor, today, out),
            _ => {}
        },
        PagesAct::Mode { page, mode } => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_page_mode(&c, &page, mode);
            // a Proxy page has no share link: what the key store kept of it goes
            if done(ws, result, |notes| notes, out) && mode == PageMode::Proxy {
                keep_share(ws, &page, None, out);
            }
        }
        PagesAct::Vm { page, vm, on } => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_page_vm(&c, &page, &vm, on);
            done(ws, result, |()| Vec::new(), out);
        }
        PagesAct::SaveName => save_name(ws, &actor, today, out),
        PagesAct::SaveAddress => save_address(ws, &actor, today, out),
        PagesAct::SaveLink => save_link(ws, &actor, today, out),
        PagesAct::ClearLink(page) => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.clear_page_link(&c, &page);
            if done(ws, result, |()| Vec::new(), out) {
                keep_share(ws, &page, None, out);
            }
        }
        PagesAct::Pause { page, on } => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_page_paused(&c, &page, on);
            done(ws, result, |()| Vec::new(), out);
        }
        PagesAct::RollBack(page) => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.roll_back_page(&c, &page);
            done(ws, result, |_| Vec::new(), out);
        }
        PagesAct::SetLive { page, label } => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_page_live(&c, &page, &label);
            done(ws, result, |()| Vec::new(), out);
        }
        PagesAct::CopyLines(page) => match ws.workspace.page_wanted(&page) {
            Ok(wanted) => out.push(Effect::Copy(zone_text(&wanted.records))),
            Err(words) => ws.notice = Some(words),
        },
        PagesAct::RemovePage(page) => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.remove_page(&c, &page);
            if done(ws, result, |()| Vec::new(), out) {
                keep_share(ws, &page, None, out);
                ws.sheet = Sheet::None;
            }
        }
    }
}

/// Every step of the form that adds a page, on a copy of the workspace.
fn try_add(
    trial: &mut Workspace,
    c: &PagesCtx<'_>,
    typed: (&str, &str, &str, &str),
    mode: PageMode,
    served: (&[Id], &[Id]),
) -> Outcome<(String, Vec<Words>, Option<SharePart>)> {
    let (vms, networks) = served;
    let (file, name, address, link) = typed;
    let added = trial.add_page(c, name, file, mode)?;
    let mut part = None;
    match mode {
        PageMode::Proxy => {
            if !address.trim().is_empty() {
                trial.set_page_address(c, &added.id, address)?;
            }
            // the servers of a page come from its networks when there are any; else from the ones that were ticked
            if networks.is_empty() {
                for vm in vms {
                    trial.set_page_vm(c, &added.id, vm, true)?;
                }
            }
            for network in networks {
                trial.set_page_network(c, &added.id, network, true)?;
            }
        }
        PageMode::Link => {
            if !link.trim().is_empty() {
                part = Some(trial.set_page_link(c, &added.id, link)?);
            }
        }
    }
    Ok((added.id, added.notes, part))
}

/// "Add the page" of the form: all of it, or none of it.
fn save_page(ws: &mut Ws, actor: &str, today: u32, out: &mut Vec<Effect>) {
    if !matches!(ws.sheet, Sheet::Pages(PageSheet::Add)) {
        return;
    }
    let (file, name, address, link) = (ws.drafts.page_file.clone(), ws.drafts.page_name.clone(), ws.drafts.page_address.clone(), ws.drafts.page_link.clone());
    // the typed link is not kept as text, whatever comes of it
    ws.drafts.page_link.clear();
    let mut trial = ws.workspace.clone();
    let c = PagesCtx { actor, today, limits: &ws.limits };
    // one network: the page is put in it without a question; from the second on the form asked
    let pages_networks: Vec<Id> = ws.workspace.networks_of_kind(NetworkKind::Pages).iter().map(|n| n.id.clone()).collect();
    let networks: Vec<Id> = if pages_networks.len() == 1 { pages_networks } else { ws.pages_ui.networks.clone() };
    match try_add(&mut trial, &c, (&file, &name, &address, &link), ws.pages_ui.mode, (&ws.pages_ui.vms, &networks)) {
        Ok((id, notes, part)) => {
            ws.workspace = trial;
            ws.pages_ui.page = Some(id.clone());
            ws.notice = first(notes);
            out.push(Effect::Save);
            if let Some(part) = part {
                keep_share(ws, &id, Some(part), out);
            }
            ws.drafts.page_file.clear();
            ws.drafts.page_name.clear();
            ws.drafts.page_address.clear();
            ws.pages_ui.vms.clear();
            ws.pages_ui.networks.clear();
            let behind = ws.phone.then_some(id);
            back_to(ws, behind.as_deref());
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// "Rename" of the name sheet.
fn save_name(ws: &mut Ws, actor: &str, today: u32, out: &mut Vec<Effect>) {
    let Sheet::Pages(PageSheet::Rename { id }) = ws.sheet.clone() else { return };
    let typed = ws.drafts.page_name.clone();
    let c = PagesCtx { actor, today, limits: &ws.limits };
    let result = ws.workspace.rename_page(&c, &id, &typed);
    if done(ws, result, |notes| notes, out) {
        let behind = page_behind(ws);
        back_to(ws, behind.as_deref());
    }
}

/// "Save the address" of the address sheet.
fn save_address(ws: &mut Ws, actor: &str, today: u32, out: &mut Vec<Effect>) {
    let Sheet::Pages(PageSheet::Address { id }) = ws.sheet.clone() else { return };
    let typed = ws.drafts.page_address.clone();
    let c = PagesCtx { actor, today, limits: &ws.limits };
    let result = ws.workspace.set_page_address(&c, &id, &typed);
    if done(ws, result, |()| Vec::new(), out) {
        let behind = page_behind(ws);
        back_to(ws, behind.as_deref());
    }
}

/// "Use this link" of the link sheet: the link is read, the part that opens the page goes to the
/// key store, and the text is cleared whether the link was taken or refused.
fn save_link(ws: &mut Ws, actor: &str, today: u32, out: &mut Vec<Effect>) {
    let Sheet::Pages(PageSheet::Link { id }) = ws.sheet.clone() else { return };
    let typed = std::mem::take(&mut ws.drafts.page_link);
    let c = PagesCtx { actor, today, limits: &ws.limits };
    let result = ws.workspace.set_page_link(&c, &id, &typed);
    drop(typed);
    match result {
        Ok(part) => {
            ws.notice = None;
            out.push(Effect::Save);
            keep_share(ws, &id, Some(part), out);
            let behind = page_behind(ws);
            back_to(ws, behind.as_deref());
        }
        Err(words) => ws.notice = Some(words),
    }
}

#[cfg(test)]
#[path = "ws_pages_test.rs"]
mod ws_pages_test;
