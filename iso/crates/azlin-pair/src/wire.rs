//! The frames of both protocols (JSON, one per transport frame) and the sealing of an approval
//! connection.
//!
//! An approval connection starts with one greeting each way in the clear: the id of the phone and a
//! fresh nonce, then the nonce of the computer. Each direction then has a key of its own,
//! `KDF("azlin-approve/2 <direction>"; pair key, phone nonce, computer nonce)`, and every later frame is
//! sealed under it with a counter as the nonce. A frame recorded on one connection opens on no other,
//! and a frame dropped, repeated or reordered breaks the counter.

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    kdf::{kdf, Context},
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::approve::Request;
use crate::device::DeviceInfo;
use crate::transport::{recv_by, Channel};
use crate::{PairError, Secret32};

/// The version both greetings carry.
pub(crate) const VERSION: u32 = 2;
/// The length of a nonce of a greeting.
pub(crate) const NONCE_LEN: usize = 32;
/// The cipher of the frames, and what every frame is bound to besides its key.
const CIPHER: AeadAlg = AeadAlg::XChaCha20Poly1305;
const FRAME_AD: &[u8] = b"azlin-approve/2 frame";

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
    /// Phone: a public key made for this pairing under the suite `suite`, and its description.
    Hello {
        v: u32,
        suite: u16,
        #[serde(with = "crate::secret::b64_bytes")]
        kem: Vec<u8>,
        device: DeviceInfo,
    },
    /// Computer: 32 random bytes sealed to that key, and its own description.
    Challenge {
        #[serde(with = "crate::secret::b64_bytes")]
        sealed: Vec<u8>,
        device: DeviceInfo,
    },
    /// Either side: its proof of the secret.
    Proof {
        #[serde(with = "crate::secret::b64_bytes")]
        tag: Vec<u8>,
    },
    /// Phone: the owner saw the same digits; the approval key's signature over them.
    Accept {
        #[serde(with = "crate::secret::b64_bytes")]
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
        #[serde(with = "crate::secret::b64_bytes")]
        nonce: Vec<u8>,
    },
    HelloAck {
        #[serde(with = "crate::secret::b64_bytes")]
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
    PhoneToComputer,
    ComputerToPhone,
}

impl Direction {
    const fn context(self) -> Context {
        match self {
            Direction::PhoneToComputer => Context("azlin-approve/2 phone to computer"),
            Direction::ComputerToPhone => Context("azlin-approve/2 computer to phone"),
        }
    }
}

/// The key and the frame counter of one direction.
pub(crate) struct Sealer {
    key: Secret32,
    counter: u64,
}

impl Sealer {
    /// The key of `dir` on the connection greeted with these two nonces.
    pub(crate) fn new(
        pair_key: &Secret32,
        phone_nonce: &[u8],
        computer_nonce: &[u8],
        dir: Direction,
    ) -> Result<Sealer, PairError> {
        let mut key = Zeroizing::new([0u8; 32]);
        kdf(
            &dir.context(),
            &[pair_key.as_bytes(), phone_nonce, computer_nonce],
            &mut *key,
        )
        .map_err(|_| {
            PairError::Protocol("the keys of the connection could not be computed".into())
        })?;
        Ok(Sealer {
            key: Secret32::from_bytes(*key),
            counter: 0,
        })
    }

    /// The nonce of the next frame: the counter behind zeros.
    fn nonce(&self) -> Vec<u8> {
        let mut nonce = vec![0u8; CIPHER.nonce_len().saturating_sub(8)];
        nonce.extend_from_slice(&self.counter.to_be_bytes());
        nonce
    }

    pub(crate) fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>, PairError> {
        let sealed =
            aead_seal_with_nonce(CIPHER, self.key.as_bytes(), &self.nonce(), FRAME_AD, plain)
                .map_err(|_| PairError::Protocol("a frame could not be sealed".into()))?;
        self.counter += 1;
        Ok(sealed)
    }

    pub(crate) fn open(&mut self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, PairError> {
        let plain =
            aead_open_with_nonce(CIPHER, self.key.as_bytes(), &self.nonce(), FRAME_AD, sealed)
                .map_err(|_| {
                    PairError::Protocol("a frame that does not open under the pair key".into())
                })?;
        self.counter += 1;
        Ok(plain)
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
