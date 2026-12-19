//! What the app asks of a provider that has a programming interface, as one trait. The order
//! engine ([`super::order`]) works against this trait only; each provider is one implementation
//! behind the `Transport` seam of the storage crate, so a test (or the local stack) answers the
//! calls without a network.

use super::model::{CreateRequest, Deleted, Offer, ProviderId, Rdns, ServerView, TokenState};
use crate::words::{Outcome, Words};

/// What `create` came to. It is called at most once per order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Created {
    /// The provider took the order: this server exists (maybe still being made) and costs money.
    Accepted {
        server: ServerView,
        /// The id of the key the app registered at the provider for this server, if it did.
        key_id: Option<String>,
    },
    /// The provider said no, and nothing was made. The words say why.
    Refused(Words),
    /// The call was sent and no answer is known (lost, timed out, a failure on the provider's
    /// side). The app does not send it again: it looks for the server by its name.
    Unknown(Words),
}

/// A provider with a programming interface.
pub trait VmProvider: Send + Sync {
    /// Which provider this is.
    fn id(&self) -> ProviderId;

    /// Whether the token works and may write. It changes nothing at the provider.
    ///
    /// # Errors
    ///
    /// The token is refused, or the provider cannot be reached.
    fn verify_token(&self) -> Outcome<TokenState>;

    /// The sizes and places that fit a small mail server, with price and stock. Changes nothing.
    ///
    /// # Errors
    ///
    /// The provider cannot be reached or its list cannot be read.
    fn catalog(&self) -> Outcome<Vec<Offer>>;

    /// Makes one server: the key is put into the account when the provider wants it there first,
    /// then the server is ordered with that key and no password. A BILLED call: only the order
    /// engine calls it, once.
    fn create(&self, request: &CreateRequest) -> Created;

    /// Whether [`VmProvider::create`] sends [`CreateRequest::user_data`] to the server. When not,
    /// the order carries no host key and the first connection asks for the fingerprint.
    fn takes_user_data(&self) -> bool {
        false
    }

    /// The server with this id. `None` when the provider knows none.
    ///
    /// # Errors
    ///
    /// The provider cannot be reached or its answer cannot be read.
    fn view(&self, id: &str) -> Outcome<Option<ServerView>>;

    /// The server of the app with this name. `None` when there is none. Looks for a lost order.
    ///
    /// # Errors
    ///
    /// The provider cannot be reached or its answer cannot be read.
    fn find(&self, name: &str) -> Outcome<Option<ServerView>>;

    /// Sets the reverse name of the server's IPv4 address to `name`.
    ///
    /// # Errors
    ///
    /// The provider refused, or cannot be reached.
    fn set_rdns(&self, server: &ServerView, name: &str) -> Outcome<Rdns>;

    /// Deletes the server and, when the app registered a key for it, that key. Idempotent: a
    /// server that is gone is [`Deleted::AlreadyGone`].
    ///
    /// # Errors
    ///
    /// The provider refused or cannot be reached.
    fn delete(&self, id: &str, key_id: Option<&str>) -> Outcome<Deleted>;
}
