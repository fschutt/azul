//! The frames of both protocols (JSON, one per transport frame) and the sealing of an approval
//! connection.
//!
//! An approval connection starts with one greeting each way in the clear: the phone's device id
//! and a fresh nonce, then the computer's nonce. Each direction then has its own key,
//! `HKDF-SHA256(salt = phone nonce || computer nonce, ikm = pair key, info = "azlin-approve-v1 "
//! || direction)`, and every later frame is ChaCha20-Poly1305 under it with a counter as the
//! nonce. A frame recorded on one connection opens on no other, and a frame dropped, repeated
//! or reordered breaks the counter.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::approve::Request;
use crate::device::DeviceInfo;
use crate::transport::{recv_by, Channel};
use crate::{PairError, Secret32};

/// The version both greetings carry.
pub(crate) const VERSION: u32 = 1;

pub(crate) fn encode<T: Serialize>(v: &T) -> Result<Vec<u8>, PairError> {
    serde_json::to_vec(v).map_err(|e| PairError::Protocol(e.to_string()))
}

pub(crate) fn decode<T: DeserializeOwned>(b: &[u8]) -> Result<T, PairError> {
    serde_json::from_slice(b).map_err(|e| PairError::Protocol(format!("unreadable frame: {e}")))
}

/// The pairing's frames, in the order they are sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum PairFrame {
    /// Phone: its X25519 key for this pairing and its description.
    Hello {
        v: u32,
        #[serde(with = "crate::b64_bytes")]
        eph: Vec<u8>,
        device: DeviceInfo,
    },
    /// Computer: the same of its own.
    Challenge {
        #[serde(with = "crate::b64_bytes")]
        eph: Vec<u8>,
        device: DeviceInfo,
    },
    /// Either side: its proof of the secret.
    Proof {
        #[serde(with = "crate::b64_bytes")]
        tag: Vec<u8>,
    },
    /// Phone: the owner saw the same digits; the approval key's signature over them.
    Accept {
        #[serde(with = "crate::b64_bytes")]
        sig: Vec<u8>,
    },
    /// Phone: the owner saw other digits, or said no.
    Reject { reason: String },
    /// Computer: paired.
    Done,
    /// Computer: stopped, and why.
    Abort { reason: String },
}

/// The approval protocol's frames. `Hello` and `HelloAck` travel in the clear, the rest sealed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum ApproveFrame {
    Hello {
        v: u32,
        device_id: String,
        #[serde(with = "crate::b64_bytes")]
        nonce: Vec<u8>,
    },
    HelloAck {
        #[serde(with = "crate::b64_bytes")]
        nonce: Vec<u8>,
    },
    /// Phone: anything pending?
    Fetch,
    /// Computer: this request.
    Pending { request: Request },
    /// Computer: nothing; the last request that expired, if one did.
    Nothing {
        expired: Option<crate::approve::ExpiredNote>,
    },
    /// Phone: the signed approval (`approve`) or the signed refusal (`refuse`).
    Answer {
        request_id: String,
        verdict: String,
        text: String,
    },
    /// Computer: whether the answer was taken.
    Outcome { accepted: bool, reason: String },
}

/// Which way a sealed frame travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    PhoneToMac,
    MacToPhone,
}

impl Direction {
    fn info(self) -> &'static [u8] {
        match self {
            Direction::PhoneToMac => b"azlin-approve-v1 phone->mac",
            Direction::MacToPhone => b"azlin-approve-v1 mac->phone",
        }
    }
}

/// One direction's key and frame counter.
pub(crate) struct Sealer {
    cipher: ChaCha20Poly1305,
    counter: u64,
}

impl Sealer {
    /// The key of `dir` on the connection greeted with these two nonces.
    pub(crate) fn new(
        pair_key: &Secret32,
        phone_nonce: &[u8],
        mac_nonce: &[u8],
        dir: Direction,
    ) -> Sealer {
        let mut salt = phone_nonce.to_vec();
        salt.extend_from_slice(mac_nonce);
        let key = crate::transcript::hkdf32(&salt, pair_key.as_bytes(), dir.info());
        Sealer {
            cipher: ChaCha20Poly1305::new(Key::from_slice(&key)),
            counter: 0,
        }
    }

    fn nonce(&self) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&self.counter.to_be_bytes());
        n
    }

    pub(crate) fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>, PairError> {
        let n = self.nonce();
        let ct = self
            .cipher
            .encrypt(
                Nonce::from_slice(&n),
                Payload {
                    msg: plain,
                    aad: b"azlin-approve-v1",
                },
            )
            .map_err(|_| PairError::Protocol("sealing failed".into()))?;
        self.counter += 1;
        Ok(ct)
    }

    pub(crate) fn open(&mut self, sealed: &[u8]) -> Result<Vec<u8>, PairError> {
        let n = self.nonce();
        let pt = self
            .cipher
            .decrypt(
                Nonce::from_slice(&n),
                Payload {
                    msg: sealed,
                    aad: b"azlin-approve-v1",
                },
            )
            .map_err(|_| {
                PairError::Protocol("a frame that does not open under the pair key".into())
            })?;
        self.counter += 1;
        Ok(pt)
    }
}

/// An approval connection after its greetings: frames sealed one way, opened the other.
pub(crate) struct Sealed {
    pub(crate) ch: Box<dyn Channel>,
    tx: Sealer,
    rx: Sealer,
}

impl Sealed {
    pub(crate) fn new(ch: Box<dyn Channel>, tx: Sealer, rx: Sealer) -> Sealed {
        Sealed { ch, tx, rx }
    }

    pub(crate) async fn send(&mut self, f: &ApproveFrame) -> Result<(), PairError> {
        let sealed = self.tx.seal(&encode(f)?)?;
        self.ch.send(&sealed).await
    }

    pub(crate) async fn recv(
        &mut self,
        deadline: tokio::time::Instant,
    ) -> Result<ApproveFrame, PairError> {
        let sealed = recv_by(self.ch.as_mut(), deadline).await?;
        decode(&self.rx.open(&sealed)?)
    }
}
