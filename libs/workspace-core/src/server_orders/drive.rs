//! The orders for the copy of the mail in the drive: where the drive is, which mailboxes are copied, the key with which the server adds the copies, and
//! copies that go back into a mailbox.
//!
//! What the server does with them is in `azlin_root::drive`. This module makes the values from what the workspace knows, and sentences from the answers.

use std::time::Duration;

use azlin_orders::{Digest, SecretText};
pub use azlin_root::drive::{Again, Brought, Copying, Drive, Key, Looked, OldMail, Order, Rules, Runs, Seconds, Service, Services, Then};
use azlin_root::{
    drive::{Base64, Done, Endpoint, KeyId, KeyPart, MailboxSays, Name, No, SealTo, StorageSays},
    mail::{Address, Uploads},
};

use super::{
    mail::address_of,
    program::{Version, FILE_TIME},
    Ended, Known, Left, OwnedServer, Refusal, Rng, Sent,
};
use crate::{
    server_files::DropKey,
    words::{Outcome, Words},
};

type SentDrive = Sent<azlin_root::Done, azlin_root::No, Words>;

fn bad_link(field: &str) -> Words {
    Words::new("azworkspace-drive-link-bad").arg("field", field)
}

/// The public key of the drive, for an order.
///
/// # Errors
///
/// `azworkspace-drive-link-bad` with the field that is not valid.
pub fn seal_to(key: &DropKey) -> Outcome<SealTo> {
    Ok(SealTo {
        suite: key.suite,
        key_id: KeyId::try_from(key.key_id.clone()).map_err(|_| bad_link("drop.key_id"))?,
        public: Base64::try_from(key.public.clone()).map_err(|_| bad_link("drop.public"))?,
    })
}

/// Where the drive is.
///
/// # Errors
///
/// `azworkspace-drive-link-bad` with the field that is not valid.
pub fn drive(name: &str, endpoint: &str, region: &str, bucket: &str, key: &DropKey) -> Outcome<Drive> {
    let word = |text: &str, field: &str| Name::try_from(text.to_string()).map_err(|_| bad_link(field));
    Ok(Drive {
        name: word(name, "drive")?,
        endpoint: Endpoint::try_from(endpoint.to_string()).map_err(|_| bad_link("endpoint"))?,
        region: word(region, "region")?,
        bucket: word(bucket, "bucket")?,
        seal_to: seal_to(key)?,
    })
}

/// What is copied, by mailbox.
///
/// # Errors
///
/// An address is none, or `azworkspace-rules-bad` when there are too many.
pub fn rules<'a>(mailboxes: impl IntoIterator<Item = (&'a str, Then)>) -> Outcome<Rules> {
    let rules = mailboxes.into_iter().map(|(address, then)| Ok((address_of(address)?, then))).collect::<Outcome<std::collections::BTreeMap<Address, Then>>>()?;
    Rules::try_from(rules).map_err(|_| Words::new("azworkspace-rules-bad").arg("field", "mailboxes"))
}

/// The key of the storage as a person typed it.
///
/// # Errors
///
/// `azworkspace-drive-key-bad` with the field `id` or `secret`.
pub fn key(id: &str, secret: &str) -> Outcome<Key> {
    let key = Key { id: SecretText::new(id.to_string()), secret: SecretText::new(secret.to_string()) };
    match key.check() {
        Ok(()) => Ok(key),
        Err(part) => Err(Words::new("azworkspace-drive-key-bad").arg(
            "field",
            match part {
                KeyPart::Id => "id",
                KeyPart::Secret => "secret",
            },
        )),
    }
}

/// Copies of one mailbox that go to the server with one order.
pub struct Batch {
    /// As `azdrive` reads them.
    pub frames: Vec<u8>,
    pub messages: u64,
}

/// The copies of one mailbox, oldest first.
pub trait Copies {
    /// How many messages there are in all.
    fn total(&self) -> u64;

    /// The next ones; `None` after the last.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    fn next_batch(&mut self) -> Outcome<Option<Batch>>;
}

/// What became of the copies so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Back {
    pub restored: u64,
    /// In the mailbox already.
    pub present: u64,
    pub failed: u64,
}

impl Back {
    #[must_use]
    pub fn done(&self) -> u64 {
        self.restored + self.present + self.failed
    }
}

/// What the caller says after each batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoOn {
    Yes,
    /// The batches so far stay in the mailbox.
    Stop,
}

/// What a caller of [`OwnedServer::bring_back_copies`] is told, and how it waits.
pub struct Progress<'a> {
    /// Called after each batch with what is done and how many messages there are in all.
    pub told: &'a mut dyn FnMut(Back, u64) -> GoOn,
    /// Lets time pass before a batch is sent again.
    pub wait: &'a mut dyn FnMut(Duration),
}

/// How often a batch is sent when its answer is lost. What is in the mailbox already is left alone.
const TRIES: u32 = 3;
/// How often it is sent while the server works on another order, for example on the batch whose answer was lost. The server itself waits 20 seconds
/// each time, so that is ten minutes in all.
const BUSY_TRIES: u32 = 20;
const BUSY_WAIT: Duration = Duration::from_secs(10);

/// Whether the mail server takes more mail in an hour than usual.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Limits {
    Usual,
    Raised,
}

fn takes_no_more(sent: &SentDrive) -> bool {
    matches!(sent, Sent::Ended(Ended::Stopped { why: azlin_root::No::Drive(No::Mailbox(MailboxSays::TooMuch)), .. }))
}

impl OwnedServer<'_> {
    fn drive(&self, known: &mut Known, order: Order, file: &[u8], rng: &mut dyn Rng) -> SentDrive {
        self.with(|sender| sender.own(known, azlin_root::Order::Drive(order), file, rng))
    }

    fn of_drive_no(&self, no: azlin_root::No) -> Words {
        let azlin_root::No::Drive(no) = no else { return self.refused(&no) };
        Words::new(match no {
            No::NoProgram | No::NoDrive => "azworkspace-drive-key-no-link",
            No::KeyUnfit => return Words::new("azworkspace-drive-key-bad").arg("field", "json"),
            No::NoSeal => "azworkspace-drive-key-no-seal",
            No::KeyNotOpened => "azworkspace-drive-key-not-loaded",
            No::KeyTooWide => "azworkspace-drive-key-wide",
            No::OldProgram => "azworkspace-drive-key-old-program",
            No::DidNotStay => "azworkspace-drive-key-not-running",
            No::StillRuns => "azworkspace-drive-key-still-running",
            No::Storage(says) => match says {
                StorageSays::Down => "azworkspace-sync-code-storage-down",
                StorageSays::Denied => "azworkspace-drive-key-denied",
                StorageSays::KeyEnded => "azworkspace-drive-key-ended",
                StorageSays::Full => "azworkspace-sync-code-storage-full",
                StorageSays::Clock => "azworkspace-sync-code-clock",
                StorageSays::Unproven => "azworkspace-sync-code-unproven",
                StorageSays::Unsupported => "azworkspace-sync-code-unsupported",
                StorageSays::Trust => "azworkspace-sync-code-trust",
                StorageSays::Other => return self.refused(&no),
            },
            No::Mailbox(says) => match says {
                MailboxSays::NoRule => "azworkspace-back-no-rule",
                MailboxSays::Password => "azworkspace-back-password",
                MailboxSays::Down => "azworkspace-sync-code-jmap-down",
                MailboxSays::TooMuch => "azworkspace-back-quota",
                MailboxSays::Upgrading => return self.words("azworkspace-mail-program-upgrading"),
                MailboxSays::Other => return self.refused(&no),
            },
            No::OtherVersion | No::DoesNotStart => return self.words("azworkspace-drive-program-no-start"),
            No::Newer(version) => return Words::new("azworkspace-install-program-newer").arg("version", version),
            No::NoRoom => return self.words("azworkspace-orders-no-room"),
            No::NotRead | No::NotWritten | No::NotStarted | No::Refused | No::NoAccount => return self.refused(&no),
        })
    }

    /// What the server did. An answer to another question is none.
    fn drive_done(&self, sent: SentDrive) -> Outcome<Done> {
        // an order that began and ended in the middle says why, and only the ones for the key say more than that
        if let Sent::Ended(Ended::Stopped { why: azlin_root::No::Drive(why @ (No::Mailbox(_) | No::StillRuns)), left: _ }) = sent {
            return Err(self.of_drive_no(azlin_root::No::Drive(why)));
        }
        match self.done(sent, |no| self.of_drive_no(no))? {
            azlin_root::Done::Drive(done) => Ok(done),
            azlin_root::Done::Around(_)
            | azlin_root::Done::LockedDown { .. }
            | azlin_root::Done::PortOpen { .. }
            | azlin_root::Done::PortClosed
            | azlin_root::Done::UpdatesOn
            | azlin_root::Done::Mail(_)
            | azlin_root::Done::Accounts(_)
            | azlin_root::Done::Watch(_) => Err(self.no_answer()),
        }
    }

    /// What the two services of the copy do. Nothing is changed.
    ///
    /// # Errors
    ///
    /// The words of the connection or `azworkspace-orders-<reason>`, as for all orders of this module.
    pub fn look_drive(&self, known: &mut Known, rng: &mut dyn Rng) -> Outcome<Looked> {
        let sent = self.drive(known, Order::Look, &[], rng);
        let Done::Looked(looked) = self.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(looked)
    }

    /// Puts `azdrive` on the server, with its accounts, its folders and both services. A newer one that is there stays. Given again, it changes nothing.
    ///
    /// # Errors
    ///
    /// `azworkspace-install-program-newer`, `azworkspace-drive-program-no-start`, or as [`OwnedServer::look_drive`].
    pub fn bring_drive(&self, known: &mut Known, version: Version, program: &[u8], rng: &mut dyn Rng) -> Outcome<Brought> {
        let server = OwnedServer { limit: self.limit.max(FILE_TIME), ..*self };
        let sent = server.drive(known, Order::Bring { version, sha384: Digest::of(program), bytes: program.len() as u64 }, program, rng);
        let Done::Brought(brought) = server.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(brought)
    }

    /// Tells the server where the drive is. The copying starts when it has the key for the storage.
    ///
    /// # Errors
    ///
    /// As [`OwnedServer::look_drive`].
    pub fn set_drive(&self, known: &mut Known, drive: &Drive, rng: &mut dyn Rng) -> Outcome<Copying> {
        let sent = self.drive(known, Order::SetDrive { drive: drive.clone() }, &[], rng);
        let Done::DriveSet(copying) = self.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(copying)
    }

    /// The mailboxes that are copied from now on. One that is not in the list is not copied any more.
    ///
    /// # Errors
    ///
    /// As [`OwnedServer::look_drive`].
    pub fn set_rules(&self, known: &mut Known, rules: &Rules, rng: &mut dyn Rng) -> Outcome<()> {
        let sent = self.drive(known, Order::SetRules { rules: rules.clone() }, &[], rng);
        let Done::RulesSet = self.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(())
    }

    /// Gives the server its key for the storage. It stays there only when the storage takes it and it can do nothing but add copies of mail. Otherwise
    /// the one from before is in use again, and the words say why.
    ///
    /// # Errors
    ///
    /// `azworkspace-drive-key-<reason>`; `azworkspace-drive-key-stuck` when nobody knows which key is in use. The rest as [`OwnedServer::look_drive`].
    pub fn give_key(&self, known: &mut Known, key: &Key, rng: &mut dyn Rng) -> Outcome<()> {
        let sent = self.drive(known, Order::GiveKey { key: key.clone() }, &[], rng);
        if let Sent::Ended(Ended::Stopped { left: Left::NotKnown | Left::Changed, .. }) = sent {
            return Err(Words::new("azworkspace-drive-key-stuck"));
        }
        let Done::KeyKept = self.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(())
    }

    /// Takes that key off the server. The copying stops, and the mail stays where it is.
    ///
    /// # Errors
    ///
    /// `azworkspace-drive-key-still-running`, or as [`OwnedServer::look_drive`].
    pub fn take_key(&self, known: &mut Known, rng: &mut dyn Rng) -> Outcome<()> {
        let sent = self.drive(known, Order::TakeKey, &[], rng);
        let Done::KeyTaken = self.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(())
    }

    /// Nothing of this mailbox is deleted on the server until [`OwnedServer::go_on_deleting`].
    ///
    /// # Errors
    ///
    /// As [`OwnedServer::look_drive`].
    pub fn stop_deleting(&self, known: &mut Known, address: &str, rng: &mut dyn Rng) -> Outcome<()> {
        let sent = self.drive(known, Order::StopDeleting { address: address_of(address)? }, &[], rng);
        let Done::DeletingStopped = self.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(())
    }

    /// The rule of this mailbox holds again.
    ///
    /// # Errors
    ///
    /// As [`OwnedServer::look_drive`].
    pub fn go_on_deleting(&self, known: &mut Known, address: &str, rng: &mut dyn Rng) -> Outcome<()> {
        let sent = self.drive(known, Order::GoOnDeleting { address: address_of(address)? }, &[], rng);
        let Done::DeletingGoesOn = self.drive_done(sent)? else { return Err(self.no_answer()) };
        Ok(())
    }

    /// Puts every message of `copies` back into the mailbox.
    ///
    /// The mail server takes only so much mail of one mailbox in an hour. When a mailbox has more, that limit is raised for the time of the work.
    ///
    /// # Errors
    ///
    /// The storage or the server did not answer, or `azworkspace-back-<reason>`. What is back stays, and the next run goes on.
    pub fn bring_back_copies(&self, known: &mut Known, address: &str, copies: &mut dyn Copies, rng: &mut dyn Rng, progress: &mut Progress<'_>) -> Outcome<Back> {
        let address = address_of(address)?;
        let mut limits = Limits::Usual;
        let back = self.every_batch(known, &address, copies, rng, progress, &mut limits);
        match limits {
            Limits::Usual => {}
            // when this does not work, the limit stays raised until the next mailbox comes back. Nothing is lost by it
            Limits::Raised => drop(self.set_uploads(known, Uploads::Usual, rng)),
        }
        back
    }

    fn set_uploads(&self, known: &mut Known, uploads: Uploads, rng: &mut dyn Rng) -> Outcome<()> {
        let sent = self.mail(known, azlin_root::mail::Order::SetUploads { uploads }, rng);
        let azlin_root::mail::Done::Uploads(_) = self.mail_done("", sent)? else { return Err(self.no_answer()) };
        Ok(())
    }

    fn every_batch(&self, known: &mut Known, address: &Address, copies: &mut dyn Copies, rng: &mut dyn Rng, progress: &mut Progress<'_>, limits: &mut Limits) -> Outcome<Back> {
        let mut sum = Back::default();
        while let Some(batch) = copies.next_batch()? {
            if batch.messages == 0 {
                continue;
            }
            let mut sent = self.send_batch(known, address, &batch, rng, progress);
            if takes_no_more(&sent) && *limits == Limits::Usual {
                *limits = Limits::Raised;
                self.set_uploads(known, Uploads::Many, rng).map_err(|_| Words::new("azworkspace-back-quota"))?;
                sent = self.send_batch(known, address, &batch, rng, progress);
            }
            let Done::Back(azlin_root::drive::Back { restored, present, failed, copying }) = self.drive_done(sent)? else { return Err(self.no_answer()) };
            match copying {
                Again::AsBefore => {}
                Again::Stands => return Err(Words::new("azworkspace-back-not-started")),
            }
            sum = Back { restored: sum.restored.saturating_add(restored), present: sum.present.saturating_add(present), failed: sum.failed.saturating_add(failed) };
            match (progress.told)(sum, copies.total()) {
                GoOn::Yes => {}
                GoOn::Stop => break,
            }
        }
        Ok(sum)
    }

    /// Sends one batch, again when nobody knows what became of it.
    fn send_batch(&self, known: &mut Known, address: &Address, batch: &Batch, rng: &mut dyn Rng, progress: &mut Progress<'_>) -> SentDrive {
        let (sha384, bytes) = (Digest::of(&batch.frames), batch.frames.len() as u64);
        let (mut lost, mut busy) = (0, 0);
        loop {
            let sent = self.drive(known, Order::BringBack { address: address.clone(), sha384, bytes }, &batch.frames, rng);
            match &sent {
                Sent::NotStarted(_) | Sent::Ended(Ended::NotKnown(_)) if lost + 1 < TRIES => lost += 1,
                Sent::Ended(Ended::Refused(Refusal::Busy)) if busy + 1 < BUSY_TRIES => busy += 1,
                Sent::Ended(Ended::Done(_) | Ended::Refused(_) | Ended::No(_) | Ended::Stopped { .. } | Ended::NotKnown(_))
                | Sent::NotStarted(_)
                | Sent::NotSealed(_)
                | Sent::NoProgram
                | Sent::NoNumber => return sent,
            }
            (progress.wait)(BUSY_WAIT);
        }
    }
}

#[cfg(test)]
#[path = "drive_test.rs"]
mod drive_test;
