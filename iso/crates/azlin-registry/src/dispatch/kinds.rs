//! The table of the registry's orders: one row each, with who sends it and which right he needs. An
//! order without a row does not compile.
//!
//! A message that needs one right for one thing and another for something else has a kind for each.
//! Example: `log_append` brings a new message, or the word that a pack has the old ones now. A
//! visitor of a link may send the first and never the second.

use azlin_contract::native::Right;

use super::origin::{Job, ServiceKey};

/// Who sends an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    /// Somebody at a device, an app or a link, or somebody whom nobody knows. He needs this right,
    /// the same one that the message names (`azlin_wire::question::Ask::right`), and the order
    /// writes no further than this.
    People(Right, Touches),
    /// Whoever has a paper that this service signed. The order checks the signature.
    Service(ServiceKey),
    /// The cluster itself, in a run of this job.
    Cluster(Job),
}

/// Which rows the order of a person may write. All of them are in one account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touches {
    /// Those of the space for which he has the right, and those of its account.
    OneSpace,
    /// Those of the account for which he has it, and of no space.
    TheAccount,
    /// The right names no single space or account: the order comes from a stranger, or it is about
    /// things of many spaces and has an answer for each. It looks up itself what he may do.
    WhatItLooksUp,
}

macro_rules! kinds {
    ($($(#[$meta:meta])* $name:ident = $number:literal, $word:literal, $sender:expr;)+) => {
        /// The orders that the registry takes. The number stands in the log of the metadata group:
        /// it is never used again for something else.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Kind {
            $($(#[$meta])* $name,)+
        }

        impl Kind {
            /// Every kind, in the order of the table.
            pub const ALL: &'static [Kind] = &[$(Kind::$name,)+];

            /// The number in the log.
            pub const fn number(self) -> u16 {
                match self {
                    $(Kind::$name => $number,)+
                }
            }

            /// The word in a log line and in an answer.
            pub const fn word(self) -> &'static str {
                match self {
                    $(Kind::$name => $word,)+
                }
            }

            /// Who sends it.
            pub const fn sender(self) -> Sender {
                match self {
                    $(Kind::$name => $sender,)+
                }
            }
        }
    };
}

kinds! {
    // signing in and devices
    /// A new credential.
    SessionRefresh = 1, "session_refresh", Sender::People(Right::Anybody, Touches::WhatItLooksUp);
    /// A new device shows its keys.
    EnrollBegin = 2, "device_enroll_begin", Sender::People(Right::Anybody, Touches::WhatItLooksUp);
    // 3 was the claim of a new device. With its signed entry in the team log it is in.
    /// Where a device is reached.
    PushRegister = 4, "push_register", Sender::People(Right::Own, Touches::TheAccount);

    // the team log
    /// Entries of the team log, from somebody in the team.
    TeamLogAppend = 16, "team_log_append", Sender::People(Right::Signed, Touches::TheAccount);
    /// One entry that takes devices out.
    DeviceRemove = 17, "device_remove", Sender::People(Right::Signed, Touches::TheAccount);
    /// The first entry of an account, or of somebody who was invited.
    TeamLogJoin = 18, "team_log_join", Sender::People(Right::Joining, Touches::TheAccount);
    /// Entries of somebody who comes back without a device.
    TeamLogRecover = 19, "team_log_recover", Sender::People(Right::Recovering, Touches::TheAccount);

    // the member list of a space
    /// The first entry of a space.
    SpaceCreate = 32, "space_create", Sender::People(Right::Signed, Touches::OneSpace);
    /// A new key.
    SpaceKeyRotate = 33, "space_key_rotate", Sender::People(Right::Signed, Touches::OneSpace);
    /// How much of the past a new member may read.
    SpaceHistorySet = 34, "space_history_set", Sender::People(Right::Signed, Touches::OneSpace);
    /// Somebody gets a role.
    GrantSet = 35, "grant_set", Sender::People(Right::Signed, Touches::OneSpace);
    /// Somebody loses it.
    GrantRevoke = 36, "grant_revoke", Sender::People(Right::Signed, Touches::OneSpace);
    /// How long old versions stay.
    RetentionSet = 37, "retention_set", Sender::People(Right::Signed, Touches::OneSpace);
    /// A file request.
    RequestCreate = 38, "request_create", Sender::People(Right::Signed, Touches::OneSpace);
    /// Its end.
    RequestRevoke = 39, "request_revoke", Sender::People(Right::Signed, Touches::OneSpace);
    /// Wrapped keys for others who may read, from somebody who has the key.
    KeysAdd = 40, "keys_add", Sender::People(Right::Own, Touches::WhatItLooksUp);

    // files and logs
    /// The next entry of the files.
    HeadSet = 48, "head_set", Sender::People(Right::Change, Touches::OneSpace);
    /// A record of a log.
    LogAppend = 49, "log_append", Sender::People(Right::Append, Touches::OneSpace);
    /// The word that a pack has the older records of a log now.
    LogTidy = 55, "log_tidy", Sender::People(Right::Change, Touches::OneSpace);
    /// Objects go, by a signed record.
    ObjectDelete = 50, "object_delete", Sender::People(Right::Change, Touches::OneSpace);
    /// They come back.
    ObjectRestore = 51, "object_restore", Sender::People(Right::Change, Touches::OneSpace);
    /// Objects may not be deleted until a day.
    LockSet = 52, "lock_set", Sender::People(Right::Signed, Touches::OneSpace);
    /// An admin keeps a space or objects as they are.
    HoldSet = 53, "hold_set", Sender::People(Right::Signed, Touches::OneSpace);
    /// The operator sets a space back to an earlier time.
    RestoreAsOf = 54, "restore_as_of", Sender::Service(ServiceKey::Operator);
    /// After the whole storage was brought back from a copy: all files of a space are there again.
    FilesBack = 56, "files_back", Sender::Cluster(Job::Restore);

    // links
    /// A new link.
    LinkCreate = 64, "link_create", Sender::People(Right::Read, Touches::OneSpace);
    /// Its options, its key, a pause.
    LinkUpdate = 65, "link_update", Sender::People(Right::Manage, Touches::OneSpace);
    /// The version of a folder that it shows.
    LinkRepoint = 71, "link_repoint", Sender::People(Right::Change, Touches::OneSpace);
    /// Its end.
    LinkRevoke = 66, "link_revoke", Sender::People(Right::Own, Touches::WhatItLooksUp);
    // 67 was a password at a link. The leader counts the wrong ones in its memory.
    /// A file for a file request: its files and bytes are counted.
    RequestUpload = 68, "request_upload", Sender::People(Right::Drop, Touches::OneSpace);
    /// Somebody opens a link.
    LinkOpen = 69, "link_open", Sender::People(Right::Anybody, Touches::WhatItLooksUp);
    /// What went out over many links since the last time.
    LinkCount = 70, "link_count", Sender::Cluster(Job::LinkCounts);

    // what services say
    /// What an account has paid for.
    EntitlementPut = 80, "entitlement_put", Sender::Service(ServiceKey::Payments);
    /// An order of the operator about an account.
    OperatorRow = 81, "operator_row", Sender::Service(ServiceKey::Operator);
    /// The operator's word that a key is over: a payments key, or a key of the metadata group.
    KeyRevocation = 82, "key_revocation", Sender::Service(ServiceKey::Operator);

    // the cluster itself
    /// A step in the life of a key of the metadata group.
    GroupKey = 96, "group_key", Sender::Cluster(Job::Keys);
    /// The regular work: holds that end, accounts whose next step is due, keys that are over.
    Tick = 97, "tick", Sender::Cluster(Job::Tick);
    /// A signed map: its keys and the servers that vote.
    Map = 98, "map", Sender::Cluster(Job::Map);
    /// One step of the deletion of an account.
    AccountErase = 99, "account_erase", Sender::Cluster(Job::Tick);
}
