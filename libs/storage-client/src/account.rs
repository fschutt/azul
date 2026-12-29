//! For whom the client speaks.

use std::{
    fmt,
    sync::{Arc, Mutex},
};

use azlin_creds::refresh::RefreshRequest;
use azlin_regbase::{Challenge, Exporter};
use azlin_wire::verbs::HelloBody;

use crate::turns::held;

/// The person and the device, as the program knows them. The keys stay with the program: in the
/// keychain of the system, for example.
///
/// Both functions run on a thread that may wait for a keychain or a person.
pub trait Account: Send + Sync {
    /// Who this device is: its credential, and its signature over the exporter
    /// (`azlin_regbase::sign_hello_proof`). It is asked once for each new connection. The exporter
    /// belongs to that connection alone, so the signature is worth nothing on another one.
    ///
    /// # Errors
    ///
    /// There is no credential, or the key cannot be used now.
    fn hello(&self, exporter: &Exporter) -> Result<HelloBody, NoCredential>;

    /// The question for a new credential, for [`Client::refresh`](crate::Client::refresh). The
    /// challenge is of the connection that the question goes over; a request with the token of the
    /// device does not need it.
    ///
    /// # Errors
    ///
    /// There is no token, or the key cannot be used now.
    fn renewal(&self, challenge: &Challenge) -> Result<RefreshRequest, NoCredential>;
}

/// The program could not say who it is, for example because the keychain is locked. The client asks
/// again with the next question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoCredential;

impl fmt::Display for NoCredential {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("this device cannot say who it is now")
    }
}

impl std::error::Error for NoCredential {}

/// The account of a client. Empty: the client is a stranger, and a node answers him with the state
/// of its health and the public part of the map only.
pub(crate) struct Speaker(Mutex<Option<Arc<dyn Account>>>);

impl Speaker {
    pub(crate) const fn nobody() -> Speaker {
        Speaker(Mutex::new(None))
    }

    pub(crate) fn set(&self, account: Option<Arc<dyn Account>>) {
        *held(&self.0) = account;
    }

    pub(crate) fn now(&self) -> Option<Arc<dyn Account>> {
        held(&self.0).clone()
    }
}
