//! The orders about the accounts of a server: whose keys sign in over SSH, and how that ends.
//!
//! ```text
//! Look                                       each account with its keys and with what runs for it, and the open connections
//! OwnConnection                              the key that opened the connection of this order
//! LetIn { key: ssh-..., like: SHA256:... }   the key signs in wherever `like` does
//! End { account: clara }                     whatever runs for `clara` ends, and does not start again with the server
//! KeyOpens { key: SHA256:..., opens: only-orders }   the key starts this program and nothing else, not even a shell
//! TakeKeys { keys: [...], keep: SHA256:..., ends: their-accounts }  the keys go out of all key files, and every session of their accounts ends
//! EndSessions { account: deploy, which: old }  the sessions end that the order before should have ended, and nobody else is signed out
//! BringBack { account: clara }               what `End` stopped starts again
//! ```
//!
//! Which keys belong to a person who leaves is decided in the app. When everything of the person's own account ends too, the app sends `End` first: a
//! program that runs can write the key back.
//!
//! Whose session of a shared account it is, nobody asks: the name of a key, of a certificate or of a line in the journal does not prove it. So when somebody
//! leaves who could sign in as `deploy`, everybody is signed out there and signs in again. The one session that stays is the one of the order, known by
//! its process.
//!
//! What this cannot do: put somebody out who was root here and prepared for it. A program of root that writes a key back, another SSH server, or another
//! account of that person stays. A key that comes back is in the list of the next `Look`. And a file that a shell reads when somebody signs in, for example
//! `~/.profile`, is not looked at.

use std::collections::BTreeSet;

use azlin_orders::{Does, Role};
use serde::{Deserialize, Serialize};

use crate::{Seen, Shown, SignIn, SshdNo, UndoNo};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// Who can sign in, and what runs for whom. Nothing is changed.
    Look,
    /// How the connection of this order was signed in. The app asks it with a new key, before it takes the old one away: a config of ssh can name both, and
    /// then the old one could have opened it.
    OwnConnection,
    /// Lets a new key in wherever `like` does. It gets a line in each key file that has `like`, with the same options in front. `like` is the key that the
    /// app signs in with, and the order is refused when it is not in the key file of that account.
    LetIn { key: KeyLine, like: KeyPrint },
    /// What the key `key` of the account that the app signs in with opens from now on. That account has to be root.
    ///
    /// With [`Opens::OnlyOrders`] whoever steals the key gets no shell, and an order needs the signature of an owner or an admin besides. The change goes
    /// back by itself without a yes over a new connection, as a lock down does.
    KeyOpens { key: KeyPrint, opens: Opens },
    /// Takes these keys out of the key files of all accounts, and then ends the sessions that `ends` says, with all programs in them. `keep` is the key of
    /// the app itself. The order is refused when that one would no longer let the app in.
    ///
    /// Which keys went out of which account is written down before the first file changes. A session that does not end is in [`Accounts::old`] of the next
    /// looks, also when the answer to this order was lost.
    TakeKeys { keys: BTreeSet<KeyPrint>, keep: KeyPrint, ends: SessionsOf },
    /// Ends sessions of an account, with all programs in them. The one of the order never ends. The keys, the files and the services of the account stay.
    EndSessions { account: Login, which: Which },
    /// Ends all programs and services of an account. The account, its files and its keys stay. Refused for root and for the account that the app signs in
    /// with.
    End { account: Login },
    /// Starts again what [`Order::End`] stopped.
    BringBack { account: Login },
}

impl Order {
    /// For the record of the orders on the server.
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Order::Look => "accounts-look",
            Order::OwnConnection => "accounts-own-connection",
            Order::LetIn { .. } => "accounts-let-in",
            Order::KeyOpens { .. } => "accounts-key-opens",
            Order::TakeKeys { .. } => "accounts-take-keys",
            Order::EndSessions { .. } => "accounts-end-sessions",
            Order::End { .. } => "accounts-end",
            Order::BringBack { .. } => "accounts-bring-back",
        }
    }

    /// Whether it changes the server.
    #[must_use]
    pub fn does(&self) -> Does {
        match self {
            Order::Look | Order::OwnConnection => Does::Looks,
            Order::LetIn { .. } | Order::KeyOpens { .. } | Order::TakeKeys { .. } | Order::EndSessions { .. } | Order::End { .. } | Order::BringBack { .. } => Does::Changes,
        }
    }

    /// Who may give it at least.
    #[must_use]
    pub fn least(&self) -> Role {
        match self {
            // reads
            Order::Look | Order::OwnConnection => Role::Admin,
            // whoever has the key gets what the app has
            Order::LetIn { .. } => Role::Owner,
            Order::KeyOpens { opens: Opens::Shell, .. } => Role::Owner,
            Order::KeyOpens { opens: Opens::OnlyOrders, .. } => Role::Admin,
            // take SSH keys and programs away, and let nobody in. An admin can take out the SSH key of an owner. The place of the owner in the list of
            // this program stays, and so does the console of the provider
            Order::TakeKeys { .. } | Order::EndSessions { .. } | Order::End { .. } => Role::Admin,
            // starts only what `End` stopped and wrote down, with the settings that it had
            Order::BringBack { .. } => Role::Admin,
        }
    }
}

/// Which sessions end when keys go out of the key files. The one of the order never ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum SessionsOf {
    /// The ones that these keys opened. For a computer that has a new key and gives up its old one: nobody leaves.
    TheseKeys,
    /// Every session of every account that one of the keys could sign in to. For somebody who leaves.
    TheirAccounts,
}

/// Which sessions [`Order::EndSessions`] ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Which {
    /// Every one. For somebody who could come in without a key of the key files, for example with a password.
    Every,
    /// The ones in [`Accounts::old`]: an earlier order should have ended them. Whoever signed in since then goes on working.
    ///
    /// On a server where systemd has no name for a sign-in, the programs whose connection is gone end with them: nobody can say which sign-in they are from.
    Old,
}

/// The name of an account, for example `deploy` or `CORP\clara`. It becomes a part of the path of a crontab, so it has no `/` and no control character.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Login(String);

/// A text that is no name of an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoLogin;

impl std::fmt::Display for NoLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no name of an account")
    }
}

impl std::error::Error for NoLogin {}

impl TryFrom<String> for Login {
    type Error = NoLogin;

    fn try_from(text: String) -> Result<Login, NoLogin> {
        let is_foreign = |letter: char| matches!(letter, '/' | ':') || letter.is_control();
        if text.is_empty() || text.len() > 256 || text.starts_with(['.', '-']) || text.contains(is_foreign) { Err(NoLogin) } else { Ok(Login(text)) }
    }
}

impl From<Login> for String {
    fn from(login: Login) -> String {
        login.0
    }
}

impl Login {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The fingerprint of a public key, as `ssh-keygen -l` and sshd write it: `SHA256:` and 43 characters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct KeyPrint(String);

/// A text that is no such fingerprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoKeyPrint;

impl std::fmt::Display for NoKeyPrint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no fingerprint of a public key")
    }
}

impl std::error::Error for NoKeyPrint {}

impl TryFrom<String> for KeyPrint {
    type Error = NoKeyPrint;

    fn try_from(text: String) -> Result<KeyPrint, NoKeyPrint> {
        let digits = text.strip_prefix("SHA256:").ok_or(NoKeyPrint)?;
        let fits = digits.len() == 43 && digits.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'));
        if fits { Ok(KeyPrint(text)) } else { Err(NoKeyPrint) }
    }
}

impl From<KeyPrint> for String {
    fn from(print: KeyPrint) -> String {
        print.0
    }
}

impl KeyPrint {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a key opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Opens {
    /// Everything that the account may do.
    Shell,
    /// This program, for one order for each connection.
    OnlyOrders,
}

/// A public key as a key file has it: its type and the key, for example `ssh-ed25519 AAAA...`, without options and without a comment.
///
/// The two words have only letters that mean nothing else in such a file. Whether it is a whole key is looked at on the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct KeyLine(String);

/// A text that is no such line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoKeyLine;

impl std::fmt::Display for NoKeyLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no public key")
    }
}

impl std::error::Error for NoKeyLine {}

impl TryFrom<String> for KeyLine {
    type Error = NoKeyLine;

    fn try_from(text: String) -> Result<KeyLine, NoKeyLine> {
        /// The longest key of today with ML-DSA has less than 2000.
        const MOST: usize = 8 << 10;
        let (kind, key) = text.split_once(' ').ok_or(NoKeyLine)?;
        let is_kind = kind.starts_with(|letter: char| letter.is_ascii_lowercase()) && kind.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'@' | b'.'));
        let is_key = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='));
        if is_kind && is_key && text.len() <= MOST { Ok(KeyLine(text)) } else { Err(NoKeyLine) }
    }
}

impl From<KeyLine> for String {
    fn from(line: KeyLine) -> String {
        line.0
    }
}

impl KeyLine {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Accounts(Accounts),
    OwnConnection(By),
    /// The key signs in at the account that the app signs in with. `not`: the other key files that have `like` and could not be written.
    LetIn { not: Vec<Still> },
    /// The key opens this now. [`Opens::OnlyOrders`] waits for the yes, except when it was so before.
    KeyOpens(Opens),
    TookKeys(TookKeys),
    /// What is still there of the sessions that should have ended. Not known: nobody could look.
    EndedSessions { left: Seen<Vec<OldSession>> },
    /// `stays` is what of the account still runs or can start again. Empty: nothing. Not known: it could not be looked at again.
    ///
    /// `stopped` is what [`Order::BringBack`] starts again, also after an earlier [`Order::End`].
    ///
    /// A list that is too long for an answer is not known either.
    Ended { stays: Seen<BTreeSet<Runs>>, stopped: Seen<BTreeSet<Runs>> },
    /// What did not start again. Empty: everything did.
    Back { stays_away: BTreeSet<Runs> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accounts {
    /// The accounts with a key, and the ones whose key files could not be read.
    pub accounts: Vec<Account>,
    pub sign_in: Seen<SignIn>,
    /// How somebody can sign in without a line in a key file.
    pub other_ways: Seen<BTreeSet<OtherWay>>,
    /// The open connections, without the one of this order.
    pub connections: Seen<Vec<Connection>>,
    /// The sessions that should have ended, because [`Order::TakeKeys`] took a key out of their account after they began.
    pub old: Seen<Vec<OldSession>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub login: Login,
    pub whose: Whose,
    pub keys: Vec<Key>,
    /// How many more lines its key files have. An answer has room for a certain number only.
    pub more_keys: usize,
    /// The keys that [`SessionsOf::TheirAccounts`] took out of its files since this program is here. Whoever had one could leave something in the account.
    pub taken: BTreeSet<KeyPrint>,
    /// Its key files that could not be read. One of them can hold more keys.
    pub unread: Vec<Shown>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Whose {
    /// Root, or the account that the app signs in with. [`Order::End`] does not take it.
    ///
    /// `runs` has only what whoever is signed in as it can set up for later: its crontab, its jobs, and the services that it starts itself.
    Ours { runs: Seen<BTreeSet<Runs>> },
    /// Not known: a part of it could not be read, so it can be the account of a service.
    Other { runs: Seen<BTreeSet<Runs>> },
}

/// A line of a key file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Key {
    /// `about` is the type of the key and the words behind it, for example `ssh-ed25519 clara@laptop`.
    Is { print: KeyPrint, about: Shown },
    /// This program does not understand the line, and sshd may. A person has to look at it.
    Unreadable { line: Shown },
}

/// Something that runs for an account or starts by itself.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runs {
    /// A service of the server that runs as the account, or the timer or socket that starts one, for example `site.timer`.
    Unit(Shown),
    /// A service that the account started without root (`systemctl --user`).
    OwnUnit(Shown),
    /// The services of the account start with the server, also when nobody signs in (`loginctl enable-linger`).
    Lingers,
    /// The crontab of the account, or a job for later (`at`).
    Job(Shown),
    /// A file of root with a line that starts something as this account, for example `/etc/cron.d/site`. No order changes it.
    JobOfRoot(Shown),
    /// Another program. In a look only the ones that belong to no SSH connection are listed.
    Program(Shown),
    /// A website that azproxy serves as the account, for example `example.org`. Only a look lists it.
    Website(Shown),
    /// azproxy runs as the account, and the names of its websites could not be read.
    WebsitesNotRead,
}

/// A way in without a line in a key file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OtherWay {
    /// A program tells sshd which keys are good (`AuthorizedKeysCommand`).
    Command(Shown),
    /// Whoever has a certificate of this authority gets in (`TrustedUserCAKeys`).
    Authority(Shown),
    /// Settings for some connections only, for example `Match address 10.0.0.0/8`. For them other key files can count.
    Match(Shown),
}

/// An open SSH connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// The number of its process.
    pub process: u32,
    /// The session that it belongs to: [`OldSession::id`].
    pub session: Shown,
    pub login: Shown,
    pub by: By,
}

/// How a connection was signed in, as sshd wrote it down.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum By {
    Key(KeyPrint),
    /// With a password, for example.
    NoKey,
    /// The journal has no line about it, or it was a certificate: its number and its name say nothing about a line of a key file.
    NotKnown,
}

/// A session that began before a key went out of its account, and that is still there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldSession {
    pub login: Login,
    /// The start of the server and the name, or the number of the process and when it began. No other session ever has the same one.
    pub id: Shown,
    /// The name that systemd gave it, for example `session-12.scope`, or else the number of its process.
    pub name: Shown,
    /// What runs in it, for example `sshd-session` and `bash`, or only `node` when the connection is gone and a program went on.
    pub programs: BTreeSet<Shown>,
    /// The keys that went out.
    pub keys: BTreeSet<KeyPrint>,
}

/// What came of [`Order::TakeKeys`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TookKeys {
    /// Where one of the keys can still be. Empty: they are in no key file any more.
    pub still: Vec<Still>,
    /// The connections of these keys that did not end, and the ones of other accounts of which nobody knows how they were signed in. Not known: nobody can
    /// say which key opened which connection. With [`SessionsOf::TheseKeys`] none was ended then.
    ///
    /// What is left of the sessions of [`SessionsOf::TheirAccounts`] is in [`Accounts::old`].
    pub open: Seen<Vec<Connection>>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Still {
    pub login: Login,
    pub file: Shown,
    pub why: StillWhy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StillWhy {
    /// The file could not be read, so a key can be in it.
    NotRead,
    /// The file could not be written.
    NotWritten,
    /// The key was gone, and it is there again. A program of the account writes it back.
    CameBack,
}

/// Why an order about the accounts was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// The accounts of the server could not be listed.
    Accounts,
    /// More accounts than this program asks sshd about.
    TooMany,
    /// The server has no account with this name.
    NoAccount,
    /// sshd did not say where the keys are.
    Sshd(SshdNo),
    /// It could not be found out which account the app signed in with.
    OwnLogin,
    /// Root, or the account that the app signs in with.
    Ours,
    /// The key of the app is not in the key file of the account that the app signs in with. Without the other keys nobody might get in.
    NotKept,
    /// The order would take the key of the app itself.
    WouldTakeOwn,
    /// The app does not sign in as root. The key file is in a folder of the account, and nothing would bring it back by itself.
    NotAsRoot,
    /// The line of the key has options that this program did not write, for example `from="10.0.0.1"`.
    OtherOptions,
    Undo(UndoNo),
    /// What is to be let in is no whole public key.
    NoKey,
    /// The key file of the account that the app signs in with could not be written. The key is let in nowhere.
    NotWritten,
    /// What runs for the account could not be read.
    Runs,
    /// What is stopped could not be written down first, so nobody could bring it back. Or which key goes out of which account could not, so nobody would
    /// hear of a session that stays.
    NotRecorded,
    /// Nothing of this account was stopped here.
    NothingStopped,
}

#[cfg(test)]
#[path = "accounts_test.rs"]
mod accounts_test;
