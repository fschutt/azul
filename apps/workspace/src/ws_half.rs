//! Half done things in the window. Everything can be written down in any order: a thing that waits for another one is grey, says what it needs
//! ("Needs a domain"), and a press leads there and back again with the thing chosen. The Overview has the list of what is left to do.
//!
//! What a thing needs says [`azworkspace_core::half`], from the workspace, each time anew. Here are the words, the rows and the presses. Nothing
//! that costs money, changes a server or sends something is started here without a press.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Action, Id, MailDomain, Person, ServerRole},
    checks::{Fix, Level},
    half::{FirstTo, Need, Point, Press, SentFolder, Stand, Thing, What},
    installs::Program,
};

use crate::{
    ws::Ws,
    ws_actions::{Act, Effect},
    ws_deploy::{DeployAct, TakesFolder},
    ws_flow::Flow,
    ws_look::{self, button, dot, grey_dot, heading, muted, pressable},
    ws_mail::role_words,
    ws_nav::{Section, View},
    ws_rights,
    ws_servers::ServerTab,
    Manager,
};

/// What a press at a half done thing does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HalfAct {
    /// Goes to where the missing thing is added. The window comes back to where it was when it is there.
    Get { need: Need, whom: Vec<Thing> },
    Show(Thing),
    /// The domain for the address of a person.
    Choose { person: Id, domain: String },
    /// "Use for mail": the domain gets the records of the mail server, before anybody has an address there.
    MailAt(String),
    /// A folder that another program sent waits for a web server.
    KeepFolder(SentFolder),
    /// The form that puts the folder with this path online.
    PutOnline(String),
    /// The folder with this path is not put online.
    DropFolder(String),
    /// Back from the way to a missing thing, without it.
    Back,
}

/// The way to a missing thing, while the window is at the place where it is added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Errand {
    need: Need,
    whom: Vec<Thing>,
    back: (Section, usize),
}

/// What was added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Supply {
    Domain(String),
    /// The domain that the mail server is for was chosen.
    MailDomain,
    Server(Id),
}

impl Supply {
    /// Whether it is what `need` asks for.
    fn fits(&self, need: &Need) -> bool {
        match (self, need) {
            (Supply::Domain(_), Need::Domain | Need::ThisDomain(_)) | (Supply::MailDomain, Need::WhichDomain) | (Supply::Server(_), Need::MailServer | Need::WebServer) => true,
            (Supply::Domain(_), Need::WhichDomain | Need::MailServer | Need::WebServer)
            | (Supply::MailDomain, Need::Domain | Need::ThisDomain(_) | Need::MailServer | Need::WebServer)
            | (Supply::Server(_), Need::Domain | Need::ThisDomain(_) | Need::WhichDomain) => false,
        }
    }
}

// ---- the actions ----

pub(crate) fn reduce(ws: &mut Ws, act: HalfAct, out: &mut Vec<Effect>) {
    match act {
        HalfAct::Get { need, whom } => get(ws, need, whom, out),
        HalfAct::Show(thing) => show(ws, &thing),
        HalfAct::Choose { person, domain } => give_domain(ws, &person, &domain, out),
        HalfAct::MailAt(domain) => {
            if let Some(server) = ws.workspace.first_mail_server().map(|server| server.id.clone()) {
                mail_at(ws, &domain, &server, out);
                let _led = arrived(ws, &Supply::MailDomain, out); // drop: without an errand the page of the domain stays
            }
        }
        HalfAct::KeepFolder(folder) => {
            ws.open_section(Section::Overview);
            match ws.workspace.keep_sent(folder) {
                Ok(()) => out.push(Effect::Save),
                Err(words) => ws.notice = Some(words),
            }
        }
        HalfAct::PutOnline(path) => {
            if let Some(folder) = ws.workspace.take_sent(&path) {
                out.push(Effect::Save);
                let act = match folder.first {
                    FirstTo::Everybody => DeployAct::Folder(folder.path),
                    FirstTo::AFew => DeployAct::RollOutFolder(folder.path),
                };
                crate::ws_host_deploy::reduce(ws, act, out);
            }
        }
        HalfAct::DropFolder(path) => {
            if ws.workspace.take_sent(&path).is_some() {
                out.push(Effect::Save);
            }
        }
        HalfAct::Back => back(ws),
    }
}

/// `domain` gets the records of the mail server `server`.
fn mail_at(ws: &mut Ws, domain: &str, server: &str, out: &mut Vec<Effect>) {
    match ws.workspace.plan_mail_records(domain, server) {
        Ok(()) => out.push(Effect::Save),
        Err(words) => ws.notice = Some(words),
    }
}

/// Ends the way to a missing thing where it began.
pub(crate) fn back(ws: &mut Ws) {
    if let Some(errand) = ws.errand.take() {
        go(ws, errand.back);
    }
}

fn get(ws: &mut Ws, need: Need, whom: Vec<Thing>, out: &mut Vec<Effect>) {
    let back = (ws.section, ws.tab);
    match &need {
        Need::WhichDomain => match whom.first() {
            // each domain has "Use for mail"
            Some(Thing::Server(_)) => open_page(ws, Section::Domains, View::Domains),
            // the domains are there: they stand beside the address
            Some(thing @ (Thing::Address(_) | Thing::Domain(_) | Thing::Website(_))) => {
                show(ws, thing);
                return;
            }
            None => return,
        },
        Need::Domain => ws.open_section(Section::Domains),
        Need::ThisDomain(name) => {
            ws.open_section(Section::Domains);
            ws.drafts.domain.clone_from(name);
        }
        // the flow lies over the page, and gives it back
        Need::MailServer => crate::ws_vm_picker::open(ws, Some(ServerRole::Mail), out),
        Need::WebServer => crate::ws_vm_picker::open(ws, Some(ServerRole::Pages), out),
    }
    ws.errand = Some(Errand { need, whom, back });
}

/// Where the window went when something was added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Led {
    /// Back to the thing that needed it.
    Back,
    /// It was added for itself.
    Nowhere,
}

/// `what` was added. When the window was on the way to it, the thing that needed it gets it and is shown again. Every place that adds a domain
/// or a server calls this.
pub(crate) fn arrived(ws: &mut Ws, what: &Supply, out: &mut Vec<Effect>) -> Led {
    let Some(errand) = ws.errand.take_if(|errand| what.fits(&errand.need)) else { return Led::Nowhere };
    for thing in &errand.whom {
        match (what, thing) {
            // one that names another domain goes on waiting for that one
            (Supply::Domain(name), Thing::Address(person)) if is_without_domain(ws, person) => give_domain(ws, person, name, out),
            // whoever asks for a mail server at a domain wants mail there, with an address or before it
            (Supply::Server(server), Thing::Domain(name)) if errand.need == Need::MailServer => mail_at(ws, name, server, out),
            // the rest finds each other when it is saved
            (Supply::Domain(_) | Supply::MailDomain | Supply::Server(_), Thing::Address(_) | Thing::Domain(_) | Thing::Website(_) | Thing::Server(_)) => {}
        }
    }
    go(ws, errand.back);
    Led::Back
}

fn is_without_domain(ws: &Ws, person: &str) -> bool {
    ws.workspace.people.iter().filter(|one| one.id == person).filter_map(|one| one.mail.as_ref()).any(|mail| mail.domain == MailDomain::NotChosen)
}

fn give_domain(ws: &mut Ws, person: &str, domain: &str, out: &mut Vec<Effect>) {
    let Some(local) = ws.workspace.people.iter().find(|one| one.id == person).and_then(|one| one.mail.as_ref()).map(|mail| mail.local_part.clone()) else { return };
    match ws.workspace.give_mail(person, &local, domain, &ws.limits) {
        Ok(()) => out.push(Effect::Save),
        Err(words) => ws.notice = Some(words),
    }
}

fn go(ws: &mut Ws, (section, tab): (Section, usize)) {
    ws.open_section(section);
    ws.tab = tab;
}

/// Opens the page `view` of `section`.
pub(crate) fn open_page(ws: &mut Ws, section: Section, view: View) {
    ws.open_section(section);
    ws.tab = ws.views().iter().position(|one| *one == view).unwrap_or(0);
}

/// The page that shows `thing`.
fn show(ws: &mut Ws, thing: &Thing) {
    let (section, view) = place_of(thing);
    open_page(ws, section, view);
    match thing {
        Thing::Address(_) => {}
        Thing::Domain(name) => crate::ws_cloudflare::open(ws, Some(name.clone())),
        Thing::Server(id) => ws.show_server(id, ServerTab::State),
        Thing::Website(id) => ws.pages_ui.page = Some(id.clone()),
    }
}

const fn place_of(thing: &Thing) -> (Section, View) {
    match thing {
        Thing::Address(_) => (Section::Mail, View::Mailboxes),
        Thing::Domain(_) => (Section::Domains, View::Names),
        Thing::Server(_) => (Section::Servers, View::Servers),
        Thing::Website(_) => (Section::Pages, View::Pages),
    }
}

/// The page that lists the things of the kind of `thing`.
fn list_of(ws: &Ws, thing: &Thing) -> Act {
    let (section, view) = match thing {
        Thing::Domain(_) => (Section::Domains, View::Domains),
        Thing::Address(_) | Thing::Server(_) | Thing::Website(_) => place_of(thing),
    };
    page_act(ws, section, view)
}

/// The press that opens the page `view` of `section`.
pub(crate) fn page_act(ws: &Ws, section: Section, view: View) -> Act {
    Act::OpenView(section, ws.views_of(section).iter().position(|one| *one == view).unwrap_or(0))
}

/// What follows without a choice is done before the workspace is saved, whatever changed it. Only where the person may change all of it: what
/// the computer of a member writes by itself the others refuse.
pub(crate) fn settle(ws: &mut Ws) {
    let may = ws.actor_role().is_some_and(|role| role.allows(Action::ManageServers) && role.allows(Action::ManagePeople));
    if may {
        let _changed = ws.workspace.settle(&ws.limits); // drop: it is saved either way
    }
}

// ---- the words ----

fn name_of(ws: &Ws, thing: &Thing) -> String {
    match thing {
        Thing::Address(id) => ws.workspace.people.iter().find(|person| person.id == *id).map_or_else(String::new, |person| person.address().unwrap_or_else(|| person.name.clone())),
        Thing::Domain(name) => name.clone(),
        Thing::Server(id) => ws.workspace.server(id).map_or_else(String::new, |server| server.name.clone()),
        Thing::Website(id) => crate::ws_pages::page_name(&ws.workspace, id),
    }
}

/// The names of `things`, the first three and how many more.
fn names(ws: &Ws, things: &[&Thing]) -> String {
    const SHOWN: usize = 3;
    let shown: Vec<String> = things.iter().take(SHOWN).map(|thing| name_of(ws, thing)).collect();
    match things.len().saturating_sub(SHOWN) {
        0 => shown.join(", "),
        more => format!("{} +{more}", shown.join(", ")),
    }
}

/// "Needs a domain"
fn needs(need: &Need) -> String {
    match need {
        Need::Domain => t("azworkspace-half-needs-domain"),
        Need::ThisDomain(name) => t_args("azworkspace-half-needs-this-domain", &[("name", Arg::from(name.as_str()))]),
        Need::WhichDomain => t("azworkspace-half-which-domain"),
        Need::MailServer => t("azworkspace-half-needs-mail-server"),
        Need::WebServer => t("azworkspace-half-needs-web-server"),
    }
}

/// The key of the button that makes `press`.
const fn label(press: &Press) -> &'static str {
    match press {
        Press::GiveKey(_) => "azworkspace-half-do-key",
        Press::ConfirmServer(_) => "azworkspace-server-confirm",
        Press::SetUpMail(_) => "azworkspace-half-do-mail",
        Press::PutProgram(_, Program::Azproxy) => "azworkspace-half-do-web",
        Press::PutProgram(_, Program::Azci) => "azworkspace-half-do-runner",
        Press::AddRecords(_) => "azworkspace-fix-add-lines",
        Press::MoveMail(_) => "azworkspace-mailmove-go",
        Press::MakeMailbox(_) => "azworkspace-mailbox-make",
        Press::SetAddress(_) => "azworkspace-half-do-address",
        Press::PickServer(_) => "azworkspace-half-do-server",
        Press::Publish(_) => "azworkspace-guide-website",
        Press::SetLink(_) => "azworkspace-half-do-link",
    }
}

fn act_of(press: &Press) -> Act {
    match press {
        Press::GiveKey(id) => Act::ServerFix(id.clone(), Fix::AddKey),
        // it reads the key of the server and asks
        Press::ConfirmServer(id) => Act::CheckServer(id.clone()),
        Press::SetUpMail(id) => Act::ServerFix(id.clone(), Fix::InstallAgain),
        Press::PutProgram(id, program) => Act::Programs(crate::ws_programs::ProgramsAct::Install { server: id.clone(), program: *program }),
        Press::MakeMailbox(id) => Act::MakeMailbox(id.clone()),
        // done on the page of the thing
        Press::AddRecords(_) | Press::MoveMail(_) | Press::SetAddress(_) | Press::PickServer(_) | Press::Publish(_) | Press::SetLink(_) => Act::Half(HalfAct::Show(press.thing())),
    }
}

// ---- in the lists ----

/// The mark of a thing in its list: grey as long as it waits or nothing is known, amber when a press is left, red when one failed.
pub(crate) fn mark(stand: &Stand) -> Dom {
    match stand {
        Stand::Needs(_) | Stand::Behind(_) | Stand::Settling | Stand::Unused => grey_dot(),
        Stand::Asks(_) => dot(Level::Warn),
        Stand::Failed(_) => dot(Level::Fail),
        Stand::Ready => dot(Level::Ok),
    }
}

/// How faint the name of a thing is in its list.
pub(crate) const fn shade(stand: &Stand) -> &'static str {
    if stand.waits() { "opacity: 0.6;" } else { "" }
}

/// Words that lead somewhere.
fn link(ws: &Ws, app: &RefAny, words: &str, id: &str, act: Act) -> Dom {
    if ws_rights::refused(ws, &act).is_some() {
        return muted(words).with_id(id);
    }
    let row = pieces::flex_row(
        "gap: 2px; align-items: center; min-height: 28px; font-size: 13px; color: system:accent; cursor: pointer; align-self: flex-start;",
        vec![pieces::block("min-width: 0px;", pieces::text(words)), Dom::create_icon(AzString::from("chevron_right")).with_css("font-size: 18px; width: 18px; flex-shrink: 0;")],
    );
    pressable(app, row, words, act).with_id(id)
}

/// What `thing` waits for, with the way there ("Needs a domain"). `None`: it waits for nothing.
pub(crate) fn way(ws: &Ws, app: &RefAny, thing: &Thing, id: &str) -> Option<Dom> {
    let last = ws.workspace.last_of(thing);
    let (words, act) = match ws.workspace.stand(&last)? {
        Stand::Needs(need) => (needs(&need), Act::Half(HalfAct::Get { need, whom: vec![thing.clone()] })),
        Stand::Behind(_) | Stand::Asks(_) | Stand::Failed(_) | Stand::Settling | Stand::Unused | Stand::Ready => {
            if last == *thing {
                return None;
            }
            (t_args("azworkspace-half-waits", &[("name", Arg::from(name_of(ws, &last)))]), Act::Half(HalfAct::Show(last)))
        }
    };
    Some(link(ws, app, &words, id, act))
}

/// The one press that `thing` asks for, as a button.
pub(crate) fn press_button(app: &RefAny, stand: &Stand, id: &str) -> Option<Dom> {
    match stand {
        Stand::Asks(press) | Stand::Failed(press) => Some(button(app, label(press), id, act_of(press))),
        Stand::Needs(_) | Stand::Behind(_) | Stand::Settling | Stand::Unused | Stand::Ready => None,
    }
}

/// The address of `person` in the list of the mailboxes. `None`: he has none.
pub(crate) fn address_row(ws: &Ws, app: &RefAny, person: &Person) -> Option<Dom> {
    use azworkspace_core::admin_model::Mailbox;
    let mail = person.mail.as_ref()?;
    let thing = Thing::Address(person.id.clone());
    let stand = ws.workspace.stand(&thing)?;
    let id = format!("workspace-person-{}", person.id);
    let address = mail.address().unwrap_or_else(|| mail.local_part.clone());
    let mut words = vec![pieces::block("font-weight: bold; font-size: 13px;", pieces::text(person.name.as_str())), muted(&format!("{address} - {}", t(role_words(person.role))))];
    if let Mailbox::Failed(why) = &mail.mailbox {
        words.push(ws_look::plain(&ws_look::say(why)));
    }
    let below = match &stand {
        Stand::Needs(Need::WhichDomain) => Some(domains(ws, app, &person.id, &id)),
        Stand::Needs(_) | Stand::Behind(_) => way(ws, app, &thing, &format!("{id}-needs")),
        Stand::Asks(_) | Stand::Failed(_) | Stand::Settling | Stand::Unused | Stand::Ready => None,
    };
    let end = if stand == Stand::Ready {
        let act = Act::Password(crate::ws_password::PasswordAct::Ask(address));
        Some(button(app, "azworkspace-mailbox-new-password", &format!("{id}-password"), act))
    } else {
        press_button(app, &stand, &format!("{id}-make"))
    };
    let column = pieces::column(&format!("gap: 2px; min-width: 0px; {}", shade(&stand)), words);
    let mut row = vec![mark(&stand), pieces::column("flex: 1 1 0px; min-width: 0px; gap: 2px;", [column].into_iter().chain(below).collect())];
    row.extend(end);
    Some(pieces::flex_row("gap: 10px; padding: 8px 10px; border: 1px solid system:separator; border-radius: 6px; min-width: 0px;", row).with_id(id.as_str()))
}

/// The domains to choose one from, for the address of `person`.
fn domains(ws: &Ws, app: &RefAny, person: &str, id: &str) -> Dom {
    let choose = |domain: &str| Act::Half(HalfAct::Choose { person: person.to_string(), domain: domain.to_string() });
    let chips = ws.workspace.domains.iter().enumerate().map(|(at, domain)| crate::ws_groups_ui::chip(app, &domain.name, &format!("{id}-domain-{at}"), choose(&domain.name), false));
    let words = muted(&t("azworkspace-half-which-domain"));
    pieces::flex_row("gap: 8px; flex-wrap: wrap; align-items: center;", [words].into_iter().chain(chips).collect())
}

/// Above the page to which a press at a half done thing led: for whom, and the way back. A flow has its own.
pub(crate) fn strip(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let errand = ws.errand.as_ref().filter(|_| ws.flows.shown().is_none())?;
    let words = t_args("azworkspace-half-for", &[("name", Arg::from(names(ws, &errand.whom.iter().collect::<Vec<_>>())))]);
    let row = vec![
        pieces::block("flex: 1 1 0px; min-width: 0px; font-size: 13px;", pieces::text(words)),
        button(app, "azworkspace-flow-back", "workspace-errand-back", Act::Half(HalfAct::Back)),
    ];
    Some(pieces::flex_row("gap: 10px; align-items: center; padding: 8px 16px; flex-shrink: 0; border-bottom: 1px solid system:separator;", row).with_id("workspace-errand"))
}

// ---- on the Overview ----

/// One row of the list: a press, or several of one kind at different things.
struct Open {
    icon: &'static str,
    title: String,
    about: String,
    act: Act,
    /// The end of its id.
    id: String,
    /// What takes the thing away, for one that nothing else shows.
    away: Option<Act>,
}

/// Whether the first setup of the mail has `thing`: its card says what comes next.
fn is_of_the_setup(ws: &Ws, thing: &Thing) -> bool {
    let setup = &ws.workspace.onboarding;
    if setup.resume_page().is_none() {
        return false;
    }
    match thing {
        Thing::Domain(name) => *name == setup.domain,
        Thing::Server(id) => setup.server.as_ref() == Some(id),
        Thing::Address(id) => ws.workspace.people.iter().filter(|person| person.id == *id).filter_map(|person| person.mail.as_ref()).any(|mail| mail.is_at(&setup.domain) && mail.local_part == setup.first_address),
        Thing::Website(_) => false,
    }
}

/// What the list shows: each thing once. What failed stands among the things that need a look, with its reason.
fn points(ws: &Ws) -> Vec<Point> {
    let mut points = ws.workspace.open_points();
    points.retain(|point| match &point.what {
        What::Again(_) => false,
        // where mailboxes are, a missing record is a fault and no step of the setup: `ws_lines` says it
        What::Do(Press::AddRecords(name)) => !ws.workspace.has_mailboxes_at(name),
        // the card of the flow goes on with it
        What::Get(Need::MailServer | Need::WebServer) => !ws.flows.is_begun(Flow::Server),
        What::Get(_) | What::Do(_) => true,
    });
    points.retain(|point| !point.whom.iter().all(|thing| is_of_the_setup(ws, thing)));
    points
}

const fn icon(what: &What) -> &'static str {
    match what {
        What::Get(Need::Domain | Need::ThisDomain(_) | Need::WhichDomain) => "language",
        What::Get(Need::MailServer | Need::WebServer) => "dns",
        What::Do(press) | What::Again(press) => match press {
            Press::GiveKey(_) => "vpn_key",
            Press::ConfirmServer(_) | Press::PickServer(_) => "dns",
            Press::SetUpMail(_) | Press::MakeMailbox(_) | Press::MoveMail(_) => "mail",
            Press::PutProgram(_, Program::Azci) => "play_circle",
            Press::AddRecords(_) | Press::SetAddress(_) => "language",
            Press::PutProgram(_, Program::Azproxy) | Press::Publish(_) => "public",
            Press::SetLink(_) => "link",
        },
    }
}

/// The row of `same`, points of one kind.
fn open_row(ws: &Ws, same: &[Point]) -> Option<Open> {
    let first = same.first()?;
    let (title, own, act) = match &first.what {
        What::Get(need) => {
            let title = match need {
                Need::Domain => t("azworkspace-guide-domain"),
                Need::ThisDomain(name) if same.len() == 1 => t_args("azworkspace-half-get-this-domain", &[("name", Arg::from(name.as_str()))]),
                Need::ThisDomain(_) => t("azworkspace-guide-domain"),
                Need::WhichDomain => t("azworkspace-half-which-domain"),
                Need::MailServer => t("azworkspace-half-get-mail-server"),
                Need::WebServer => t("azworkspace-pages-vm-add"),
            };
            (title, None, Act::Half(HalfAct::Get { need: need.clone(), whom: first.whom.clone() }))
        }
        What::Do(press) | What::Again(press) => {
            let act = if same.len() == 1 { act_of(press) } else { list_of(ws, &press.thing()) };
            (t(label(press)), Some(press.thing()), act)
        }
    };
    let about = match own {
        // several of one kind: what waits behind each says its own row in its list
        Some(_) if same.len() > 1 => {
            let things: Vec<Thing> = same.iter().filter_map(|point| own_of(&point.what)).collect();
            names(ws, &things.iter().collect::<Vec<_>>())
        }
        Some(own) => {
            let behind: Vec<&Thing> = first.whom.iter().filter(|thing| **thing != own).collect();
            let name = name_of(ws, &own);
            if behind.is_empty() { name } else { format!("{name} · {}", t_args("azworkspace-half-for", &[("name", Arg::from(names(ws, &behind)))])) }
        }
        None => t_args("azworkspace-half-for", &[("name", Arg::from(names(ws, &same.iter().flat_map(|point| &point.whom).collect::<Vec<_>>())))]),
    };
    Some(Open { icon: icon(&first.what), title, about, act, id: first.what.place().to_string(), away: None })
}

/// The row of a folder that another program sent: it needs a web server, waits for one that is being set up, or can go online.
fn folder_row(ws: &Ws, at: usize, folder: &SentFolder) -> Open {
    let name = std::path::Path::new(&folder.path).file_name().map_or_else(|| folder.path.clone(), |name| name.to_string_lossy().into_owned());
    let server = ws.workspace.servers.iter().find(|server| server.roles.contains(&ServerRole::Pages));
    let (about, act) = match (crate::ws_host_deploy::takes_folder(ws), server) {
        (TakesFolder::Yes | TakesFolder::NotAllowed, _) => (folder.path.clone(), HalfAct::PutOnline(folder.path.clone())),
        (TakesFolder::NoWebServer, Some(server)) => (t_args("azworkspace-half-waits", &[("name", Arg::from(server.name.as_str()))]), HalfAct::Show(Thing::Server(server.id.clone()))),
        (TakesFolder::NoWebServer, None) => (needs(&Need::WebServer), HalfAct::Get { need: Need::WebServer, whom: Vec::new() }),
    };
    Open {
        icon: "drive_folder_upload",
        title: t_args("azworkspace-half-put-online", &[("name", Arg::from(name))]),
        about,
        act: Act::Half(act),
        id: format!("folder-{at}"),
        away: Some(Act::Half(HalfAct::DropFolder(folder.path.clone()))),
    }
}

fn own_of(what: &What) -> Option<Thing> {
    match what {
        What::Get(_) => None,
        What::Do(press) | What::Again(press) => Some(press.thing()),
    }
}

fn open(ws: &Ws) -> Vec<Open> {
    let points = points(ws);
    let kinds = points.chunk_by(|a, b| a.what.place() == b.what.place());
    let folders = ws.workspace.sent.iter().enumerate().map(|(at, folder)| folder_row(ws, at, folder));
    // what this person may not do is not offered
    kinds.filter_map(|same| open_row(ws, same)).chain(folders).filter(|row| ws_rights::refused(ws, &row.act).is_none()).collect()
}

/// What is left to do, each thing once, in the order in which one sets things up. `None`: nothing is open.
pub(crate) fn on_overview(m: &Manager, app: &RefAny) -> Option<Dom> {
    let rows = open(&m.ws);
    if rows.is_empty() {
        return None;
    }
    let rows = rows.into_iter().enumerate().map(|(at, row)| draw(app, at, row)).collect();
    let list = pieces::column("flex-shrink: 0; border: 1px solid system:separator; border-radius: 8px; overflow: hidden;", rows);
    Some(pieces::column("gap: 8px; flex-shrink: 0;", vec![heading(&t("azworkspace-half-title")), list]).with_id("workspace-next"))
}

fn draw(app: &RefAny, at: usize, row: Open) -> Dom {
    let glyph = |name: &str, size: u32, opacity: &str| Dom::create_icon(AzString::from(name)).with_css(format!("font-size: {size}px; width: {size}px; flex-shrink: 0; opacity: {opacity};"));
    let words = vec![pieces::block("font-size: 14px; font-weight: bold;", pieces::text(row.title.as_str())), muted(&row.about)];
    let line = if at > 0 { "border-top: 1px solid system:separator;" } else { "" };
    let inside = pieces::flex_row(
        &format!("gap: 12px; align-items: center; padding: 10px 14px; min-height: 52px; box-sizing: border-box; cursor: pointer; {line}"),
        vec![glyph(row.icon, 22, "0.85"), pieces::column("flex: 1 1 0px; min-width: 0px; gap: 2px;", words), glyph("chevron_right", 20, "0.5")],
    );
    let id = format!("workspace-next-{}", row.id);
    let press = pressable(app, inside, &format!("{}: {}", row.title, row.about), row.act).with_id(id.as_str());
    match row.away {
        None => press,
        // beside the press and not in it: a press in a press would do both
        Some(act) => pieces::flex_row(
            "gap: 8px; align-items: center; padding-right: 14px;",
            vec![pieces::block("flex: 1 1 0px; min-width: 0px;", press), button(app, "azworkspace-half-drop-folder", &format!("{id}-drop"), act)],
        ),
    }
}

/// Whether what `step` offers was begun, so that the list says how it goes on.
pub(crate) fn has_begun(ws: &Ws, step: crate::ws_guide::Step) -> bool {
    use crate::ws_guide::Step;
    let open = || ws.workspace.open_points().into_iter().map(|point| point.what);
    match step {
        Step::Domain => open().any(|what| matches!(what, What::Get(Need::Domain | Need::ThisDomain(_)))),
        Step::Server => open().any(|what| matches!(what, What::Get(Need::MailServer | Need::WebServer))),
        Step::Email => ws.workspace.people.iter().any(|person| person.mail.is_some()) || ws.workspace.first_mail_server().is_some(),
        Step::Website => !ws.workspace.sent.is_empty(),
        Step::Files | Step::People | Step::Join | Step::Ci | Step::Database => false,
    }
}

#[cfg(test)]
#[path = "ws_half_test.rs"]
mod ws_half_test;
