//! The refresh frames: what a client sends to renew its credentials and what the node answers
//! (planning/architecture.md section 2.4 "The metadata group and the session plane").
//!
//! - [`RefreshRequest`]: the account, WHO refreshes and with what ([`RefreshFrom`]), and the client's version
//!   (the `min_client` rule). A device, an app principal and a recovery way each sign over the connection
//!   (`azlin_regbase::proof`), so what they send is worth nothing on another connection.
//! - [`RefreshAnswerWire`]: a grant (the credential's bytes, notices, the person's own devices), a refusal (the
//!   machine word of the reason, the end of a hold, the minimum client version), or the word that this device
//!   has asked again since.
//!
//! Neither has a secret in it. Whoever reads a request on the way cannot send it again on his own
//! connection, and a credential is refused without a signature of the key that it names. So an answer that
//! gets lost costs nothing: the client asks again, with the same key.
//!
//! A device also says which credential it got last, and how often it has asked since. When somebody has copied
//! its key file, two computers ask with one key, and sooner or later one of them names a credential that the
//! servers do not expect. Nobody is locked out by that. The person hears of it: [`OwnDevice::twice_on`].
//!
//! The frames are not signed and are not copied between versions (a refresh request is made fresh every
//! time), so no golden vector is a compatibility promise of an old release yet: the vectors pin the bytes
//! of this build.
//!
//! `Debug` prints the lengths of signatures and credentials and the first bytes of ids, never a whole one.

use core::fmt;

use azlin_cbor::{decode, IntMap, IntMapBuilder, Limits, Value};
use azlin_regbase::{
    AccountId, AsksFrom, ClientVersion, CredentialNonce, DayStart, DeviceId, HardwareSignature,
    KeyProof, LeaderTime, MemberId, RefusalWord, SignatureSet, SmallText, Way,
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
const R_ATTEMPT: u64 = 9;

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
const A_ATTEMPT: u64 = 7;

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
        /// How often it has asked with this `last`, this question included. When a server gets to an earlier
        /// question after a later one, the number shows it.
        attempt: u32,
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
        /// The signatures over the connection (`AsksFrom::Recovery`).
        signatures: SignatureSet,
    },
}

impl RefreshFrom {
    /// What the signature has to be about, beside the account and the connection.
    ///
    /// Caller: whoever checks the signature of a question that he has read.
    pub fn says(&self) -> AsksFrom {
        match self {
            RefreshFrom::Device {
                device,
                last,
                attempt,
                ..
            } => AsksFrom::Device {
                device: *device,
                last: *last,
                attempt: *attempt,
            },
            RefreshFrom::App { member, .. } => AsksFrom::App(*member),
            RefreshFrom::Recovering { member, .. } => AsksFrom::Recovery(*member),
        }
    }
}

/// The ids as four bytes and `..`.
impl fmt::Debug for RefreshFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefreshFrom::Device {
                device,
                proof,
                last,
                attempt,
            } => write!(
                f,
                "Device({:?}, {proof:?}, {last:?}, {attempt})",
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

/// The number of a question, from the field with this key.
fn read_attempt(number: u64, key: u64) -> Result<u32, WireError> {
    u32::try_from(number).map_err(|_| WireError::OutOfRange(key))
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
                attempt,
            } => {
                let map = signed(map, FROM_DEVICE, device.as_bytes(), proof)
                    .put(R_ATTEMPT, uint_of(u64::from(*attempt)));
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
        let attempt = match map.opt_u64(R_ATTEMPT)? {
            Some(number) => Some(read_attempt(number, R_ATTEMPT)?),
            None => None,
        };
        map.finish()?;
        let from = match (from, hardware, way, last, attempt) {
            (FROM_DEVICE, hardware, None, last, Some(attempt)) => RefreshFrom::Device {
                device: DeviceId::from_bytes(subject),
                proof: KeyProof {
                    signature,
                    hardware,
                },
                last,
                attempt,
            },
            (FROM_APP, hardware, None, None, None) => RefreshFrom::App {
                member: MemberId::from_bytes(subject),
                proof: KeyProof {
                    signature,
                    hardware,
                },
            },
            (FROM_RECOVERING, None, Some(way), None, None) => RefreshFrom::Recovering {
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

/// The answer to a question for a new credential.
///
/// Implements planning/architecture.md section 2.4 (a `reason` beside the status).
///
/// Caller: the node (makes it and `encode`s it), `azlin-session` (takes the decoded answer).
#[derive(Clone, PartialEq, Eq)]
pub enum RefreshAnswerWire {
    /// There is a new one.
    Granted {
        /// The bytes of the credential, at least one and at most [`CREDENTIAL_MAX`].
        credential: Vec<u8>,
        /// Machine words for the client, at most [`MAX_NOTICES`]. A client leaves out a word that it does not
        /// know.
        notices: Vec<SmallText>,
        /// The devices of the person who asks, at most [`MAX_OWN`]. Empty for an app and for a recovery way.
        own: Vec<OwnDevice>,
    },
    /// There is none.
    Refused {
        /// Why.
        reason: RefusalWord,
        /// The end of the enrollment hold of a `device_pending` refusal.
        hold_until: Option<LeaderTime>,
        /// The minimum client version of a `client_too_old` refusal.
        min_client: Option<ClientVersion>,
    },
    /// This device has asked again since, with the same last credential, and has got an answer to that one.
    /// Nothing has changed by this question. Example: the laptop asks one server, gives up, and asks another
    /// one. Then the first one gets to its question.
    NotTheNewest {
        /// The number of the question that was answered last. The next one of the device has to be higher.
        attempt: u32,
    },
}

impl fmt::Debug for RefreshAnswerWire {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefreshAnswerWire::Granted {
                credential,
                notices,
                own,
            } => f
                .debug_struct("Granted")
                .field("credential_len", &credential.len())
                .field("notices", notices)
                .field("own", own)
                .finish(),
            RefreshAnswerWire::Refused {
                reason,
                hold_until,
                min_client,
            } => f
                .debug_struct("Refused")
                .field("reason", reason)
                .field("hold_until", hold_until)
                .field("min_client", min_client)
                .finish(),
            RefreshAnswerWire::NotTheNewest { attempt } => f
                .debug_struct("NotTheNewest")
                .field("attempt", attempt)
                .finish(),
        }
    }
}

impl RefreshAnswerWire {
    /// A grant: the credential's bytes, the notices, and the devices of the person.
    pub fn granted(
        credential: Vec<u8>,
        notices: Vec<SmallText>,
        own: Vec<OwnDevice>,
    ) -> RefreshAnswerWire {
        RefreshAnswerWire::Granted {
            credential,
            notices,
            own,
        }
    }

    /// A refusal: the reason word, the end of a hold, the minimum version.
    pub fn refused(
        reason: RefusalWord,
        hold_until: Option<LeaderTime>,
        min_client: Option<ClientVersion>,
    ) -> RefreshAnswerWire {
        RefreshAnswerWire::Refused {
            reason,
            hold_until,
            min_client,
        }
    }

    /// Whether each part keeps to its limit.
    fn is_well_formed(&self) -> bool {
        match self {
            RefreshAnswerWire::Granted {
                credential,
                notices,
                own,
            } => {
                !credential.is_empty()
                    && credential.len() <= CREDENTIAL_MAX
                    && notices.len() <= MAX_NOTICES
                    && notices.iter().all(SmallText::is_word)
                    && own.len() <= MAX_OWN
            }
            RefreshAnswerWire::Refused { .. } | RefreshAnswerWire::NotTheNewest { .. } => true,
        }
    }

    /// The canonical bytes of the answer. Refused: a part above its limit, an empty credential, and a notice
    /// that is no machine word (`NotCanonical`).
    ///
    /// Caller: the node (the answer's body), the tests.
    pub fn encode(&self) -> Result<Vec<u8>, CanonicalError> {
        if !self.is_well_formed() {
            return Err(CanonicalError::NotCanonical);
        }
        let mut map = IntMapBuilder::new();
        match self {
            RefreshAnswerWire::Granted {
                credential,
                notices,
                own,
            } => {
                map = map.put(A_CREDENTIAL, bytes_of(credential));
                if !notices.is_empty() {
                    let words = notices.iter().map(|n| text_of(n.as_str())).collect();
                    map = map.put(A_NOTICES, Value::Array(words));
                }
                if !own.is_empty() {
                    let devices = own.iter().map(|one| one.to_value());
                    map = map.put(A_OWN, Value::Array(devices.collect::<Result<_, _>>()?));
                }
            }
            RefreshAnswerWire::Refused {
                reason,
                hold_until,
                min_client,
            } => {
                map = map.put(A_REASON, text_of(reason.as_str()));
                if let Some(hold) = hold_until {
                    map = map.put(A_HOLD_UNTIL, uint_of(hold.as_secs()));
                }
                if let Some(min) = min_client {
                    map = map.put(A_MIN_CLIENT, version_value(*min));
                }
            }
            RefreshAnswerWire::NotTheNewest { attempt } => {
                map = map.put(A_ATTEMPT, uint_of(u64::from(*attempt)));
            }
        }
        write(&build(map)?, &ANSWER_LIMITS)
    }

    /// The answer of canonical bytes, STRICTLY (the codec's checks, exactly one of a credential, a reason and an
    /// attempt with no field of another case, the words of their vocabularies, at most [`MAX_NOTICES`] notices
    /// and [`MAX_OWN`] devices). A key nobody knows is ignored unless `crit` lists it.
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
        let attempt = match map.opt_u64(A_ATTEMPT)? {
            Some(number) => Some(read_attempt(number, A_ATTEMPT)?),
            None => None,
        };
        map.finish()?;
        let beside_a_grant = !notices.is_empty() || !own.is_empty();
        let beside_a_refusal = hold_until.is_some() || min_client.is_some();
        let answer = match (credential, reason, attempt) {
            (Some(credential), None, None) if !beside_a_refusal => RefreshAnswerWire::Granted {
                credential,
                notices,
                own,
            },
            (None, Some(reason), None) if !beside_a_grant => RefreshAnswerWire::Refused {
                reason,
                hold_until,
                min_client,
            },
            (None, None, Some(attempt)) if !beside_a_grant && !beside_a_refusal => {
                RefreshAnswerWire::NotTheNewest { attempt }
            }
            _ => return Err(WireError::Malformed),
        };
        if !answer.is_well_formed() {
            return Err(WireError::Malformed);
        }
        Ok(answer)
    }
}
