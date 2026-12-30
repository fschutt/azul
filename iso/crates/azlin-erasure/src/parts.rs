//! What the metadata group has of one account, and when each part of it goes.
//!
//! | when | what |
//! |---|---|
//! | at once | the key of the names, the links |
//! | with its space | the keys of a space, its files, its member list |
//! | when no space is left | keys of people and groups, groups, devices, members, the account |
//!
//! People, devices and their keys stay as long as one space stays, because a space under a legal hold must still be readable for those who
//! could read it.
//!
//! A new table of the registry gets a line in [`Table`]. Without one a test of the registry fails, so nobody forgets to decide.

use azlin_regbase::SpaceId;

/// What goes at once, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OncePart {
    /// The wraps of the key that opens the names and addresses in the team log. After this nobody reads them any more, here, on a device or
    /// in a backup of the log.
    NamesKeys,
    /// Links and file requests. Their numbers and readable names stay taken, so nobody else can show his files under an address that stands on
    /// a poster.
    Links,
}

/// What goes with a space, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpacePart {
    /// The wraps of its keys. After this its files are noise.
    Keys,
    /// Heads, conversations, orders, and the objects. The sweep takes the pieces from the disks, because no object names them any more.
    Files,
    /// The signed entries of its member list and the mark beside them.
    Log,
    /// Grants, and at the end the row that says that there is such a space.
    Rows,
}

/// What goes when no space is left, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LastPart {
    /// The wraps of the keys of people and groups, the notes for new devices, the ways back.
    TeamKeys,
    /// Groups, who is in them, their rules.
    Groups,
    /// The devices, and the note about each one that was taken out.
    Devices,
    /// The members, and the same notes about them.
    Members,
    /// The lines that say what was done to the account.
    AccountLog,
    /// The account itself, and the rows about it as a whole: which space is its root, how many bytes its logs have.
    Account,
}

/// One part of the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    /// It goes at once.
    Once(OncePart),
    /// It goes with its space.
    OfSpace(SpaceId, SpacePart),
    /// It goes when no space is left.
    Last(LastPart),
}

impl OncePart {
    /// The first one.
    pub const FIRST: OncePart = OncePart::NamesKeys;

    /// What comes behind it.
    #[must_use]
    pub const fn next(self) -> Option<OncePart> {
        match self {
            OncePart::NamesKeys => Some(OncePart::Links),
            OncePart::Links => None,
        }
    }
}

impl SpacePart {
    /// The first one.
    pub const FIRST: SpacePart = SpacePart::Keys;

    /// What comes behind it.
    #[must_use]
    pub const fn next(self) -> Option<SpacePart> {
        match self {
            SpacePart::Keys => Some(SpacePart::Files),
            SpacePart::Files => Some(SpacePart::Log),
            SpacePart::Log => Some(SpacePart::Rows),
            SpacePart::Rows => None,
        }
    }
}

impl LastPart {
    /// The first one.
    pub const FIRST: LastPart = LastPart::TeamKeys;

    /// What comes behind it.
    #[must_use]
    pub const fn next(self) -> Option<LastPart> {
        match self {
            LastPart::TeamKeys => Some(LastPart::Groups),
            LastPart::Groups => Some(LastPart::Devices),
            LastPart::Devices => Some(LastPart::Members),
            LastPart::Members => Some(LastPart::AccountLog),
            LastPart::AccountLog => Some(LastPart::Account),
            LastPart::Account => None,
        }
    }
}

impl Part {
    /// The tables in which its rows lie.
    #[must_use]
    pub const fn tables(self) -> &'static [Table] {
        match self {
            Part::Once(OncePart::NamesKeys) | Part::Last(LastPart::TeamKeys) => &[Table::TeamRow],
            Part::Once(OncePart::Links) => &[Table::ShareRow],
            Part::OfSpace(_, SpacePart::Keys | SpacePart::Rows) => &[Table::SpaceRow],
            Part::OfSpace(_, SpacePart::Files) => &[Table::SyncRow],
            Part::OfSpace(_, SpacePart::Log) => &[Table::LogEntry, Table::LogMark],
            Part::Last(LastPart::Groups) => &[Table::GroupMember, Table::GroupPolicy, Table::Group],
            Part::Last(LastPart::Devices) => &[Table::Device, Table::Revocation],
            Part::Last(LastPart::Members) => &[Table::Member, Table::Revocation],
            Part::Last(LastPart::AccountLog) => &[Table::AccountLog],
            Part::Last(LastPart::Account) => &[Table::SpaceRow, Table::SyncRow, Table::Account],
        }
    }
}

/// A table of the registry with rows of single accounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Table {
    /// Accounts.
    Account,
    /// What was done to an account.
    AccountLog,
    /// Members.
    Member,
    /// Devices.
    Device,
    /// What was taken back.
    Revocation,
    /// Groups of people.
    Group,
    /// Who is in a group.
    GroupMember,
    /// The rules of a group.
    GroupPolicy,
    /// The signed entries of the team log and of the member lists.
    LogEntry,
    /// How far the rows follow a log.
    LogMark,
    /// What is known about the spaces.
    SpaceRow,
    /// Keys and notes beside the team log.
    TeamRow,
    /// Links and file requests.
    ShareRow,
    /// Paid plans that wait for the first who shows their secret. A used one says which account has got it.
    Invitation,
    /// Files, conversations, locks, holds.
    SyncRow,
}

/// What an erased account leaves behind in a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaves {
    /// No row.
    NoRow,
    /// The entries of the team log, their mark, and what the operator signed when that log was set back. The names in the entries cannot be
    /// opened any more.
    TeamLog,
    /// No row about a link. A list beside the table keeps each number and each readable name, and says that it belongs to nobody any more. So
    /// nobody else gets the address that stands on a poster.
    NumbersOfLinks,
    /// No row about a space. The same kind of list keeps the number of each space, so it is never given out again.
    NumbersOfSpaces,
    /// A row that goes by itself on the last day of its paper, whoever it is about. Until then a second try with the same secret hears that
    /// it was used.
    UntilItsDay,
}

impl Table {
    /// All of them.
    pub const ALL: [Table; 15] = [
        Table::Account,
        Table::AccountLog,
        Table::Member,
        Table::Device,
        Table::Revocation,
        Table::Group,
        Table::GroupMember,
        Table::GroupPolicy,
        Table::LogEntry,
        Table::LogMark,
        Table::SpaceRow,
        Table::TeamRow,
        Table::ShareRow,
        Table::Invitation,
        Table::SyncRow,
    ];

    /// Its name in the database.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Table::Account => "reg_account",
            Table::AccountLog => "reg_account_log",
            Table::Member => "reg_member",
            Table::Device => "reg_device",
            Table::Revocation => "reg_revocation",
            Table::Group => "reg_group",
            Table::GroupMember => "reg_group_member",
            Table::GroupPolicy => "reg_group_policy",
            Table::LogEntry => "reg_log_entry",
            Table::LogMark => "reg_log_mark",
            Table::SpaceRow => "reg_space_row",
            Table::TeamRow => "reg_team_row",
            Table::ShareRow => "reg_share_row",
            Table::Invitation => "reg_invitation",
            Table::SyncRow => "reg_sync_row",
        }
    }

    /// What stays in it.
    #[must_use]
    pub const fn leaves(self) -> Leaves {
        match self {
            Table::LogEntry | Table::LogMark | Table::SyncRow => Leaves::TeamLog,
            Table::ShareRow => Leaves::NumbersOfLinks,
            Table::SpaceRow => Leaves::NumbersOfSpaces,
            Table::Invitation => Leaves::UntilItsDay,
            Table::Account
            | Table::AccountLog
            | Table::Member
            | Table::Device
            | Table::Revocation
            | Table::Group
            | Table::GroupMember
            | Table::GroupPolicy
            | Table::TeamRow => Leaves::NoRow,
        }
    }
}

#[cfg(test)]
#[path = "parts_test.rs"]
mod tests;
