//! A stolen payments key that writes an old day on an entitlement. The other rules of the payments keys are
//! tested in tests/creds/entitlement_tests.rs; this one is in the library because the replay of
//! scripts/mutants/X-DELTA-W1S9E-5.patch runs the tests of the library only.

use azlin_keys::{Entropy, EntropyError, Span};
use azlin_regbase::{
    new_key_suite, AccountId, AccountKind, AnchorSet, AnchorsFrom, DayStart, EntitlementState,
    Features, KeyWindow, LeaderTime, RegionId, RegionSet, SmallText,
};
use azlin_seams::ByteCount;

use super::{sign_entitlement, verify_entitlement, EntitlementClaims, EntitlementFor};
use crate::error::EntitlementError;
use crate::signer::{SeedSigner, Signer};

const DAY: u64 = 86_400;

/// The same bytes every time: what a signature draws does not matter here.
struct Same;

impl Entropy for Same {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        out.fill(7);
        Ok(())
    }
}

fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

fn claims(issued_day: u64) -> EntitlementClaims {
    EntitlementClaims {
        whom: EntitlementFor::Account(AccountId::from_bytes([0x11; 16])),
        kind: AccountKind::Team,
        seats: 25,
        quota: ByteCount::gib(500),
        retention: Span::days(90),
        features: Features::new(vec![SmallText::new("team").expect("a word")]).expect("features"),
        period_until: None,
        state: EntitlementState::Active,
        regions_allowed: RegionSet::new(vec![RegionId::new(1)]).expect("regions"),
        issued_at: DayStart::from_start(at(issued_day * DAY)).expect("a day start"),
        version: 7,
    }
}

/// The attack of drift row X-DELTA-W1S9E-5: the payments key was retired at day 200 and is stolen
/// afterwards; the thief signs an entitlement and writes a day inside the old window on it, so that the
/// retirement rule (the window is tested at the day of issue) accepts it. The registry has revoked the
/// key from day 150: an entitlement dated at or after that day is refused, as an alarm, however long
/// after the retirement it is put.
#[test]
fn a_stolen_payments_key_cannot_back_date_an_entitlement() {
    let secret = [new_key_suite().0.to_be_bytes().as_slice(), &[41u8; 64]].concat();
    let payments = SeedSigner::from_secret(&secret).expect("the seeds of a key");
    let anchors = |revoked_from_day: Option<u64>| AnchorSet {
        payments: vec![KeyWindow {
            public: payments.public(),
            not_before: at(0),
            not_after: Some(at(200 * DAY)),
            revoked_from: revoked_from_day.map(|d| at(d * DAY)),
        }],
        operator: Vec::new(),
        identity: Vec::new(),
        from: AnchorsFrom::NoMap,
    };
    let thief_now = at(300 * DAY + 10);
    let signed = |issued_day: u64| {
        sign_entitlement(&payments, claims(issued_day), &mut Same).expect("signs")
    };
    // nobody marked the key revoked: the back-dated day verifies, which is why the mark exists
    assert!(
        verify_entitlement(&signed(160), &anchors(None), thief_now).is_ok(),
        "a retired key that is not revoked keeps its entitlements"
    );
    // revoked from day 150: the same entitlement is refused, and so is the revocation day itself
    for issued_day in [160, 150] {
        assert_eq!(
            verify_entitlement(&signed(issued_day), &anchors(Some(150)), thief_now).err(),
            Some(EntitlementError::Revoked),
            "dated day {issued_day}"
        );
    }
    assert!(EntitlementError::Revoked.is_alarm());
    // what the key signed before the revocation stays valid, also long after it
    assert!(verify_entitlement(&signed(149), &anchors(Some(150)), thief_now).is_ok());
}
