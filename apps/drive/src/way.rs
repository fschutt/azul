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

use azcloud_kit::{operators::OperatorProblem, SharedKeyring, TokenError, TokenServer};
use azul_appkit::l10n::{t_text, Phrase, Text};
use azul_storage::{config::OPERATOR_PREFIX, operator::OperatorTrust};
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

/// The way to one token server: its address, and the transport that carries requests to its hosts and to no other.
pub(crate) struct Way {
    url: String,
    transport: AzulTransport,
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
            return Ok(Way { url: place.to_string(), transport: AzulTransport::azlin(USER_AGENT) });
        };
        let operator = keyring.operators().get(id).map_err(|why| TokenError::Config(t_text(&problem_text(&why))))?;
        Ok(Way::of(operator.trust()))
    }

    fn of(operator: &OperatorTrust) -> Way {
        Way { url: operator.token_server().to_string(), transport: AzulTransport::operator(USER_AGENT, operator) }
    }

    /// The token server.
    ///
    /// # Errors
    ///
    /// An address that no token server has.
    pub(crate) fn server(&self) -> Result<TokenServer<'_>, TokenError> {
        TokenServer::new(&self.url, &self.transport)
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
                .map(|operator| Way::of(&operator))
                .map_err(|why| TokenError::Config(t_text(&problem_text(&why)))),
        }
    }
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
