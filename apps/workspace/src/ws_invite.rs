//! How a person comes into the workspace, in two flows.
//!
//! **Add person** (who invites): a name; where the workspace is kept, when it is not shared yet; the invitation, to copy, to hand on or to scan. It says
//! "waiting" until the person is there. No domain, no mail address and no key is asked for.
//!
//! **Join team** (who was invited): the link, pasted or opened; who invites, into which workspace, under which name, and where it is kept; then the yes.
//! Nothing of the invitation is done before that yes, and nothing of it is touched: the folder that it names can be anybody's.
//!
//! An invitation is a secret for as long as it works. It is made for the open page and is kept in no file and no log (a link that starts the app a second
//! time goes to the running program through a file in the app's own folder, which goes when it is read). It works once, ends after seven days, and can be
//! taken back. Whoever comes with it is a member: more than that needs a press of an administrator ([`crate::ws_team::apply`]).

use std::time::{Duration, Instant};

use azlin_foreign_folder::place::is_on_another_computer;
use azlin_space_kit::Service;
use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
    qr::QrCode,
    ui::qr_dom,
};
use azworkspace_core::{
    admin_model::{Id, Role},
    checks::Level,
    invitation::{Invitation, Lasts, Meeting},
    secret_stores::Zeroizing,
    team,
    team_file::Place,
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::{Act, Effect},
    ws_flow::{self, Flow, FlowPage, Main, Press},
    ws_groups::person_name,
    ws_look::{button, code_block, controls, dot, field, heading, muted, plain, primary, say},
    ws_team::{self, TeamAct},
    ws_team_work::{ForWhom, Made},
};

/// Where somebody who was invited gets the app.
const APP_PAGE: &str = "https://azlin.io/apps/workspace";

/// The open page of "Add person".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum InviteStep {
    #[default]
    Who,
    /// Where the workspace is kept. Only as long as it is not shared.
    Place,
    Code,
}

/// Whether the page of the invitation still has to ask for one: another look at the list ran when it opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CodeWish {
    #[default]
    Asked,
    StillToAsk,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct InviteUi {
    pub(crate) step: InviteStep,
    /// Who is invited, once the list has the person.
    pub(crate) person: Option<Id>,
    wish: CodeWish,
    problem: Option<Words>,
}

/// The open page of "Join team".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum JoinStep {
    #[default]
    Paste,
    /// What the invitation says, before the yes.
    Look,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct JoinUi {
    pub(crate) step: JoinStep,
    pub(crate) found: Option<Invitation>,
    /// Since when the page says what the invitation is.
    pub(crate) shown: Option<Instant>,
    problem: Option<Words>,
}

/// The yes counts after this time: the second click of a double click, and a key that is held down, are no yes to a page that nobody has read.
const READ_FIRST: Duration = Duration::from_millis(1_000);

// ---- who invites ----

/// Opens "Add person"; with `person` the invitation of somebody whom the list has and who has not come.
pub(crate) fn open(ws: &mut Ws, person: Option<Id>, out: &mut Vec<Effect>) {
    ws.close_sheet();
    ws_team::forget_form(ws);
    ws.drafts.invite_name.clear();
    ws.drafts.own_name.clear();
    let step = match (&person, &ws.team.file) {
        (None, _) => InviteStep::Who,
        (Some(_), Some(_)) => InviteStep::Code,
        // whoever invites is in the list first: it says who may say the rest
        (Some(_), None) if crate::ws_people::is_unlisted(ws) => InviteStep::Who,
        (Some(_), None) => InviteStep::Place,
    };
    ws.invite = InviteUi { step, person, ..InviteUi::default() };
    ws.flows.open(Flow::Invite);
    match step {
        InviteStep::Code => ask_for_code(ws, out),
        InviteStep::Who | InviteStep::Place => {}
    }
}

/// The main button.
pub(crate) fn next(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.invite.problem = None;
    match ws.invite.step {
        InviteStep::Who => {
            if let Err(why) = names_are_there(ws) {
                ws.invite.problem = Some(why);
            } else if ws.team.file.is_none() {
                ws.invite.step = InviteStep::Place;
            } else if add(ws, out) {
                ws.invite.step = InviteStep::Code;
                ask_for_code(ws, out);
            }
        }
        InviteStep::Place => {
            if add(ws, out) {
                ws_team::share(ws, out);
            }
        }
        InviteStep::Code => ask_for_code(ws, out),
    }
}

/// "Invite later": the person stands in the list, and nothing is shared.
pub(crate) fn later(ws: &mut Ws, out: &mut Vec<Effect>) {
    if add(ws, out) {
        ws.groups_ui.person.clone_from(&ws.invite.person);
        ws.flows.end(Flow::Invite);
        closed(ws, Flow::Invite);
    }
}

pub(crate) fn back(ws: &mut Ws) {
    ws.invite.problem = None;
    ws.team.problem = None;
    match ws.invite.step {
        InviteStep::Place => ws.invite.step = InviteStep::Who,
        InviteStep::Who | InviteStep::Code => {}
    }
}

fn names_are_there(ws: &Ws) -> Result<(), Words> {
    let is_empty = |text: &str| text.trim().is_empty();
    if ws.invite.person.is_none() && is_empty(&ws.drafts.invite_name) {
        Err(Words::new("azworkspace-model-person-name"))
    } else if crate::ws_people::is_unlisted(ws) && is_empty(&ws.drafts.own_name) {
        Err(Words::new("azworkspace-invite-own-name-missing"))
    } else {
        Ok(())
    }
}

/// Whoever made the workspace and stands in no list yet gets the entry of its owner, with the name that was typed.
pub(crate) fn add_myself(ws: &mut Ws, out: &mut Vec<Effect>) -> Result<(), Words> {
    if crate::ws_people::is_unlisted(ws) {
        if ws.drafts.own_name.trim().is_empty() {
            return Err(Words::new("azworkspace-invite-own-name-missing"));
        }
        let name = ws.drafts.own_name.clone();
        ws.workspace.add_maker(&name, &ws.limits)?;
        out.push(Effect::Save);
    }
    Ok(())
}

/// The field for that name; none for somebody who stands in the list.
pub(crate) fn own_name(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let row = || field(app, Field::OwnName, &ws.drafts.own_name, "azworkspace-invite-own-name", "azworkspace-invite-own-name-placeholder", "workspace-invite-own-name", "gap: 3px; align-items: stretch;");
    crate::ws_people::is_unlisted(ws).then(row)
}

/// Puts whoever invites and whoever is invited into the list, each once. Says what is wrong on the page, and whether both are there.
#[must_use]
fn add(ws: &mut Ws, out: &mut Vec<Effect>) -> bool {
    let added = names_are_there(ws).and_then(|()| {
        add_myself(ws, out)?;
        if ws.invite.person.is_none() {
            let name = ws.drafts.invite_name.clone();
            // whoever is invited is a member; another role is given later, by a choice of its own
            let added = ws.workspace.add_person(&name, Role::Member, &ws.limits)?;
            ws.invite.person = Some(added.id);
            out.push(Effect::Save);
        }
        Ok(())
    });
    ws.invite.problem = added.err();
    ws.invite.problem.is_none()
}

/// A new invitation: the one of before ends. While another look runs it is asked for after that one ([`still_to_ask`]).
fn ask_for_code(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(person) = ws.invite.person.clone() else { return };
    ws.team.code = None;
    if ws.team.busy {
        ws.invite.wish = CodeWish::StillToAsk;
    } else {
        ws.invite.wish = CodeWish::Asked;
        ws_team::invite(ws, person, out);
    }
}

/// The workspace is shared now: the invitation that it was shared for comes next.
pub(crate) fn is_shared_now(ws: &mut Ws) {
    if ws.flows.is_begun(Flow::Invite) && ws.invite.step == InviteStep::Place && ws.invite.person.is_some() {
        ws.invite.step = InviteStep::Code;
        ws.invite.wish = CodeWish::StillToAsk;
    }
}

/// What the window does after a look: the invitation that could not be asked for before it.
pub(crate) fn still_to_ask(ws: &Ws) -> Option<Act> {
    let is_open = ws.flows.is_begun(Flow::Invite) && ws.invite.step == InviteStep::Code;
    match ws.invite.wish {
        CodeWish::StillToAsk if is_open => Some(Act::Team(TeamAct::InviteNext)),
        CodeWish::StillToAsk | CodeWish::Asked => None,
    }
}

/// How the invited person stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrives {
    NotYet,
    /// Somebody came with the invitation, and a press lets them in.
    AtTheDoor,
    IsThere,
}

fn arrives(ws: &Ws) -> Arrives {
    let person = ws.invite.person.as_deref().and_then(|id| ws.workspace.person(id));
    match person.and_then(|person| person.member.as_ref()) {
        Some(_) => Arrives::IsThere,
        None if ws.team.arrivals.iter().any(|one| Some(&one.person) == ws.invite.person.as_ref()) => Arrives::AtTheDoor,
        None => Arrives::NotYet,
    }
}

/// Whether somebody looks at an invitation and waits for the person: the list is read more often then.
pub(crate) fn is_waiting(ws: &Ws) -> bool {
    ws.flows.shown() == Some(Flow::Invite) && ws.invite.step == InviteStep::Code && ws.team.code.is_some() && arrives(ws) == Arrives::NotYet
}

/// The invitation that `made` stands for. `None` when the workspace is not shared any more.
pub(crate) fn invitation(ws: &Ws, made: &Made) -> Option<Invitation> {
    let file = ws.team.file.as_ref()?;
    let me = ws.actor();
    let whom = match &made.for_whom {
        ForWhom::OwnComputer => me.as_str(),
        ForWhom::Person(id) => id.as_str(),
    };
    let person = ws.workspace.person(whom)?;
    let meeting = match &file.place {
        Place::Folder(path) => Meeting::Folder(path.clone()),
        Place::Drive(id) => Meeting::Drive { name: ws.team.drives.iter().find(|(drive, _)| drive == id).map(|(_, name)| name.clone()).unwrap_or_default() },
    };
    // drop: a code that the space made is one
    let key = Service::code_bytes(&made.code).ok()?;
    Some(Invitation { team: ws.workspace.name.clone(), by: person_name(ws, &me), name: person.name.clone(), role: person.role, meeting, until: made.until, key })
}

/// The text to send: who invites, where the app is, and the link. A link of this scheme cannot be pressed in most mail programs and messengers, and nobody
/// has the app yet.
pub(crate) fn text(invitation: &Invitation, for_whom: &ForWhom) -> Zeroizing<String> {
    let by = Arg::from(invitation.by.as_str());
    let first = match for_whom {
        // whoever has this one is that person at once: it does not look like something to send
        ForWhom::OwnComputer => t_args("azworkspace-invitation-text-own", &[("name", by)]),
        ForWhom::Person(_) if invitation.team.is_empty() => t_args("azworkspace-invitation-text-by", &[("by", by)]),
        ForWhom::Person(_) => t_args("azworkspace-invitation-text-into", &[("by", by), ("team", Arg::from(invitation.team.as_str()))]),
    };
    let link = invitation.link();
    Zeroizing::new(format!(
        "{first}\n\n{}\n{}\n\n{}\n\n{}\n",
        t_args("azworkspace-invitation-text-app", &[("page", Arg::from(APP_PAGE))]),
        t_args("azworkspace-invitation-text-paste", &[("button", Arg::from(t("azworkspace-guide-join")))]),
        link.as_str(),
        t_args("azworkspace-invitation-text-until", &[("until", Arg::from(day(invitation.until)))]),
    ))
}

fn day(at: u64) -> String {
    crate::ws_groups::date_words(azworkspace_core::groups::day_of(at))
}

/// What the open page says is wrong.
fn problem(words: Option<&Words>) -> Option<Dom> {
    words.map(|words| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-team-problem"))
}

fn act(act: TeamAct) -> Act {
    Act::Team(act)
}

fn go(label: &str, what: TeamAct) -> Main {
    Main::Go { label: t(label), press: Press::Act(Box::new(act(what))) }
}

/// The button waits while the list is read.
fn go_or_wait(ws: &Ws, label: &str, what: TeamAct) -> Main {
    if ws.team.busy { Main::Held { label: t(label), why: t("azworkspace-busy-team") } } else { go(label, what) }
}

/// The invitation: the text, its buttons, and the link as a picture to scan.
pub(crate) fn code_rows(ws: &Ws, app: &RefAny, made: &Made) -> Vec<Dom> {
    let Some(invitation) = invitation(ws, made) else { return Vec::new() };
    let mut buttons = vec![primary(app, "azworkspace-invitation-copy", "workspace-team-code-copy", act(TeamAct::CopyCode))];
    match &made.for_whom {
        ForWhom::Person(_) if ws.can_share => buttons.push(button(app, "azworkspace-invitation-share", "workspace-team-code-share", act(TeamAct::ShareCode))),
        ForWhom::Person(_) | ForWhom::OwnComputer => {}
    }
    let mut rows = vec![code_block("workspace-team-code-shown", &text(&invitation, &made.for_whom)), controls(buttons)];
    // drop: a link that is too long for a picture is copied
    if let Ok(symbol) = QrCode::encode(invitation.link().as_bytes()) {
        rows.push(pieces::block("align-self: flex-start;", qr_dom(&symbol, 3)).with_id("workspace-team-code-qr"));
    }
    rows
}

fn invite_page(ws: &Ws, app: &RefAny) -> (Vec<Dom>, Main) {
    let mut rows = Vec::new();
    let main = match ws.invite.step {
        InviteStep::Who => {
            if ws.invite.person.is_none() {
                rows.push(field(app, Field::InviteName, &ws.drafts.invite_name, "azworkspace-person-name", "azworkspace-person-name-placeholder", "workspace-invite-name", "gap: 3px; align-items: stretch;"));
            }
            rows.extend(own_name(ws, app));
            rows.extend(problem(ws.invite.problem.as_ref()));
            go("azworkspace-button-next", TeamAct::InviteNext)
        }
        InviteStep::Place => {
            rows.push(plain(&t("azworkspace-team-share-what")));
            rows.extend(crate::ws_team_ui::place(ws, app));
            rows.extend(problem(ws.invite.problem.as_ref().or(ws.team.problem.as_ref())));
            if !ws.team.busy {
                rows.push(controls(vec![button(app, "azworkspace-invite-later", "workspace-invite-later", act(TeamAct::InviteLater))]));
            }
            go_or_wait(ws, "azworkspace-invite-go", TeamAct::InviteNext)
        }
        InviteStep::Code => {
            let name = ws.invite.person.as_deref().map(|id| person_name(ws, id)).unwrap_or_default();
            let line = |level: Level, words: &str, more: &[(&str, Arg)]| {
                let mut args = vec![("name", Arg::from(name.as_str()))];
                args.extend(more.iter().cloned());
                pieces::flex_row("gap: 8px; align-items: center;", vec![dot(level), plain(&t_args(words, &args))]).with_id("workspace-invite-state")
            };
            let done = Main::Go { label: t("azworkspace-button-finish"), press: ws_flow::cancel(Flow::Invite, false) };
            match (arrives(ws), &ws.team.code) {
                (Arrives::IsThere, _) => {
                    rows.push(line(Level::Ok, "azworkspace-invite-came", &[]));
                    done
                }
                (Arrives::AtTheDoor, _) => {
                    rows.extend(crate::ws_team_ui::arrivals(ws, app));
                    done
                }
                (Arrives::NotYet, Some(made)) => {
                    rows.push(line(Level::Warn, "azworkspace-invite-waits", &[("until", Arg::from(day(made.until)))]));
                    rows.extend(code_rows(ws, app, made));
                    done
                }
                (Arrives::NotYet, None) if ws.team.busy => {
                    rows.push(muted(&t("azworkspace-busy-team")));
                    Main::Held { label: t("azworkspace-button-finish"), why: t("azworkspace-busy-team") }
                }
                (Arrives::NotYet, None) => {
                    rows.extend(problem(ws.team.problem.as_ref()));
                    go(if ws.team.problem.is_some() { "azworkspace-try-again" } else { "azworkspace-invite-go" }, TeamAct::InviteNext)
                }
            }
        }
    };
    (rows, main)
}

// ---- who was invited ----

/// Why nobody can join from here: this computer has a workspace with something in it, or is in one that is shared.
fn cannot_join(ws: &Ws) -> Option<Words> {
    (ws.team.file.is_some() || !team::has_nothing(&ws.workspace)).then(|| Words::new("azworkspace-team-not-empty"))
}

/// Opens "Join team".
pub(crate) fn open_join(ws: &mut Ws) {
    if let Some(why) = cannot_join(ws) {
        ws.notice = Some(why);
        return;
    }
    ws.close_sheet();
    ws_team::forget_form(ws);
    ws.join = JoinUi::default();
    ws.flows.open(Flow::Join);
}

/// A link was opened outside of the window: the page that says what it is, and nothing more.
pub(crate) fn link_came(ws: &mut Ws, link: &str) {
    open_join(ws);
    if ws.flows.shown() == Some(Flow::Join) {
        read(ws, link);
    }
}

/// What the field for the folder begins with. Windows signs in at the computer of `\\host\share` as soon as somebody looks there, and sends it a proof of
/// the person's password. So such a folder is not taken from a link: the person opens it and chooses it.
fn folder_of_link(path: &str, is_windows: bool) -> String {
    if is_on_another_computer(path, is_windows) { String::new() } else { path.to_string() }
}

/// Reads the invitation in `text`. It is only looked at: the folder that it names is touched after the yes.
fn read(ws: &mut Ws, text: &str) {
    let found = Invitation::find(text).map_err(|why| why.words()).and_then(|found| match found.lasts(crate::ws_actions::now()) {
        Lasts::Yes => Ok(found),
        Lasts::Ended => Err(Words::new("azworkspace-team-code-ended")),
    });
    match found {
        Ok(found) => {
            match &found.meeting {
                Meeting::Folder(path) => ws.drafts.team_folder = folder_of_link(path, cfg!(windows)),
                Meeting::Drive { name } | Meeting::Bucket { name, .. } => ws.team.drive = ws.team.drives.iter().find(|(_, drive)| drive == name).map(|(id, _)| id.clone()),
            }
            ws.drafts.team_code.clear();
            ws.join = JoinUi { step: JoinStep::Look, found: Some(found), shown: Some(Instant::now()), problem: None };
        }
        Err(why) => ws.join.problem = Some(why),
    }
}

/// The main button.
pub(crate) fn join_next(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.join.shown.is_some_and(|since| since.elapsed() < READ_FIRST) {
        return;
    }
    ws.join.problem = None;
    match (ws.join.step, ws.join.found.as_ref().map(|found| Service::code_of_bytes(&found.key))) {
        (JoinStep::Paste, _) => {
            let text = Zeroizing::new(ws.drafts.team_code.clone());
            read(ws, &text);
        }
        (JoinStep::Look, Some(Ok(code))) => ws_team::join(ws, code, out),
        (JoinStep::Look, Some(Err(_)) | None) => ws.join.problem = Some(Words::new("azworkspace-invitation-cut")),
    }
}

pub(crate) fn join_back(ws: &mut Ws) {
    ws.join = JoinUi::default();
    ws.team.problem = None;
}

fn join_page(ws: &Ws, app: &RefAny) -> (Vec<Dom>, Main) {
    let mut rows = Vec::new();
    let main = match (ws.join.step, &ws.join.found) {
        (JoinStep::Paste, _) | (JoinStep::Look, None) => {
            rows.push(field(app, Field::TeamCode, &ws.drafts.team_code, "azworkspace-join-link", "azworkspace-join-link-placeholder", "workspace-team-code", "gap: 3px; align-items: stretch;"));
            rows.extend(problem(ws.join.problem.as_ref()));
            go("azworkspace-button-next", TeamAct::JoinNext)
        }
        (JoinStep::Look, Some(found)) => {
            rows.push(heading(&t_args("azworkspace-join-by", &[("by", Arg::from(found.by.as_str()))])).with_id("workspace-join-by"));
            let row = |label: &str, value: String| pieces::flex_row("gap: 10px;", vec![pieces::block("width: 150px; flex-shrink: 0; font-size: 13px; opacity: 0.75;", pieces::text(t(label))), plain(&value)]);
            let mut lines = Vec::new();
            if !found.team.is_empty() {
                lines.push(row("azworkspace-join-team", found.team.clone()));
            }
            lines.push(row("azworkspace-join-name", found.name.clone()));
            lines.push(row("azworkspace-people-role", t(crate::ws_mail::role_words(found.role))));
            lines.push(row("azworkspace-join-until", day(found.until)));
            rows.push(pieces::column("gap: 6px;", lines).with_id("workspace-join-what"));
            rows.extend(crate::ws_team_ui::place(ws, app));
            rows.push(muted(&t("azworkspace-join-expected")));
            rows.extend(problem(ws.join.problem.as_ref().or(ws.team.problem.as_ref())));
            match &found.meeting {
                Meeting::Drive { name } | Meeting::Bucket { name, .. } if ws.team.drive.is_none() && ws.drafts.team_folder.trim().is_empty() => {
                    Main::Held { label: t("azworkspace-guide-join"), why: t_args("azworkspace-join-no-drive", &[("name", Arg::from(name.as_str()))]) }
                }
                Meeting::Folder(path) if ws.team.drive.is_none() && ws.drafts.team_folder.trim().is_empty() => {
                    Main::Held { label: t("azworkspace-guide-join"), why: t_args("azworkspace-join-own-folder", &[("path", Arg::from(path.as_str()))]) }
                }
                Meeting::Folder(_) | Meeting::Drive { .. } | Meeting::Bucket { .. } => go_or_wait(ws, "azworkspace-guide-join", TeamAct::JoinNext),
            }
        }
    };
    (rows, main)
}

// ---- both ----

/// The open page of `flow`, in the frame that all flows have.
pub(crate) fn flow_page(ws: &Ws, app: &RefAny, flow: Flow) -> FlowPage {
    let back = |what: TeamAct| Some(Press::Act(Box::new(act(what))));
    if flow == Flow::Join {
        let ((page, main), step) = (join_page(ws, app), ws.join.step);
        return FlowPage {
            flow,
            steps: vec![t("azworkspace-join-step-link"), t("azworkspace-join-step-look")],
            step: match step {
                JoinStep::Paste => 0,
                JoinStep::Look => 1,
            },
            page,
            back: match step {
                JoinStep::Look if !ws.team.busy => back(TeamAct::JoinBack),
                JoinStep::Look | JoinStep::Paste => None,
            },
            main,
            cancel: (!ws.team.busy).then(|| ws_flow::cancel(flow, false)),
        };
    }
    let (page, main) = invite_page(ws, app);
    let is_shared = ws.team.file.is_some();
    let mut steps = vec![t("azworkspace-invite-step-who")];
    if !is_shared {
        steps.push(t("azworkspace-invite-step-place"));
    }
    steps.push(t("azworkspace-invite-step-code"));
    let step = match ws.invite.step {
        InviteStep::Who => 0,
        InviteStep::Place => 1,
        InviteStep::Code => steps.len() - 1,
    };
    let is_added = ws.invite.person.is_some();
    FlowPage {
        flow,
        steps,
        step,
        page,
        back: match ws.invite.step {
            InviteStep::Place if !is_added && !ws.team.busy => back(TeamAct::InviteBack),
            InviteStep::Place | InviteStep::Who | InviteStep::Code => None,
        },
        main,
        // the person stands in the list, and the page says how to go on; the invitation is taken back on the page of the person
        cancel: (!ws.team.busy && ws.invite.step != InviteStep::Code).then(|| ws_flow::cancel(flow, false)),
    }
}

/// `flow` is over, or was cancelled: what was typed and the invitation are forgotten.
pub(crate) fn closed(ws: &mut Ws, flow: Flow) {
    match flow {
        Flow::Invite => ws.invite = InviteUi::default(),
        Flow::Join => ws.join = JoinUi::default(),
        Flow::Apps | Flow::Server => return,
    }
    ws.drafts.invite_name.clear();
    ws.drafts.own_name.clear();
    ws_team::forget_form(ws);
}

/// Nobody is signed in any more: neither an invitation nor a link stays behind the lock.
pub(crate) fn locked(ws: &mut Ws) {
    for flow in [Flow::Invite, Flow::Join] {
        ws.flows.end(flow);
        closed(ws, flow);
    }
    ws.waiting.retain(|order| !matches!(order.wish, crate::wish::Wish::Join(_)));
}

#[cfg(test)]
#[path = "ws_invite_test.rs"]
mod ws_invite_test;
