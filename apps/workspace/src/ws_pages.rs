//! The pages: what the screen holds of them while it runs, and what its buttons do.
//!
//! The model is the core crate's (`pages`, `page_link`): this file only decides who acts, what is
//! open and what a form holds, and it calls the model's commands. A refusal of the model is words;
//! they go to the notice and the sheet shows them. A command that worked asks for a save. The
//! person who acts is the one the facts name.
//!
//! A share link is read at once. What the workspace keeps of it is the part that does not open the
//! page. The part that does goes to the key store in a job of its own ([`Out::KeepShare`]), and the
//! text the person typed is cleared whether the link was taken or refused.
//!
//! The form that adds a page is atomic: it is tried on a copy of the workspace, and the workspace
//! changes only when every step worked.
//!
//! The screen reaches nothing but what [`Facts`] and the model give it (`screen`); what lies outside it is a [`Cmd`].

use std::{fmt, path::Path};

use azworkspace_core::{
    admin_model::{Id, ServerRole, Workspace},
    checks::Level,
    dns_records::zone_text,
    networks::NetworkKind,
    page_link::SharePart,
    pages::{PageMode, PagesCtx},
    words::{Outcome, Words},
};

use crate::{
    screen::{self, done, Facts},
    ws_lines::{Line, Place},
};

/// What lies over the page in the Pages section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PageSheet {
    /// One page (a phone shows it as a sheet, a desktop beside the list).
    Page { id: String },
    /// The form that adds a page.
    Add,
    /// The same for the folder of a website: its first version is deployed next. `address`: the one the folder names already.
    AddFor { folder: String, address: Option<String> },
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
    RollBack(String),
    SetLive { page: String, label: String },
    /// Copies the DNS lines of a Proxy page.
    CopyLines(String),
    RemovePage(String),
}

/// The texts of the pages that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageField {
    /// The file of a page being added (a name in the synced folder).
    File,
    /// The name of a page being added or renamed.
    Name,
    /// The address of a Proxy page.
    Address,
    /// A share link being pasted. It is read at once and never kept as text.
    Link,
}

/// What the forms of the pages hold.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct PagesDrafts {
    pub(crate) file: String,
    pub(crate) name: String,
    pub(crate) address: String,
    /// A pasted share link: cleared as soon as the link is read, or refused.
    pub(crate) link: String,
}

impl PagesDrafts {
    pub(crate) fn get(&self, field: PageField) -> &str {
        match field {
            PageField::File => &self.file,
            PageField::Name => &self.name,
            PageField::Address => &self.address,
            PageField::Link => &self.link,
        }
    }

    pub(crate) fn set(&mut self, field: PageField, text: &str) {
        match field {
            PageField::File => self.file = text.to_string(),
            PageField::Name => self.name = text.to_string(),
            PageField::Address => self.address = text.to_string(),
            PageField::Link => self.link = text.to_string(),
        }
    }

    /// Every text of the forms is empty again.
    fn clear(&mut self) {
        self.file.clear();
        self.name.clear();
        self.address.clear();
        self.link.clear();
    }
}

/// A link that was pasted opens the page for whoever has it: it never prints.
impl fmt::Debug for PagesDrafts {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let link = if self.link.is_empty() { "" } else { "***" };
        out.debug_struct("PagesDrafts").field("file", &self.file).field("name", &self.name).field("address", &self.address).field("link", &link).finish()
    }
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
    /// The texts of the forms.
    pub(crate) drafts: PagesDrafts,
}

impl Default for PagesUi {
    fn default() -> PagesUi {
        PagesUi { page: None, mode: PageMode::OFFERED[0], vms: Vec::new(), networks: Vec::new(), drafts: PagesDrafts::default() }
    }
}

/// What only this screen asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    /// The key store keeps the part of the share link of this page that opens it (`Some`), or forgets what it kept (`None`).
    KeepShare { page: String, part: Option<SharePart> },
    /// The form of a server is opened, for a server with this role.
    AddServer(ServerRole),
    /// The server (its id) is shown where the servers are looked after.
    OpenServer(String),
    /// The page is there: its first version comes from this folder.
    Deploy { page: String, folder: String },
}

/// What the pages ask of their host.
pub(crate) type Cmd = screen::Cmd<PageSheet, Out>;

/// The page the screen shows: the one chosen if it is still a page, else the first.
pub(crate) fn open_page(st: &PagesUi, model: &Workspace) -> Option<String> {
    st.page.clone().filter(|id| model.page(id).is_some()).or_else(|| model.pages.list.first().map(|p| p.id.clone()))
}

/// The page a sheet was opened from: only a phone's sheet of a page leads on to other sheets, and
/// the sheet that is done goes back to it.
pub(crate) fn page_behind(f: &Facts<'_>, st: &PagesUi, model: &Workspace) -> Option<String> {
    if f.phone && f.shown { open_page(st, model) } else { None }
}

/// The name of a page, or what stands for one that is gone.
pub(crate) fn page_name(model: &Workspace, id: &str) -> String {
    model.page(id).map_or_else(|| id.to_string(), |p| p.name.clone())
}

/// Where the screen goes after a sheet is done: a phone back to the page, a desktop to the list.
fn back_to(f: &Facts<'_>, page: Option<&str>, cmds: &mut Vec<Cmd>) {
    match (f.phone, page) {
        (true, Some(page)) => cmds.push(Cmd::Open(PageSheet::Page { id: page.to_string() })),
        _ => cmds.push(Cmd::Close),
    }
}

/// Opens a sheet with its form empty (or with what the sheet is about).
fn open_sheet(st: &mut PagesUi, model: &Workspace, sheet: PageSheet, cmds: &mut Vec<Cmd>) {
    st.drafts.clear();
    cmds.push(Cmd::Unfocus);
    match &sheet {
        PageSheet::AddFor { folder, address } => {
            let name = Path::new(folder).file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            st.mode = PageMode::Proxy;
            st.vms.clear();
            st.networks = model.networks_of_kind(NetworkKind::Pages).iter().find(|network| !network.members.is_empty()).map(|network| network.id.clone()).into_iter().collect();
            st.drafts.file = free_file(model, &name);
            st.drafts.name = name;
            st.drafts.address = address.clone().unwrap_or_default();
        }
        PageSheet::Add => {
            st.mode = PageMode::OFFERED[0];
            st.vms.clear();
            st.networks.clear();
        }
        PageSheet::Rename { id } => st.drafts.name = page_name(model, id),
        PageSheet::Address { id } => st.drafts.address = model.page(id).map(|p| p.address.clone()).unwrap_or_default(),
        _ => {}
    }
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Open(sheet));
}

/// The name of the file of a page that is made from the folder `name`: no other page has it.
fn free_file(model: &Workspace, name: &str) -> String {
    let stem: String = name.chars().filter(|c| !matches!(c, '/' | '\\') && !c.is_control()).collect();
    let stem = stem.trim().trim_start_matches('.');
    let stem = if stem.is_empty() { "site" } else { stem };
    let taken = |file: &String| model.pages.list.iter().any(|page| page.file.to_lowercase() == file.to_lowercase());
    // one of the names is free: there are more of them than pages
    std::iter::once(format!("{stem}.sdt")).chain((2..=model.pages.list.len() + 2).map(|n| format!("{stem}-{n}.sdt"))).find(|file| !taken(file)).unwrap_or_else(|| format!("{stem}.sdt"))
}

/// The model's words for a refusal, or its first note.
fn first(notes: Vec<Words>) -> Option<Words> {
    notes.into_iter().next()
}

/// Asks the key store to keep the part of a share link that opens the page (`Some`), or to forget
/// what it kept (`None`).
fn keep_share(page: &str, part: Option<SharePart>, cmds: &mut Vec<Cmd>) {
    cmds.push(Cmd::Out(Out::KeepShare { page: page.to_string(), part }));
}

/// Who acts, and the caps that hold.
fn ctx<'a>(f: &Facts<'a>) -> PagesCtx<'a> {
    PagesCtx { actor: f.actor, today: f.today, limits: f.limits }
}

/// The lines of the pages that need a look: a page that does not answer, a certificate that ends,
/// a page that waits for something. A paused page is paused on purpose and says nothing here.
pub(crate) fn lines(model: &Workspace, today: u32) -> Vec<Line> {
    model
        .page_rows(today)
        .into_iter()
        .filter(|row| row.level != Level::Ok)
        .map(|row| Line { id: format!("page:{}", row.id), level: row.level, source: row.name, words: row.state, fix: None, place: Place::Page(row.id) })
        .collect()
}

/// What the buttons of the Pages section do. `sheet` is the sheet of the pages that lies open, if one does.
pub(crate) fn update(st: &mut PagesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&PageSheet>, msg: PagesAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match msg {
        PagesAct::OpenPage(id) => {
            st.page = Some(id.clone());
            if f.phone {
                cmds.push(Cmd::Open(PageSheet::Page { id }));
            }
        }
        PagesAct::Sheet(sheet) => open_sheet(st, model, sheet, &mut cmds),
        PagesAct::Back(page) => {
            st.drafts.link.clear();
            back_to(f, page.as_deref(), &mut cmds);
        }
        PagesAct::AddVm => {
            if !f.may_manage_servers(model) {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
                return cmds;
            }
            if model.servers.len() >= f.limits.servers {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-limit-servers").arg("max", f.limits.servers))));
                return cmds;
            }
            cmds.push(Cmd::Out(Out::AddServer(ServerRole::Pages)));
        }
        PagesAct::OpenVm(id) => cmds.push(Cmd::Out(Out::OpenServer(id))),
        PagesAct::DraftMode(mode) => st.mode = mode,
        PagesAct::DraftVm(id) => {
            if let Some(at) = st.vms.iter().position(|v| *v == id) {
                st.vms.remove(at);
            } else {
                st.vms.push(id);
            }
        }
        PagesAct::DraftNetwork(id) => {
            if let Some(at) = st.networks.iter().position(|n| *n == id) {
                st.networks.remove(at);
            } else {
                st.networks.push(id);
            }
        }
        PagesAct::SavePage => save_page(st, model, f, sheet, &mut cmds),
        PagesAct::Enter => match sheet {
            Some(PageSheet::Add | PageSheet::AddFor { .. }) => save_page(st, model, f, sheet, &mut cmds),
            Some(PageSheet::Rename { .. }) => save_name(st, model, f, sheet, &mut cmds),
            Some(PageSheet::Address { .. }) => save_address(st, model, f, sheet, &mut cmds),
            Some(PageSheet::Link { .. }) => save_link(st, model, f, sheet, &mut cmds),
            _ => {}
        },
        PagesAct::Mode { page, mode } => {
            let result = model.set_page_mode(&ctx(f), &page, mode);
            // a Proxy page has no share link: what the key store kept of it goes
            if done(result, |notes| notes, &mut cmds) && mode == PageMode::Proxy {
                keep_share(&page, None, &mut cmds);
            }
        }
        PagesAct::Vm { page, vm, on } => {
            let result = model.set_page_vm(&ctx(f), &page, &vm, on);
            done(result, |()| Vec::new(), &mut cmds);
        }
        PagesAct::SaveName => save_name(st, model, f, sheet, &mut cmds),
        PagesAct::SaveAddress => save_address(st, model, f, sheet, &mut cmds),
        PagesAct::SaveLink => save_link(st, model, f, sheet, &mut cmds),
        PagesAct::ClearLink(page) => {
            let result = model.clear_page_link(&ctx(f), &page);
            if done(result, |()| Vec::new(), &mut cmds) {
                keep_share(&page, None, &mut cmds);
            }
        }
        PagesAct::RollBack(page) => {
            let result = model.roll_back_page(&ctx(f), &page);
            done(result, |_| Vec::new(), &mut cmds);
        }
        PagesAct::SetLive { page, label } => {
            let result = model.set_page_live(&ctx(f), &page, &label);
            done(result, |()| Vec::new(), &mut cmds);
        }
        PagesAct::CopyLines(page) => match model.page_wanted(&page) {
            Ok(wanted) => cmds.push(Cmd::Copy(zone_text(&wanted.records))),
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
        PagesAct::RemovePage(page) => {
            let result = model.remove_page(&ctx(f), &page);
            if done(result, |()| Vec::new(), &mut cmds) {
                keep_share(&page, None, &mut cmds);
                cmds.push(Cmd::Close);
            }
        }
    }
    cmds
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
fn save_page(st: &mut PagesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&PageSheet>, cmds: &mut Vec<Cmd>) {
    let folder = match sheet {
        Some(PageSheet::Add) => None,
        Some(PageSheet::AddFor { folder, .. }) => Some(folder.clone()),
        Some(PageSheet::Page { .. } | PageSheet::Rename { .. } | PageSheet::Address { .. } | PageSheet::Link { .. } | PageSheet::Versions { .. } | PageSheet::Remove { .. }) | None => return,
    };
    let (file, name, address, link) = (st.drafts.file.clone(), st.drafts.name.clone(), st.drafts.address.clone(), st.drafts.link.clone());
    // its first version is deployed next, and that needs the address
    if folder.is_some() && address.trim().is_empty() {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-address-empty"))));
        return;
    }
    // the typed link is not kept as text, whatever comes of it
    st.drafts.link.clear();
    let mut trial = model.clone();
    let c = ctx(f);
    // one network: the page is put in it without a question; from the second on the form asked
    let pages_networks: Vec<Id> = model.networks_of_kind(NetworkKind::Pages).iter().map(|n| n.id.clone()).collect();
    let networks: Vec<Id> = if pages_networks.len() == 1 { pages_networks } else { st.networks.clone() };
    let tried = try_add(&mut trial, &c, (&file, &name, &address, &link), st.mode, (&st.vms, &networks));
    match tried {
        Ok((id, notes, part)) => {
            *model = trial;
            st.page = Some(id.clone());
            cmds.push(Cmd::Notice(first(notes)));
            cmds.push(Cmd::Save);
            if let Some(part) = part {
                keep_share(&id, Some(part), cmds);
            }
            st.drafts.file.clear();
            st.drafts.name.clear();
            st.drafts.address.clear();
            st.vms.clear();
            st.networks.clear();
            match folder {
                Some(folder) => cmds.push(Cmd::Out(Out::Deploy { page: id, folder })),
                None => {
                    let behind = f.phone.then_some(id);
                    back_to(f, behind.as_deref(), cmds);
                }
            }
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

/// "Rename" of the name sheet.
fn save_name(st: &mut PagesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&PageSheet>, cmds: &mut Vec<Cmd>) {
    let Some(PageSheet::Rename { id }) = sheet else { return };
    let typed = st.drafts.name.clone();
    let result = model.rename_page(&ctx(f), id, &typed);
    if done(result, |notes| notes, cmds) {
        let behind = page_behind(f, st, model);
        back_to(f, behind.as_deref(), cmds);
    }
}

/// "Save the address" of the address sheet.
fn save_address(st: &mut PagesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&PageSheet>, cmds: &mut Vec<Cmd>) {
    let Some(PageSheet::Address { id }) = sheet else { return };
    let typed = st.drafts.address.clone();
    let commands: Vec<String> = model.plan_page_sites(&ctx(f), id).map(|sites| sites.iter().map(|site| site.remove_command()).collect()).unwrap_or_default();
    let before = model.page(id).filter(|page| page.reports.iter().any(|report| report.live.is_some())).map(|page| page.address.clone()).unwrap_or_default();
    let result = model.set_page_address(&ctx(f), id, &typed);
    let now = model.page(id).map(|page| page.address.clone()).unwrap_or_default();
    // the servers go by the address: what they have under the old one stays until it is taken away there
    let old = (!before.is_empty() && !before.eq_ignore_ascii_case(&now)).then(|| Words::new("azworkspace-pages-address-old").arg("host", &before).arg("command", commands.join("; ")));
    if done(result, |()| old.into_iter().collect(), cmds) {
        let behind = page_behind(f, st, model);
        back_to(f, behind.as_deref(), cmds);
    }
}

/// "Use this link" of the link sheet: the link is read, the part that opens the page goes to the
/// key store, and the text is cleared whether the link was taken or refused.
fn save_link(st: &mut PagesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&PageSheet>, cmds: &mut Vec<Cmd>) {
    let Some(PageSheet::Link { id }) = sheet else { return };
    let typed = std::mem::take(&mut st.drafts.link);
    let result = model.set_page_link(&ctx(f), id, &typed);
    drop(typed);
    match result {
        Ok(part) => {
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Save);
            keep_share(id, Some(part), cmds);
            let behind = page_behind(f, st, model);
            back_to(f, behind.as_deref(), cmds);
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

#[cfg(test)]
#[path = "ws_pages_test.rs"]
mod ws_pages_test;
