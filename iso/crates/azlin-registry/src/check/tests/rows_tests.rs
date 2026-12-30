//! A row that is missing, old, foreign or unreadable is a refusal, each with its own word.

use azlin_regbase::{AccountId, AccountRole, DeviceId, FamilyId, MemberId, PolicyEpoch};

use crate::apply::{refusal_defects, Code, Refusal};
use crate::check::rows::{account, account_as_new_as, device, family, member};
use crate::check::{NoRow, Which};
use crate::error::StoreError;
use crate::rows::{DeviceState, MemberState};
use crate::testkit::{FaultyRead, Fixture};

const NOBODY: [u8; 16] = [0xee; 16];

#[test]
fn a_missing_row_is_never_yes() {
    let f = Fixture::personal();
    let reg = &f.reg;
    assert_eq!(
        account(reg, &AccountId::from_bytes(NOBODY)),
        Err(NoRow::Missing(Which::Account))
    );
    assert_eq!(
        account_as_new_as(reg, &AccountId::from_bytes(NOBODY), PolicyEpoch::new(0)),
        Err(NoRow::Missing(Which::Account))
    );
    assert_eq!(
        member(reg, &f.account, &MemberId::from_bytes(NOBODY)),
        Err(NoRow::Missing(Which::Member))
    );
    assert_eq!(
        device(reg, &f.account, &f.owner, &DeviceId::from_bytes(NOBODY)),
        Err(NoRow::Missing(Which::Device))
    );
    assert_eq!(
        family(reg, &f.account, &f.device, &FamilyId::from_bytes(NOBODY)),
        Err(NoRow::Missing(Which::Family))
    );
    // and what is there is found, so the lines above refuse because of the row
    assert_eq!(
        account(reg, &f.account).map(|row| row.account),
        Ok(f.account)
    );
    assert_eq!(
        member(reg, &f.account, &f.owner).map(|row| row.member),
        Ok(f.owner)
    );
    assert_eq!(
        device(reg, &f.account, &f.owner, &f.device).map(|row| row.device),
        Ok(f.device)
    );
    assert_eq!(
        family(reg, &f.account, &f.device, &f.family).map(|row| row.family),
        Ok(f.family)
    );
}

#[test]
fn the_row_of_somebody_else_is_no_row() {
    let mut f = Fixture::personal();
    let theirs = AccountId::from_bytes([0x77; 16]);
    let stranger = f.add_member(theirs, AccountRole::Owner, MemberState::Active);
    let phone = f.add_device(theirs, stranger, DeviceState::Active);
    let (token, _) = f.add_family(phone).expect("the device is there");
    let foreign = Err(NoRow::Foreign(Which::Device));

    // a device of another account, and one of another person of the same account
    assert_eq!(device(&f.reg, &f.account, &f.owner, &phone), foreign);
    let colleague = f.add_member(f.account, AccountRole::Member, MemberState::Active);
    assert_eq!(device(&f.reg, &f.account, &colleague, &f.device), foreign);
    assert_eq!(
        family(&f.reg, &f.account, &f.device, &token),
        Err(NoRow::Foreign(Which::Family))
    );
}

#[test]
fn a_copy_that_is_behind_the_caller_says_so() {
    let mut f = Fixture::personal();
    assert!(f.set_account(f.account, |row| row.policy_epoch = PolicyEpoch::new(4)));
    let at = |seen| account_as_new_as(&f.reg, &f.account, PolicyEpoch::new(seen)).map(|_| ());
    assert_eq!(at(3), Ok(()));
    assert_eq!(at(4), Ok(()));
    assert_eq!(at(5), Err(NoRow::Old(Which::Account)));
}

#[test]
fn a_store_that_does_not_answer_is_no_missing_row() {
    let f = Fixture::personal();
    let failed = |which| NoRow::Unreadable(which, StoreError::Unavailable);
    assert_eq!(
        account(&FaultyRead::new(&f.reg, 1), &f.account),
        Err(failed(Which::Account))
    );
    assert_eq!(
        member(&FaultyRead::new(&f.reg, 1), &f.account, &f.owner),
        Err(failed(Which::Member))
    );
    assert_eq!(
        device(&FaultyRead::new(&f.reg, 1), &f.account, &f.owner, &f.device),
        Err(failed(Which::Device))
    );
    assert_eq!(
        family(
            &FaultyRead::new(&f.reg, 1),
            &f.account,
            &f.device,
            &f.family
        ),
        Err(failed(Which::Family))
    );
}

#[test]
fn the_four_refusals_have_a_code_and_a_word() {
    let which = [Which::Account, Which::Member, Which::Device, Which::Family];
    for which in which {
        let missing = NoRow::Missing(which);
        let old = NoRow::Old(which);
        let foreign = NoRow::Foreign(which);
        let unreadable = NoRow::Unreadable(which, StoreError::Unavailable);
        for refusal in [missing, old, foreign, unreadable] {
            assert!(refusal_defects(&refusal).is_empty(), "{refusal:?}");
        }
        // a stranger cannot tell an id that is taken from one that is free
        assert_eq!(missing.code(), foreign.code());
        assert_eq!(missing.reason(), foreign.reason());
        // and these two say that the caller did nothing wrong
        assert_eq!(old.code(), Code::Lagging);
        assert_eq!(unreadable.code(), Code::NotReady);
    }
}
