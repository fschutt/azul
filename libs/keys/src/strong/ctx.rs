//! Which key an envelope holds. The text of it is signed with the envelope and bound to what is sealed.
//!
//! ```text
//! person/<member>/<n>/<id>        key n of a person, for a device of hers or for a way back
//! older-person/<member>/<n>/<id>  the same key, sealed to a later key of the person
//! group/<group>/<n>/<id>          key n of a group
//! space/<space>/<n>/<id>          key n of a space
//! older-space/<space>/<n>/<id>    the same key, sealed to a later key of the space
//! request/<request>/1/<id>        the public key of a file request, for somebody who may only send files
//! names/<account>/1/<id>          the key of the names in the team log
//! ```
//!
//! The first id has 32 lowercase hex digits, the number none in front that is zero. The last id is the one of the
//! key inside, 64 digits: for a space the id that its list names, for a person and a group the
//! [`KeyId::of_kem`] of the public half that the team log names, for a file request that of the key in the
//! list of its space, and for the names the one that [`NamesKey::id`](super::names::NamesKey::id) makes. A file request
//! and the names keep their key for life, so there the number is always 1.
//!
//! **Why the number.** Anna's laptop makes key 2 and seals it to her phone and to the paper. A server on the way
//! puts the envelopes of key 1 in their place: the same laptop has signed them, and they are for the same phone
//! and the same paper. If they did not say "key 1", everybody would take them. Then the laptop burns, and it was
//! the only one with key 2.
//!
//! **Why the id.** The laptop makes key 2, and the entry is refused because another one came first. It draws
//! another key 2. Now there are two envelopes for the phone that say "key 2", and one of them opens nothing.

use core::fmt;

use crate::ids::{parse_hex, AccountId, Epoch, GroupId, KeyId, MemberId, RequestId, SpaceId};

use super::StrongEnvelope;

/// The longest text of a context, in bytes.
///
/// Caller: the reader of an envelope.
pub(super) const CTX_MOST: usize = 128;

/// Whose key it is.
///
/// Caller: [`Ctx`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Holds {
    /// The key of a person.
    Person(MemberId),
    /// The key of a person, sealed to a later key of hers.
    OlderPerson(MemberId),
    /// The key of a group.
    Group(GroupId),
    /// The key of a space.
    Space(SpaceId),
    /// The key of a space, sealed to a later key of the space.
    OlderSpace(SpaceId),
    /// The key of a file request: the public half, to which files are sealed.
    Request(RequestId),
    /// The key with which the names in the team log of this account are sealed.
    Names(AccountId),
}

/// Which key an envelope holds.
///
/// Caller: [`wrap`](super::wrap), [`StrongEnvelope::check`]. The names of persons, groups and spaces make it:
/// [`PersonKey::ctx`](super::person::PersonKey::ctx), [`NamedSpaceKey::ctx`](super::space::NamedSpaceKey::ctx),
/// [`group_ctx`](super::hierarchy::group_ctx), [`request_ctx`](super::request::request_ctx),
/// [`names_ctx`](super::names::names_ctx).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ctx {
    /// Whose key it is.
    pub of: Holds,
    /// Its number.
    pub epoch: Epoch,
    /// Its id, as the signed log or list names it.
    pub key: KeyId,
}

/// The text that is signed and sealed. It has the whole id of a file request, and whoever has that id can send files
/// there. So a log line uses `{:?}`, which has only the first bytes.
impl fmt::Display for Ctx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.of {
            Holds::Person(member) => write!(f, "person/{member}")?,
            Holds::OlderPerson(member) => write!(f, "older-person/{member}")?,
            Holds::Group(group) => write!(f, "group/{group}")?,
            Holds::Space(space) => write!(f, "space/{space}")?,
            Holds::OlderSpace(space) => write!(f, "older-space/{space}")?,
            Holds::Request(request) => write!(f, "request/{request}")?,
            Holds::Names(account) => write!(f, "names/{account}")?,
        }
        write!(f, "/{}/{}", self.epoch, self.key)
    }
}

impl Ctx {
    /// Reads the text. `None` for every text that [`Ctx`] would not write itself, so there is one text for each.
    pub(super) fn parse(text: &str) -> Option<Ctx> {
        let mut parts = text.splitn(4, '/');
        let (word, id) = (parts.next()?, parse_hex::<16>(parts.next()?).ok()?);
        let of = match word {
            "person" => Holds::Person(MemberId::from_bytes(id)),
            "older-person" => Holds::OlderPerson(MemberId::from_bytes(id)),
            "group" => Holds::Group(GroupId::from_bytes(id)),
            "space" => Holds::Space(SpaceId::from_bytes(id)),
            "older-space" => Holds::OlderSpace(SpaceId::from_bytes(id)),
            "request" => Holds::Request(RequestId::from_bytes(id)),
            "names" => Holds::Names(AccountId::from_bytes(id)),
            _ => return None,
        };
        let epoch = Epoch::new(parts.next()?.parse().ok()?)?;
        let key = KeyId::from_bytes(parse_hex::<32>(parts.next()?).ok()?);
        let ctx = Ctx { of, epoch, key };
        let counts = match ctx.of {
            Holds::Request(_) | Holds::Names(_) => ctx.epoch == Epoch::FIRST,
            Holds::Person(_) | Holds::OlderPerson(_) | Holds::Group(_) | Holds::Space(_) | Holds::OlderSpace(_) => true,
        };
        // The number could still have a plus or zeroes in front.
        (counts && ctx.to_string() == text).then_some(ctx)
    }
}

/// The name of a stored envelope: which key of a person or of a space is inside, and which key opens it.
///
/// Caller: the store of the envelopes, [`person`](super::person), [`space`](super::space).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WrapName {
    /// The key with this number, sealed to a device, a way back, a person or a group.
    Key {
        /// The number of the key inside.
        epoch: Epoch,
        /// The id of the public key that it is sealed to: `recipient` in azlin/1.
        to: KeyId,
    },
    /// The link: the key with this number, sealed to a later key of the same person or space. *Example.* The
    /// phone that made key 2 was in the hands of a thief, and its link to key 1 opens nothing. A device that
    /// still has key 1 seals it to key 3, and that is another name.
    Older {
        /// The number of the key inside.
        epoch: Epoch,
        /// The id of the key that it is sealed to. For a space this is a key that comes from the later key, and
        /// nobody has published it.
        to: KeyId,
    },
}

impl WrapName {
    /// The number of the key inside.
    pub fn epoch(&self) -> Epoch {
        match self {
            WrapName::Key { epoch, .. } | WrapName::Older { epoch, .. } => *epoch,
        }
    }

    /// The id of the key that it is sealed to.
    pub fn to(&self) -> KeyId {
        match self {
            WrapName::Key { to, .. } | WrapName::Older { to, .. } => *to,
        }
    }
}

/// An envelope with its name.
///
/// Caller: what `make_missing` gives for a person or a space, and what is opened again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyWrap {
    /// Its name.
    pub name: WrapName,
    /// The envelope.
    pub envelope: StrongEnvelope,
}
