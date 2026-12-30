//! The mail server of a site, as its owner set it. It is one file beside the secrets of the site, so that a password is never kept for
//! another server than the one it was typed for. It is read for each mail: a change holds from the next one on, and the app goes on.

use std::{fs, io};

use azdrive_cli::tools::exit::{self, Failure};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::{
    relay::store::{secret_read, secret_write},
    store::Store,
    visitor::access::Mail,
};

/// The file, in the folder of the secrets of the site.
pub(crate) static FILE: &str = "AZL_MAIL";
/// The recipients in one hour when the owner says nothing, and the most he can say.
pub const PER_HOUR: u64 = 200;
pub const MOST_PER_HOUR: u64 = 100_000;

/// What becomes of the mails of a preview: somebody tries a shop there, and its customers get no mail unless the owner wants it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Previews {
    /// The app hears that they were taken, and nobody gets them.
    #[default]
    Hold,
    /// They go out like the ones of the site.
    Send,
}

impl Previews {
    pub const ALL: [Previews; 2] = [Previews::Hold, Previews::Send];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Previews::Hold => "hold",
            Previews::Send => "send",
        }
    }

    /// The one with this word; `None` is a word that this version does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Previews> {
        Previews::ALL.into_iter().find(|previews| previews.word() == word)
    }
}

/// How a site sends mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailSettings {
    pub server: Mail,
    /// The recipients in one hour.
    pub per_hour: u64,
    pub previews: Previews,
}

impl MailSettings {
    /// The settings as JSON; without `secrets`, the password is the word `true` when there is one.
    #[must_use]
    pub fn to_json(&self, secrets: bool) -> Value {
        json!({ "server": self.server.to_json(secrets), "per_hour": self.per_hour, "previews": self.previews.word() })
    }

    /// Reads the settings; a password that is `true` or left out is the one of `before` when the server and the user are the same.
    ///
    /// # Errors
    ///
    /// A sentence for the first thing that is wrong.
    pub fn from_json(value: &Value, before: Option<&MailSettings>) -> Result<MailSettings, String> {
        let server = value.get("server").ok_or("the mail server is missing")?;
        let server = Mail::from_json(server, before.map(|before| &before.server)).map_err(|refusal| refusal.text)?;
        if server.user.is_some() != server.password.is_some() {
            return Err("a mail server with a login needs the user and the password".to_string());
        }
        let per_hour = match value.get("per_hour") {
            None | Some(Value::Null) => PER_HOUR,
            Some(number) => number.as_u64().filter(|number| (1..=MOST_PER_HOUR).contains(number)).ok_or_else(|| format!("the mails in one hour are a number from 1 to {MOST_PER_HOUR}"))?,
        };
        let previews = match value.get("previews") {
            None | Some(Value::Null) => Previews::default(),
            Some(word) => word.as_str().and_then(Previews::of_word).ok_or("the mails of the previews are hold or send")?,
        };
        Ok(MailSettings { server, per_hour, previews })
    }
}

/// How the mail of a site stands.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Stand {
    NotSetUp,
    Set(Box<MailSettings>),
    /// The file is there and is not what this program wrote.
    Unreadable { why: String },
}

/// The kinds of [`Stand`], for another program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    NotSetUp,
    Set,
    Unreadable,
}

impl Is {
    pub const ALL: [Is; 3] = [Is::NotSetUp, Is::Set, Is::Unreadable];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Is::NotSetUp => "not-set-up",
            Is::Set => "set",
            Is::Unreadable => "unreadable",
        }
    }

    /// The one with this word; `None` is a word that this version does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Is> {
        Is::ALL.into_iter().find(|is| is.word() == word)
    }
}

impl Stand {
    #[must_use]
    pub const fn is(&self) -> Is {
        match self {
            Stand::NotSetUp => Is::NotSetUp,
            Stand::Set(_) => Is::Set,
            Stand::Unreadable { .. } => Is::Unreadable,
        }
    }
}

/// How the mail of `host` stands, in the folder `root` of a proxy.
pub fn stand(store: &Store, host: &str) -> Stand {
    let secrets = store.secrets_dir();
    match fs::symlink_metadata(secrets.join(host).join(FILE)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Stand::NotSetUp,
        Err(error) => return Stand::Unreadable { why: error.to_string() },
        Ok(_) => {}
    }
    let read = secret_read(&secrets, host, FILE).map_err(|failure| failure.message).and_then(|bytes| {
        let bytes = Zeroizing::new(bytes);
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| "the file of the mail settings is damaged".to_string())?;
        MailSettings::from_json(&value, None)
    });
    match read {
        Ok(settings) => Stand::Set(Box::new(settings)),
        Err(why) => Stand::Unreadable { why },
    }
}

/// Keeps the settings.
///
/// # Errors
///
/// A usage failure for a name that is none, the failures of the disk.
pub fn keep(store: &Store, host: &str, settings: &MailSettings) -> Result<(), Failure> {
    let text = Zeroizing::new(settings.to_json(true).to_string());
    secret_write(&store.secrets_dir(), host, FILE, text.as_bytes()).map(|_| ())
}

/// Takes the settings away.
///
/// # Errors
///
/// The failures of the disk.
pub fn forget(store: &Store, host: &str) -> Result<(), Failure> {
    if !crate::store::valid_site_name(host) {
        return Err(Failure::new(exit::USAGE, "mail", format!("{host:?} is no host name")));
    }
    let file = store.secrets_dir().join(host).join(FILE);
    match fs::remove_file(&file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(Failure::io(&file.display().to_string(), &error)),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;
