//! The registry's tables and apply plumbing, and the session, devices, account, keys,
//! check and dispatch units of the metadata group (planning/architecture.md section 2.4 "The
//! metadata group and the session plane", section 5.3 "Registry: accounts, members, devices",
//! section 5.10 "The account policy", section 5.11 "Access", section 5.13 "events"; build unit S9,
//! lanes W1-S9a, S9b, S9c, S9d, S9f, S9g, S9i).
//!
//! This crate is the registry as ONE state machine: pure logic, no I/O, no clock, no randomness, no
//! SQL and no Raft. Every transition is a function `(view of the registry, context of the entry,
//! command) -> changes, events, effects and a reply`; the dispatcher (S9i) commits the changes and
//! the SQLite adapter (the integration unit S9-int) is one implementation of the store seam.
//!
//! What lane W1-S9a owns (the foundation the other lanes build on):
//!
//! | module | what |
//! |---|---|
//! | [`canon`] | the canonical byte form of every row, the strict decoder, the declaration macros |
//! | [`rows`] | one struct per table of section 5.3 (`reg_account`, `reg_member`, `reg_device`, `reg_revocation`, the invitations, the account log, the key epochs, the groups) |
//! | [`columns`] | the list of every column (`REGISTRY_COLUMNS`), what the schema gate reads |
//! | [`policy`] | `AccountPolicy`: the fields the registry reads, as data (no defaults: azlin-policy's) |
//! | [`store`] | `RegistryRead` (bounded pages, a failed read is an error), `Change`, `RegistryStore`, `MemRegistry`, `Overlay` (the leader's dry run) |
//! | [`apply`] | `ApplyCtx`, `Applied`, the `Refusal` trait over azlin-contract's status codes |
//! | [`events`] | `DerivedEvent`, `Audience`, `audience_devices`, `Effect` (section 5.13) |
//! | [`digest`] | `registry_digest` and `account_digest`: the checkpoint's "hash of the registry state" |
//! | [`dump`] | `dump_account` and `load_dump`: an account moves between groups whole |
//! | [`erase`] | the deletion of a whole account, one step for each order of the leader |
//! | [`erase_rows`] | `EraseRow`: the journal of deletions, how far each one is, and the spaces that have to stay |
//! | [`entries`] | `EntryRow`: the entries of the team log and of the member lists, as they were signed |
//! | [`space_rows`] | `SpaceRowOf`: what a space is now, who may do what in it, and its wrapped keys |
//! | [`damaged`] | `Called`: what stands beside a wrapped key that does not open, and what can take its place |
//! | [`team_rows`] | `TeamRowOf`: the wrapped keys of persons and groups, the notes for new devices, the ways back |
//! | [`share_rows`] | `ShareRowOf`: the links and the file requests of an account, and the files that came in |
//! | [`said`] | `Said`: a question of azlin/1 with its bytes, for a row and for an order |
//! | [`own_spaces`] | the spaces in which somebody has a role now, those of other accounts too |
//! | [`cluster_rows`] | the root key whose maps the group takes, and `TakenMap`, the newest of them |
//! | [`sync_rows`] | `SyncRow`: the heads and logs of a space, what needs an object, what was deleted, locks and holds |
//! | [`restore`] | the whole storage comes back from a copy: the table that the operator signs, and the rows after it |
//! | [`groups`] | `GroupWrite` and `group_changes`: the registry's side of the team log's group entries |
//! | [`error`] | the typed errors |
//! | `testkit` | the fixtures and wrappers every lane's tests use (feature `testkit`, and `cfg(test)`) |
//!
//! The directories `session`, `devices`, `account`, `keys`, `check` and `dispatch` belong to the
//! lanes S9b, S9c, S9d, S9f, S9g and S9i. The vocabulary is azlin-regbase's, azlin-keys' and
//! azlin-seams' (COMMON-W1R R3), re-exported as [`base`].

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]

#[macro_use]
pub mod canon;
pub mod columns;
pub mod error;
pub mod policy;
pub mod rows;
#[macro_use]
pub mod store;
pub mod apply;
pub mod as_guest;
pub mod cluster_rows;
pub mod damaged;
pub mod digest;
pub mod dump;
pub mod entries;
pub mod erase;
pub mod erase_rows;
pub mod events;
pub mod groups;
pub mod own_spaces;
pub mod said;
pub mod share_rows;
pub mod space_rows;
pub mod sync_rows;
pub mod team_rows;

pub mod account;
pub mod check;
pub mod devices;
pub mod dispatch;
pub mod keys;
pub mod restore;
pub mod session;

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

#[cfg(test)]
mod tests;

pub use azlin_regbase as base;

pub use apply::{refusal_defects, Applied, ApplyCtx, Class, Code, Refusal, Sure, TimeNotAgreed};
pub use cluster_rows::{RevokedKeys, TakenMap};
pub use columns::{Column, ColumnKind, TimeKind, REGISTRY_COLUMNS};
pub use damaged::Called;
pub use digest::{account_digest, registry_digest};
pub use dump::{dump_account, load_dump, AccountDump, DUMP_MAGIC};
pub use entries::{
    each_entry, entries_digest, EntriesLimit, EntryKey, EntryRow, LogMark, LogOf,
    ENTRIES_PAGE_MOST, ENTRY_COLUMNS, ENTRY_LENGTH_MOST, MARK_COLUMNS,
};
pub use erase_rows::{
    erased, open_to, standing_of, EraseDrop, EraseRow, EraseRowKey, OpenTo, Owner, TakeOut, Taken,
    ERASE_ROW_COLUMNS,
};
pub use error::{ApplyError, CanonError, DumpError, Invariant, StoreError};
pub use events::{
    audience_devices, Audience, DerivedEvent, Effect, EventKind, EventSubject, LogSubject,
};
pub use groups::{day_not_before, group_changes, GroupWrite};
pub use policy::{AccountPolicy, PolicyCore, PolicyRest};
pub use rows::{
    AccountDoor, AccountRow, AccountState, AppFacts, DeviceRow, DeviceState, EnrolledBy, GroupKind,
    GroupMemberRow, GroupPolicyRow, GroupRole, GroupRow, GroupState, Holds, InvitationRow,
    KeyEpochRow, LastGiven, LogLine, LostCredential, MemberRow, MemberState, RevocationRow,
    RevocationSubject, RevokeReason, VoterSet,
};
pub use said::Said;
pub use share_rows::{
    each_share_row, share_rows_digest, LinkNow, LinkPart, RequestNow, RequestPart, ShareFact,
    ShareRowKey, ShareRowOf, SharedId, SHARE_ROW_COLUMNS,
};
pub use space_rows::{
    each_space_row, space_rows_digest, Droppable, Further, KeyFor, KeyRow, Moved, SpaceFact,
    SpacePart, SpaceRowKey, SpaceRowOf, Took, SPACE_ROW_COLUMNS,
};
pub use store::{
    anchors_fit, Change, GroupMemberKey, LogSeq, MemRegistry, Overlay, PageLimit, RegistryRead,
    RegistryStore, GROUPS_OF_MEMBER_MAX, PAGE_MAX,
};
pub use team_rows::{
    each_team_row, team_rows_digest, KeyOfASpace, TeamFact, TeamKey, TeamKeyOf, TeamRowKey,
    TeamRowOf, WayRow, TEAM_ROW_COLUMNS,
};
