//! An order on its way: the address, the order and the signature over both.
//!
//! ```text
//! AZORDER1 | length of the address | length of the order | length of the signature | address | order | signature | attached file
//! ```
//!
//! The lengths are four bytes each, the highest first. The machine reads a fixed form with fixed limits and checks the signature over the bytes as
//! they came. Only then does it read what they say, so somebody without the key reaches this file and the signature check, and no JSON.

use std::io::{self, Read};

use azul_crypto::{
    limits::Limits,
    policy::Policy,
    rng::Rng,
    sig::{self, SigSet, SigningKeys, Verdict, VerifyKeys},
};
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

use crate::{frame, Act, Entry, Head, Keys, Number, OrderSet, Part, Refusal, ServerId};

const MAGIC: &[u8; 8] = b"AZORDER1";
/// What the signature is about. A signature of the same key for something else, for example a list of servers, is none for an order.
const DOMAIN: &str = "azlin-orders/1";
const HEAD_MOST: usize = 4096;
/// 1 MiB. Anything larger is an attached file.
pub const ACT_MOST: usize = 1 << 20;
const SIGNATURE_MOST: usize = 64 << 10;

/// The bytes that are signed: the length of the address stands in front, so that no byte can move from the address into the order.
fn signed_bytes(head: &[u8], act: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(8 + head.len() + act.len()));
    bytes.extend_from_slice(&(head.len() as u64).to_be_bytes());
    bytes.extend_from_slice(head);
    bytes.extend_from_slice(act);
    bytes
}

/// Why an order could not be made ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSealed {
    /// The order is longer than [`ACT_MOST`].
    TooLong,
    /// It has no JSON form, for example a map whose keys are no texts.
    NoForm,
    /// The key could not sign: the policy of `azlin-crypto` refuses its kind, or the system gives no random bytes.
    NoSignature,
}

/// Writes an order as the machine reads it. An attached file follows behind it.
///
/// # Errors
///
/// [`NotSealed`]. Nothing was sent.
pub fn seal<S: OrderSet>(keys: &SigningKeys, server: ServerId, number: Number, act: &Act<S>, rng: &mut dyn Rng) -> Result<Zeroizing<Vec<u8>>, NotSealed> {
    let head = serde_json::to_vec(&Head { server, number, set: act.set() }).map_err(|_| NotSealed::NoForm)?;
    // the whole room at once: a buffer that grows leaves copies of a password behind in the memory
    let mut body = Zeroizing::new(Vec::with_capacity(ACT_MOST));
    match act {
        Act::Frame(order) => serde_json::to_writer(&mut *body, order),
        Act::Own(order) => serde_json::to_writer(&mut *body, order),
    }
    .map_err(|_| NotSealed::NoForm)?;
    if head.len() > HEAD_MOST || body.len() > ACT_MOST {
        return Err(NotSealed::TooLong);
    }
    let signature = sig::sign(&Policy::strongest(), keys, DOMAIN, &signed_bytes(&head, &body), rng).map_err(|_| NotSealed::NoSignature)?.to_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(20 + head.len() + body.len() + signature.len()));
    out.extend_from_slice(MAGIC);
    for part in [&head[..], &body[..], &signature[..]] {
        out.extend_from_slice(&u32::try_from(part.len()).map_err(|_| NotSealed::TooLong)?.to_be_bytes());
    }
    for part in [&head[..], &body[..], &signature[..]] {
        out.extend_from_slice(part);
    }
    Ok(out)
}

/// Why the input is no order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotRead {
    /// It does not begin like one.
    NoOrder,
    /// A part is longer than allowed.
    TooLong,
    /// It ended before the order did, or the connection broke.
    Cut(io::ErrorKind),
}

impl From<NotRead> for Refusal {
    fn from(not: NotRead) -> Refusal {
        Refusal::Unreadable(match not {
            NotRead::NoOrder | NotRead::TooLong => Part::Envelope,
            NotRead::Cut(_) => Part::Cut,
        })
    }
}

/// No good signature over exactly these bytes, of a key that counts here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotSigned;

/// An order as it came, not checked yet. It gives nothing away but [`Sealed::check`] and [`Sealed::check_with`].
pub struct Sealed {
    head: Zeroizing<Vec<u8>>,
    act: Zeroizing<Vec<u8>>,
    signature: Zeroizing<Vec<u8>>,
}

pub(crate) fn part(from: &mut dyn Read, length: usize) -> Result<Zeroizing<Vec<u8>>, NotRead> {
    let mut bytes = Zeroizing::new(vec![0; length]);
    from.read_exact(&mut bytes).map_err(|error| NotRead::Cut(error.kind()))?;
    Ok(bytes)
}

pub(crate) fn length(from: &mut dyn Read, most: usize) -> Result<usize, NotRead> {
    let mut bytes = [0; 4];
    from.read_exact(&mut bytes).map_err(|error| NotRead::Cut(error.kind()))?;
    match usize::try_from(u32::from_be_bytes(bytes)) {
        Ok(length) if length <= most => Ok(length),
        Ok(_) | Err(_) => Err(NotRead::TooLong),
    }
}

impl Sealed {
    /// Reads one order and stops right behind it, where an attached file begins.
    ///
    /// # Errors
    ///
    /// [`NotRead`].
    pub fn read(from: &mut dyn Read) -> Result<Sealed, NotRead> {
        if part(from, MAGIC.len())?.as_slice() != MAGIC {
            return Err(NotRead::NoOrder);
        }
        let (head, act, signature) = (length(from, HEAD_MOST)?, length(from, ACT_MOST)?, length(from, SIGNATURE_MOST)?);
        Ok(Sealed { head: part(from, head)?, act: part(from, act)?, signature: part(from, signature)? })
    }

    fn is_signed(&self, key: &VerifyKeys) -> Result<(), NotSigned> {
        let set = SigSet::from_bytes(&self.signature, &Limits::default()).map_err(|_| NotSigned)?;
        // the length of a set with one signature for each part of the key, and nothing beside them
        if set.suite != key.suite || sig::sigset_len(key.suite) != Ok(self.signature.len()) {
            return Err(NotSigned);
        }
        match sig::verify(&Policy::strongest(), key, DOMAIN, &signed_bytes(&self.head, &self.act), &set) {
            Verdict::Verified(_) => Ok(()),
            Verdict::Unverified(_) => Err(NotSigned),
        }
    }

    /// Checks the signature with one key.
    ///
    /// # Errors
    ///
    /// [`NotSigned`]: another key, another kind of key, changed bytes, or bytes that are no signature.
    pub fn check(self, key: &VerifyKeys) -> Result<Checked, NotSigned> {
        self.is_signed(key).map(|()| Checked { head: self.head, act: self.act })
    }

    /// Finds the key of the list that signed this. The order does not say which one it is, because nothing in it is read before the signature is good. So
    /// each key is tried, and a list is short.
    ///
    /// # Errors
    ///
    /// [`NotSigned`]: none of them did.
    pub fn check_with(self, keys: &Keys) -> Result<(Checked, &Entry), NotSigned> {
        let signed = |entry: &&Entry| entry.key.read().is_ok_and(|key| self.is_signed(&key).is_ok());
        let by = keys.entries().iter().find(signed).ok_or(NotSigned)?;
        Ok((Checked { head: self.head, act: self.act }, by))
    }
}

/// An order with a good signature. Whether it is for this machine and new, and whether the role of the key may give it, is still open.
pub struct Checked {
    head: Zeroizing<Vec<u8>>,
    act: Zeroizing<Vec<u8>>,
}

impl Checked {
    /// # Errors
    ///
    /// The address does not read.
    pub fn head(&self) -> Result<Head, Refusal> {
        serde_json::from_slice(&self.head).map_err(|_| Refusal::Unreadable(Part::Address))
    }

    /// The order, for a program with the list `S`.
    ///
    /// # Errors
    ///
    /// It is for another program or another version, or it does not read. What does not read is not repeated in the answer: it can hold a password.
    pub fn act<S: OrderSet>(&self, head: &Head) -> Result<Act<S>, Refusal> {
        fn read<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Refusal> {
            serde_json::from_slice(bytes).map_err(|_| Refusal::Unreadable(Part::Order))
        }
        match (head.set.name.as_str(), head.set.version) {
            (frame::Order::NAME, frame::Order::VERSION) => read(&self.act).map(Act::Frame),
            (frame::Order::NAME, _) => Err(Refusal::OtherVersion { have: frame::Order::VERSION }),
            (name, version) if name == S::NAME && version == S::VERSION => read(&self.act).map(Act::Own),
            (name, _) if name == S::NAME => Err(Refusal::OtherVersion { have: S::VERSION }),
            _ => Err(Refusal::OtherProgram { have: S::NAME.to_string() }),
        }
    }
}

#[cfg(test)]
#[path = "sealed_test.rs"]
mod sealed_test;
