//! The one error type of the key tree. It carries a stable machine code and the numbers that
//! matter. The words for a person belong to the app (strict l10n).

use core::fmt;

use azlin_keys::strong::StrongError;
use azlin_keys::GroupId;
use azul_crypto::CryptoError;

/// What can go wrong. Nothing here panics. A failed call changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// The group is not in the shape.
    UnknownGroup(GroupId),
    /// A group with this id is already in the shape.
    DuplicateGroup(GroupId),
    /// The parent of a group is not in the shape.
    UnknownParent(GroupId),
    /// The group would be its own ancestor.
    Cycle(GroupId),
    /// The chain of parents is longer than the cap.
    TooDeep {
        group: GroupId,
        depth: usize,
        max: usize,
    },
    /// The group still has child groups.
    HasChildren(GroupId),
    /// An input is over its cap. `what` names it. The cap can be raised in `TreeLimits`.
    TooMany {
        what: &'static str,
        len: usize,
        max: usize,
    },
    /// The epoch counter of a group is used up.
    EpochOverflow,
    /// The log names two keys of a group with the same number. It never does.
    NamedTwice(GroupId),
    /// It was not said how the key of this group stands. That is no "it is good".
    NoAnswer(GroupId),
    /// A key could not be made, sealed or opened.
    Keys(StrongError),
}

impl TreeError {
    /// A stable code for logs and for the app's word table.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            TreeError::UnknownGroup(_) => "tree-unknown-group",
            TreeError::DuplicateGroup(_) => "tree-duplicate-group",
            TreeError::UnknownParent(_) => "tree-unknown-parent",
            TreeError::Cycle(_) => "tree-cycle",
            TreeError::TooDeep { .. } => "tree-too-deep",
            TreeError::HasChildren(_) => "tree-has-children",
            TreeError::TooMany { .. } => "tree-too-many",
            TreeError::EpochOverflow => "tree-epoch-overflow",
            TreeError::NamedTwice(_) => "tree-named-twice",
            TreeError::NoAnswer(_) => "tree-no-answer",
            TreeError::Keys(_) => "tree-keys",
        }
    }
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code())?;
        match self {
            TreeError::UnknownGroup(g)
            | TreeError::DuplicateGroup(g)
            | TreeError::UnknownParent(g)
            | TreeError::Cycle(g)
            | TreeError::NamedTwice(g)
            | TreeError::NoAnswer(g)
            | TreeError::HasChildren(g) => write!(f, " group={g}"),
            TreeError::TooDeep { group, depth, max } => {
                write!(f, " group={group} depth={depth} max={max}")
            }
            TreeError::TooMany { what, len, max } => write!(f, " what={what} len={len} max={max}"),
            TreeError::Keys(e) => write!(f, " {e}"),
            TreeError::EpochOverflow => Ok(()),
        }
    }
}

impl std::error::Error for TreeError {}

impl From<StrongError> for TreeError {
    fn from(error: StrongError) -> Self {
        TreeError::Keys(error)
    }
}

impl From<CryptoError> for TreeError {
    fn from(error: CryptoError) -> Self {
        TreeError::Keys(StrongError::Crypto(error))
    }
}
