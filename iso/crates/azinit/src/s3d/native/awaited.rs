//! Two things that the protocol says itself, and that this door reads from here until `libs/contract` and `libs/wire`
//! have them: the list of the rights, and which one a question needs.
//!
//! When they are there, [`Right`] becomes a `pub use`, and [`HasRight`] goes: [`super::allowed`] then asks the question.

use azlin_wire::question::Ask;
use azlin_wire::verbs::*;

/// What somebody needs for a question. Each question needs exactly one, and there is no "none": a question that a
/// stranger may ask says [`Right::Anybody`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Right {
    /// Everybody, without a credential too.
    Anybody = 1,
    /// A device or an app, and only about itself, its person and its spaces. Never a link.
    Own = 2,
    /// A device of an active member of the account. No app and no guest of the account.
    Member = 3,
    /// Whoever reads in this space: a viewer, an editor, a manager, an app with that permission.
    Read = 4,
    /// [`Right::Read`], or a link whose record names exactly this object.
    Open = 5,
    /// Whoever reads and writes in this space: an editor, a manager, an app with both.
    Change = 6,
    /// [`Right::Change`], or a link for its own log of comments.
    Append = 7,
    /// Whoever holds the address of the file request.
    Drop = 8,
    /// A manager of the space, or an app with that permission.
    Manage = 9,
    /// Somebody known sends it, and the signature in the body decides.
    Signed = 10,
    /// Whoever began this upload, with the same device.
    OwnUpload = 11,
    /// A server of this cluster, by its key in the signed map.
    OtherNode = 12,
    /// The payments service or the operator, by a key that the signed map names.
    Service = 13,
    /// Somebody without a credential who names an open invitation, or an account that has no first entry yet.
    Joining = 14,
    /// Whoever proved a way back into his account, for a few minutes.
    Recovering = 15,
}

/// A question that says which right it needs.
pub trait HasRight: Ask {
    fn right(&self) -> Right;
}

macro_rules! rights {
    ($($right:ident: $($question:ident)+;)+) => {
        $($(impl HasRight for $question {
            fn right(&self) -> Right {
                Right::$right
            }
        })+)+
    };
}

rights! {
    Anybody: Hello Ping MapGet PriceList SessionRefresh DeviceEnrollBegin DeviceEnrollFinish LinkResolve LinkLogin;
    Own: Watch MemberAssert PushRegister SpaceKeyGet;
    Member: TeamLogGet MemberGet;
    Read: ObjectLocate ObjectList HeadGet HeadList LogGet SpaceChainGet LinkCreate LinkList ObjectVerify LockGet
        ReplicaStatus;
    Open: ObjectGet;
    Change: PackPut PackCommit ObjectDelete HeadSet InboxList;
    Append: LogAppend;
    Drop: RequestUpload;
    Manage: LinkUpdate LinkRevoke;
    Signed: DeviceRemove SpaceCreate SpaceKeyRotate RetentionSet SpaceHistorySet GrantSet GrantRevoke RequestCreate
        RequestRevoke TeamLogAppend LockSet HoldSet SpacePromote;
    OwnUpload: ShardPut ShardForward PackCancel;
    OtherNode: ReplicateStream;
    Service: RestoreAsOf EntitlementPut;
}
