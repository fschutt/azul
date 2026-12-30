//! The window as the host of the screens of the Pages and the Runners sections.
//!
//! A screen (`screen`) holds its own state, takes the model and the facts of the world around it, and answers with
//! commands. This file and the `ws_host_*` files next to it are the only ones that name the window: they hand a
//! screen what it needs (the borrows are taken field by field, so that the state and the model of the window can be
//! borrowed mutably next to the facts), and they carry out what it asks, in the order it asked.
//!
//! What the window does with a command is the same for every screen; what only one screen asks for (`Cmd::Out`) is
//! carried out by the `ws_host_*` file of that screen.

use crate::{
    screen::{Cmd, Seat},
    ws::{Field, Sheet, Ws},
    ws_actions::Effect,
    ws_copying::Copied,
    ws_jobs::Next,
};

/// What is read from the window before the borrows of a call are taken (these need the window as a whole).
pub(crate) struct Pre {
    pub(crate) actor: String,
    pub(crate) seat: Seat,
    pub(crate) today: u32,
    pub(crate) now: u64,
    pub(crate) calm: bool,
}

impl Pre {
    pub(crate) fn of(ws: &Ws) -> Pre {
        Pre {
            actor: ws.actor(),
            // what somebody started who is only away goes on as if he sat there
            seat: if ws.login.shown() && !ws.works_on() { Seat::Left } else { Seat::Taken },
            today: ws.today(),
            now: azul_appkit::update::unix_now(),
            calm: ws.services.sample_dns.is_none() && ws.running == 0 && !ws.onboarding_open && !ws.login.shown() && !ws.is_stranger() && !ws.servers_wait_for_keys(),
        }
    }
}

/// The facts a screen is handed, borrowed from the window field by field. `$ws` is the window (`&Ws` or `&mut Ws`), `$pre`
/// a [`Pre`] made before, `$shown` whether the tab of the screen is the one on show.
macro_rules! facts {
    ($ws:ident, $pre:ident, $shown:expr) => {
        $crate::screen::Facts {
            backends: &$ws.services.backends,
            limits: &$ws.limits,
            actor: &$pre.actor,
            seat: $pre.seat,
            now: $pre.now,
            today: $pre.today,
            phone: $ws.phone,
            shown: $shown,
            notice: $ws.notice.as_ref(),
            running: $ws.running,
            calm: $pre.calm,
        }
    };
}
pub(crate) use facts;

/// Carries out what a screen asked, in the order it asked. `open` puts a sheet of the screen into the sheets of the window;
/// `out` carries out what only the screen asks for.
pub(crate) fn carry<S, X>(
    ws: &mut Ws,
    cmds: Vec<Cmd<S, X>>,
    open: impl Fn(S) -> Sheet,
    mut out_x: impl FnMut(&mut Ws, X, &mut Vec<Effect>),
    out: &mut Vec<Effect>,
) {
    for cmd in cmds {
        match cmd {
            Cmd::Open(sheet) => ws.sheet = open(sheet),
            Cmd::Close => ws.close_sheet(),
            Cmd::Notice(words) => ws.notice = words,
            Cmd::Save => out.push(Effect::Save),
            Cmd::Copy(text) => out.push(Effect::Copy(text)),
            Cmd::CopySays(text, words) => out.push(Effect::CopySays(text, words)),
            Cmd::CopySecret(text) => out.push(Effect::CopySecret(text)),
            Cmd::Log(at, words) => ws.log(at, words),
            Cmd::Notify(notice) if crate::ws_notify::is_wanted(&ws.workspace, notice.about) => ws.outbox.push(notice),
            Cmd::Notify(_) => {}
            Cmd::Unfocus => ws.field = Field::None,
            Cmd::Out(x) => out_x(ws, x, out),
        }
    }
}

/// What the window does after an answer was put in: the save and the jobs that follow from what the screens asked.
pub(crate) fn next_of(out: Vec<Effect>) -> Next {
    let mut next = Next::default();
    for effect in out {
        match effect {
            Effect::Save => next.save = true,
            Effect::Job(job) => next.jobs.push(*job),
            Effect::OpenUrl(url) => next.open_urls.push(url),
            Effect::Copy(text) => next.copy.push((text, Copied::Quietly)),
            Effect::CopySays(text, words) => next.copy.push((text, Copied::Says(words))),
            Effect::Say(line) => println!("{line}"),
            // only a button opens a dialog, or the system's sheet to hand something on, or copies a secret
            Effect::PickFolder
            | Effect::PickSdt
            | Effect::PickRepository
            | Effect::PickWorkflow
            | Effect::Browse(_)
            | Effect::SaveAs { .. }
            | Effect::AskPerson(_)
            | Effect::HandOn(_)
            | Effect::CopySecret(_)
            | Effect::ForgetCopied => {}
        }
    }
    next
}

impl Ws {
    /// Keeps `text` as the draft of `field`: the texts of a screen are kept by the screen, the others by the window.
    pub(crate) fn keep_draft(&mut self, field: &Field, text: &str) {
        match field {
            Field::Networks(field) => self.networks_ui.drafts.set(*field, text),
            Field::Databases(field) => self.databases_ui.drafts.set(*field, text),
            Field::Adv(field) => self.site_ui.adv.set(*field, text),
            Field::Out(field) => self.site_ui.out.set(*field, text),
            Field::SiteKeys(field) => self.site_ui.keys.form.set(*field, text),
            Field::Deploy(field) => self.deploy_ui.drafts.set(*field, text),
            Field::Runners(field) => self.runners_ui.drafts.set(*field, text),
            Field::Ssh(field) => self.ssh_ui.drafts.set(*field, text),
            Field::Pages(field) => self.pages_ui.drafts.set(*field, text),
            Field::NewSite(field) => self.newsite_ui.set(*field, text),
            Field::File(crate::ws_openfile::FileField::Host) => self.file_ui.host = text.chars().take(253).collect(),
            Field::PageConnect(field) => self.connect_ui.drafts.set(*field, text),
            Field::Zone(field) => self.zone_ui.set(*field, text),
            Field::CfToken(owner) => crate::ws_cloudflare::type_key(self, owner, text),
            Field::Requests(field) => self.requests_ui.drafts.set(*field, text),
            Field::Vm(field) => self.vm.typed.set(*field, text),
            Field::CiRepository => self.ci_server.address = text.chars().take(300).collect(),
            Field::Rule(field) => {
                if let Some(editor) = &mut self.monitor.alerts.editor {
                    editor.set(*field, text);
                }
            }
            other => self.drafts.set(other, text),
        }
    }

    /// The draft of `field`.
    #[cfg(test)]
    pub(crate) fn draft(&self, field: &Field) -> &str {
        match field {
            Field::Networks(field) => self.networks_ui.drafts.get(*field),
            Field::Databases(field) => self.databases_ui.drafts.get(*field),
            Field::Adv(field) => self.site_ui.adv.text(*field),
            Field::Out(field) => self.site_ui.out.text(*field),
            Field::SiteKeys(field) => self.site_ui.keys.form.get(*field),
            Field::Deploy(field) => self.deploy_ui.drafts.get(*field),
            Field::Runners(field) => self.runners_ui.drafts.get(*field),
            Field::Ssh(field) => self.ssh_ui.drafts.get(*field),
            Field::Pages(field) => self.pages_ui.drafts.get(*field),
            Field::NewSite(field) => self.newsite_ui.get(*field),
            Field::File(crate::ws_openfile::FileField::Host) => &self.file_ui.host,
            Field::PageConnect(field) => self.connect_ui.drafts.get(*field),
            Field::Zone(field) => self.zone_ui.text(*field),
            Field::Requests(field) => self.requests_ui.drafts.get(*field),
            Field::Vm(field) => self.vm.typed.get(*field),
            Field::CiRepository => &self.ci_server.address,
            Field::Rule(field) => self.monitor.alerts.editor.as_ref().map_or("", |editor| editor.text(*field)),
            other => self.drafts.get(other),
        }
    }
}
