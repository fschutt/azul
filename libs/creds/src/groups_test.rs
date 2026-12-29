//! The placement check by itself. What it means for a whole credential and a whole assertion is tested in
//! tests/creds/placement.rs; this one is in the library because the replay of
//! scripts/mutants/X-DELTA-W1S9E-3.patch runs the tests of the library only.

use azlin_regbase::{AccountId, MetaGroupId};

use super::{check_placement, InstalledAccount};
use crate::error::Placement;

#[test]
fn a_group_vouches_only_for_the_accounts_that_live_on_it() {
    let (one, two) = (MetaGroupId::new(1), MetaGroupId::new(2));
    let account = AccountId::from_bytes([0x11; 16]);
    let placed = InstalledAccount::new(account, one);
    assert_eq!(check_placement(&placed, &account, one), Ok(()));
    assert_eq!(
        check_placement(&placed, &account, two),
        Err(Placement::GroupMismatch)
    );
    // an account the verifier does not know is refused, whichever group vouches for it
    let unknown = AccountId::from_bytes([0x99; 16]);
    for group in [one, two] {
        assert_eq!(
            check_placement(&placed, &unknown, group),
            Err(Placement::UnknownAccount)
        );
    }
}
