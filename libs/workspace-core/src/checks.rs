//! The check list: the one model behind every health line the app shows (a server, a domain, the
//! mail of a company). A check has an id, a level, plain words and, when the app can mend it, a
//! fix. The app draws one row per check; a Fix button runs the fix.

use serde::{Deserialize, Serialize};

use crate::words::Words;

/// How bad it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level {
    /// Fine.
    Ok,
    /// Works, but could be better (or could not be asked).
    Warn,
    /// Does not work.
    Fail,
}

/// What the app can do about a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fix {
    /// Start the mail service again.
    RestartService,
    /// Open the mail ports in the server's firewall.
    OpenPorts,
    /// Put the records into DNS (the link to the provider, or the list to copy).
    AddDnsRecords,
    /// Only the company that hosts the server can do this one (the reverse name): the row says so,
    /// the app has no button.
    AtTheHost,
    /// Ask for a certificate.
    GetCertificate,
    /// Install again (the steps that ran are not run again).
    InstallAgain,
    /// The server does not know the key: the person signs in once with the password, and the key is put there.
    AddKey,
    /// The last change of a network is sent to its servers again.
    SendAgain,
    /// The keys of this computer go into a backup.
    SaveBackup,
    /// The server takes no passwords any more. A question comes first.
    PasswordsOff,
    /// The login gets a new password, which the app keeps.
    NewPassword,
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// A stable name of what is checked: `service`, `port-25`, `dns-mx`, `certificate`.
    pub id: String,
    pub level: Level,
    /// What to show, in plain words.
    pub words: Words,
    pub fix: Option<Fix>,
}

impl Check {
    #[must_use]
    pub fn new(id: &str, level: Level, words: Words) -> Check {
        Check { id: id.to_string(), level, words, fix: None }
    }

    /// With a fix.
    #[must_use]
    pub fn fixed_by(mut self, fix: Fix) -> Check {
        self.fix = Some(fix);
        self
    }
}

/// The worst level of a list (`Ok` for an empty one).
#[must_use]
pub fn worst(checks: &[Check]) -> Level {
    checks.iter().map(|c| c.level).max().unwrap_or(Level::Ok)
}
