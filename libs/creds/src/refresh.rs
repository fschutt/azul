//! The refresh frames: what a client sends to renew its credentials and what the node answers
//! (planning/architecture.md section 2.4 "The metadata group and the session plane").
//!
//! - [`RefreshRequest`]: the account, WHO refreshes and with what ([`RefreshFrom`]), and the client's version
//!   (the `min_client` rule). A device, an app principal and a recovery way each sign over the connection
//!   (`azlin_regbase::proof`), so what they send is worth nothing on another connection.
//! - [`RefreshAnswerWire`]: either a grant (the credential's bytes, notices, the person's own devices) or a
//!   refusal (the machine word of the reason, the end of a hold, the minimum client version).
//!
//! Neither has a secret in it. Whoever reads a request on the way cannot send it again on his own
//! connection, and a credential is refused without a signature of the key that it names. So an answer that
//! gets lost costs nothing: the client asks again, with the same key.
//!
//! A device also says which credential it got last. When somebody has copied its key file, two computers
//! ask with one key, and sooner or later one of them names a credential that the servers do not expect.
//! Nobody is locked out by that. The person hears of it: [`OwnDevice::twice_on`].
//!
//! The frames are not signed and are not copied between versions (a refresh request is made fresh every
//! time), so no golden vector is a compatibility promise of an old release yet: the vectors pin the bytes
//! of this build.
//!
//! `Debug` prints the lengths of signatures and credentials and the first bytes of ids, never a whole one.

use core::fmt;

use azlin_cbor::{decode, IntMap, IntMapBuilder, Limits, Value};
use azlin_regbase::{
    AccountId, ClientVersion, CredentialNonce, DayStart, DeviceId, HardwareSignature, KeyProof,
    LeaderTime, MemberId, RefusalWord, SignatureSet, SmallText, Way,
};

use crate::canon::{build, bytes_of, text_of, uint_of, write, Short, DOCUMENT_MAX};
use crate::error::{CanonicalError, WireError};

/// The most notices an answer carries (planning/architecture.md section 1.4 rule 4). est.
pub const MAX_NOTICES: usize = 4;

/// The most devices an answer names.
pub const MAX_OWN: usize = 50;

/// The longest credential an answer carries: the limit of a signed structure.
pub const CREDENTIAL_MAX: usize = DOCUMENT_MAX as usize;

/// The limits of a request. It has about 5,000 bytes: a signature set (4,765 bytes), when the device has a
/// hardware key 64 more, and about a hundred for the rest.
const REQUEST_LIMITS: Limits = Limits {
    max_input: 8 * 1024,
    max_depth: 3,
    max_items: 16,
    max_total_items: 64,
    max_text: 7 * 1024,
};

/// The limits of an answer: a credential, about 1,700 bytes for fifty devices, and a few small fields.
const ANSWER_LIMITS: Limits = Limits {
    max_input: DOCUMENT_MAX + 4 * 1024,
    max_depth: 3,
    max_items: 64,
    max_total_items: 512,
    max_text: DOCUMENT_MAX,
};

// The wire keys of a request.
const R_ACCOUNT: u64 = 1;
const R_FROM: u64 = 2;
const R_SUBJECT: u64 = 3;
const R_SIGNATURE: u64 = 4;
const R_CLIENT: u64 = 5;
const R_HARDWARE: u64 = 6;
const R_WAY: u64 = 7;
const R_LAST: u64 = 8;

// The numbers of the cases of `RefreshFrom`.
const FROM_DEVICE: u64 = 1;
const FROM_APP: u64 = 2;
const FROM_RECOVERING: u64 = 3;

// The numbers of the ways, as in the signed list.
const WAY_CODE: u64 = 1;
const WAY_CONTACTS: u64 = 2;

// The wire keys of an answer.
const A_CREDENTIAL: u64 = 1;
const A_NOTICES: u64 = 2;
const A_REASON: u64 = 3;
const A_HOLD_UNTIL: u64 = 4;
const A_MIN_CLIENT: u64 = 5;
const A_OWN: u64 = 6;

// The wire keys of one device in an answer.
const D_DEVICE: u64 = 1;
const D_LAST_SEEN: u64 = 2;
const D_TWICE_ON: u64 = 3;

/// Who asks for a credential, and with what he proves it: always with a signature over the connection.
///
/// Implements planning/architecture.md section 2.4.
///
/// Caller: `RefreshRequest`; the registry's `RefreshSubject` is built from it.
pub enum RefreshFrom {
    /// A device. It signs with its key, and with the key inside its chip too when it has one.
    Device {
        /// Which device.
        device: DeviceId,
        /// The signatures.
        proof: KeyProof,
        /// The credential that it got last, by its nonce. `None` when it has none, for example because it
        /// is new.
        last: Option<CredentialNonce>,
    },
    /// An app principal (a member of kind `app`). Many copies of an app may run with one key, so it does not
    /// say what it got last.
    App {
        /// Which one.
        member: MemberId,
        /// The signatures.
        proof: KeyProof,
    },
    /// Somebody without a working device, with a key that comes out of a recovery way. He gets a credential
    /// for ten minutes with the scope `Recovering` alone.
    Recovering {
        /// Whose way it is.
        member: MemberId,
        /// Which of his ways. The signed list has the public key of each.
        way: Way,
        /// The signatures over the connection (`ProofPurpose::Recovery`).
        signatures: SignatureSet,
    },
}

/// The ids as four bytes and `..`.
impl fmt::Debug for RefreshFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefreshFrom::Device {
                device,
                proof,
                last,
            } => write!(
                f,
                "Device({:?}, {proof:?}, {last:?})",
                Short(device.as_bytes())
            ),
            RefreshFrom::App { member, proof } => {
                write!(f, "App({:?}, {proof:?})", Short(member.as_bytes()))
            }
            RefreshFrom::Recovering {
                member,
                way,
                signatures,
            } => write!(
                f,
                "Recovering({:?}, {way:?}, {signatures:?})",
                Short(member.as_bytes())
            ),
        }
    }
}

/// A refresh request.
///
/// Implements planning/architecture.md section 2.4.
///
/// Caller: `azlin-session` (makes it), the node (`decode`), the registry's `prepare_refresh` (turns it into
/// its command).
pub struct RefreshRequest {
    /// The account.
    pub account: AccountId,
    /// Who refreshes, and the proof.
    pub from: RefreshFrom,
    /// The client's version (the account's `min_client` rule).
    pub client: ClientVersion,
}

impl fmt::Debug for RefreshRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshRequest")
            .field("account", &Short(self.account.as_bytes()))
            .field("from", &self.from)
            .field("client", &self.client)
            .finish()
    }
}

/// A client version as an array of three numbers.
fn version_value(v: ClientVersion) -> Value {
    Value::Array(vec![
        uint_of(u64::from(v.major())),
        uint_of(u64::from(v.minor())),
        uint_of(u64::from(v.patch())),
    ])
}

/// A client version from a wire array of three numbers.
fn read_version(items: &[Value]) -> Result<ClientVersion, WireError> {
    match items {
        [Value::Uint(major), Value::Uint(minor), Value::Uint(patch)] => {
            let part = |n: &u64| u16::try_from(*n).map_err(|_| WireError::Malformed);
            Ok(ClientVersion::new(part(major)?, part(minor)?, part(patch)?))
        }
        _ => Err(WireError::Malformed),
    }
}

/// The way with this number on the wire.
fn read_way(number: u64) -> Result<Way, WireError> {
    match number {
        WAY_CODE => Ok(Way::Code),
        WAY_CONTACTS => Ok(Way::Contacts),
        _ => Err(WireError::Malformed),
    }
}

impl RefreshRequest {
    /// The canonical bytes of the request.
    ///
    /// Caller: the client, the tests.
    pub fn encode(&self) -> Result<Vec<u8>, CanonicalError> {
        let map = IntMapBuilder::new()
            .put(R_ACCOUNT, bytes_of(self.account.as_bytes()))
            .put(R_CLIENT, version_value(self.client));
        let map = match &self.from {
            RefreshFrom::Device {
                device,
                proof,
                last,
            } => {
                let map = signed(map, FROM_DEVICE, device.as_bytes(), proof);
                match last {
                    Some(nonce) => map.put(R_LAST, bytes_of(nonce.as_bytes())),
                    None => map,
                }
            }
            RefreshFrom::App { member, proof } => signed(map, FROM_APP, member.as_bytes(), proof),
            RefreshFrom::Recovering {
                member,
                way,
                signatures,
            } => map
                .put(R_FROM, uint_of(FROM_RECOVERING))
                .put(R_SUBJECT, bytes_of(member.as_bytes()))
                .put(R_SIGNATURE, bytes_of(signatures.as_bytes()))
                .put(
                    R_WAY,
                    uint_of(match way {
                        Way::Code => WAY_CODE,
                        Way::Contacts => WAY_CONTACTS,
                    }),
                ),
        };
        write(&build(map)?, &REQUEST_LIMITS)
    }

    /// The request of canonical bytes, STRICTLY (the codec's checks, exactly one case whose fields are all
    /// there, and no field of another case). A key nobody knows is ignored unless `crit` lists it.
    ///
    /// Caller: the node, the tests.
    pub fn decode(bytes: &[u8]) -> Result<RefreshRequest, WireError> {
        let value = decode(bytes, &REQUEST_LIMITS)?;
        let mut map = IntMap::new(&value)?;
        let account = AccountId::from_bytes(map.req_bytes_n::<16>(R_ACCOUNT)?);
        let from = map.req_u64(R_FROM)?;
        let subject = map.req_bytes_n::<16>(R_SUBJECT)?;
        let signature = SignatureSet::from_bytes(map.req_bytes(R_SIGNATURE)?)?;
        let client = read_version(map.req_array(R_CLIENT)?)?;
        let hardware = map
            .opt_bytes_n::<{ HardwareSignature::LEN }>(R_HARDWARE)?
            .map(HardwareSignature::from_bytes);
        let way = match map.opt_u64(R_WAY)? {
            Some(number) => Some(read_way(number)?),
            None => None,
        };
        let last = map
            .opt_bytes_n::<16>(R_LAST)?
            .map(CredentialNonce::from_bytes);
        map.finish()?;
        let from = match (from, hardware, way, last) {
            (FROM_DEVICE, hardware, None, last) => RefreshFrom::Device {
                device: DeviceId::from_bytes(subject),
                proof: KeyProof {
                    signature,
                    hardware,
                },
                last,
            },
            (FROM_APP, hardware, None, None) => RefreshFrom::App {
                member: MemberId::from_bytes(subject),
                proof: KeyProof {
                    signature,
                    hardware,
                },
            },
            (FROM_RECOVERING, None, Some(way), None) => RefreshFrom::Recovering {
                member: MemberId::from_bytes(subject),
                way,
                signatures: signature,
            },
            _ => return Err(WireError::Malformed),
        };
        Ok(RefreshRequest {
            account,
            from,
            client,
        })
    }
}

/// The part of a request that a device and an app have in common: who it is, and what it signed with.
fn signed(map: IntMapBuilder, from: u64, subject: &[u8; 16], proof: &KeyProof) -> IntMapBuilder {
    let map = map
        .put(R_FROM, uint_of(from))
        .put(R_SUBJECT, bytes_of(subject))
        .put(R_SIGNATURE, bytes_of(proof.signature.as_bytes()));
    match &proof.hardware {
        Some(hardware) => map.put(R_HARDWARE, bytes_of(hardware.as_bytes())),
        None => map,
    }
}

/// One device of the person who asks, as she sees it in the list of her devices.
///
/// Caller: the registry (makes it from the row of the device), the program (shows it).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OwnDevice {
    /// Which device.
    pub device: DeviceId,
    /// The day on which it got a credential last.
    pub last_seen: DayStart,
    /// The last day on which two computers seem to have asked with the key of this device. One of them may
    /// be a copy that somebody made. It may also be the same computer after a folder came back from a
    /// backup, so this is a question to the person and locks nobody out.
    pub twice_on: Option<DayStart>,
}

impl fmt::Debug for OwnDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnDevice")
            .field("device", &Short(self.device.as_bytes()))
            .field("last_seen", &self.last_seen)
            .field("twice_on", &self.twice_on)
            .finish()
    }
}

impl OwnDevice {
    fn to_value(self) -> Result<Value, CanonicalError> {
        let map = IntMapBuilder::new()
            .put(D_DEVICE, bytes_of(self.device.as_bytes()))
            .put(D_LAST_SEEN, uint_of(self.last_seen.start().as_secs()));
        build(match self.twice_on {
            Some(day) => map.put(D_TWICE_ON, uint_of(day.start().as_secs())),
            None => map,
        })
    }

    fn from_value(value: &Value) -> Result<OwnDevice, WireError> {
        let mut map = IntMap::new(value)?;
        let device = DeviceId::from_bytes(map.req_bytes_n::<16>(D_DEVICE)?);
        let last_seen = day_of(map.req_u64(D_LAST_SEEN)?, D_LAST_SEEN)?;
        let twice_on = match map.opt_u64(D_TWICE_ON)? {
            Some(secs) => Some(day_of(secs, D_TWICE_ON)?),
            None => None,
        };
        map.finish()?;
        Ok(OwnDevice {
            device,
            last_seen,
            twice_on,
        })
    }
}

/// The day that begins at this second. Any other second of a day would say more than the day.
fn day_of(secs: u64, key: u64) -> Result<DayStart, WireError> {
    DayStart::from_start(LeaderTime::from_secs(secs)).ok_or(WireError::OutOfRange(key))
}

/// A refresh answer: a grant, or a refusal (exactly one of `credential` and `reason`).
///
/// - A GRANT has `credential` (the bytes of a `Credential`), `notices` and, for a device, `own`; it has no
///   reason, no hold and no minimum version.
/// - A REFUSAL has the `reason` word, and where the reason has them the end of a hold and the minimum client
///   version.
///
/// `notices` are machine words (`SmallText`, at most [`MAX_NOTICES`]): a client ignores a word it does not
/// know.
///
/// The constructors [`RefreshAnswerWire::granted`] and [`RefreshAnswerWire::refused`] make the two shapes;
/// encode and decode refuse every other combination.
///
/// Implements planning/architecture.md section 2.4 (a `reason` beside the status).
///
/// Caller: the node (makes it and `encode`s it), `azlin-session` (takes the decoded answer).
pub struct RefreshAnswerWire {
    /// The bytes of the credential; present exactly when the refresh was granted.
    pub credential: Option<Vec<u8>>,
    /// Machine words for the client; present only with a credential.
    pub notices: Vec<SmallText>,
    /// The devices of the person who asks, at most [`MAX_OWN`]; present only with the credential of a device.
    pub own: Vec<OwnDevice>,
    /// Why the refresh was refused; present exactly when the refresh was refused.
    pub reason: Option<RefusalWord>,
    /// The end of the enrollment hold of a `device_pending` refusal.
    pub hold_until: Option<LeaderTime>,
    /// The minimum client version of a `client_too_old` refusal.
    pub min_client: Option<ClientVersion>,
}

impl fmt::Debug for RefreshAnswerWire {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshAnswerWire")
            .field("credential_len", &self.credential.as_ref().map(Vec::len))
            .field("notices", &self.notices)
            .field("own", &self.own)
            .field("reason", &self.reason)
            .field("hold_until", &self.hold_until)
            .field("min_client", &self.min_client)
            .finish()
    }
}

impl RefreshAnswerWire {
    /// A grant: the credential's bytes, the notices, and the devices of the person.
    pub fn granted(
        credential: Vec<u8>,
        notices: Vec<SmallText>,
        own: Vec<OwnDevice>,
    ) -> RefreshAnswerWire {
        RefreshAnswerWire {
            credential: Some(credential),
            notices,
            own,
            reason: None,
            hold_until: None,
            min_client: None,
        }
    }

    /// A refusal: the reason word, the end of a hold, the minimum version.
    pub fn refused(
        reason: RefusalWord,
        hold_until: Option<LeaderTime>,
        min_client: Option<ClientVersion>,
    ) -> RefreshAnswerWire {
        RefreshAnswerWire {
            credential: None,
            notices: Vec::new(),
            own: Vec::new(),
            reason: Some(reason),
            hold_until,
            min_client,
        }
    }

    /// Whether the fields make one of the two shapes (see the type).
    fn is_well_formed(&self) -> bool {
        if self.notices.len() > MAX_NOTICES
            || self.notices.iter().any(|n| !n.is_word())
            || self.own.len() > MAX_OWN
        {
            return false;
        }
        match (&self.credential, self.reason) {
            (Some(credential), None) => {
                !credential.is_empty()
                    && credential.len() <= CREDENTIAL_MAX
                    && self.hold_until.is_none()
                    && self.min_client.is_none()
            }
            (None, Some(_)) => self.notices.is_empty() && self.own.is_empty(),
            _ => false,
        }
    }

    /// The canonical bytes of the answer. Refused: any combination of fields that is neither a grant nor a
    /// refusal (`NotCanonical`).
    ///
    /// Caller: the node (the answer's body), the tests.
    pub fn encode(&self) -> Result<Vec<u8>, CanonicalError> {
        if !self.is_well_formed() {
            return Err(CanonicalError::NotCanonical);
        }
        let mut map = IntMapBuilder::new();
        if let Some(credential) = &self.credential {
            map = map.put(A_CREDENTIAL, bytes_of(credential));
        }
        if !self.notices.is_empty() {
            let words = self.notices.iter().map(|n| text_of(n.as_str())).collect();
            map = map.put(A_NOTICES, Value::Array(words));
        }
        if let Some(reason) = self.reason {
            map = map.put(A_REASON, text_of(reason.as_str()));
        }
        if let Some(hold) = self.hold_until {
            map = map.put(A_HOLD_UNTIL, uint_of(hold.as_secs()));
        }
        if let Some(min) = self.min_client {
            map = map.put(A_MIN_CLIENT, version_value(min));
        }
        if !self.own.is_empty() {
            let devices = self.own.iter().map(|one| one.to_value());
            map = map.put(A_OWN, Value::Array(devices.collect::<Result<_, _>>()?));
        }
        write(&build(map)?, &ANSWER_LIMITS)
    }

    /// The answer of canonical bytes, STRICTLY (the codec's checks, exactly one of a credential and a
    /// reason, the words of their vocabularies, at most [`MAX_NOTICES`] notices and [`MAX_OWN`] devices). A
    /// key nobody knows is ignored unless `crit` lists it.
    ///
    /// Caller: the client, the tests.
    pub fn decode(bytes: &[u8]) -> Result<RefreshAnswerWire, WireError> {
        let value = decode(bytes, &ANSWER_LIMITS)?;
        let mut map = IntMap::new(&value)?;
        let credential = map.opt_bytes(A_CREDENTIAL)?.map(<[u8]>::to_vec);
        let mut notices: Vec<SmallText> = Vec::new();
        if let Some(items) = map.opt_array(A_NOTICES)? {
            if items.is_empty() {
                // The writer leaves the key out: an empty array would be a second encoding.
                return Err(WireError::NotCanonical);
            }
            if items.len() > MAX_NOTICES {
                return Err(WireError::TooMany);
            }
            for item in items {
                let Value::Text(word) = item else {
                    return Err(WireError::Malformed);
                };
                notices.push(SmallText::new(word).map_err(|_| WireError::Malformed)?);
            }
        }
        let reason = match map.opt_text(A_REASON)? {
            Some(word) => Some(
                word.parse::<RefusalWord>()
                    .map_err(|_| WireError::UnknownWord)?,
            ),
            None => None,
        };
        let hold_until = map.opt_u64(A_HOLD_UNTIL)?.map(LeaderTime::from_secs);
        let min_client = match map.opt_array(A_MIN_CLIENT)? {
            Some(items) => Some(read_version(items)?),
            None => None,
        };
        let own: Vec<OwnDevice> = match map.opt_array(A_OWN)? {
            Some([]) => return Err(WireError::NotCanonical),
            Some(items) if items.len() > MAX_OWN => return Err(WireError::TooMany),
            Some(items) => items
                .iter()
                .map(OwnDevice::from_value)
                .collect::<Result<_, _>>()?,
            None => Vec::new(),
        };
        map.finish()?;
        let answer = RefreshAnswerWire {
            credential,
            notices,
            own,
            reason,
            hold_until,
            min_client,
        };
        if !answer.is_well_formed() {
            return Err(WireError::Malformed);
        }
        Ok(answer)
    }
}
