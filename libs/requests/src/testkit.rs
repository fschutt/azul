//! What the tests of this library share: keys, a request and a file on its way.

use core::num::NonZeroU32;

use azlin_content::PackName;
use azlin_regbase::{
    new_key_suite, sign_sender, AccountId, DocumentKey, DropId, LeaderTime, MemberId, RequestId,
    SealPublic, Sent, SignatureSet,
};
use azlin_seams::{ByteCount, Entropy, EntropyError};
use azlin_spaces::{Actor, FileRequest, RequestRow};
use azul_crypto::{
    kem::{kem_keygen_from_seed, KemSecret},
    RngError,
};

/// Random bytes that are 1, 2, 3 and so on.
pub struct Counting(pub u8);

impl Counting {
    fn next(&mut self, out: &mut [u8]) {
        for byte in out {
            self.0 = self.0.wrapping_add(1);
            *byte = self.0;
        }
    }
}

impl Entropy for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.next(out);
        Ok(())
    }
}

impl azul_crypto::Rng for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.next(out);
        Ok(())
    }
}

pub fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(seconds)
}

pub fn drop_id(n: u8) -> DropId {
    DropId::from_bytes([n; 16])
}

pub fn request_id(n: u8) -> RequestId {
    RequestId::from_bytes([n; 16])
}

/// The key of a request, both halves.
pub fn request_key(n: u8) -> (SealPublic, KemSecret) {
    let (public, secret) = kem_keygen_from_seed(new_key_suite(), &[n; 32]).unwrap();
    (SealPublic::new(public.suite, public.bytes).unwrap(), secret)
}

/// The key of somebody who sends files, such as a mail server.
pub fn sender(n: u8) -> DocumentKey {
    DocumentKey::generate(&mut Counting(n)).unwrap()
}

/// A request that takes three files and 1,000 bytes, from everybody, until the second 5,000.
pub fn request() -> RequestRow {
    RequestRow {
        request: FileRequest {
            request: request_id(1),
            key: request_key(1).0,
            writer: None,
            expires: Some(at(5_000)),
            most_files: NonZeroU32::new(3).unwrap(),
            most_bytes: ByteCount::new(1_000),
        },
        made_at: at(1_000),
        by: Actor {
            account: AccountId::from_bytes([1; 16]),
            member: MemberId::from_bytes([1; 16]),
        },
        set_at: at(1_000),
        ended_at: None,
    }
}

/// The same, and only the owner of `key` may send.
pub fn request_for(key: &DocumentKey) -> RequestRow {
    let mut row = request();
    row.request.writer = Some(key.public().clone());
    row
}

/// A file of `length` bytes on its way into the request.
pub fn sent(drop: u8, length: u64) -> Sent {
    Sent {
        request: request_id(1),
        drop: drop_id(drop),
        length,
        hash: PackName::from_bytes([drop; 32]),
    }
}

pub fn signatures(sent: &Sent, key: &DocumentKey) -> SignatureSet {
    sign_sender(sent, key, &mut Counting(9)).unwrap()
}
