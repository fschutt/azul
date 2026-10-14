//! Shard receipts. A disk's server signs one for every shard it has written and synced: shard `pos`
//! of chunk `chunk` in bucket `bucket`, `len` bytes with this BLAKE3, is durable on disk `disk`,
//! placed under map epoch `epoch`. The metadata group counts receipts before an object counts as
//! saved, so it never has to trust whoever uploaded it: only the server of a disk can sign for
//! that disk, with the node key the cluster map lists for the server.
//!
//! The signed message has a fixed width: a domain string, then every field big-endian in a fixed
//! order. No two receipts sign the same bytes, no other signed message of ours starts with the
//! same domain, and no serializer can change what is signed between versions. The encoded receipt
//! is the same fields without the domain, then the signature.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::needle::Cursor;

/// The first bytes of every signed receipt message.
pub const DOMAIN: &[u8; 16] = b"azlin-receipt-v1";
/// Bytes of the fields a receipt states.
const FIELDS_LEN: usize = 8 + 8 + 16 + 1 + 4 + 4 + 32;
/// Bytes of the signed message: the domain, then the fields.
pub const MESSAGE_LEN: usize = DOMAIN.len() + FIELDS_LEN;
/// Bytes of an encoded receipt: the fields, then the Ed25519 signature.
pub const RECEIPT_LEN: usize = FIELDS_LEN + 64;

/// What a disk's server signs once a shard is on disk and synced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Receipt {
    /// The map epoch the shard was placed under. The metadata group checks that the disk was a
    /// valid place for the position at this epoch.
    pub epoch: u64,
    /// The bucket (metadata group id) the chunk belongs to.
    pub bucket: u64,
    /// The chunk's id.
    pub chunk: [u8; 16],
    /// Which shard of the chunk.
    pub pos: u8,
    /// The map's id of the disk the shard landed on; it names the server whose key signs.
    pub disk: u32,
    /// The shard's length in bytes.
    pub len: u32,
    /// BLAKE3 of the shard's bytes.
    pub blake3: [u8; 32],
    /// Ed25519 over [`Receipt::message`] by the node key of the disk's server; zero before
    /// [`Receipt::signed`].
    pub sig: [u8; 64],
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReceiptError {
    /// An encoded receipt is exactly [`RECEIPT_LEN`] bytes.
    #[error("a receipt of {0} bytes: it has a fixed length")]
    Length(usize),
    /// The signature is not the given key's over this receipt.
    #[error("the receipt's signature does not verify")]
    Signature,
}

impl Receipt {
    /// The bytes the signature covers.
    pub fn message(&self) -> [u8; MESSAGE_LEN] {
        let mut m = [0u8; MESSAGE_LEN];
        let mut w = Cursor { at: 0 };
        w.put(&mut m, DOMAIN);
        w.put(&mut m, &self.fields());
        m
    }

    /// The fields in their fixed order, big-endian.
    fn fields(&self) -> [u8; FIELDS_LEN] {
        let mut f = [0u8; FIELDS_LEN];
        let mut w = Cursor { at: 0 };
        w.put(&mut f, &self.epoch.to_be_bytes());
        w.put(&mut f, &self.bucket.to_be_bytes());
        w.put(&mut f, &self.chunk);
        w.put(&mut f, &[self.pos]);
        w.put(&mut f, &self.disk.to_be_bytes());
        w.put(&mut f, &self.len.to_be_bytes());
        w.put(&mut f, &self.blake3);
        f
    }

    /// This receipt signed by `key` (the node key of the disk's server).
    pub fn signed(self, key: &SigningKey) -> Receipt {
        Receipt {
            sig: key.sign(&self.message()).to_bytes(),
            ..self
        }
    }

    /// Whether `node_key` signed this receipt. Strict verification: a signature that only a weak
    /// key or a malleated encoding would accept is refused.
    pub fn verify(&self, node_key: &VerifyingKey) -> Result<(), ReceiptError> {
        let sig = Signature::from_bytes(&self.sig);
        node_key
            .verify_strict(&self.message(), &sig)
            .map_err(|_| ReceiptError::Signature)
    }

    /// Whether two receipts state the same shard on the same disk, whatever their signatures.
    pub fn same_shard(&self, other: &Receipt) -> bool {
        self.fields() == other.fields()
    }

    pub fn encode(&self) -> [u8; RECEIPT_LEN] {
        let mut b = [0u8; RECEIPT_LEN];
        let mut w = Cursor { at: 0 };
        w.put(&mut b, &self.fields());
        w.put(&mut b, &self.sig);
        b
    }

    /// The receipt in `b`, which must be exactly [`RECEIPT_LEN`] bytes. It is not verified.
    pub fn decode(b: &[u8]) -> Result<Receipt, ReceiptError> {
        let short = ReceiptError::Length(b.len());
        if b.len() != RECEIPT_LEN {
            return Err(short);
        }
        let mut r = Cursor { at: 0 };
        // the fields are read in the order they are written in, which is their order in `b`
        let decoded = (|| {
            Some(Receipt {
                epoch: u64::from_be_bytes(r.take(b)?),
                bucket: u64::from_be_bytes(r.take(b)?),
                chunk: r.take(b)?,
                pos: u8::from_be_bytes(r.take(b)?),
                disk: u32::from_be_bytes(r.take(b)?),
                len: u32::from_be_bytes(r.take(b)?),
                blake3: r.take(b)?,
                sig: r.take(b)?,
            })
        })();
        decoded.ok_or(short)
    }
}

/// A receipt serializes as its [`RECEIPT_LEN`] bytes: compact in postcard, and the same fixed
/// layout wherever it is stored.
impl Serialize for Receipt {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.encode())
    }
}

impl<'de> Deserialize<'de> for Receipt {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Receipt, D::Error> {
        d.deserialize_bytes(ReceiptVisitor)
    }
}

/// Takes a receipt as bytes (postcard and other binary formats) or as a sequence of numbers (JSON).
struct ReceiptVisitor;

impl<'de> serde::de::Visitor<'de> for ReceiptVisitor {
    type Value = Receipt;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the {RECEIPT_LEN} bytes of a receipt")
    }

    fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Receipt, E> {
        Receipt::decode(v).map_err(E::custom)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Receipt, A::Error> {
        let mut buf = [0u8; RECEIPT_LEN];
        for (i, b) in buf.iter_mut().enumerate() {
            *b = seq
                .next_element()?
                .ok_or_else(|| serde::de::Error::invalid_length(i, &self))?;
        }
        // a longer sequence is refused rather than cut, as a longer byte string is
        if seq.next_element::<u8>()?.is_some() {
            return Err(serde::de::Error::invalid_length(RECEIPT_LEN + 1, &self));
        }
        Receipt::decode(&buf).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }

    fn sample() -> Receipt {
        Receipt {
            epoch: 0x0102_0304_0506_0708,
            bucket: 42,
            chunk: [0xc1; 16],
            pos: 3,
            disk: 0x0a0b_0c0d,
            len: 1 << 20,
            blake3: [0xb3; 32],
            sig: [0; 64],
        }
    }

    #[test]
    fn a_receipt_verifies_with_the_key_that_signed_it_and_no_other() {
        let r = sample().signed(&key(1));
        assert_ne!(r.sig, [0; 64], "signed");
        assert_eq!(r.verify(&key(1).verifying_key()), Ok(()));
        assert_eq!(
            r.verify(&key(2).verifying_key()),
            Err(ReceiptError::Signature),
            "another server's key"
        );
        assert!(
            sample().verify(&key(1).verifying_key()).is_err(),
            "an unsigned receipt"
        );
    }

    #[test]
    fn changing_any_field_breaks_the_signature() {
        let vk = key(1).verifying_key();
        let r = sample().signed(&key(1));
        let changed = [
            Receipt { epoch: 1, ..r },
            Receipt { bucket: 43, ..r },
            Receipt {
                chunk: [0; 16],
                ..r
            },
            Receipt { pos: 4, ..r },
            Receipt { disk: 1, ..r },
            Receipt { len: 7, ..r },
            Receipt {
                blake3: [0; 32],
                ..r
            },
        ];
        for (i, c) in changed.iter().enumerate() {
            assert!(c.verify(&vk).is_err(), "field {i} changed");
            assert!(!c.same_shard(&r), "field {i}: another shard");
        }
        let mut flipped = r;
        flipped.sig[10] ^= 1;
        assert!(flipped.verify(&vk).is_err(), "a flipped signature bit");
        assert!(
            flipped.same_shard(&r),
            "the same shard, whatever the signature"
        );
    }

    /// The signed bytes are the protocol: every server and the metadata group must build them the
    /// same way, so the layout is fixed here byte by byte.
    #[test]
    fn the_signed_message_is_the_domain_and_the_fields_big_endian() {
        let m = sample().message();
        assert_eq!(&m[0..16], b"azlin-receipt-v1");
        assert_eq!(&m[16..24], &0x0102_0304_0506_0708u64.to_be_bytes(), "epoch");
        assert_eq!(&m[24..32], &42u64.to_be_bytes(), "bucket");
        assert_eq!(&m[32..48], &[0xc1; 16], "chunk");
        assert_eq!(m[48], 3, "pos");
        assert_eq!(&m[49..53], &0x0a0b_0c0du32.to_be_bytes(), "disk");
        assert_eq!(&m[53..57], &(1u32 << 20).to_be_bytes(), "len");
        assert_eq!(&m[57..89], &[0xb3; 32], "blake3");
        assert_eq!(m.len(), 89);
    }

    #[test]
    fn a_receipt_round_trips_through_its_bytes_postcard_and_json() {
        let r = sample().signed(&key(7));
        let enc = r.encode();
        assert_eq!(&enc[..FIELDS_LEN], &r.message()[DOMAIN.len()..]);
        assert_eq!(&enc[FIELDS_LEN..], &r.sig[..]);
        assert_eq!(Receipt::decode(&enc), Ok(r));
        let pc = postcard::to_allocvec(&r).unwrap();
        assert_eq!(postcard::from_bytes::<Receipt>(&pc).unwrap(), r);
        let js = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Receipt>(&js).unwrap(), r);
        let in_a_list = postcard::to_allocvec(&vec![r, r]).unwrap();
        assert_eq!(
            postcard::from_bytes::<Vec<Receipt>>(&in_a_list).unwrap(),
            vec![r, r]
        );
    }

    #[test]
    fn a_receipt_of_the_wrong_length_is_refused() {
        let enc = sample().signed(&key(1)).encode();
        assert_eq!(
            Receipt::decode(&enc[..RECEIPT_LEN - 1]),
            Err(ReceiptError::Length(RECEIPT_LEN - 1))
        );
        let mut long = enc.to_vec();
        long.push(0);
        assert_eq!(
            Receipt::decode(&long),
            Err(ReceiptError::Length(RECEIPT_LEN + 1))
        );
        assert!(Receipt::decode(&[]).is_err());
        let short_json = serde_json::to_string(&vec![1u8; 10]).unwrap();
        assert!(serde_json::from_str::<Receipt>(&short_json).is_err());
    }
}
