//! What a server told, and nobody has proven.

use crate::{bad::Bad, body::Body};

/// A value that came from a server and that no signature covers. Whoever has one has to say what he takes it for.
///
/// Example: `object_list` leaves out a pack. A program that tidies up and believes "it is not on the server" deletes the only copy. So the functions
/// that delete, overwrite, trust a key or call a file safe take checked types only: what `azlin_space_log`, `azlin_chain` or the signed receipts say.
/// There is no `From` out of a `Claimed`, and no `Deref`: a search for the three names below finds every place that believes a server.
///
/// It holds for refusals and for the news of a `watch` as well. "Your device was removed" without its proof
/// ([`crate::verbs::RightProof`]) leads to the next server, and never to an empty disk.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claimed<T>(T);

impl<T> Claimed<T> {
    pub const fn of(told: T) -> Claimed<T> {
        Claimed(told)
    }

    /// To show it to a person, or to write it into a log for people.
    #[must_use]
    pub const fn to_show(&self) -> &T {
        &self.0
    }

    /// To decide what to ask next, whom, and how much to read for it.
    #[must_use]
    pub const fn to_ask_next(&self) -> &T {
        &self.0
    }

    /// To hand it to the function that checks it. What counts afterwards is what that function gives back.
    #[must_use]
    pub fn to_check(self) -> T {
        self.0
    }
}

impl<T: Body> Claimed<T> {
    /// A body as a server sent it.
    ///
    /// # Errors
    ///
    /// See [`Body::read`].
    pub fn read(bytes: &[u8]) -> Result<Claimed<T>, Bad> {
        T::read(bytes).map(Claimed)
    }
}
