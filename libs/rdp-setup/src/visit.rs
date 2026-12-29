//! The whole way for a window: which certificate the server shows, the yes of the person, the sign-in, a new password in place of the mailed one, and the
//! line that sets the server up. The certificates that a person said yes to stand in a file, passwords that the app makes in the key store of the system.
//!
//! ```no_run
//! # use azlin_rdp_setup::{Cancel, Contact, Heard, Limits, Login, Renew, Server, Visit};
//! # use azworkspace_core::{key_store::KeyStore, stalwart_plan::Secret, vm::windows::Join};
//! # fn person_says_yes(fingerprint: &str) -> bool { false }
//! # fn accept(machine: &str, code: &str) {}
//! # fn set_up(store: &dyn KeyStore, join: Join<'_>, mailed: Secret) -> Option<()> {
//! let visit = Visit { server: Server::read("198.51.100.7")?, known: "known_remote_desktops".as_ref(), store, limits: Limits::default(), cancel: Cancel::default() };
//! let certificate = match visit.contact().ok()? {
//!     Contact::Known(certificate) => certificate,
//!     Contact::New(certificate) => person_says_yes(&certificate.fingerprint()).then_some(certificate)?,
//!     Contact::Changed { .. } => return None,
//! };
//! let end = visit.set_up(&certificate, &Login::read("Administrator")?, mailed, Renew::Password, &join.line_with_id("9c8a62").ok()?, |heard| match heard {
//!     Heard::Code(code) => accept(join.name, &code),
//!     Heard::Went(event) => println!("{event:?}"),
//!     Heard::NotKept(words) => println!("{words:?}"),
//! });
//! # end.ok().map(drop)
//! # }
//! ```

use std::path::Path;

use azlin_mesh_requests::code_in;
use azworkspace_core::{
    key_store::KeyStore,
    ssh::{known_host_name, pin, pinned_blobs, unpin, HostKey},
    ssh_password::{Kept, Offered},
    stalwart_plan::Secret,
    words::Words,
};
use zeroize::Zeroizing;

use crate::{
    limits::Limits,
    net::{look, run, Cancel, Server},
    outcome::{At, Event, NewPassword, Refusal, Stop, Why},
    script::{base64, Job},
    session::Account,
    tls::Certificate,
};

/// How the file of the certificates names them, beside the names that ssh has for its keys.
const KIND: &str = "x509-remote-desktop";
/// How long the line may take. The machine downloads azci, asks to join and waits up to ten minutes for a yes.
const SECONDS: u32 = 20 * 60;
/// The exit code when no program of the line ran.
const NO_PROGRAM: i32 = 101;

/// Who signs in, as a person types it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    user: String,
    /// The domain in front of the name: `COMPANY` of `COMPANY\anna`.
    domain: Option<String>,
}

impl Login {
    /// Reads `Administrator`, `COMPANY\anna` or `anna@company.example`. `.\anna` is the account `anna` of the server itself.
    #[must_use]
    pub fn read(text: &str) -> Option<Login> {
        let (domain, user) = match text.trim().split_once('\\') {
            Some((".", user)) => (None, user),
            Some((domain, user)) => (Some(domain), user),
            None => (None, text.trim()),
        };
        // the signs that Windows takes in no name
        let good = |name: &str| !name.is_empty() && name.chars().count() <= 256 && !name.chars().any(|sign| sign.is_control() || "\"/\\[]:;|=,+*?<>".contains(sign));
        (good(user) && domain.is_none_or(good)).then(|| Login { user: user.to_string(), domain: domain.map(str::to_string) })
    }

    /// An account of a company network. Its password lives on another server and cannot be changed on this one.
    #[must_use]
    pub fn is_of_domain(&self) -> bool {
        self.domain.is_some() || self.user.contains('@')
    }
}

/// Whether a person said yes to the certificate of the server before.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Contact {
    Known(Certificate),
    /// The first contact: a person compares the fingerprint.
    New(Certificate),
    /// The server shows another certificate than before. Windows makes a new one about every six months, and somebody in between shows another one too: only a
    /// person can tell the two apart.
    Changed { before: Vec<Certificate>, now: Certificate },
}

/// What becomes of the password that was typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renew {
    /// It stays.
    No,
    /// The app makes another one. It is in the key store before the server gets it.
    Password,
}

/// What happens on the way, for the person or for the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    Went(Event),
    /// The machine asks to join the network, with this code of six digits. It came over the connection to the server, so a request with the same code is the
    /// one of this server.
    Code(String),
    /// The certificate or the new password could not be kept. The set-up goes on.
    NotKept(Words),
}

/// How the line ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Exit {
    Worked,
    /// No program of the line ran, for example because the download failed.
    NoProgram,
    Failed(i32),
}

/// Why nothing was set up.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Fault {
    Stopped(Stop),
    /// The key store gave no answer, so the server was not asked.
    Store(Words),
    /// A new password was wanted for an account of a company network.
    OfDomain,
}

/// One server that is set up.
pub struct Visit<'a> {
    pub server: Server,
    /// The file with the certificates that a person said yes to.
    pub known: &'a Path,
    pub store: &'a dyn KeyStore,
    pub limits: Limits,
    pub cancel: Cancel,
}

/// The password of one sign-in.
enum Way<'a> {
    /// The one of the person, and the one that replaces it.
    Typed { password: &'a Secret, new: Option<&'a Secret> },
    /// One that the app made at an earlier visit.
    Own(&'a Secret),
}

impl Visit<'_> {
    /// Fetches the certificate of the server, without a sign-in, and compares it with the ones of before.
    ///
    /// # Errors
    ///
    /// Why the server showed none.
    pub fn contact(&self) -> Result<Contact, Stop> {
        let now = look(&self.server, &self.limits, &self.cancel)?.certificate;
        let before = pinned_blobs(self.known, &self.server.host, self.server.port);
        Ok(if before.is_empty() {
            Contact::New(now)
        } else if before.iter().any(|der| der == now.der()) {
            Contact::Known(now)
        } else {
            Contact::Changed { before: before.iter().filter_map(|der| Certificate::read(der)).collect(), now }
        })
    }

    /// Signs in and runs `line`. `agreed` is the certificate that the person said yes to; it is kept once the server has proved that it is its own. When the
    /// server refuses the typed password, the ones that the app made for this login at earlier visits are tried.
    ///
    /// # Errors
    ///
    /// Why the line did not run to its end.
    pub fn set_up(&self, agreed: &Certificate, login: &Login, typed: Secret, renew: Renew, line: &str, mut tell: impl FnMut(Heard)) -> Result<Exit, Fault> {
        let kept = Kept::login(&login.user, &self.server.host, self.server.port);
        let own = kept.passwords(self.store).map_err(Fault::Store)?;
        let new = match renew {
            Renew::Password if login.is_of_domain() => return Err(Fault::OfDomain),
            Renew::Password => Some(kept.offer(self.store).map_err(Fault::Store)?),
            Renew::No => None,
        };
        let mut signed_in = false;
        let mut end = self.go(agreed, login, &kept, &Way::Typed { password: &typed, new: new.as_ref().map(Offered::password) }, line, &mut signed_in, &mut tell);
        for password in own.iter().filter(|own| **own != typed) {
            if !matches!(&end, Err(Stop { why: Why::Refused(Refusal::Password), .. })) {
                break;
            }
            end = self.go(agreed, login, &kept, &Way::Own(password), line, &mut signed_in, &mut tell);
        }
        // a password that no server has heard of opens nothing
        if let (false, Some(Offered::New(_))) = (signed_in, &new) {
            if let Err(words) = kept.withdraw(self.store) {
                tell(Heard::NotKept(words));
            }
        }
        match end.map_err(Fault::Stopped)? {
            0 => Ok(Exit::Worked),
            NO_PROGRAM => Ok(Exit::NoProgram),
            code => Ok(Exit::Failed(code)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn go(&self, agreed: &Certificate, login: &Login, kept: &Kept, way: &Way<'_>, line: &str, signed_in: &mut bool, tell: &mut dyn FnMut(Heard)) -> Result<i32, Stop> {
        let text = |secret: &Secret| Zeroizing::new(secret.expose().to_string());
        let (password, new) = match way {
            Way::Typed { password, new } => (text(password), new.map(text)),
            Way::Own(password) => (text(password), None),
        };
        let job = Job::new(line, new, SECONDS).map_err(|no| Stop { at: At::Greeting, why: Why::Job(no), picture: None })?;
        let account = Account { user: login.user.clone(), domain: login.domain.clone(), password };
        run(&self.server, agreed.hash(), account, job, &self.limits, &self.cancel, |event| {
            let stored = match (&event, way) {
                (Event::SignedIn(_), Way::Typed { .. }) => {
                    *signed_in = true;
                    self.remember(agreed)
                }
                (Event::SignedIn(_), Way::Own(password)) => {
                    *signed_in = true;
                    self.remember(agreed).and(kept.settle(self.store, password))
                }
                (Event::NewPassword(NewPassword::Done), Way::Typed { new: Some(new), .. }) => kept.settle(self.store, new),
                (Event::NewPassword(NewPassword::Refused), Way::Typed { new: Some(_), .. }) => kept.withdraw(self.store),
                // the script speaks of a new password only when it got one
                (Event::NewPassword(_), Way::Typed { new: None, .. } | Way::Own(_)) => Ok(()),
                (Event::Desktop | Event::Trying(_) | Event::Started | Event::Asking | Event::Running | Event::Said(_), _) => Ok(()),
            };
            let code = if let Event::Said(text) = &event { code_in(text) } else { None };
            tell(Heard::Went(event));
            if let Err(words) = stored {
                tell(Heard::NotKept(words));
            }
            if let Some(code) = code {
                tell(Heard::Code(code));
            }
        })
    }

    /// Keeps the certificate in place of the one of before.
    fn remember(&self, certificate: &Certificate) -> Result<(), Words> {
        let Server { host, port } = &self.server;
        if pinned_blobs(self.known, host, *port).iter().any(|der| der == certificate.der()) {
            return Ok(());
        }
        unpin(self.known, host, *port)?;
        let line = format!("{} {KIND} {}", known_host_name(host, *port), base64(certificate.der()));
        pin(self.known, &HostKey { line, algorithm: KIND.to_string(), fingerprint: certificate.fingerprint() })
    }
}

#[cfg(test)]
#[path = "visit_test.rs"]
mod visit_test;
