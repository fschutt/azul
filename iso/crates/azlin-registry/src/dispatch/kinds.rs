//! The table of the registry's orders: one row each, with who sends it. An order without a row does
//! not compile.

use super::origin::{Job, ServiceKey};

/// Who sends an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    /// Somebody at a device, an app or a link. Which right the message needs stands beside the
    /// message.
    People,
    /// A service, by its key in the signed map.
    Service(ServiceKey),
    /// The cluster itself, in a run of this job.
    Cluster(Job),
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
    SessionRefresh = 1, "session_refresh", Sender::People;
    /// A new device shows its keys.
    EnrollBegin = 2, "device_enroll_begin", Sender::People;
    // 3 was the claim of a new device. With its signed entry in the team log it is in.
    /// Where a device is reached.
    PushRegister = 4, "push_register", Sender::People;

    // the team log
    /// Entries of the team log.
    TeamLogAppend = 16, "team_log_append", Sender::People;
    /// One entry that takes devices out.
    DeviceRemove = 17, "device_remove", Sender::People;

    // the member list of a space
    /// The first entry of a space.
    SpaceCreate = 32, "space_create", Sender::People;
    /// A new key.
    SpaceKeyRotate = 33, "space_key_rotate", Sender::People;
    /// How much of the past a new member may read.
    SpaceHistorySet = 34, "space_history_set", Sender::People;
    /// Somebody gets a role.
    GrantSet = 35, "grant_set", Sender::People;
    /// Somebody loses it.
    GrantRevoke = 36, "grant_revoke", Sender::People;
    /// How long old versions stay.
    RetentionSet = 37, "retention_set", Sender::People;
    /// A file request.
    RequestCreate = 38, "request_create", Sender::People;
    /// Its end.
    RequestRevoke = 39, "request_revoke", Sender::People;
    /// Wrapped keys for others who may read, from somebody who has the key.
    KeysAdd = 40, "keys_add", Sender::People;

    // files and logs
    /// The next entry of the files.
    HeadSet = 48, "head_set", Sender::People;
    /// A record of a log.
    LogAppend = 49, "log_append", Sender::People;
    /// Objects go, by a signed record.
    ObjectDelete = 50, "object_delete", Sender::People;
    /// They come back.
    ObjectRestore = 51, "object_restore", Sender::People;
    /// Objects may not be deleted until a day.
    LockSet = 52, "lock_set", Sender::People;
    /// An admin keeps a space or objects as they are.
    HoldSet = 53, "hold_set", Sender::People;
    /// The operator sets a space back to an earlier time.
    RestoreAsOf = 54, "restore_as_of", Sender::Service(ServiceKey::Operator);

    // links
    /// A new link.
    LinkCreate = 64, "link_create", Sender::People;
    /// Its options, or the version that it shows.
    LinkUpdate = 65, "link_update", Sender::People;
    /// Its end.
    LinkRevoke = 66, "link_revoke", Sender::People;
    // 67 was a password at a link. The leader counts the wrong ones in its memory.
    /// A file for a file request: its files and bytes are counted.
    RequestUpload = 68, "request_upload", Sender::People;
    /// Somebody opens a link.
    LinkOpen = 69, "link_open", Sender::People;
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
}
