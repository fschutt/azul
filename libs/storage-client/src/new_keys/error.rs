//! Why no key is made and none is sealed.

use azlin_keys::strong::StrongError;
use azlin_spaces::Grantee;

use crate::{
    enroll::NoKeys,
    signed_in::{BadList, NoSpaceKey},
};

/// Why this device makes no key and seals none. In every case nothing was sent.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoNewKey {
    /// This device is not in the team, or its hold is not over.
    #[error("this device is not in the account")]
    NotIn,
    /// The servers signed the end of a list more than ten minutes ago, or it was not read at all. Somebody can be out
    /// since then, and he would get the key. The lists are read again first.
    #[error("the list of members was read too long ago")]
    ListsOld,
    /// The lists do not say it: this device has not read enough of them.
    #[error("the lists of the account were not read far enough")]
    ListsShort,
    /// This device does not have the newest key of the space itself. Example: it was off for a week, and key 8 was made
    /// meanwhile. It writes nothing into the space until somebody has sealed key 8 to its person.
    #[error(transparent)]
    NotMine(#[from] NoSpaceKey),
    /// The rules of the space do not take the entry, for example because the person does not manage the space. The
    /// servers would say the same, so it is not sent.
    #[error("the space does not allow a new key: {0}")]
    Refused(BadList),
    /// The table with the ends of the logs is of another space, or it was signed too long ago.
    #[error("the ends of the logs were read too long ago")]
    EndsOld,
    /// Somebody of another account is in the space, and the log of his account was not read. Without it nobody can say
    /// which key is his.
    #[error("the account of a guest was not read: {guest:?}")]
    GuestNotRead { guest: Grantee },
    /// Every number is used.
    #[error("the list of this space is full")]
    Full,
    #[error(transparent)]
    Keys(#[from] NoKeys),
    /// The entry or an envelope is longer than a message may be.
    #[error("the new key does not fit into a message")]
    TooLong,
}

impl From<StrongError> for NoNewKey {
    fn from(why: StrongError) -> NoNewKey {
        NoNewKey::Keys(why.into())
    }
}
