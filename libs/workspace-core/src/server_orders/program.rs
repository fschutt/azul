//! The orders about the program of the mail server. What the app makes of the answers is in [`crate::mail_setup`] and [`crate::mail_upgrade`].

use std::time::Duration;

pub use azlin_root::mail::{
    program::{
        Answers, Certificate, Data, Difference, Domain, Done, Is, KeyKind, Listener, Machine, Order, Part, Program, PublicKey, Runs, Stand, Step, Trouble, Upgrade, Version,
        Waiting, FILE_MOST,
    },
    Address,
};
use azlin_root::mail::{program::No, Order as MailOrder};

use super::{Known, OwnedServer, Rng};
use crate::words::{Outcome, Words};

/// How long a program may take on its way, or a mail server that first copies the mail of an older version. At 200 kbit a second a program is there in time.
pub(super) const FILE_TIME: Duration = Duration::from_secs(3600);

impl OwnedServer<'_> {
    /// Gives an order about the program of the mail server. `file` is the archive of [`Order::Bring`], and empty for every other order.
    ///
    /// # Errors
    ///
    /// The words of the connection, `azworkspace-orders-<reason>`, or why the server did not do it.
    pub fn mail_program(&self, known: &mut Known, order: Order, file: &[u8], rng: &mut dyn Rng) -> Outcome<Done> {
        let limit = match &order {
            // the mail of an older version is copied first, and the server goes on with it when nobody waits any more
            Order::SetUp { .. } | Order::Bring { .. } => self.limit.max(FILE_TIME),
            Order::LookAtMachine
            | Order::Look { .. }
            | Order::Upgrade { .. }
            | Order::GetCertificate { .. }
            | Order::Restart
            | Order::DeleteOldData
            | Order::ShowAdministrator
            | Order::TakeAway => self.limit,
        };
        let domain = match &order {
            Order::Look { domain, .. } | Order::SetUp { domain, .. } | Order::GetCertificate { domain, .. } => domain.to_string(),
            Order::LookAtMachine | Order::Bring { .. } | Order::Upgrade { .. } | Order::Restart | Order::DeleteOldData | Order::ShowAdministrator | Order::TakeAway => String::new(),
        };
        let server = OwnedServer { limit, ..*self };
        let sent = server.with(|sender| sender.own(known, azlin_root::Order::Mail(MailOrder::Program(order)), file, rng));
        let azlin_root::mail::Done::Program(done) = server.mail_done(&format!("@{domain}"), sent)? else { return Err(self.no_answer()) };
        Ok(done)
    }

    pub(super) fn of_program_no(&self, domain: &str, no: No) -> Words {
        match no {
            No::Archive => Words::new("azworkspace-install-archive"),
            No::OtherVersion | No::DoesNotStart => self.words("azworkspace-mail-program-no-start"),
            No::NoRoom => self.words("azworkspace-orders-no-room"),
            No::FolderClosed => self.words("azworkspace-mail-program-opt-closed"),
            No::OtherRuns(version) => self.words("azworkspace-mail-program-other").arg("version", version),
            No::OtherService => self.words("azworkspace-mail-program-not-ours"),
            No::PortTaken(port) => self.words("azworkspace-mail-program-port").arg("port", port),
            No::PortsNotKnown => self.words("azworkspace-lock-ports-not-known"),
            No::NotLockedDown => self.words("azworkspace-mail-program-lock-first"),
            No::FirstStart => Words::new("azworkspace-install-recovery"),
            No::NoDomain => Words::new("azworkspace-mail-no-domain").arg("domain", domain),
            No::Upgrading => self.words("azworkspace-mail-program-upgrading"),
            No::NotNewer => self.words("azworkspace-mail-program-not-newer"),
            No::DataElsewhere => self.words("azworkspace-mail-program-data-elsewhere"),
            No::OlderThanData(version) => self.words("azworkspace-mail-program-older-than-mail").arg("version", version),
            No::DataNotKnown => self.words("azworkspace-mail-program-mail-not-known"),
            No::NotWritten | No::NotBrought | No::NoAccount | No::NotAtStart | No::Setting(_) | No::UpgradeNotKnown | No::RoomNotKnown => self.refused(&no),
        }
    }
}

#[cfg(test)]
#[path = "program_test.rs"]
mod program_test;
