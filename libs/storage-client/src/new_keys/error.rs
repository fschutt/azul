//! Why no key is made and none is sealed.

use azlin_groupkeys::TreeError;
use azlin_keys::strong::StrongError;
use azlin_seams::GroupId;
use azlin_spaces::Grantee;

use crate::{
    enroll::{NoEntry, NoKeys},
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
    /// The person does not have a key of this group to which something may be sealed: he is not in it, nobody has given
    /// him the newest one yet, or it needs a new one first.
    #[error("this device has no key of the group {group} that counts now")]
    NoGroupKey { group: GroupId },
    /// Nobody has a key of his own to which the new one could be sealed, so it would be lost with this device. For a group:
    /// nobody is in it. For a space: everybody who reads in it needs a new key of his own first. Example: "Plans" is shared
    /// with "Sales" alone, and "Sales" needs a new key since this morning. It is made first, and then the one of "Plans".
    #[error("nobody could open the new key yet")]
    NobodyOpens,
    /// The rules of the team log do not take the entry, for example because the person does not administer the group.
    #[error(transparent)]
    Team(#[from] NoEntry),
    /// The groups of the log are more than a tree of keys may have.
    #[error("the keys of the groups: {0}")]
    Groups(TreeError),
    /// The rules of the space do not take the entry, for example because the person does not manage the space. The
    /// servers would say the same, so it is not sent.
    #[error("the space does not allow a new key: {0}")]
    Refused(BadList),
    /// The table with the ends of the logs is of another space, or it was signed too long ago.
    #[error("the ends of the logs were read too long ago")]
    EndsOld,
    /// A conversation of the space ends earlier by this table than this device has read it, or with another message. If the new
    /// key named that end, the messages behind it would count for nobody. Another server can give the right table.
    #[error("the table with the ends of the logs is not what this device has read")]
    EndsDiffer,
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

impl From<TreeError> for NoNewKey {
    fn from(why: TreeError) -> NoNewKey {
        if let TreeError::Keys(why) = why {
            why.into()
        } else {
            NoNewKey::Groups(why)
        }
    }
}
