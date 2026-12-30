//! Where a request of a drive goes: to Azlin's token server, or to the one of the storage operator the drive is from.
//!
//! The window and its jobs name a token server with one text, its place: the address of Azlin's token server (the one of
//! this run), or `operator:<id>`, as the kit's own records do ([`TokenServer::reference`]). The address of an operator is
//! never in that text. It comes from the card the person confirmed, read on the worker thread when the request is made
//! ([`Way::to`]), so no file and no answer sends a drive's token to an address of its choice. An operator that is not on
//! this computer is a question for the person ([`problem_text`]), and never another server.
//!
//! The window opens drives itself and never waits for the keyring: a worker leaves the operators it read in
//! [`KnownOperators`], and the window takes them from there.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azcloud_kit::{
    operators::OperatorProblem, prices::SeenSigners, AzlinSession, SharedKeyring, TokenError, TokenServer, Zeroizing,
};
use azul_appkit::l10n::{t_text, Phrase, Text};
use azul_storage::{
    config::{keyring_key, OPERATOR_PREFIX},
    operator::OperatorTrust,
};
use azul_storage_azul::azul_transport::AzulTransport;

use crate::USER_AGENT;

/// The place of the storage operator `id`.
pub(crate) fn place_of(id: &str) -> String {
    format!("{OPERATOR_PREFIX}{id}")
}

/// The storage operator the place names; `None`: Azlin.
pub(crate) fn operator_of(place: &str) -> Option<&str> {
    place.trim().strip_prefix(OPERATOR_PREFIX)
}

/// Whose a drive is, as its drive token in the keyring of this computer says.
#[derive(Debug, PartialEq, Eq)]
enum Whose {
    Azlins,
    Operators(String),
    /// This computer keeps no token of the drive.
    Unknown,
}

fn whose(drive_id: &str, keyring: &SharedKeyring) -> Result<Whose, TokenError> {
    let text = keyring.get(&keyring_key(drive_id)).map_err(|why| TokenError::Config(why.to_string()))?;
    let Some(text) = text.map(Zeroizing::new) else {
        return Ok(Whose::Unknown);
    };
    let session = AzlinSession::from_keyring_secret_without_credentials(&text)?;
    if session.drive_id != drive_id || session.drive_token.is_empty() {
        return Ok(Whose::Unknown);
    }
    Ok(match session.operator()? {
        Some(operator) => Whose::Operators(operator.to_string()),
        None => Whose::Azlins,
    })
}

/// What a request does when this computer keeps no token of the drive, so that only the list of drives says whose it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WithoutToken {
    /// It is not sent: nobody pressed for it, or nobody was told where it goes.
    Refused,
    /// It goes: the person read the seller's name and pressed.
    Told,
}

/// Holds `place`, which is what drives.json says, against the drive's own token. That file is one any program of the person
/// can write. A drive token names its operator and is refused by itself; the issue key of a payment and the signature of
/// a recovery code do not, and go nowhere before this.
///
/// # Errors
///
/// The two do not agree; or this computer keeps no token of the drive, or cannot read it, and `without` says no.
fn agrees(drive_id: &str, place: &str, keyring: &SharedKeyring, without: WithoutToken) -> Result<(), TokenError> {
    let whose = match (whose(drive_id, keyring), without) {
        (Ok(whose), _) => whose,
        (Err(_), WithoutToken::Told) => Whose::Unknown,
        (Err(why), WithoutToken::Refused) => return Err(why),
    };
    let same = match (&whose, without) {
        (Whose::Azlins, _) => operator_of(place).is_none(),
        (Whose::Operators(id), _) => operator_of(place) == Some(id.as_str()),
        (Whose::Unknown, WithoutToken::Told) => true,
        (Whose::Unknown, WithoutToken::Refused) => {
            return Err(TokenError::SignIn(format!("this device keeps no session of the drive {drive_id}")));
        }
    };
    if same {
        Ok(())
    } else {
        Err(TokenError::Config(t_text(&Text::key("azdrive-operators-mismatch"))))
    }
}

/// The way to one token server: its address, and the transport that carries requests to its hosts and to no other.
pub(crate) struct Way {
    url: String,
    transport: AzulTransport,
    /// Which map key signed the last prices of a service, in the keyring of this computer.
    signers: SeenSigners,
}

impl Way {
    /// The way to the token server at `place`. Blocking: it reads the operator's card with `keyring`. For Azlin nothing
    /// is read.
    ///
    /// # Errors
    ///
    /// The operator is not on this computer, or its card is not the confirmed one any more.
    pub(crate) fn to(place: &str, keyring: &SharedKeyring) -> Result<Way, TokenError> {
        let Some(id) = operator_of(place) else {
            return Ok(Way {
                url: place.to_string(),
                transport: AzulTransport::azlin(USER_AGENT),
                signers: keyring.signers(),
            });
        };
        let operator = keyring.operators().get(id).map_err(|why| TokenError::Config(t_text(&problem_text(&why))))?;
        Ok(Way::of(operator.trust(), keyring))
    }

    /// The way for what belongs to the drive `drive_id` and does not say by itself whose it is: the issue key of its payment,
    /// the signature of its recovery code. Blocking.
    ///
    /// # Errors
    ///
    /// As [`Way::to`]; and `place` is not the one of the drive's own token ([`WithoutToken`]).
    pub(crate) fn of_drive(
        drive_id: &str,
        place: &str,
        keyring: &SharedKeyring,
        without: WithoutToken,
    ) -> Result<Way, TokenError> {
        agrees(drive_id, place, keyring, without)?;
        Way::to(place, keyring)
    }

    fn of(operator: &OperatorTrust, keyring: &SharedKeyring) -> Way {
        Way {
            url: operator.token_server().to_string(),
            transport: AzulTransport::operator(USER_AGENT, operator),
            signers: keyring.signers(),
        }
    }

    /// The token server.
    ///
    /// # Errors
    ///
    /// An address that no token server has.
    pub(crate) fn server(&self) -> Result<TokenServer<'_>, TokenError> {
        TokenServer::new(&self.url, &self.transport).map(|server| server.with_signers(self.signers.clone()))
    }

    /// What carries the requests.
    pub(crate) fn transport(&self) -> &AzulTransport {
        &self.transport
    }
}

/// The storage operators whose cards a worker thread read since the start. The clones are one list.
#[derive(Clone, Default)]
pub(crate) struct KnownOperators(Arc<Mutex<HashMap<String, OperatorTrust>>>);

impl KnownOperators {
    fn list(&self) -> MutexGuard<'_, HashMap<String, OperatorTrust>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The operator `id`, if it was read.
    pub(crate) fn get(&self, id: &str) -> Option<OperatorTrust> {
        self.list().get(id).cloned()
    }

    /// Keeps the operator that a card names.
    pub(crate) fn learn(&self, operator: &OperatorTrust) {
        self.list().insert(operator.id().to_string(), operator.clone());
    }

    /// The person took the operator `id` off this computer.
    pub(crate) fn forget(&self, id: &str) {
        self.list().remove(id);
    }

    /// Reads the operator `id` with `keyring` and keeps it. Blocking.
    ///
    /// # Errors
    ///
    /// It is not on this computer, or its card is not the confirmed one any more: it is kept no longer then. Or the
    /// keyring did not answer.
    pub(crate) fn read(&self, id: &str, keyring: &SharedKeyring) -> Result<OperatorTrust, OperatorProblem> {
        match keyring.operators().get(id) {
            Ok(operator) => {
                self.learn(operator.trust());
                Ok(operator.trust().clone())
            }
            Err(why) => {
                match &why {
                    OperatorProblem::NotAdded { .. } | OperatorProblem::CardMissing { .. } => self.forget(id),
                    OperatorProblem::Unreadable(_) => {}
                }
                Err(why)
            }
        }
    }

    /// [`Way::to`], and the operator is kept: for the jobs that make a drive the window opens.
    ///
    /// # Errors
    ///
    /// As [`Way::to`].
    pub(crate) fn way(&self, place: &str, keyring: &SharedKeyring) -> Result<Way, TokenError> {
        match operator_of(place) {
            None => Way::to(place, keyring),
            Some(id) => self
                .read(id, keyring)
                .map(|operator| Way::of(&operator, keyring))
                .map_err(|why| TokenError::Config(t_text(&problem_text(&why)))),
        }
    }

    /// [`Way::of_drive`], and the operator is kept.
    ///
    /// # Errors
    ///
    /// As [`Way::of_drive`].
    pub(crate) fn way_of_drive(
        &self,
        drive_id: &str,
        place: &str,
        keyring: &SharedKeyring,
        without: WithoutToken,
    ) -> Result<Way, TokenError> {
        agrees(drive_id, place, keyring, without)?;
        self.way(place, keyring)
    }
}

/// Where a recovery code's signature goes, for every dialog that asks for the code ([`WithoutToken::Told`]): Azlin, or the
/// operator `id` with its fingerprint, and with its name when a worker read its card.
pub(crate) fn goes_to(id: Option<&str>, known: &KnownOperators) -> Text {
    let named = match id {
        None => String::from("Azlin"),
        Some(id) => {
            let mark = azcloud_kit::operators::fingerprint(id);
            match known.get(id) {
                Some(operator) => format!("{} ({mark})", operator.name()),
                None => mark,
            }
        }
    };
    Text::from(Phrase::new("azdrive-operators-goes-to").arg("operator", named))
}

/// Why the operator of a drive cannot be asked, as the window says it.
pub(crate) fn problem_text(problem: &OperatorProblem) -> Text {
    let mark = problem.fingerprint().unwrap_or_default();
    match problem {
        OperatorProblem::NotAdded { .. } => {
            Text::from(Phrase::new("azdrive-operators-not-added").arg("fingerprint", mark))
        }
        OperatorProblem::CardMissing { name, .. } => Text::from(
            Phrase::new("azdrive-operators-card-missing").arg("name", name.clone()).arg("fingerprint", mark),
        ),
        OperatorProblem::Unreadable(why) => {
            Text::from(Phrase::new("azdrive-operators-failed").arg("why", why.to_string()))
        }
    }
}

#[cfg(test)]
#[path = "way_test.rs"]
mod way_test;
