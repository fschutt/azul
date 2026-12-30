//! How a device is reached: the token of its push service, and the address at which it answers the other
//! devices of the same person.
//!
//! Example: Anna's laptop is asleep, and somebody puts a file into her file request. The storage sends the
//! sealed token of the laptop to the push relay, which can open it, and the laptop wakes up. Her phone lies
//! beside the laptop and is awake: it has signed its address, so the laptop can fetch files from it without
//! the way over a server.
//!
//! A device says this for itself only. The two ways do not change each other.

use azlin_cbor::Limits;
use azlin_regbase::{
    AccountId, DeviceId, LeaderTime, MemberId, NoAddress, PeerAddress, SealedBlob, Written,
};

use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Code, Refusal};
use crate::canon::{Canon, Reader, Writer};
use crate::check::{rows, NoRow};
use crate::error::{ApplyError, CanonError};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::rows::{DeviceRow, DeviceState};
use crate::store::{Change, RegistryRead};

/// The most bytes of an address with its signatures.
const ADDRESS_MOST: usize = 16 * 1024;

/// What a device says about the ways to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    /// Its token at Apple or Google, sealed to the push relay.
    Push(SealedBlob),
    /// It is not to be woken any more.
    NoPush,
    /// Where it answers other devices, signed by itself.
    Peer(PeerAddress),
    /// It does not answer other devices any more.
    NoPeer,
}

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchCmd {
    /// `push_register`: the device that asks says how it is reached. Which device that is comes from its
    /// credential, and never from its message.
    Reach {
        /// Its account.
        account: AccountId,
        /// Its person.
        member: MemberId,
        /// The device.
        device: DeviceId,
        /// What it says.
        way: Way,
    },
}

closed_enum! {
    /// Why the ways to a device stay as they are.
    NoReach, "refusal of a way to a device", {
        /// The account has no such device of this person.
        NoDevice = 1 => "no_such_device",
        /// It waits for its approval.
        NotActive = 2 => "not_active",
        /// It was taken out.
        Revoked = 3 => "credentials_revoked",
        /// The address is the one of another device.
        OfAnother = 4 => "address_of_another_device",
        /// The device did not sign the address.
        NotSigned = 5 => "address_not_signed",
        /// The time of the address is over.
        Over = 6 => "address_too_old",
        /// The address counts for longer than an hour.
        TooLong = 7 => "address_too_long",
    }
}

impl Refusal for NoReach {
    fn code(&self) -> Code {
        match self {
            NoReach::NoDevice => Code::NotFound,
            NoReach::Revoked => Code::Revoked,
            NoReach::NotActive | NoReach::OfAnother | NoReach::NotSigned => Code::Forbidden,
            NoReach::Over | NoReach::TooLong => Code::BadRequest,
        }
    }

    fn reason(&self) -> &'static str {
        self.as_str()
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

impl From<NoAddress> for NoReach {
    fn from(why: NoAddress) -> NoReach {
        match why {
            NoAddress::NotSigned => NoReach::NotSigned,
            NoAddress::Over => NoReach::Over,
            NoAddress::TooLong => NoReach::TooLong,
        }
    }
}

/// The answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchReply {
    /// It is written down, or it was so before.
    Kept,
    /// It was refused.
    Refused(NoReach),
}

impl Order for WatchCmd {
    type Reply = WatchReply;

    fn kind(&self) -> Kind {
        match self {
            WatchCmd::Reach { .. } => Kind::PushRegister,
        }
    }

    fn account(&self) -> AccountId {
        match self {
            WatchCmd::Reach { account, .. } => *account,
        }
    }

    /// An account that nobody has paid for is still read, and its devices still hear what happens in it.
    fn needs(&self) -> AccountNeeds {
        match self {
            WatchCmd::Reach { .. } => AccountNeeds::Open,
        }
    }

    fn apply(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
    ) -> Result<Applied<WatchReply>, ApplyError> {
        let WatchCmd::Reach {
            account,
            member,
            device,
            way,
        } = self;
        let row = match rows::device(view, account, member, device) {
            Ok(row) => row,
            Err(NoRow::Unreadable(_, why)) => return Err(why.into()),
            Err(NoRow::Missing(_) | NoRow::Old(_) | NoRow::Foreign(_)) => {
                return Ok(refused(NoReach::NoDevice))
            }
        };
        match row.state {
            DeviceState::Active => {}
            DeviceState::Pending => return Ok(refused(NoReach::NotActive)),
            DeviceState::Revoked => return Ok(refused(NoReach::Revoked)),
        }
        match new_row(&row, way, entry.ctx.now) {
            Err(why) => Ok(refused(why)),
            Ok(new) => Ok(Applied {
                changes: if new == row {
                    Vec::new()
                } else {
                    vec![Change::PutDevice(new)]
                },
                events: heard(way, entry, *account, *member),
                effects: Vec::new(),
                reply: WatchReply::Kept,
            }),
        }
    }
}

fn refused(why: NoReach) -> Applied<WatchReply> {
    Applied::nothing(WatchReply::Refused(why))
}

/// The row of the device after what it said.
fn new_row(row: &DeviceRow, way: &Way, now: LeaderTime) -> Result<DeviceRow, NoReach> {
    let mut new = row.clone();
    match way {
        Way::Push(token) => new.push_sealed = Some(token.clone()),
        Way::NoPush => new.push_sealed = None,
        Way::NoPeer => new.p2p_id = None,
        Way::Peer(address) => {
            if address.device() != row.device {
                return Err(NoReach::OfAnother);
            }
            // a row whose keys no longer count has signed nothing that counts
            let key = row.keys.signer().map_err(|_| NoReach::NotSigned)?;
            let peer = address.check(&key, now)?;
            new.p2p_id = Some(*peer.as_bytes());
        }
    }
    Ok(new)
}

/// What the other devices of the person hear. The address is told also when it is the old one: what is new in
/// it is how long it counts.
fn heard(way: &Way, entry: &Entry<'_>, account: AccountId, member: MemberId) -> Vec<DerivedEvent> {
    match way {
        Way::Peer(address) => vec![DerivedEvent {
            kind: EventKind::PeerOnline,
            account,
            subject: EventSubject::Peer(address.clone()),
            audience: Audience::MemberDevices(member),
            index: entry.ctx.index,
        }],
        Way::Push(_) | Way::NoPush | Way::NoPeer => Vec::new(),
    }
}

impl Reply for WatchReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match self {
            WatchReply::Kept => None,
            WatchReply::Refused(why) => Some(why),
        }
    }
}

// ---- the bytes in the log ----

fn put_address(w: &mut Writer, address: &PeerAddress) {
    // the device, the address, the time and two signatures are 5 KiB, so the limits of a header always hold them
    match azlin_cbor::encode(&address.to_value(), &Limits::HEADER) {
        Ok(bytes) => w.blob(&bytes),
        // an empty address is none, so the reader refuses it
        Err(_) => w.blob(&[]),
    }
}

fn get_address(r: &mut Reader<'_>) -> Result<PeerAddress, CanonError> {
    let bad = CanonError::BadValue("PeerAddress");
    let value = azlin_cbor::decode(r.blob(ADDRESS_MOST)?, &Limits::HEADER).map_err(|_| bad)?;
    PeerAddress::from_value(&value).map_err(|_| bad)
}

impl Canon for Way {
    fn put(&self, w: &mut Writer) {
        match self {
            Way::Push(token) => {
                w.u8(1);
                token.put(w);
            }
            Way::NoPush => w.u8(2),
            Way::Peer(address) => {
                w.u8(3);
                put_address(w, address);
            }
            Way::NoPeer => w.u8(4),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Way, CanonError> {
        match r.u8()? {
            1 => Ok(Way::Push(SealedBlob::get(r)?)),
            2 => Ok(Way::NoPush),
            3 => Ok(Way::Peer(get_address(r)?)),
            4 => Ok(Way::NoPeer),
            _ => Err(CanonError::BadTag("Way")),
        }
    }
}

impl Canon for WatchCmd {
    fn put(&self, w: &mut Writer) {
        match self {
            WatchCmd::Reach {
                account,
                member,
                device,
                way,
            } => {
                w.u8(1);
                account.put(w);
                member.put(w);
                device.put(w);
                way.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<WatchCmd, CanonError> {
        match r.u8()? {
            1 => Ok(WatchCmd::Reach {
                account: AccountId::get(r)?,
                member: MemberId::get(r)?,
                device: DeviceId::get(r)?,
                way: Way::get(r)?,
            }),
            _ => Err(CanonError::BadTag("WatchCmd")),
        }
    }
}

impl Canon for WatchReply {
    fn put(&self, w: &mut Writer) {
        match self {
            WatchReply::Kept => w.u8(1),
            WatchReply::Refused(why) => {
                w.u8(2);
                why.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<WatchReply, CanonError> {
        match r.u8()? {
            1 => Ok(WatchReply::Kept),
            2 => Ok(WatchReply::Refused(NoReach::get(r)?)),
            _ => Err(CanonError::BadTag("WatchReply")),
        }
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
