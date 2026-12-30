//! Reading a row that decides about a right.
//!
//! A read has four ways to give no row, and each is a refusal with its own word. There is no
//! function here that returns an `Option`, a `bool` or a default, so whoever writes `?` refuses:
//!
//! | [`NoRow`] | example | what the caller does |
//! |---|---|---|
//! | `Missing` | nobody ever added this device | gives up |
//! | `Old` | the rules of the account changed a second ago, and this server has not read that yet | asks another server |
//! | `Foreign` | the device exists, in another account | gives up, and cannot tell it from `Missing` |
//! | `Unreadable` | the disk did not answer | asks again later |

use azlin_regbase::{AccountId, DeviceId, FamilyId, MemberId, PolicyEpoch};

use crate::apply::{Code, Refusal};
use crate::error::StoreError;
use crate::rows::{AccountRow, DeviceRow, FamilyRow, MemberRow};
use crate::store::RegistryRead;

/// Which row was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Which {
    /// The account.
    Account,
    /// The person or the app.
    Member,
    /// The device.
    Device,
    /// The token family.
    Family,
}

/// Why there is no row to go by. It is always a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRow {
    /// The registry has no such row.
    Missing(Which),
    /// This copy of the registry is older than what the caller has seen.
    Old(Which),
    /// There is a row with this id, and it belongs to somebody else.
    Foreign(Which),
    /// The store did not answer, or the row does not decode.
    Unreadable(Which, StoreError),
}

impl Refusal for NoRow {
    fn code(&self) -> Code {
        match self {
            // one code for both: a stranger does not learn which ids are taken
            NoRow::Missing(_) | NoRow::Foreign(_) => Code::NotFound,
            NoRow::Old(_) => Code::Lagging,
            NoRow::Unreadable(..) => Code::NotReady,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            NoRow::Missing(which) | NoRow::Foreign(which) => match which {
                Which::Account => "no_such_account",
                Which::Member => "no_such_member",
                Which::Device => "no_such_device",
                Which::Family => "no_such_family",
            },
            NoRow::Old(_) => "registry_behind",
            NoRow::Unreadable(..) => "registry_unreadable",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// The row, or why there is none.
fn there<T>(which: Which, read: Result<Option<T>, StoreError>) -> Result<T, NoRow> {
    match read {
        Ok(Some(row)) => Ok(row),
        Ok(None) => Err(NoRow::Missing(which)),
        Err(why) => Err(NoRow::Unreadable(which, why)),
    }
}

/// The row when it is `ours`.
fn ours<T>(which: Which, row: T, ours: impl FnOnce(&T) -> bool) -> Result<T, NoRow> {
    if ours(&row) {
        Ok(row)
    } else {
        Err(NoRow::Foreign(which))
    }
}

/// The account `id`.
pub fn account(view: &impl RegistryRead, id: &AccountId) -> Result<AccountRow, NoRow> {
    let row = there(Which::Account, view.account(id))?;
    ours(Which::Account, row, |row| row.account == *id)
}

/// The account `id`, when this copy knows its rules at least as far as `seen`, the number of the
/// rules in the caller's credential.
pub fn account_as_new_as(
    view: &impl RegistryRead,
    id: &AccountId,
    seen: PolicyEpoch,
) -> Result<AccountRow, NoRow> {
    let row = account(view, id)?;
    if row.policy_epoch.get() < seen.get() {
        return Err(NoRow::Old(Which::Account));
    }
    Ok(row)
}

/// The member `id` of `account`.
pub fn member(
    view: &impl RegistryRead,
    account: &AccountId,
    id: &MemberId,
) -> Result<MemberRow, NoRow> {
    let row = there(Which::Member, view.member(account, id))?;
    ours(Which::Member, row, |row| {
        row.account == *account && row.member == *id
    })
}

/// The device `id`, when it is one of `member` in `account`.
pub fn device(
    view: &impl RegistryRead,
    account: &AccountId,
    member: &MemberId,
    id: &DeviceId,
) -> Result<DeviceRow, NoRow> {
    let row = there(Which::Device, view.device(id))?;
    ours(Which::Device, row, |row| {
        row.device == *id && row.account == *account && row.member == *member
    })
}

/// The token family `id`, when it is one of `device` in `account`.
pub fn family(
    view: &impl RegistryRead,
    account: &AccountId,
    device: &DeviceId,
    id: &FamilyId,
) -> Result<FamilyRow, NoRow> {
    let row = there(Which::Family, view.family(id))?;
    ours(Which::Family, row, |row| {
        row.family == *id && row.account == *account && row.device == *device
    })
}
