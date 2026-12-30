//! A time server for the tests, written from the RFC and not from the code that it tests: it has its own tree and its own way to sign.

use azul_crypto::compat::{ed25519_from_seed, Ed25519Pair};
use azul_crypto::hash::sha512;

use super::message::{pack, Tag};
use super::packet::frame;
use super::request::{Nonce, Request, ServerKey};

/// 2026-12-30, about noon.
pub(crate) const TIME: u64 = 1_798_632_000;

pub(crate) fn pair(seed: u8) -> Ed25519Pair {
    ed25519_from_seed(&[seed; 32])
}

/// The long-term key of the server with this seed.
pub(crate) fn key(seed: u8) -> ServerKey {
    ServerKey::new(pair(seed).public()).expect("a key")
}

/// A question to the server with this seed.
pub(crate) fn question(seed: u8, nonce: u8) -> Request {
    Request::new(Nonce::drawn([nonce; 32]), key(seed))
}

fn short(bytes: &[u8]) -> [u8; 32] {
    sha512(bytes)[..32].try_into().expect("32 bytes")
}

/// Everything in an answer, so that a test can change one thing before it is signed.
#[derive(Clone)]
pub(crate) struct Answer {
    pub(crate) kind: u32,
    pub(crate) nonce: [u8; 32],
    pub(crate) version: u32,
    pub(crate) versions: Vec<u32>,
    pub(crate) radius: u32,
    pub(crate) time: u64,
    pub(crate) root: [u8; 32],
    pub(crate) path: Vec<[u8; 32]>,
    pub(crate) index: u32,
    pub(crate) from: u64,
    pub(crate) until: u64,
    /// The seed of the key that signs the key of these days.
    pub(crate) long: u8,
    /// The seed of the key that is named as the key of these days.
    pub(crate) named: u8,
    /// The seed of the key that signs the time.
    pub(crate) signs: u8,
}

impl Answer {
    /// The answer of server `seed` to one of several questions that came at once. Their number is a power of two.
    pub(crate) fn to_one_of(seed: u8, questions: &[&Request], which: usize) -> Answer {
        assert!(questions.len().is_power_of_two());
        let mut row: Vec<[u8; 32]> = questions
            .iter()
            .map(|question| short(&[&[0u8][..], question.packet()].concat()))
            .collect();
        let (mut at, mut path) = (which, Vec::new());
        while row.len() > 1 {
            path.push(row[at ^ 1]);
            row = row
                .chunks(2)
                .map(|two| short(&[&[1u8][..], &two[0], &two[1]].concat()))
                .collect();
            at /= 2;
        }
        Answer {
            kind: 1,
            nonce: questions[which].nonce().0,
            version: 1,
            versions: vec![1],
            radius: 3,
            time: TIME,
            root: row[0],
            path,
            index: u32::try_from(which).expect("a small number"),
            from: TIME - 86_400,
            until: TIME + 86_400,
            long: seed,
            named: seed ^ 0x80,
            signs: seed ^ 0x80,
        }
    }

    /// The answer of server `seed` to one question.
    pub(crate) fn to(seed: u8, question: &Request) -> Answer {
        Answer::to_one_of(seed, &[question], 0)
    }

    /// The same at another time.
    pub(crate) fn at(mut self, time: u64) -> Answer {
        (self.time, self.from, self.until) = (time, time - 86_400, time + 86_400);
        self
    }

    /// The part that the key of these days signs.
    fn signed_part(&self) -> Vec<u8> {
        let versions: Vec<u8> = self
            .versions
            .iter()
            .flat_map(|version| version.to_le_bytes())
            .collect();
        pack(&[
            (Tag::VER, &self.version.to_le_bytes()),
            (Tag::RADI, &self.radius.to_le_bytes()),
            (Tag::MIDP, &self.time.to_le_bytes()),
            (Tag::VERS, &versions),
            (Tag::ROOT, &self.root),
        ])
    }

    /// The five values of the answer and the two inside them, signed.
    pub(crate) fn packet(&self) -> Vec<u8> {
        let delegation = pack(&[
            (Tag::PUBK, &pair(self.named).public()),
            (Tag::MINT, &self.from.to_le_bytes()),
            (Tag::MAXT, &self.until.to_le_bytes()),
        ]);
        let of_key = pair(self.long).sign(
            &[
                b"Roughtime v1 delegation signature\0".as_slice(),
                &delegation,
            ]
            .concat(),
        );
        let certificate = pack(&[(Tag::SIG, &of_key), (Tag::DELE, &delegation)]);
        let signed_part = self.signed_part();
        let of_time = pair(self.signs).sign(
            &[
                b"Roughtime v1 response signature\0".as_slice(),
                &signed_part,
            ]
            .concat(),
        );
        frame(&pack(&[
            (Tag::SIG, &of_time),
            (Tag::NONC, &self.nonce),
            (Tag::TYPE, &self.kind.to_le_bytes()),
            (Tag::PATH, &self.path.concat()),
            (Tag::SREP, &signed_part),
            (Tag::CERT, &certificate),
            (Tag::INDX, &self.index.to_le_bytes()),
        ]))
    }
}
