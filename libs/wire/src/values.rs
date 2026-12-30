//! The other types of single fields: times, lengths, lists, bytes that are only carried, and the answer that can say "not known".

use std::fmt;

use azlin_cbor::Value;
use azlin_known::{Read, Why};
use azlin_regbase::{AccountKind, ClientVersion, Features, LeaderTime, SmallText, FEATURES_MAX};

use crate::{
    bad::Bad,
    head::{Parts, Worth},
    ids::number,
    limits::*,
    shape::{Case, Kind, Part},
};

/// Seconds since 1970 by the clock of the metadata group's leader. Rules about time take only this one.
impl Worth for LeaderTime {
    const KIND: Kind = Kind::Number {
        least: 0,
        most: TIME_MOST,
    };

    fn to_value(&self) -> Value {
        Value::Uint(self.as_secs())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        number(value, field).map(LeaderTime::from_secs)
    }
}

/// A number with limits of its own.
macro_rules! amount {
    ($($(#[$about:meta])* $amount:ident = $least:expr, $most:expr;)+) => {
        $($(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $amount(u64);

        impl $amount {
            pub const LEAST: u64 = $least;
            pub const MOST: u64 = $most;

            /// Nothing for a number outside of the limits.
            #[must_use]
            pub const fn new(number: u64) -> Option<$amount> {
                if number < Self::LEAST || number > Self::MOST {
                    None
                } else {
                    Some($amount(number))
                }
            }

            #[must_use]
            pub const fn get(self) -> u64 {
                self.0
            }
        }

        impl Worth for $amount {
            const KIND: Kind = Kind::Number { least: $least, most: $most };

            fn to_value(&self) -> Value {
                Value::Uint(self.0)
            }

            fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
                $amount::new(number(value, field)?).ok_or(Bad::OverLimit { field })
            }
        })+
    };
}

amount! {
    /// Seconds since a program was started.
    Uptime = 0, TIME_MOST;
    /// Milliseconds to wait before the next try.
    Wait = 1, WAIT_MOST_MS;
    /// The length of an object in bytes. There is no empty one: a pack has a header.
    ObjectLength = 1, OBJECT_MOST as u64;
    /// The length of what `object_get` reads, or how much of it somebody wants.
    ReadLength = 1, OBJECT_MOST as u64;
    /// A place in what `object_get` reads, or the bytes of a part of it.
    ReadBytes = 0, OBJECT_MOST as u64;
    /// The entries that somebody wants in one answer.
    Count = 1, NAMES_MOST as u64;
    /// A limit that a node tells, or bytes that are counted.
    Amount = 0, u64::MAX;
    /// How many documents follow behind a header.
    Rows = 0, NAMES_MOST as u64;
    /// The heads that somebody wants in one answer to `head_list`.
    HeadCount = 1, HEADS_MOST as u64;
    /// The records that somebody wants in one answer to `log_get`.
    RecordCount = 1, RECORDS_MOST as u64;
    /// The files that somebody wants in one answer to `inbox_list`.
    InboxCount = 1, INBOX_MOST as u64;
    /// The entries of a signed log that somebody wants in one answer.
    EntryCount = 1, ENTRIES_MOST as u64;
    /// Days, for a lock.
    Days = 1, 36_500;
    /// A time that an option names, in seconds, such as "a week after it was opened first".
    Seconds = 1, SPAN_MOST;
    /// A time that has passed, in seconds; 0 is "less than one".
    Behind = 0, TIME_MOST;
    /// A limit of bytes. There is no limit of 0: whoever wants to stop a link pauses it.
    BytesLimit = 1, u64::MAX;
    /// A limit of downloads or of files.
    CountLimit = 1, u32::MAX as u64;
    /// A limit of devices.
    DevicesLimit = 1, u16::MAX as u64;
    /// The place of a shard in its stripe: first the data, then the parity.
    ShardPlace = 0, SHARDS_MOST as u64 - 1;
    /// How many shards.
    ShardCount = 0, SHARDS_MOST as u64;
    /// The bytes of a stripe, or of one shard of it.
    StripeLength = 1, STRIPE_MOST as u64;
    /// How many rows a restore has.
    TreeRows = 0, TREE_ROWS_MOST;
    /// The place of a row in the tree, from 0.
    TreePlace = 0, TREE_ROWS_MOST - 1;
    /// The length of a signed order to a server, and of the file behind it.
    OrderLength = 1, NODE_ORDER_MOST;
    OrderFileLength = 0, NODE_ORDER_FILE_MOST;
    /// The guesses that are left for the password of a link.
    GuessesLeft = 0, 100;
}

impl Amount {
    /// Every number is one.
    #[must_use]
    pub const fn of(number: u64) -> Amount {
        Amount(number)
    }
}

const PART_OF_A_VERSION: Kind = Kind::Number {
    least: 0,
    most: u16::MAX as u64,
};

/// The three numbers of a version of the client, `[0, 9, 2]`.
impl Worth for ClientVersion {
    const KIND: Kind = Kind::Row(&[PART_OF_A_VERSION, PART_OF_A_VERSION, PART_OF_A_VERSION]);

    fn to_value(&self) -> Value {
        Value::Array(
            [self.major(), self.minor(), self.patch()]
                .map(|part| Value::Uint(u64::from(part)))
                .to_vec(),
        )
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let Some([major, minor, patch]) = value.as_array() else {
            return Err(Bad::OtherKind { field });
        };
        let part = |value: &Value| {
            u16::try_from(number(value, field)?).map_err(|_| Bad::OverLimit { field })
        };
        Ok(ClientVersion::new(part(major)?, part(minor)?, part(patch)?))
    }
}

/// What an account was opened as. The kinds differ in the rules with which an account begins.
impl Worth for AccountKind {
    const KIND: Kind = Kind::Word(&[(1, "Personal"), (2, "Family"), (3, "Team"), (4, "Business")]);

    fn to_value(&self) -> Value {
        Value::Uint(match self {
            AccountKind::Personal => 1,
            AccountKind::Family => 2,
            AccountKind::Team => 3,
            AccountKind::Business => 4,
        })
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        match number(value, field)? {
            1 => Ok(AccountKind::Personal),
            2 => Ok(AccountKind::Family),
            3 => Ok(AccountKind::Team),
            4 => Ok(AccountKind::Business),
            _ => Err(Bad::UnknownWord { field }),
        }
    }
}

const SMALL_TEXT: u32 = 64;

/// A short text to show, such as the name of a release: printable ASCII. It is never an outcome.
impl Worth for SmallText {
    const KIND: Kind = Kind::Text {
        least: 0,
        most: SMALL_TEXT,
    };

    fn to_value(&self) -> Value {
        Value::Text(self.as_str().to_string())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let text = value.as_text().ok_or(Bad::OtherKind { field })?;
        SmallText::new(text).map_err(|_| Bad::NotAllowed { field })
    }
}

/// The names of features, in order and each once. This is the one list where a name that nobody knows is no fault: a newer client asks an
/// older node, and the node answers with those it has. A field that belongs to a feature is only sent when both sides named the feature.
impl Worth for Features {
    const KIND: Kind = Kind::List {
        least: 0,
        most: FEATURES_MAX as u32,
        of: &Kind::Text {
            least: 1,
            most: SMALL_TEXT,
        },
    };

    fn to_value(&self) -> Value {
        Value::Array(self.as_slice().iter().map(|name| name.to_value()).collect())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let names = value.as_array().ok_or(Bad::OtherKind { field })?;
        let names = names
            .iter()
            .map(|name| SmallText::from_value(name, field))
            .collect::<Result<Vec<_>, _>>()?;
        // `Features` sorts them. A list that was not in order comes out in another spelling, and `Header::decode` refuses it there.
        Features::new(names).map_err(|_| Bad::NotAllowed { field })
    }
}

/// Bytes that this crate only carries. `Debug` shows how many there are.
macro_rules! carried {
    ($($(#[$about:meta])* $carried:ident = $most:expr;)+) => {
        $($(#[$about])*
        #[derive(Clone, PartialEq, Eq)]
        pub struct $carried(Vec<u8>);

        impl $carried {
            pub const MOST: u32 = $most;

            /// Nothing for no bytes at all, or for more than `MOST`.
            #[must_use]
            pub fn new(bytes: Vec<u8>) -> Option<$carried> {
                if bytes.is_empty() || bytes.len() > Self::MOST as usize {
                    None
                } else {
                    Some($carried(bytes))
                }
            }

            #[must_use]
            pub fn as_bytes(&self) -> &[u8] {
                &self.0
            }
        }

        impl fmt::Debug for $carried {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(out, concat!(stringify!($carried), "({} bytes)"), self.0.len())
            }
        }

        impl Worth for $carried {
            const KIND: Kind = Kind::Bytes { least: 1, most: $most };

            fn to_value(&self) -> Value {
                Value::Bytes(self.0.clone())
            }

            fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
                let bytes = value.as_bytes().ok_or(Bad::OtherKind { field })?;
                $carried::new(bytes.to_vec()).ok_or(Bad::OverLimit { field })
            }
        })+
    };
}

carried! {
    /// A credential as `azlin_creds::Credential::encode` writes it, with the certificate of the key that signed it.
    CredentialBytes = CREDENTIAL_MOST;
    /// The certificate of the key with which the metadata group signs, as `azlin_creds::Certificate::encode` writes it.
    CertificateBytes = CERTIFICATE_MOST;
    /// The public key with which somebody signs, as `azlin_regbase::SignerPublic::to_bytes` writes it.
    PublicKey = PUBLIC_KEY_MOST;
    /// A set of signatures as `azul_crypto::sig::SigSet::to_bytes` writes it.
    Signatures = SIGNATURES_MOST;
    /// The public keys of a device, those with which it signs and those to which somebody seals: `azlin_regbase::StrongColumns::to_bytes`.
    DeviceKeys = DEVICE_KEYS_MOST;
    /// The name of a device, sealed to its owner.
    SealedLabel = LABEL_MOST;
    /// One piece of evidence for a new device. What it is says the [`crate::verbs::EvidenceKind`] beside it.
    EvidenceBytes = EVIDENCE_MOST;
    /// The token of an upload whose shards the client makes.
    SessionToken = SESSION_TOKEN_MOST;
    /// The value of a head.
    HeadBytes = HEAD_MOST as u32;
    /// A key wrapped to somebody, `azlin_keys::strong::StrongEnvelope`. The server keeps it and cannot open it.
    Envelope = ENVELOPE_MOST;
    /// The signed bytes of a record of a log, `azlin_sync_node::record::RecordText`. What a message says in them is sealed; an order is open.
    RecordBytes = RECORD_TEXT_MOST;
    /// The signed bytes of an entry in the chain of a space, with their domain in front.
    SpaceEntryBytes = SPACE_ENTRY_MOST;
    /// The signed bytes of an entry in the team log, with their domain in front.
    TeamEntryBytes = TEAM_ENTRY_MOST;
    /// The names and mail addresses of an entry in the team log, sealed with a key that only the members have.
    SealedNames = NAMES_SEALED_MOST;
    /// One row of the tree over an account: a member, a device or a group, as they are after the newest entry of the team log. `azlin_teamlog`
    /// writes and reads it.
    TeamStateRow = TEAM_STATE_ROW_MOST;
    /// What the server keeps of the password of a link.
    PasswordRecord = PASSWORD_RECORD_MOST;
    /// What the device that lets a new one in tells it, sealed to the new one: how far both lists go, and the last entry of each space. The hash
    /// of these bytes stands in the signed entry, because anybody can seal something to a public key.
    SealedNote = NOTE_MOST;
    /// The title of a link, sealed with its key.
    SealedTitle = TITLE_MOST;
    /// The message of a link, sealed with its key.
    SealedMessage = MESSAGE_MOST;
    /// The key of a link, sealed with the key of its space (`azlin_linkkit::own`).
    SealedLinkKey = LINK_KEY_SEALED_MOST;
    /// The public key of a file request, sealed with the key of the link that takes files for it.
    SealedRequestKey = REQUEST_KEY_SEALED_MOST;
    /// A piece of the tables of an account, in the form in which an account moves.
    Segment = SEGMENT_MOST;
}

/// A list of `LEAST` to `MOST` values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List<T, const LEAST: u32, const MOST: u32>(Vec<T>);

impl<T, const LEAST: u32, const MOST: u32> List<T, LEAST, MOST> {
    /// Nothing for a list that is too short or too long.
    #[must_use]
    pub fn new(values: Vec<T>) -> Option<Self> {
        if values.len() < LEAST as usize || values.len() > MOST as usize {
            None
        } else {
            Some(List(values))
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }

    #[must_use]
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T: Ord, const LEAST: u32, const MOST: u32> List<T, LEAST, MOST> {
    /// Whether it is a set: each value once and in order, so there is one way to write it.
    ///
    /// # Errors
    ///
    /// Two values that do not rise.
    pub fn rises(&self, field: &'static str) -> Result<(), Bad> {
        if self.0.is_sorted_by(|one, next| one < next) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field })
        }
    }
}

impl<T: Worth, const LEAST: u32, const MOST: u32> Worth for List<T, LEAST, MOST> {
    const KIND: Kind = Kind::List {
        least: LEAST,
        most: MOST,
        of: &T::KIND,
    };

    fn to_value(&self) -> Value {
        Value::Array(self.0.iter().map(Worth::to_value).collect())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let values = value.as_array().ok_or(Bad::OtherKind { field })?;
        let values = values
            .iter()
            .map(|value| T::from_value(value, field))
            .collect::<Result<Vec<_>, _>>()?;
        List::new(values).ok_or(Bad::OverLimit { field })
    }
}

words! {
    /// A setting that is on or off.
    Switch {
        1 Off,
        2 On,
    }
}

/// A setting that need not have a value, such as the day on which a link ends. `Unset` is said and never left out: a client that forgets the field
/// gets a refusal, and not a link that never ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting<T> {
    Unset,
    Is(T),
}

impl<T: Worth> Worth for Setting<T> {
    const KIND: Kind = Kind::Choice(&[
        Case {
            number: 1,
            name: "Unset",
            parts: &[],
        },
        Case {
            number: 2,
            name: "Is",
            parts: &[Part {
                name: "value",
                kind: T::KIND,
            }],
        },
    ]);

    fn to_value(&self) -> Value {
        Value::Array(match self {
            Setting::Unset => vec![Value::Uint(1)],
            Setting::Is(value) => vec![Value::Uint(2), value.to_value()],
        })
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let (number, mut parts) = Parts::of(value, field)?;
        let setting = match number {
            1 => Setting::Unset,
            2 => Setting::Is(parts.take("value")?),
            _ => return Err(Bad::UnknownWord { field }),
        };
        parts.end(field)?;
        Ok(setting)
    }
}

words! {
    /// Why a node cannot say whether something is there.
    WhyNotKnown {
        /// The node may not read it.
        1 Refused,
        /// It is longer than the node reads.
        2 TooLong,
        /// It was read and is damaged.
        3 Unreadable,
        /// The disk or the database failed.
        4 Failed,
        /// The server that was asked did not answer.
        5 NoAnswer,
    }
}

impl From<Why> for WhyNotKnown {
    fn from(why: Why) -> WhyNotKnown {
        match why {
            Why::Refused => WhyNotKnown::Refused,
            Why::TooLong { .. } => WhyNotKnown::TooLong,
            Why::Unreadable => WhyNotKnown::Unreadable,
            Why::Failed(_) | Why::Ended { .. } => WhyNotKnown::Failed,
            Why::NoAnswer => WhyNotKnown::NoAnswer,
        }
    }
}

/// What a node says about something that may not be there. The three answers of [`azlin_known::Read`] stay three, and there is a fourth.
///
/// Example: a client asks for the lock of a pack. "There is none" lets it delete the pack, "the database cannot be read" does not.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told<T> {
    Known(T),
    NotThere,
    NotKnown(WhyNotKnown),
    /// It is there, and it is not signed by the one who should have signed it.
    SignedByAnother,
}

impl<T> From<Read<T>> for Told<T> {
    fn from(read: Read<T>) -> Told<T> {
        match read {
            Read::Known(value) => Told::Known(value),
            Read::NotThere => Told::NotThere,
            Read::NotKnown(why) => Told::NotKnown(why.into()),
        }
    }
}

impl<T: Worth> Worth for Told<T> {
    const KIND: Kind = Kind::Choice(&[
        Case {
            number: 1,
            name: "Known",
            parts: &[Part {
                name: "value",
                kind: T::KIND,
            }],
        },
        Case {
            number: 2,
            name: "NotThere",
            parts: &[],
        },
        Case {
            number: 3,
            name: "NotKnown",
            parts: &[Part {
                name: "why",
                kind: WhyNotKnown::KIND,
            }],
        },
        Case {
            number: 4,
            name: "SignedByAnother",
            parts: &[],
        },
    ]);

    fn to_value(&self) -> Value {
        Value::Array(match self {
            Told::Known(value) => vec![Value::Uint(1), value.to_value()],
            Told::NotThere => vec![Value::Uint(2)],
            Told::NotKnown(why) => vec![Value::Uint(3), why.to_value()],
            Told::SignedByAnother => vec![Value::Uint(4)],
        })
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let (number, mut parts) = Parts::of(value, field)?;
        let told = match number {
            1 => Told::Known(parts.take("value")?),
            2 => Told::NotThere,
            3 => Told::NotKnown(parts.take("why")?),
            4 => Told::SignedByAnother,
            _ => return Err(Bad::UnknownWord { field }),
        };
        parts.end(field)?;
        Ok(told)
    }
}
