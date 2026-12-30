//! The orders about the mail server, with their answers as sentences.

use azlin_orders::{Ended, Left, SecretText};
pub use azlin_root::mail::{NewPassword, Others};
use azlin_root::{
    mail::{Address, Done, DriveCopy, Locked, No, Order, Password, Renewed, WaysIn},
    Seen,
};

use super::{Known, OwnedServer, Rng, Sent};
use crate::{
    stalwart_plan::Secret,
    test_mail::TestMail,
    words::{Outcome, Words},
};

/// The key of the words that say that the server has no such mailbox.
pub const GONE: &str = "azworkspace-password-no-mailbox";
/// The key of the words that say that the change was sent and no answer came: the old password may be gone.
pub const UNSURE: &str = "azworkspace-password-unsure";

/// What ended with a new password.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct EndedSignIns {
    pub app_passwords: usize,
    pub api_keys: usize,
    pub passkeys: usize,
    /// Programs that were signed in without a password of their own (OAuth grants).
    pub programs: usize,
    /// Addresses the server told about new mail (push subscriptions).
    pub notices: usize,
    /// App passwords, API keys and passkeys that stay, because the admin wants it so.
    pub kept: usize,
    /// The second look did not find what it should: nobody can say that the old sign-ins ended.
    pub unsure: bool,
    /// What could not be ended or not be proven, in the words for the admin. The new password is set all the same.
    pub open: Vec<Words>,
}

/// How a new mailbox got its password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Made {
    /// The server made it. It is shown once and kept nowhere.
    ByTheServer(Secret),
    AsTyped,
}

/// How somebody got a password for a mailbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Got {
    /// The mailbox is new.
    Mailbox(Made),
    /// The mailbox was there. The password is shown once and kept nowhere.
    NewPassword { password: Secret, ended: Box<EndedSignIns> },
}

type SentMail = Sent<azlin_root::Done, azlin_root::No, Words>;

pub(super) fn address_of(address: &str) -> Outcome<Address> {
    Address::try_from(address.to_string()).map_err(|_| Words::new("azworkspace-mail-failed").arg("address", address).arg("detail", ""))
}

/// The credentials that ended, and what of them the person has to look at.
fn ended(address: &str, renewed: &Renewed) -> EndedSignIns {
    let about = |key: &str| Words::new(key).arg("address", address);
    let mut all = EndedSignIns::default();
    match renewed.ways_in {
        Seen::Known(WaysIn { app_passwords, api_keys, passkeys, kept }) => all = EndedSignIns { app_passwords, api_keys, passkeys, kept, ..all },
        Seen::NotKnown => {
            all.unsure = true;
            all.open.push(about("azworkspace-password-keys-open"));
        }
    }
    match renewed.copy {
        DriveCopy::Written | DriveCopy::NoCopy => {}
        DriveCopy::NotWritten => all.open.push(about("azworkspace-password-not-stored")),
    }
    match renewed.notices {
        Seen::Known(notices) => all.notices = notices,
        Seen::NotKnown => all.open.push(about("azworkspace-password-notices-open")),
    }
    match renewed.programs {
        Seen::Known(programs) => all.programs = programs,
        Seen::NotKnown => all.open.push(about("azworkspace-password-programs-open")),
    }
    match renewed.rules {
        Seen::Known(0) => {}
        Seen::Known(on) => all.open.push(about("azworkspace-password-rules-on").arg("count", on)),
        Seen::NotKnown => all.open.push(about("azworkspace-password-rules-unknown")),
    }
    all
}

impl OwnedServer<'_> {
    pub(super) fn mail(&self, known: &mut Known, order: Order, rng: &mut dyn Rng) -> SentMail {
        self.with(|sender| sender.own(known, azlin_root::Order::Mail(order), &[], rng))
    }

    fn of_mail_no(&self, address: &str, no: azlin_root::No) -> Words {
        let azlin_root::No::Mail(no) = no else { return self.refused(&no) };
        let domain = address.split_once('@').map_or("", |(_, domain)| domain);
        match no {
            No::NotUp => Words::new("azworkspace-mail-admin-nobody"),
            No::OtherProgram => Words::new("azworkspace-mail-admin-port"),
            No::ListenerNotKnown => Words::new("azworkspace-mail-admin-unknown"),
            No::NotThere => self.words("azworkspace-mail-no-server"),
            No::NoDomain => Words::new("azworkspace-mail-no-domain").arg("domain", domain),
            No::NoMailbox => Words::new(GONE).arg("address", address),
            No::NotAMailbox => Words::new("azworkspace-password-not-a-mailbox").arg("address", address),
            No::AddressTaken => Words::new("azworkspace-mail-address-taken").arg("address", address),
            No::NoPassword => Words::new("azworkspace-mail-password-unfit"),
            No::NotStored => self.words("azworkspace-mail-not-stored"),
            No::Administrator
            | No::NotLetIn
            | No::Answer
            | No::Refused
            | No::NoRandom
            | No::NotWritten
            | No::NotStarted
            | No::OldTokens
            | No::NotReloaded => self.refused(&no),
            No::Program(no) => self.of_program_no(domain, no),
        }
    }

    /// What the mail server did. An answer to another question is none.
    pub(super) fn mail_done(&self, address: &str, sent: SentMail) -> Outcome<Done> {
        match self.done(sent, |no| self.of_mail_no(address, no))? {
            azlin_root::Done::Mail(done) => Ok(done),
            azlin_root::Done::Around(_)
            | azlin_root::Done::LockedDown { .. }
            | azlin_root::Done::PortOpen { .. }
            | azlin_root::Done::PortClosed
            | azlin_root::Done::UpdatesOn
            | azlin_root::Done::Drive(_)
            | azlin_root::Done::Accounts(_)
            | azlin_root::Done::Watch(_) => Err(self.no_answer()),
        }
    }

    /// Makes the mailbox `address`. One that is there already stays as it is.
    ///
    /// # Errors
    ///
    /// The words of the connection, `azworkspace-orders-<reason>`, or why the mail server does not have the mailbox now.
    pub fn add_mailbox(&self, known: &mut Known, address: &str, password: NewPassword, rng: &mut dyn Rng) -> Outcome<Made> {
        let sent = self.mail(known, Order::AddMailbox { address: address_of(address)?, password }, rng);
        let Done::Added(password) = self.mail_done(address, sent)? else { return Err(self.no_answer()) };
        Ok(match password {
            Password::Made { password } => Made::ByTheServer(Secret::new(password.expose())),
            Password::AsTyped => Made::AsTyped,
        })
    }

    /// Gives the mailbox a new password that the server makes, and ends what was signed in with the old one. The password comes back once.
    ///
    /// # Errors
    ///
    /// The words of the connection, [`GONE`] when there is no such mailbox, [`UNSURE`] when no answer came and the old password may be gone, or why the
    /// mail server did not take it.
    pub fn new_password(&self, known: &mut Known, address: &str, others: Others, rng: &mut dyn Rng) -> Outcome<(Secret, EndedSignIns)> {
        let sent = self.mail(known, Order::NewPassword { address: address_of(address)?, others }, rng);
        if let Sent::Ended(Ended::NotKnown(_)) = sent {
            return Err(Words::new(UNSURE).arg("address", address));
        }
        let Done::Renewed(renewed) = self.mail_done(address, sent)? else { return Err(self.no_answer()) };
        Ok((Secret::new(renewed.password.expose()), ended(address, &renewed)))
    }

    /// Sees to it that the mailbox is there and that somebody has its password. One that the server has already gets a new password, and nothing that the
    /// old one opened goes on.
    ///
    /// # Errors
    ///
    /// As [`OwnedServer::new_password`] and [`OwnedServer::add_mailbox`].
    pub fn make_mailbox(&self, known: &mut Known, address: &str, rng: &mut dyn Rng) -> Outcome<Got> {
        match self.new_password(known, address, Others::End, rng) {
            Ok((password, ended)) => Ok(Got::NewPassword { password, ended: Box::new(ended) }),
            Err(words) if words.key == GONE => self.add_mailbox(known, address, NewPassword::FromServer, rng).map(Got::Mailbox),
            Err(words) => Err(words),
        }
    }

    /// Locks the mailbox of somebody who is gone. The answer says what may still be open; the order can be given again.
    ///
    /// # Errors
    ///
    /// As [`OwnedServer::new_password`].
    pub fn lock_mailbox(&self, known: &mut Known, address: &str, rng: &mut dyn Rng) -> Outcome<Locked> {
        let sent = self.mail(known, Order::LockMailbox { address: address_of(address)? }, rng);
        if let Sent::Ended(Ended::NotKnown(_)) = sent {
            return Err(Words::new(UNSURE).arg("address", address));
        }
        let Done::Locked(locked) = self.mail_done(address, sent)? else { return Err(self.no_answer()) };
        Ok(locked)
    }

    /// Sends a mail to the mailbox and looks for it there. `password` is the one of the mailbox.
    ///
    /// # Errors
    ///
    /// The words of the connection, `azworkspace-orders-<reason>`, `azworkspace-test-mail-address-bad`, or why the mail server cannot be asked.
    pub fn try_mailbox(&self, known: &mut Known, address: &str, password: &Secret, rng: &mut dyn Rng) -> Outcome<TestMail> {
        let to = Address::try_from(address.to_string()).map_err(|_| Words::new("azworkspace-test-mail-address-bad").arg("address", address))?;
        let sent = self.mail(known, Order::TryMailbox { address: to, password: SecretText::new(password.expose().to_string()) }, rng);
        let Done::Tried(tried) = self.mail_done(address, sent)? else { return Err(self.no_answer()) };
        Ok(TestMail { address: address.to_string(), tried })
    }

    /// Gives the administrator of the mail server a new password that no person sees, and ends every sign-in from before.
    ///
    /// # Errors
    ///
    /// The words of the connection or `azworkspace-orders-<reason>`; `azworkspace-access-mail-admin` when the old password is in force again.
    pub fn new_administrator(&self, known: &mut Known, rng: &mut dyn Rng) -> Outcome<()> {
        let sent = self.mail(known, Order::NewAdministrator, rng);
        if let Sent::Ended(Ended::Stopped { why, left: Left::AsBefore }) = sent {
            return Err(Words::new("azworkspace-access-mail-admin").arg("detail", format!("{why:?}")));
        }
        let Done::NewAdministrator = self.mail_done("", sent)? else { return Err(self.no_answer()) };
        Ok(())
    }
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod mail_test;
