//! The team drive says to each AzMail which mail server the team has and which mailboxes: `server.json`
//! ([`azworkspace_core::mail_settings`]). A colleague opens the drive in AzMail and types a password, nothing else.
//!
//! It is written when the copy of the mail to the drive is on (without it AzMail reads the mail from the server, and finds
//! that by the names of the domain), after each look at the copy, and only when it says something new. That is work nobody
//! asked for, so the keyring is asked nothing; when that is not enough, the Sync page says so with one button. A file of
//! another administrator that names mailboxes this workspace does not know is not written over without that button either.

use azul::prelude::*;
use azul_appkit::l10n::t;
use azul_storage::sigv4::sha256_hex;
use azworkspace_core::{
    limits::Limits,
    mail_settings::{mail_settings_file, MailMode, MailServerSettings, SettingsFile},
    words::{Outcome, Words},
};

use crate::{
    ws::{Services, Ws},
    ws_actions::{work, Effect},
    ws_drive::{act, refused, Answer, DriveAct, Job},
    ws_jobs::{mail_domain_of, Next, WsJob},
    ws_look::{self, button, card, controls, muted, plain},
    ws_mail_back::{ask_of, CopyAsk},
};

/// What this window knows of the file in the drive.
#[derive(Clone, Debug, Default)]
pub(crate) struct TeamMail {
    /// The drive was asked since the start: another administrator can have written the file.
    asked: bool,
    /// Why the drive does not have what it should say.
    pub(crate) problem: Option<Words>,
}

/// The file, on its way into the drive.
#[derive(Clone)]
pub(crate) struct TellJob {
    pub(crate) ask: CopyAsk,
    pub(crate) file: SettingsFile,
    /// The keyring may show its question; otherwise it is asked nothing.
    pub(crate) ask_person: bool,
    /// The person knows that mailboxes of the drive's file go away.
    replace: bool,
    /// The hash of the file this workspace put there last.
    last: String,
    domain: String,
    services: Services,
}

impl TellJob {
    /// How many mailboxes of the file in the drive would be gone, when the person has to say so first: another
    /// administrator wrote it. A file that cannot be read names none.
    pub(crate) fn takes_away(&self, there: &[u8]) -> usize {
        if self.replace || sha256_hex(there) == self.last {
            return 0;
        }
        let limits = Limits::default();
        let (Ok(old), Ok(new)) = (MailServerSettings::parse(there, &limits), MailServerSettings::parse(&self.file.bytes, &limits)) else {
            return 0;
        };
        old.mailboxes.iter().filter(|was| !new.mailboxes.iter().any(|is| is.address == was.address)).count()
    }
}

const OTHERS: &str = "azworkspace-team-mail-others";

/// The drive names `count` mailboxes this workspace does not know.
pub(crate) fn others(count: usize) -> Words {
    Words::new(OTHERS).arg("count", count.to_string())
}

#[derive(Clone, Debug)]
pub(crate) struct Told {
    hash: String,
    domain: String,
    /// Whether the drive had something else before.
    result: Result<bool, Words>,
}

/// What the drive should say now; `None` when it has nothing to say: no copy to the drive, or no mailbox.
fn file_of(ws: &Ws) -> Option<Outcome<(CopyAsk, SettingsFile, String)>> {
    let server = &crate::ws_drive_key::note_of(ws)?.server;
    let domain = mail_domain_of(ws, server)?;
    let below = format!("@{}", domain.to_lowercase());
    // the names of the people stay out: whoever runs the storage can read the file
    let mailboxes: Vec<_> = crate::ws_sync::addresses(ws)
        .into_iter()
        .map(|address| address.to_lowercase())
        .filter(|address| address.ends_with(&below))
        .map(|address| MailServerSettings::login(&address, None))
        .collect();
    if mailboxes.is_empty() {
        return None;
    }
    Some((|| {
        let settings = MailServerSettings::for_domain(&domain, MailMode::Drive, mailboxes, &ws.limits)?;
        Ok((ask_of(ws, String::new())?, mail_settings_file(&settings, &ws.limits)?, settings.domain))
    })())
}

fn made(ws: &mut Ws, ask_person: bool) -> Option<WsJob> {
    let Some(file) = file_of(ws) else {
        ws.team_mail.problem = None;
        return None;
    };
    match file {
        Ok((_, file, _)) if ws.team_mail.asked && !ask_person && ws.workspace.drive.mail_told == sha256_hex(&file.bytes) => {
            // the drive has it, unless the file there is another administrator's: then the button is waited for
            ws.team_mail.problem.take_if(|why| why.key != OTHERS);
            None
        }
        Ok((ask, file, domain)) => {
            let replace = ask_person && ws.team_mail.problem.as_ref().is_some_and(|why| why.key == OTHERS);
            let (last, services) = (ws.workspace.drive.mail_told.clone(), ws.services.clone());
            Some(WsJob::Drive(Box::new(Job::Tell(Box::new(TellJob { ask, file, ask_person, replace, last, domain, services })))))
        }
        Err(words) => {
            ws.team_mail.problem = Some(words);
            None
        }
    }
}

/// The work after a look at the copy, when the drive does not say yet what it should.
pub(crate) fn job(ws: &mut Ws) -> Option<WsJob> {
    if !ws.may_change_drive() {
        return None;
    }
    made(ws, false)
}

/// The button of the card: the person asks for it, so the keyring may ask back.
pub(crate) fn again(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    if let Some(job) = made(ws, true) {
        work(ws, "azworkspace-busy", job, out);
    }
}

/// Puts the file into the drive. Blocking.
pub(crate) fn run(job: TellJob) -> Told {
    let result = job.services.copies.tell(&job);
    Told { hash: sha256_hex(&job.file.bytes), domain: job.domain, result }
}

/// Puts the answer into the state.
pub(crate) fn apply(ws: &mut Ws, told: Told) -> Next {
    ws.team_mail.asked = true;
    match told.result {
        // the drive has it since the last time: that it could not be asked again is nothing to say
        Err(words) if words.key != OTHERS && ws.workspace.drive.mail_told == told.hash => {
            ws.team_mail.problem = None;
            Next::nothing()
        }
        Ok(new) => {
            ws.team_mail.problem = None;
            ws.workspace.drive.mail_told = told.hash;
            if new {
                ws.log(azul_appkit::update::unix_now(), Words::new("azworkspace-team-mail-told").arg("domain", told.domain));
            }
            Next::save()
        }
        Err(words) => {
            ws.team_mail.problem = Some(words);
            Next::nothing()
        }
    }
}

/// Why the AzMail of the others does not know the mailboxes, with the button that tries again.
pub(crate) fn card_of(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let why = ws.team_mail.problem.as_ref()?;
    let press = act(DriveAct::Tell);
    let again = if ws.running > 0 {
        ws_look::idle_button(app, "azworkspace-team-mail-tell", "workspace-team-mail-tell", press, "azworkspace-busy")
    } else {
        button(app, "azworkspace-team-mail-tell", "workspace-team-mail-tell", press)
    };
    Some(card(
        "workspace-team-mail",
        vec![plain(&t("azworkspace-team-mail-not-told")), muted(&ws_look::say(why)), controls(vec![again])],
    ))
}

#[cfg(test)]
#[path = "ws_team_mail_test.rs"]
mod ws_team_mail_test;
