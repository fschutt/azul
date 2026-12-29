//! Why bytes are no header, and why a header could not be written.

use azlin_contract::native::Verb;

/// Why bytes are not the header, or the body, that a verb asks for. The node answers `bad_request` to each of them (`unsupported_verb` to
/// [`Bad::NoFields`]), and a client that reads one from a node treats the answer as broken.
///
/// `field` is a name out of this crate, never text of the other side, so it can go into a log as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Bad {
    #[error("{bytes} bytes are more than the {most} that this may have")]
    TooLong { bytes: u64, most: u64 },
    #[error("it ends in the middle")]
    CutOff,
    #[error("something follows its end")]
    MoreBytes,
    /// A longer number than needed, keys that do not rise, text that is not UTF-8: a second way to write the same.
    #[error("it is not written in the one way that this protocol has")]
    Spelling,
    #[error("nobody knows the key {key} here")]
    UnknownKey { key: u64 },
    #[error("`{field}` is missing")]
    Missing { field: &'static str },
    #[error("`{field}` is of another kind")]
    OtherKind { field: &'static str },
    #[error("`{field}` is outside of its limits")]
    OverLimit { field: &'static str },
    #[error("`{field}` has a word that nobody knows")]
    UnknownWord { field: &'static str },
    /// The right kind and within its limits, and still nothing that this field can hold: a name with `..`, a list that is not in order.
    #[error("`{field}` cannot have this value")]
    NotAllowed { field: &'static str },
    #[error("the flags do not belong to this verb")]
    Flags,
    /// A body where the header says there is none, or none where it says there is one.
    #[error("the body does not belong to this header")]
    Body,
    /// The verb is in the table of the protocol, and this version has no fields for it.
    #[error("the fields of `{}` are not known here", .0.name())]
    NoFields(Verb),
    /// The status is `ok`, and a refusal was to be read.
    #[error("the status is no refusal")]
    NoRefusal,
}

/// Why a header could not be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotWritten {
    /// Its fields contradict each other, so the other side would refuse it.
    #[error(transparent)]
    Bad(#[from] Bad),
    // The types of the fields keep their limits, so these two are faults in this crate, and a test looks for them.
    #[error(transparent)]
    Value(#[from] azlin_cbor::EncodeError),
    #[error(transparent)]
    Map(#[from] azlin_cbor::MapError),
}

impl From<azlin_cbor::DecodeError> for Bad {
    fn from(error: azlin_cbor::DecodeError) -> Bad {
        use azlin_cbor::DecodeError as E;
        match error {
            E::Truncated => Bad::CutOff,
            E::TrailingBytes => Bad::MoreBytes,
            // `scan` checked the limits before, so what is left here is about the way it is written.
            E::NotShortest
            | E::IndefiniteLength
            | E::UnsortedMapKeys
            | E::DuplicateMapKey
            | E::DisallowedType
            | E::InvalidUtf8
            | E::DepthExceeded
            | E::TooManyItems
            | E::InputTooLarge
            | E::ReservedBreak => Bad::Spelling,
        }
    }
}
