//! The window locks by itself when the person is not at it any more: another program is in front, the window is hidden or minimized, the
//! screen is locked, the computer sleeps, for more than five seconds ([`crate::ws_suspend::MOST_AWAY`]). The dialogs and menus of this
//! window, the file dialog and the question of the system for a finger or a password are not that (`azul_appkit::away`).
//!
//! The lock is a sign-out: the keyring closes, and the page that signs in has the window. Three things are different from the button "Sign
//! out":
//!
//! - The place stays ([`Ws::person_left`]). Behind the page that signs in lie the page, the sheet and the texts as they were, and whoever
//!   signs in to the same account goes on there. No secret is among them: a pasted key, a token, a password, a recovery code and a value
//!   on the screen go, and with them the sheets that show one or ask for a yes ([`after_lock`]). One that work brings later goes too, as soon as it
//!   arrives (`ws_sign_out`).
//! - Work goes on. An install that runs on a server is carried to its end with the keys of its own session
//!   ([`azul_storage::keyring::KeyringGate::leave`]), which never gives out the key of an account. What it needs of a secret it has with it;
//!   the steps of "Connect" keep their token until they are done.
//! - What the window had to say is kept for the person ([`Ws::aside`]): on the page that signs in stands nothing of the workspace.

use azworkspace_core::{accounts_here::Told, secrets_flow, words::Words};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::Effect,
    ws_buy::BuySheet,
    ws_key_work::KeySheet as SshKeySheet,
    ws_login_log as log,
    ws_newsite::NewSheet,
    ws_secrets::SecretSheet,
    ws_site_keys::KeySheet,
    ws_sshkeys::SshSheet,
    ws_vm_picker::VmSheet,
};

/// Why the window locked by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Another program was in front, or the window was hidden or minimized.
    Away,
    /// The screen was locked, the computer slept, or a phone held the app.
    Suspended,
}

impl Why {
    /// The line of the log.
    const fn code(self) -> &'static str {
        match self {
            Why::Away => "another program was in front for more than five seconds",
            Why::Suspended => "the screen was locked or the computer slept for more than five seconds",
        }
    }
}

/// What it did to the window that nobody is at it any more.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locked {
    /// Something of the person who was here went: the sign-in, a typed code, the yes to a removal. The window is drawn anew.
    Now,
    /// There was nothing to take away, as when the same absence is told twice.
    AsBefore,
}

/// The key of the sentence that is said once.
pub(crate) const TOLD: &str = "azworkspace-lock-told";

/// What becomes of a sheet when the window locks by itself.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterLock {
    /// It is there again after the sign-in, with what was typed. A secret in it is gone.
    Stays,
    /// It shows a secret, or a yes in it would be about something that was decided before.
    Closes,
}

/// The table: a new sheet has to say here what becomes of it.
fn after_lock(sheet: &Sheet) -> AfterLock {
    use AfterLock::{Closes, Stays};
    match sheet {
        // a secret stands in them, or the person was asked who he is before they opened
        Sheet::Password { .. } | Sheet::Recovery | Sheet::ForgetAccount | Sheet::OldKeys | Sheet::Team(_) => Closes,
        Sheet::Secrets(sheet) => match sheet {
            SecretSheet::Shown | SecretSheet::Edit | SecretSheet::Rotate(_) | SecretSheet::DeleteSecret(_) | SecretSheet::DeleteStore(_) => Closes,
            SecretSheet::Connect | SecretSheet::New => Stays,
        },
        // the question before something that cannot be taken back is asked anew
        Sheet::Question(_) | Sheet::NewPassword(_) => Closes,
        Sheet::Ssh(sheet) => match sheet {
            SshSheet::RemoveClassical { .. } | SshSheet::Key(SshKeySheet::Delete { .. } | SshKeySheet::Replace { .. } | SshKeySheet::LockDown { .. } | SshKeySheet::NewKey) => Closes,
            SshSheet::Key(SshKeySheet::New | SshKeySheet::Put { .. } | SshKeySheet::FirstLogin { .. }) => Stays,
        },
        Sheet::SiteKeys(sheet) => match sheet {
            KeySheet::Shown => Closes,
            KeySheet::New => Stays,
        },
        Sheet::NewSite(sheet) => match sheet {
            NewSheet::Made | NewSheet::Password { .. } => Closes,
            NewSheet::From | NewSheet::Form => Stays,
        },
        Sheet::Vm(sheet) => match sheet {
            VmSheet::End { .. } => Closes,
            VmSheet::Light { .. } => Stays,
        },
        Sheet::Buy(sheet) => match sheet {
            BuySheet::Confirm => Closes,
        },
        Sheet::None
        | Sheet::ChangeServer { .. }
        | Sheet::HostKey { .. }
        | Sheet::Key
        | Sheet::Connect { .. }
        | Sheet::Text { .. }
        | Sheet::Check { .. }
        | Sheet::Groups(_)
        | Sheet::Runners(_)
        | Sheet::Pages(_)
        | Sheet::Mail(_)
        | Sheet::Drive(_)
        | Sheet::Upgrade(_)
        | Sheet::Move(_)
        | Sheet::Programs(_)
        | Sheet::Networks(_)
        | Sheet::Databases(_)
        | Sheet::Deploy(_)
        | Sheet::File(_)
        | Sheet::Fleet(_)
        | Sheet::Mesh(_)
        | Sheet::PageConnect(_)
        | Sheet::Zone(_)
        | Sheet::Requests(_)
        | Sheet::Rule => Stays,
    }
}

impl crate::ws::Drafts {
    /// The secrets among the texts are gone, and every other text stays.
    fn forget_secrets(&mut self) {
        for secret in [
            &mut self.key_text,
            &mut self.recovery_code,
            &mut self.team_code,
            &mut self.move_key.0,
            &mut self.mail.token,
            &mut self.mail.ovh_app,
            &mut self.mail.ovh_secret,
            &mut self.mail.ovh_consumer,
            &mut self.mail.relay_secret,
            &mut self.buy.key,
            &mut self.drive.line.0,
        ] {
            secrets_flow::wipe(secret);
        }
        self.local_password = Default::default();
        self.cf_token = crate::ws_cloudflare::PastedKey::None;
        self.secrets.wipe_secrets();
    }
}

impl Ws {
    /// The person is not at the window any more, for more than five seconds.
    pub(crate) fn person_left(&mut self, why: Why) -> Locked {
        let who = self.login.signed_in_id().map(str::to_string);
        match self.login.lock(why) {
            Locked::Now => {}
            Locked::AsBefore => return crate::ws_accounts::slept(self),
        }
        log::note(&self.home, "locked", &who.unwrap_or_default(), why.code());
        match after_lock(&self.sheet) {
            AfterLock::Closes => self.close_sheet(),
            AfterLock::Stays => {}
        }
        if self.accounts_ui.removes() {
            crate::ws_accounts::closed(self);
        }
        self.close_password();
        self.proof.forget();
        self.forget_secrets();
        self.opened = None;
        crate::ws_team::locked(self);
        self.put_aside();
        self.leave_at_work();
        Locked::Now
    }

    /// Every secret that the pages hold in the memory goes. What is no secret stays where it is.
    fn forget_secrets(&mut self) {
        self.field = Field::None;
        self.readable = Field::None;
        self.drafts.forget_secrets();
        // the key of a pasted line, which waits for the server
        self.drive_ui.held = None;
        self.connect_ui.forget_keys();
        self.zone_ui.forget_keys();
        // the pasted key went, and whoever comes back may have another one in the keychain
        crate::ws_cloudflare::saved_tokens_changed(self);
        self.databases_ui.clear_secret();
        self.newsite_ui.closed();
        self.deploy_ui.forget_links();
        self.site_ui.keys.shown = None;
        self.site_ui.out.forget();
        // the page of the company reads its access anew
        self.vm.loaded = false;
        (self.buy.session, self.buy.loaded) = (None, false);
        secrets_flow::wipe(&mut self.ssh_ui.drafts.password);
        // the link opens the page for whoever has it
        self.pages_ui.drafts.link.clear();
        crate::ws_secrets::locked(self);
    }

    /// Whether what stands in `field` is kept. Behind the page that signs in only the fields of that page are. A field of the page before it loses the
    /// keyboard when the window locks and hands in its text once more: a key that was pasted there would be back in the memory just after the lock
    /// wiped it.
    pub(crate) fn takes_text_of(&self, field: &Field) -> bool {
        !self.login.shown() || matches!(field, Field::RecoveryCode | Field::RecoveryPath | Field::LocalPassword)
    }

    /// Nothing of the workspace is said on the page that signs in: it waits for the person. What waited already goes into the activity.
    pub(crate) fn put_aside(&mut self) {
        if let Some(words) = self.notice.take() {
            if let Some(before) = self.aside.replace(words) {
                self.log(azul_appkit::update::unix_now(), before);
            }
        }
    }

    /// The keyring closes for the person. While something runs that he started, its session stays at work.
    fn leave_at_work(&mut self) {
        let his = self.services.clone();
        his.proven.set(None);
        if self.running > 0 {
            his.gate.leave();
            self.at_work = Some(Box::new(his));
        } else {
            his.gate.close();
            self.work_ends();
        }
        self.renew_services();
    }

    /// Nobody's work goes on behind the page that signs in: the keys of the sessions before are shut for good.
    pub(crate) fn work_ends(&mut self) {
        self.at_work = None;
        self.services.gate.work_is_over();
    }

    /// Nothing runs any more. What went on behind the page that signs in is done.
    pub(crate) fn work_is_done(&mut self) {
        if self.at_work.is_some() {
            self.work_ends();
            if self.login.shown() {
                // the key of a pasted line, which waits for the server
        self.drive_ui.held = None;
        self.connect_ui.forget_keys();
            }
        }
    }

    /// Whether what the person started goes on behind the page that signs in.
    pub(crate) fn works_on(&self) -> bool {
        self.login.shown() && self.at_work.is_some()
    }

    /// The answer of work is put in with `put_in`. Behind the page that signs in what follows from it has the keys of the session it was
    /// started in, not those of whoever signs in.
    pub(crate) fn with_his_keys<T>(&mut self, put_in: impl FnOnce(&mut Ws) -> T) -> T {
        let his = if self.login.shown() { self.at_work.as_deref().cloned() } else { None };
        let Some(his) = his else { return put_in(self) };
        let here = std::mem::replace(&mut self.services, his);
        let done = put_in(self);
        let his = std::mem::replace(&mut self.services, here);
        // the list of the mail servers may be a newer one now: it is the same for everybody
        self.services.approved = his.approved;
        done
    }

    /// Somebody signed in. `was_locked`: the window had locked by itself, and he is where he was.
    pub(crate) fn comes_back(&mut self, was_locked: Option<Why>, out: &mut Vec<Effect>) {
        if self.zone_ui.open.is_some() {
            // the records of the domain are read with the token of the keychain, which this sign-in opened
            crate::ws_host_zone::reduce(self, crate::ws_zone::ZoneAct::Check, out);
        }
        if let Some(words) = self.aside.take() {
            if self.notice.is_none() {
                self.notice = Some(words);
            } else {
                self.log(azul_appkit::update::unix_now(), words);
            }
        }
        if was_locked.is_some() && self.notice.is_none() && crate::ws_accounts::tell_once(self, Told::LocksByItself) {
            self.notice = Some(Words::new(TOLD));
        }
    }
}

#[cfg(test)]
#[path = "ws_lock_test.rs"]
mod ws_lock_test;
