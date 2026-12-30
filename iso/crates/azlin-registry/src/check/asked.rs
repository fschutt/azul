//! Somebody wants to do something: the question to the registry, and what it answers.
//!
//! It is asked twice, and both times [`may`](super::may) answers it. The server that Bob talks to
//! asks before it reads the body of his message. The leader asks again in the step in which the
//! change is applied. So the question stands in the log of the metadata group, and its bytes are
//! written and read here ([`Canon`]).

use std::fmt;

use azlin_contract::native::Right;
use azlin_creds::{
    AppPerms, AppScope, LinkRef, LogRef, RequestRef, Scope, Scopes, VerifiedCredential,
};
use azlin_regbase::{
    AccountId, CredentialNonce, DeviceId, LeaderTime, LogName, MemberId, ObjectName, Place,
    PolicyEpoch, RequestId, SpaceId, Written,
};
use azlin_seams::{ByteCount, ChainSeq, Hash48, RestoreEpoch};
use azlin_wire::ids::UploadId;
use azlin_wire::refuse::WhatRevoked;

use super::key::SignedWith;
use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;

// ---- the question -------------------------------------------------------------------------------

/// Who shows a credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Who {
    /// His own account. For the guest of a space it is another one than that of the space.
    pub account: AccountId,
    /// The person, or the app.
    pub member: MemberId,
    /// `None` for an app, a link, and somebody who comes back without a device.
    pub device: Option<DeviceId>,
}

/// How far a credential reaches by itself, whatever the registry says about its holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// It is the credential of a device. What its person may do says the registry.
    AllOfThePerson,
    /// An app, a link or somebody who comes back: no more than these.
    Only(Scopes),
}

/// Somebody who has shown a credential. A server makes it from the checked credential with
/// [`Known::of`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// Who it is.
    pub who: Who,
    /// The number of this one credential. When its device never got it, it opens nothing.
    pub nonce: CredentialNonce,
    /// The key that signed it. When somebody has stolen that key, none of its credentials counts any more.
    pub signed_with: SignedWith,
    /// The number of the rules of the account when the credential was given out.
    pub rules: PolicyEpoch,
    /// How far the team log of the account went then.
    pub place: Place,
    /// See [`Reach`].
    pub reach: Reach,
    /// When the credential was given out.
    pub since: LeaderTime,
    /// When it ends.
    pub until: LeaderTime,
    /// When he had signed in at his company, by the credential. `None`: it says nothing about that.
    pub signed_in: Option<LeaderTime>,
}

impl Known {
    /// The holder of this credential.
    pub fn of(credential: &VerifiedCredential) -> Known {
        Known {
            who: Who {
                account: credential.account(),
                member: credential.member(),
                device: credential.device(),
            },
            nonce: credential.nonce(),
            signed_with: SignedWith {
                group: credential.group(),
                epoch: credential.key_epoch(),
            },
            rules: credential.policy_epoch(),
            place: credential.place(),
            reach: match credential.scopes() {
                None => Reach::AllOfThePerson,
                Some(scopes) => Reach::Only(scopes.clone()),
            },
            since: credential.issued_at(),
            until: credential.expires_at(),
            signed_in: credential.sso().map(|sso| sso.auth_time),
        }
    }
}

/// Who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asker {
    /// Somebody with a credential.
    Known(Box<Known>),
    /// He has shown no credential. Some rights need none: whoever has the address of a file request
    /// may use it, and whoever brings a paper that the payments service signed is not asked who he
    /// is.
    Stranger,
    /// Another server of this cluster. Its key stands in the signed map, and its signature over the
    /// connection was checked.
    OtherNode,
}

/// Which bytes of an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    /// The first one.
    pub from: ByteCount,
    /// How many. `None`: to the end of the object.
    pub much: Option<ByteCount>,
}

/// What a question is about. The header of the message says it, so it is known before the body
/// comes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// Whoever asks, or his account.
    Account,
    /// A space.
    Space(SpaceId),
    /// One object of a space, the whole of it. A link opens this one and no other.
    Object(SpaceId, ObjectName),
    /// Some bytes of an object. A link can open a part of a pack: the files that it shows, and
    /// nothing of what lies beside them.
    Part(SpaceId, ObjectName, Part),
    /// A log of a space.
    Log(SpaceId, LogName),
    /// The member list of a space. Whoever reads in the space reads it, and so do the owners and
    /// admins of its account: they can take somebody out of a space in which they are not
    /// themselves. They get no key and no file with it.
    Members(SpaceId),
    /// The log of the orders of a space: who deleted, locked, held. For its managers, and for the
    /// owners and admins of its account.
    Orders(SpaceId),
    /// A space that is to begin. Its number was drawn by the device that makes it.
    NewSpace(SpaceId),
    /// An upload that somebody began.
    Upload(UploadId),
    /// A file request, by its address.
    Request(RequestId),
    /// A link, by the bytes of its id.
    Link([u8; 8]),
    /// An invitation that somebody without a credential names.
    Invitation {
        /// The account that invites.
        account: AccountId,
        /// The place that it keeps for him.
        member: MemberId,
    },
    /// An account that is to begin.
    NewAccount {
        /// Its number, drawn by the device that makes it.
        account: AccountId,
        /// The hash of the secret that came with an invitation
        /// (`azlin_creds::EntitlementFor::FirstWhoShows`). The secret itself stands in no log.
        voucher: Option<Hash48>,
    },
}

impl About {
    /// The space that the header names.
    pub const fn space(&self) -> Option<SpaceId> {
        match self {
            About::Space(space)
            | About::Object(space, _)
            | About::Part(space, _, _)
            | About::Log(space, _)
            | About::Members(space)
            | About::Orders(space)
            | About::NewSpace(space) => Some(*space),
            About::Account
            | About::Upload(_)
            | About::Request(_)
            | About::Link(_)
            | About::Invitation { .. }
            | About::NewAccount { .. } => None,
        }
    }
}

/// Whether somebody may do something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whether {
    /// Who asks.
    pub asker: Asker,
    /// The right that the message needs. Every message names one.
    pub right: Right,
    /// What it is about.
    pub about: About,
}

// ---- the answer ---------------------------------------------------------------------------------

/// How far the lists were read in which a right was looked up. It travels with a change to the
/// leader, whose lists may go further: somebody may have been taken out meanwhile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Places {
    /// In the team log. `None`: the right does not come from there.
    pub team: Option<Place>,
    /// In the member list of the space.
    pub space: Option<Place>,
}

/// He may.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Yes {
    /// Whose account it is about. For the guest of a space that is another one than his own.
    /// `None`: it is about no account, for example a price list.
    pub owner: Option<AccountId>,
    /// The space, also when the header does not name it: a file request belongs to one.
    pub space: Option<SpaceId>,
    /// See [`Places`].
    pub places: Places,
}

/// What the registry says about a [`Whether`]. That it could not be read is none of these: it is an
/// error, and never a no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum May {
    /// He may.
    Yes(Yes),
    /// He never had a right there. He hears the same as when the thing does not exist, so nobody
    /// finds out which numbers are taken.
    Never,
    /// He has a right there, and not this one. Example: a viewer writes.
    Smaller,
    /// He had one there, and it ended.
    Ended,
    /// His credential was given out at a place of the team log that this server has not read yet.
    /// Another server can say more.
    Behind,
    /// His credential counts no more, and his device gets a new one by itself: its time is over, or
    /// the rules of the account have changed since.
    Expired,
    /// He, his device or this one credential was taken out. No new credential helps the device.
    Revoked(WhatRevoked),
}

/// The short form for a log line, without any number of a person.
impl fmt::Display for May {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            May::Yes(_) => "yes",
            May::Never => "never had a right there",
            May::Smaller => "has a smaller right",
            May::Ended => "the right ended",
            May::Behind => "this server is behind",
            May::Expired => "needs a new credential",
            May::Revoked(what) => match what {
                WhatRevoked::Credential => "the credential was taken back",
                WhatRevoked::Device => "the device was taken out",
                WhatRevoked::Member => "the member was taken out",
                WhatRevoked::Account => "the account is gone",
            },
        })
    }
}

// ---- the bytes in the log -----------------------------------------------------------------------

/// The most bytes of a written object name: a repository name has at most 160.
const NAME_MOST: usize = 512;

/// The most scopes that are read. `Scopes::new` refuses more than its own limit.
const SCOPES_MOST: usize = azlin_creds::MAX_SCOPES;

macro_rules! sixteen_bytes {
    ($($id:ident),+) => {
        $(
            impl Canon for $id {
                fn put(&self, w: &mut Writer) {
                    w.raw(self.as_bytes());
                }

                fn get(r: &mut Reader<'_>) -> Result<$id, CanonError> {
                    Ok($id::from_bytes(r.array::<16>()?))
                }
            }
        )+
    };
}

sixteen_bytes!(SpaceId, RequestId, UploadId, LogName, LinkRef, LogRef, RequestRef);

impl Canon for Place {
    fn put(&self, w: &mut Writer) {
        w.u64(self.seq.get());
        w.raw(self.hash.as_bytes());
        w.u64(self.restores.get());
    }

    fn get(r: &mut Reader<'_>) -> Result<Place, CanonError> {
        Ok(Place {
            seq: ChainSeq::new(r.u64()?),
            hash: Hash48::from_bytes(r.array::<48>()?),
            restores: RestoreEpoch::new(r.u64()?),
        })
    }
}

impl Canon for Right {
    fn put(&self, w: &mut Writer) {
        w.u8(self.number());
    }

    fn get(r: &mut Reader<'_>) -> Result<Right, CanonError> {
        let number = r.u8()?;
        let named = Right::ALL.iter().find(|right| right.number() == number);
        named.copied().ok_or(CanonError::BadTag("Right"))
    }
}

impl Canon for ObjectName {
    fn put(&self, w: &mut Writer) {
        // the three kinds of names are short, so the limits of a header always hold them
        match azlin_cbor::encode(&self.to_value(), &azlin_cbor::Limits::HEADER) {
            Ok(bytes) => w.blob(&bytes),
            // an empty name is none, so the reader refuses it
            Err(_) => w.blob(&[]),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<ObjectName, CanonError> {
        let bad = CanonError::BadValue("ObjectName");
        let bytes = r.blob(NAME_MOST)?;
        let value = azlin_cbor::decode(bytes, &azlin_cbor::Limits::HEADER).map_err(|_| bad)?;
        ObjectName::from_value(&value).map_err(|_| bad)
    }
}

impl Canon for Who {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        self.member.put(w);
        self.device.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Who, CanonError> {
        Ok(Who {
            account: Canon::get(r)?,
            member: Canon::get(r)?,
            device: Canon::get(r)?,
        })
    }
}

impl Canon for Scope {
    fn put(&self, w: &mut Writer) {
        match self {
            Scope::LinkRead { link } => {
                w.u8(1);
                link.put(w);
            }
            Scope::RequestUpload { request } => {
                w.u8(2);
                request.put(w);
            }
            Scope::LogAppend { log } => {
                w.u8(3);
                log.put(w);
            }
            Scope::App(AppScope { space, perms }) => {
                w.u8(4);
                space.put(w);
                w.u8(perms.bits());
            }
            Scope::Recovering => w.u8(5),
            Scope::AppItself => w.u8(6),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Scope, CanonError> {
        Ok(match r.u8()? {
            1 => Scope::LinkRead {
                link: Canon::get(r)?,
            },
            2 => Scope::RequestUpload {
                request: Canon::get(r)?,
            },
            3 => Scope::LogAppend {
                log: Canon::get(r)?,
            },
            4 => Scope::App(AppScope {
                space: Canon::get(r)?,
                perms: AppPerms::new(r.u8()?).ok_or(CanonError::BadValue("AppPerms"))?,
            }),
            5 => Scope::Recovering,
            6 => Scope::AppItself,
            _ => return Err(CanonError::BadTag("Scope")),
        })
    }
}

impl Canon for Reach {
    fn put(&self, w: &mut Writer) {
        match self {
            Reach::AllOfThePerson => w.u8(1),
            Reach::Only(scopes) => {
                w.u8(2);
                w.count(scopes.len());
                scopes.as_slice().iter().for_each(|scope| scope.put(w));
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Reach, CanonError> {
        match r.u8()? {
            1 => Ok(Reach::AllOfThePerson),
            2 => {
                let bad = CanonError::BadValue("Scopes");
                let count = r.count()?;
                if count > SCOPES_MOST {
                    return Err(bad);
                }
                let mut read = Vec::with_capacity(count);
                for _ in 0..count {
                    read.push(Scope::get(r)?);
                }
                let scopes = Scopes::new(read.clone()).map_err(|_| bad)?;
                // one list has one form: sorted, and each space once
                if scopes.as_slice() != read.as_slice() {
                    return Err(bad);
                }
                Ok(Reach::Only(scopes))
            }
            _ => Err(CanonError::BadTag("Reach")),
        }
    }
}

impl Canon for SignedWith {
    fn put(&self, w: &mut Writer) {
        self.group.put(w);
        self.epoch.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<SignedWith, CanonError> {
        Ok(SignedWith {
            group: Canon::get(r)?,
            epoch: Canon::get(r)?,
        })
    }
}

impl Canon for Known {
    fn put(&self, w: &mut Writer) {
        self.who.put(w);
        self.nonce.put(w);
        self.signed_with.put(w);
        self.rules.put(w);
        self.place.put(w);
        self.reach.put(w);
        self.since.put(w);
        self.until.put(w);
        self.signed_in.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Known, CanonError> {
        Ok(Known {
            who: Canon::get(r)?,
            nonce: Canon::get(r)?,
            signed_with: Canon::get(r)?,
            rules: Canon::get(r)?,
            place: Canon::get(r)?,
            reach: Canon::get(r)?,
            since: Canon::get(r)?,
            until: Canon::get(r)?,
            signed_in: Canon::get(r)?,
        })
    }
}

impl Canon for Asker {
    fn put(&self, w: &mut Writer) {
        match self {
            Asker::Known(known) => {
                w.u8(1);
                known.put(w);
            }
            Asker::Stranger => w.u8(2),
            Asker::OtherNode => w.u8(3),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Asker, CanonError> {
        Ok(match r.u8()? {
            1 => Asker::Known(Box::new(Canon::get(r)?)),
            2 => Asker::Stranger,
            3 => Asker::OtherNode,
            _ => return Err(CanonError::BadTag("Asker")),
        })
    }
}

impl Canon for About {
    fn put(&self, w: &mut Writer) {
        match self {
            About::Account => w.u8(1),
            About::Space(space) => {
                w.u8(2);
                space.put(w);
            }
            About::Object(space, object) => {
                w.u8(3);
                space.put(w);
                object.put(w);
            }
            About::Upload(upload) => {
                w.u8(4);
                upload.put(w);
            }
            About::Request(request) => {
                w.u8(5);
                request.put(w);
            }
            About::Link(link) => {
                w.u8(6);
                w.raw(link);
            }
            About::Invitation { account, member } => {
                w.u8(7);
                account.put(w);
                member.put(w);
            }
            About::NewAccount { account, voucher } => {
                w.u8(8);
                account.put(w);
                voucher.put(w);
            }
            About::Part(space, object, Part { from, much }) => {
                w.u8(9);
                space.put(w);
                object.put(w);
                from.put(w);
                much.put(w);
            }
            About::Log(space, log) => {
                w.u8(10);
                space.put(w);
                log.put(w);
            }
            About::Members(space) => {
                w.u8(11);
                space.put(w);
            }
            About::Orders(space) => {
                w.u8(12);
                space.put(w);
            }
            About::NewSpace(space) => {
                w.u8(13);
                space.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<About, CanonError> {
        Ok(match r.u8()? {
            1 => About::Account,
            2 => About::Space(Canon::get(r)?),
            3 => About::Object(Canon::get(r)?, Canon::get(r)?),
            4 => About::Upload(Canon::get(r)?),
            5 => About::Request(Canon::get(r)?),
            6 => About::Link(r.array::<8>()?),
            7 => About::Invitation {
                account: Canon::get(r)?,
                member: Canon::get(r)?,
            },
            8 => About::NewAccount {
                account: Canon::get(r)?,
                voucher: Canon::get(r)?,
            },
            9 => About::Part(
                Canon::get(r)?,
                Canon::get(r)?,
                Part {
                    from: Canon::get(r)?,
                    much: Canon::get(r)?,
                },
            ),
            10 => About::Log(Canon::get(r)?, Canon::get(r)?),
            11 => About::Members(Canon::get(r)?),
            12 => About::Orders(Canon::get(r)?),
            13 => About::NewSpace(Canon::get(r)?),
            _ => return Err(CanonError::BadTag("About")),
        })
    }
}

impl Canon for Whether {
    fn put(&self, w: &mut Writer) {
        self.asker.put(w);
        self.right.put(w);
        self.about.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Whether, CanonError> {
        Ok(Whether {
            asker: Canon::get(r)?,
            right: Canon::get(r)?,
            about: Canon::get(r)?,
        })
    }
}

impl Canon for Places {
    fn put(&self, w: &mut Writer) {
        self.team.put(w);
        self.space.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Places, CanonError> {
        Ok(Places {
            team: Canon::get(r)?,
            space: Canon::get(r)?,
        })
    }
}
