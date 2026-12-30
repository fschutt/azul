//! The typed errors of azlin-registry (planning/architecture.md section 1.4 rules 4 and 11:
//! every limit is stated, an invariant is asserted; QUALITY rule 4: a failed read is not an absent
//! value).
//!
//! A failure has its own value: a store that cannot answer is [`StoreError::Unavailable`], never
//! "no row"; a broken invariant is an [`Invariant`] the leader's dry run turns into `bad_request`;
//! a refusal that belongs to a request is the lane's own `Refusal`, never one of these.

/// Why a read or a write of the registry's state failed. A read that fails is an error, never an
/// empty page or an absent row: the caller stops (a voter retries or stops, it never skips).
///
/// Implements planning/architecture.md section 1.4 rule 11 and QUALITY rule 4.
///
/// Caller: every `RegistryRead` and `RegistryStore` method; `ApplyError::Store`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The store cannot be reached or did not answer (the SQLite adapter's I/O failure, an
    /// injected fault in a test).
    #[error("the registry store did not answer")]
    Unavailable,
    /// A page was asked for with a limit of zero rows.
    #[error("a page needs a limit of at least one row")]
    BadPage,
    /// A stored row does not decode, or an index points at a row that is not there: the store is
    /// damaged. The word names what.
    #[error("the stored state is damaged: {0}")]
    Corrupt(&'static str),
    /// A list is longer than its bound: the word names which list. Never truncated.
    #[error("{0} is larger than its bound")]
    TooLarge(&'static str),
    /// An entry of a signed log does not have the number that comes next in its log. Nothing is written: an entry that stands is never
    /// replaced, and no log gets a gap.
    #[error("an entry does not have the next number of its log")]
    NotNext,
    /// A row of a space whose number another account has, or that no account has. Nothing is written: otherwise somebody who knows the number
    /// of a space of another account could make a space of his own out of it.
    #[error("a row of a space that this account does not have")]
    NotItsSpace,
    /// A row of a link, a readable name or a file request that another account has, or that no account has. Nothing is written: otherwise
    /// somebody could show his files under the address of somebody else's link.
    #[error("a row of a link or a file request that this account does not have")]
    NotItsShare,
    /// An order holds something that only a later release of this program reads, such as a map of a new form. Nothing is written, and this
    /// server stops before the entry until it is updated. The others take the order, so a refusal here would be another answer than theirs.
    #[error("an order needs a later release of this program")]
    NeedsUpdate,
}

/// A broken invariant of the registry (planning/architecture.md section 1.4 rule 11: "A broken
/// invariant in the store or the metadata group stops that process rather than writing wrong
/// data"; Raft apply is the exception: every voter applies the same entry, so the leader dry-runs
/// each batch and answers `bad_request` for the entry that breaks one).
///
/// The name is a stable machine word of the lane that found it (`device_without_member`).
///
/// Caller: `ApplyError::Invariant`; S9i (`invariants.rs`) and every apply function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("registry invariant broken: {name}")]
pub struct Invariant {
    /// The invariant, as a lower-case snake case word.
    pub name: &'static str,
}

impl Invariant {
    /// The broken invariant `name`.
    pub const fn new(name: &'static str) -> Invariant {
        Invariant { name }
    }
}

/// What an apply function can fail with: an infrastructure failure (the voter retries or stops,
/// it never skips the entry) or a broken invariant. A REFUSAL of a request is not an error: it is
/// the apply's reply.
///
/// Implements planning/architecture.md section 2.4 ("No entry can stop the group") and section 1.4
/// rule 11.
///
/// Caller: every `apply_*` function of S9b to S9i.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    /// The store failed.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// An invariant is broken.
    #[error("{0}")]
    Invariant(#[from] Invariant),
}

/// Why bytes are not the canonical form of a value (the strict decoder of [`crate::canon`]).
///
/// Caller: `Canon::get`, `AccountDump::from_bytes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CanonError {
    /// The bytes end before the value does.
    #[error("the bytes end too soon")]
    Truncated,
    /// Bytes follow a complete value.
    #[error("bytes follow the value")]
    TrailingBytes,
    /// A tag byte that names no variant of the type.
    #[error("not a tag of {0}")]
    BadTag(&'static str),
    /// A value outside its type's bound or not in canonical form (an unsorted set, a time that is
    /// not a day start, a text with a control byte).
    #[error("not a valid value of {0}")]
    BadValue(&'static str),
}

/// Why an account cannot be dumped or loaded (`dump_account`, `load_dump`; the account move of
/// planning/architecture.md section 2.4).
///
/// Caller: `dump_account`, `load_dump`, `AccountDump::from_bytes`; S34b (`RegistryPart`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DumpError {
    /// There is no such account to dump.
    #[error("no such account")]
    NotFound,
    /// The account already exists where the dump is loaded: nothing is overwritten.
    #[error("the account already exists")]
    Exists,
    /// The dump's digest is not the digest of its rows: it was changed or damaged.
    #[error("the dump does not match its digest")]
    DigestMismatch,
    /// A row names an account other than the dump's.
    #[error("a row of the dump belongs to another account")]
    ForeignRow,
    /// A signed log of the account has a gap, or it does not end where its mark says. Whoever reads the log from its start would get another
    /// state than the rows say, for example with somebody in a space who was taken out of it.
    #[error("a signed log of the account has a gap or another end than its mark")]
    BrokenLog,
    /// The account has more entries in its signed logs than one dump holds. Nothing is left out: it does not move in one piece.
    #[error("the account has more than {most} entries in its signed logs")]
    TooManyEntries {
        /// The most that one dump holds.
        most: usize,
    },
    /// The rows of the account together are longer than a dump may be.
    #[error("the rows of the account have more than {most} bytes")]
    TooLong {
        /// The most bytes of one dump.
        most: usize,
    },
    /// The account was erased, or its deletion is under way. A copy in another group would bring it back.
    #[error("the account was erased, or its deletion is under way")]
    Erased,
    /// The store failed.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// The bytes of the dump are not its canonical form.
    #[error("malformed dump: {0}")]
    Malformed(#[from] CanonError),
}
