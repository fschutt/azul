//! Where a device can be reached directly by the other devices of the same people, signed by the device
//! itself.
//!
//! Two computers in one room can send files to each other without a way over the server. The server
//! tells the one where the other one is. Without a signature it could tell Anna's laptop that her phone
//! is at the server's own address: the laptop would call there, and the server would learn when and
//! from where she calls. So the device signs its address, for at most an hour.

use azlin_cbor::Value;
use azlin_keys::{Entropy, Span};

use crate::{
    document::{document_verifier, DocumentKey, SignatureSet, SignerPublic},
    error::KeyFault,
    ids::{DeviceId, PeerId},
    sign::{signing_input, PEER_V1},
    time::LeaderTime,
    written::{fields, group, NotRead, Written},
};

/// The address of a device, as the device signed it.
///
/// Its fields are private. The address comes out of [`PeerAddress::check`] and of no other function, so
/// nobody can use one that was not checked. *Example:* a program that calls `address.peer` without a
/// check would call the computer of whoever wrote the message.
///
/// ```compile_fail,E0616
/// fn call(address: &azlin_regbase::PeerAddress) -> azlin_regbase::PeerId {
///     address.peer
/// }
/// ```
///
/// Caller: `push_register` (the device sends it), the news of `watch` (the server passes it on whole).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerAddress {
    /// Whose address it is.
    device: DeviceId,
    /// The address.
    peer: PeerId,
    /// The first second in which it does not count any more.
    until: LeaderTime,
    /// The signatures of the device.
    signatures: SignatureSet,
}

/// Why an address is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoAddress {
    /// The device did not sign it.
    #[error("the address is not signed by the device")]
    NotSigned,
    /// Its time is over.
    #[error("the address is too old")]
    Over,
    /// It counts for longer than an hour. An address with a time far ahead would lead people to a place
    /// where the device was long ago.
    #[error("the address counts for longer than an hour")]
    TooLong,
}

/// `device || peer || until`: every part has a fixed length, the number big-endian.
fn body(device: &DeviceId, peer: &PeerId, until: LeaderTime) -> Vec<u8> {
    [
        device.as_bytes().as_slice(),
        peer.as_bytes().as_slice(),
        until.as_secs().to_be_bytes().as_slice(),
    ]
    .concat()
}

impl PeerAddress {
    /// How long an address counts at most.
    pub const MOST: Span = Span::hours(1);

    /// The address, signed by the device.
    ///
    /// # Errors
    ///
    /// [`KeyFault`] when the key could not sign.
    pub fn sign(
        device: DeviceId,
        peer: PeerId,
        until: LeaderTime,
        key: &DocumentKey,
        ent: &mut dyn Entropy,
    ) -> Result<PeerAddress, KeyFault> {
        Ok(PeerAddress {
            device,
            peer,
            until,
            signatures: key.sign(&PEER_V1, &body(&device, &peer, until), ent)?,
        })
    }

    /// The device that the address says it is of. It tells whose key [`PeerAddress::check`] needs, and
    /// nothing more: whoever changed the address can have changed this too.
    pub fn device(&self) -> DeviceId {
        self.device
    }

    /// Until when the device says that it is there. Like [`PeerAddress::device`] it is what the address
    /// says, and nobody has checked it: a server that shows addresses to others leaves one out whose
    /// time is over, and whoever opens a connection asks [`PeerAddress::check`].
    pub fn until(&self) -> LeaderTime {
        self.until
    }

    /// The address, when the device signed it and its time is not over.
    ///
    /// `key` is the key of [`PeerAddress::device`] in the signed list of its member, read now: the
    /// address of a device that was thrown out is good for nobody, and the list is what says so.
    ///
    /// # Errors
    ///
    /// [`NoAddress`]. The signature is checked first.
    pub fn check(&self, key: &SignerPublic, now: LeaderTime) -> Result<PeerId, NoAddress> {
        let text = signing_input(&PEER_V1, &body(&self.device, &self.peer, self.until));
        key.check(&document_verifier(), &text, &self.signatures)
            .map_err(|_| NoAddress::NotSigned)?;
        if self.until <= now {
            return Err(NoAddress::Over);
        }
        match self.until.elapsed_since(now) {
            Some(left) if left <= PeerAddress::MOST => Ok(self.peer),
            Some(_) | None => Err(NoAddress::TooLong),
        }
    }
}

impl Written for PeerAddress {
    fn to_value(&self) -> Value {
        group([
            self.device.to_value(),
            self.peer.to_value(),
            self.until.to_value(),
            self.signatures.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [device, peer, until, signatures] = fields(value)?;
        Ok(PeerAddress {
            device: Written::from_value(device)?,
            peer: Written::from_value(peer)?,
            until: Written::from_value(until)?,
            signatures: Written::from_value(signatures)?,
        })
    }
}
