//! S9A-15 to S9A-20: the token family rules, specified by the token server's code and tests
//! (`authenticate_as`, `rotation`, `fresh_grant`; `refresh_tests`, `repeats_sqlite_tests`).

use azlin_keys::UnixTime;
use azlin_regbase::{
    AccountId, DayStart, DeviceId, FamilyId, Generation, MemberId, TokenHash, UsedHashes,
};

use crate::error::FamilyError;
use crate::family::{classify, first, mark_used, reissue_unused, revoke, rotate, Match};
use crate::rows::{FamilyRow, RevokeReason};
use crate::testkit::SeededRng;

fn day(n: u64) -> DayStart {
    DayStart::of(UnixTime::from_secs(1_800_000_000 + n * 86_400))
}

fn h(n: u8) -> TokenHash {
    TokenHash::from_bytes([n; 32])
}

/// A family at generation 5: `used = [h1..h4]`, `current = h5`.
fn family_at_generation_5(current_used: bool) -> FamilyRow {
    FamilyRow {
        generation: Generation::new(5),
        used: UsedHashes::new(vec![h(1), h(2), h(3), h(4)]).unwrap(),
        current: h(5),
        current_used,
        ..first(
            AccountId::from_bytes([1; 16]),
            MemberId::from_bytes([2; 16]),
            DeviceId::from_bytes([3; 16]),
            FamilyId::from_bytes([4; 16]),
            h(5),
            day(0),
        )
    }
}

/// S9A-15 `classify_matches_the_old_rules` [M].
#[test]
fn s9a_15_classify_matches_the_old_rules() {
    let family = family_at_generation_5(false);
    assert_eq!(classify(&family, &h(5)), Match::Current);
    assert_eq!(
        classify(&family, &h(4)),
        Match::LostAnswer,
        "the newest used, the current one never presented"
    );
    assert_eq!(classify(&family, &h(3)), Match::Reused);
    assert_eq!(classify(&family, &h(2)), Match::Reused);
    assert_eq!(classify(&family, &h(1)), Match::Reused);
    assert_eq!(
        classify(&family, &h(99)),
        Match::Unknown,
        "a hash never seen"
    );
    assert_eq!(classify(&family, &h(0)), Match::Unknown);

    let presented = family_at_generation_5(true);
    assert_eq!(classify(&presented, &h(5)), Match::Current);
    assert_eq!(
        classify(&presented, &h(4)),
        Match::Previous,
        "once the current token was presented"
    );
    for old in [1, 2, 3] {
        assert_eq!(classify(&presented, &h(old)), Match::Reused);
    }
    assert_eq!(classify(&presented, &h(99)), Match::Unknown);

    // a revoked family still classifies (the caller refuses it)
    let revoked = revoke(&family, day(1), RevokeReason::Reuse);
    assert_eq!(classify(&revoked, &h(5)), Match::Current);
    assert_eq!(classify(&revoked, &h(1)), Match::Reused);
    // a family with nothing rotated away has no older and no newest hash
    let fresh = first(
        AccountId::from_bytes([1; 16]),
        MemberId::from_bytes([2; 16]),
        DeviceId::from_bytes([3; 16]),
        FamilyId::from_bytes([4; 16]),
        h(7),
        day(0),
    );
    assert_eq!(classify(&fresh, &h(7)), Match::Current);
    assert_eq!(classify(&fresh, &h(6)), Match::Unknown);
}

/// The comparison is constant time: the code compares with `subtle` (no `==` on hashes, no early
/// exit), as the test reads the source (the brief's S9A-15).
#[test]
fn s9a_15_the_comparison_is_constant_time() {
    let source = include_str!("../family.rs");
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        code.contains("ct_choice"),
        "classify compares through subtle's Choice"
    );
    assert!(code.contains("use subtle::Choice"));
    for banned in [
        "== *presented",
        "== presented",
        "presented ==",
        "presented.as_bytes()",
        ".contains(presented",
        "iter().position",
    ] {
        assert!(
            !code.contains(banned),
            "classify must not compare hashes with {banned:?}"
        );
    }
    // and the hash type itself compares in constant time
    assert!(h(1).ct_equal(&h(1)) && !h(1).ct_equal(&h(2)));
}

/// S9A-16 `rotate_spends_once` [M].
#[test]
fn s9a_16_rotate_spends_once() {
    let family = family_at_generation_5(false);
    let rotated = rotate(&family, Match::Current, h(6), day(3)).unwrap();
    assert_eq!(
        rotated.used.as_slice(),
        [h(1), h(2), h(3), h(4), h(5)],
        "the current hash is the newest used"
    );
    assert_eq!(rotated.current, h(6));
    assert_eq!(rotated.generation.get(), 6);
    assert!(!rotated.current_used);
    assert_eq!((rotated.rotated_at, rotated.last_used), (day(3), day(3)));
    assert_eq!(rotated.created_at, day(0), "the rest of the row is kept");
    assert_eq!(
        (
            rotated.account,
            rotated.member,
            rotated.device,
            rotated.family
        ),
        (family.account, family.member, family.device, family.family)
    );
    assert_eq!(rotated.revoked_at, None);

    // the lost-answer swap: the lost token is spent and the caller's token stays the newest used
    let swapped = rotate(&family, Match::LostAnswer, h(6), day(3)).unwrap();
    assert_eq!(swapped.used.as_slice(), [h(1), h(2), h(3), h(5), h(4)]);
    assert_eq!(swapped.current, h(6));
    assert_eq!(swapped.generation.get(), 6);
    assert!(!swapped.current_used);
    // the caller may ask again with the same token until the new token is used
    assert_eq!(classify(&swapped, &h(4)), Match::LostAnswer);
    let again = rotate(&swapped, Match::LostAnswer, h(7), day(3)).unwrap();
    assert_eq!(again.used.as_slice(), [h(1), h(2), h(3), h(5), h(6), h(4)]);
    assert_eq!(classify(&again, &h(4)), Match::LostAnswer);
    // the lost token, if it ever shows up, is a reuse; the newest token is the current one
    assert_eq!(classify(&swapped, &h(5)), Match::Reused);
    assert_eq!(classify(&swapped, &h(6)), Match::Current);
    // once the new token is presented the caller's token is only the previous one
    let used = mark_used(&swapped, day(4));
    assert_eq!(classify(&used, &h(4)), Match::Previous);
    assert_eq!(classify(&used, &h(6)), Match::Current);

    // the other classifications do not rotate
    for m in [Match::Previous, Match::Reused, Match::Unknown] {
        assert_eq!(
            rotate(&family, m, h(6), day(3)),
            Err(FamilyError::NotRotatable),
            "{m:?}"
        );
    }
    // a revoked family is never rotatable, whatever the match
    let revoked = revoke(&family, day(1), RevokeReason::Lockdown);
    for m in [
        Match::Current,
        Match::LostAnswer,
        Match::Previous,
        Match::Reused,
        Match::Unknown,
    ] {
        assert_eq!(
            rotate(&revoked, m, h(6), day(3)),
            Err(FamilyError::Revoked),
            "{m:?}"
        );
    }
    // a generation that would wrap is refused
    let worn = FamilyRow {
        generation: Generation::new(u32::MAX),
        ..family
    };
    assert_eq!(
        rotate(&worn, Match::Current, h(6), day(3)),
        Err(FamilyError::GenerationOverflow)
    );
}

/// `used` never exceeds 20: the 21st rotation drops the oldest hash, which is then `Unknown`, not
/// `Reused` (the bound of the old code: a token leaked that long ago is not noticed).
#[test]
fn s9a_16_used_is_bounded_and_the_21st_back_is_unknown_not_reused() {
    let mut family = first(
        AccountId::from_bytes([1; 16]),
        MemberId::from_bytes([2; 16]),
        DeviceId::from_bytes([3; 16]),
        FamilyId::from_bytes([4; 16]),
        h(0),
        day(0),
    );
    for n in 1..=25u8 {
        family = rotate(&family, Match::Current, h(n), day(1)).unwrap();
        assert!(family.used.len() <= 20);
    }
    assert_eq!(family.generation.get(), 25);
    assert_eq!(family.used.len(), 20);
    // 25 rotations: h0..h24 were rotated away, the last 20 are kept (h5..h24)
    assert_eq!(classify(&family, &h(25)), Match::Current);
    assert_eq!(classify(&family, &h(24)), Match::LostAnswer);
    assert_eq!(
        classify(&family, &h(5)),
        Match::Reused,
        "the oldest hash kept"
    );
    assert_eq!(
        classify(&family, &h(4)),
        Match::Unknown,
        "the 21st back is forgotten"
    );
    assert_eq!(classify(&family, &h(0)), Match::Unknown);
}

/// S9A-17 `a_family_made_for_a_device_starts_unused`.
#[test]
fn s9a_17_a_family_made_for_a_device_starts_unused() {
    let family = first(
        AccountId::from_bytes([1; 16]),
        MemberId::from_bytes([2; 16]),
        DeviceId::from_bytes([3; 16]),
        FamilyId::from_bytes([4; 16]),
        h(9),
        day(7),
    );
    assert_eq!(family.generation, Generation::ZERO);
    assert!(!family.current_used);
    assert!(family.used.is_empty());
    assert_eq!(family.current, h(9));
    assert_eq!(
        (family.created_at, family.last_used, family.rotated_at),
        (day(7), day(7), day(7))
    );
    assert_eq!(family.revoked_at, None);
    assert_eq!(family.reason, None);
    assert_eq!(family.family, FamilyId::from_bytes([4; 16]));
    assert_eq!(family.device, DeviceId::from_bytes([3; 16]));
}

/// S9A-18 `reissue_unused_only_before_the_token_was_presented` [M].
#[test]
fn s9a_18_reissue_unused_only_before_the_token_was_presented() {
    let family = first(
        AccountId::from_bytes([1; 16]),
        MemberId::from_bytes([2; 16]),
        DeviceId::from_bytes([3; 16]),
        FamilyId::from_bytes([4; 16]),
        h(1),
        day(0),
    );
    // the answer that carried h1 was lost: the family rotates once more
    let again = reissue_unused(&family, h(2), day(1)).unwrap();
    assert_eq!(again.current, h(2));
    assert_eq!(again.used.as_slice(), [h(1)]);
    assert_eq!(again.generation.get(), 1);
    assert!(!again.current_used);
    assert_eq!((again.rotated_at, again.last_used), (day(1), day(1)));
    // and once more when that answer was lost too
    let twice = reissue_unused(&again, h(3), day(1)).unwrap();
    assert_eq!(twice.current, h(3));
    assert_eq!(twice.used.as_slice(), [h(1), h(2)]);
    assert_eq!(twice.generation.get(), 2);
    // once the current token was presented the answer did arrive
    let presented = mark_used(&again, day(2));
    assert!(presented.current_used);
    assert_eq!(presented.last_used, day(2));
    assert_eq!(
        reissue_unused(&presented, h(9), day(2)),
        Err(FamilyError::AlreadyUsed)
    );
    assert_eq!(
        reissue_unused(
            &FamilyRow {
                current_used: true,
                ..family.clone()
            },
            h(9),
            day(2)
        ),
        Err(FamilyError::AlreadyUsed)
    );
    // a revoked family is refused first
    let revoked = revoke(&family, day(1), RevokeReason::Operator);
    assert_eq!(
        reissue_unused(&revoked, h(9), day(2)),
        Err(FamilyError::Revoked)
    );
}

/// S9A-19 `revoke_is_final_and_idempotent`.
#[test]
fn s9a_19_revoke_is_final_and_idempotent() {
    let family = family_at_generation_5(false);
    let revoked = revoke(&family, day(2), RevokeReason::Reuse);
    assert_eq!(revoked.revoked_at, Some(day(2)));
    assert_eq!(revoked.reason, Some(RevokeReason::Reuse));
    // the hashes are kept: the family still classifies
    assert_eq!(revoked.current, family.current);
    assert_eq!(revoked.used, family.used);
    // a second revoke keeps the first reason and day
    let again = revoke(&revoked, day(9), RevokeReason::Operator);
    assert_eq!(again, revoked);
    // a revoked family is never rotatable, reissuable or marked used
    assert_eq!(
        rotate(&revoked, Match::Current, h(6), day(3)),
        Err(FamilyError::Revoked)
    );
    assert_eq!(
        reissue_unused(&revoked, h(6), day(3)),
        Err(FamilyError::Revoked)
    );
    assert_eq!(mark_used(&revoked, day(3)), revoked);
}

/// The most hashes a family remembers (the old code's `USED_HASHES_KEPT`), written here again on purpose: the
/// model is the specification, not a view of the code.
const KEPT: usize = 20;

/// The token server's rotation rules as plain vectors, oldest hash first: what the property test
/// compares the family with after every step.
struct Model {
    current: TokenHash,
    used: Vec<TokenHash>,
    current_used: bool,
}

impl Model {
    fn new(current: TokenHash) -> Model {
        Model {
            current,
            used: Vec::new(),
            current_used: false,
        }
    }

    fn drop_oldest(&mut self) {
        while self.used.len() > KEPT {
            self.used.remove(0);
        }
    }

    /// A refresh with the current token, or a token issued again: the current token joins the used
    /// hashes as the newest, `new` is current and unused.
    fn rotate(&mut self, new: TokenHash) {
        self.used.push(self.current);
        self.drop_oldest();
        self.current = new;
        self.current_used = false;
    }

    /// A refresh with the newest used hash, whose answer was lost: the current token (never
    /// presented) goes BEFORE it and the presented one stays the newest.
    fn swap(&mut self, new: TokenHash) {
        let newest = self.used.pop();
        self.used.push(self.current);
        self.used.extend(newest);
        self.drop_oldest();
        self.current = new;
        self.current_used = false;
    }

    fn mark_used(&mut self) {
        self.current_used = true;
    }
}

/// S9A-20 `property_rotation_sequences`: random interleavings of `rotate`, lost answers,
/// `reissue_unused`, uses of the current token and replays of ANY earlier token hash never accept a
/// hash that is in `used` except as `LostAnswer` (the newest of `used` while the current token was
/// not presented), never leave two hashes accepted as `Current`, and a replay of an older hash is
/// `Reused` or `Unknown`, never `Current`.
#[test]
fn s9a_20_property_rotation_sequences() {
    let mut rng = SeededRng::new(0x20);
    let mut checked = 0u64;
    for _sequence in 0..2_000 {
        // distinct hashes: a counter in the first four bytes
        let mut counter = 0u32;
        let mut make = || {
            counter += 1;
            let mut bytes = [0u8; 32];
            bytes[..4].copy_from_slice(&counter.to_be_bytes());
            TokenHash::from_bytes(bytes)
        };
        let mut family = first(
            AccountId::from_bytes([1; 16]),
            MemberId::from_bytes([2; 16]),
            DeviceId::from_bytes([3; 16]),
            FamilyId::from_bytes([4; 16]),
            make(),
            day(0),
        );
        let mut issued = vec![family.current];
        let mut model = Model::new(family.current);
        let mut today = 0u64;
        for _step in 0..30 {
            today += rng.below(2);
            match rng.below(6) {
                // a refresh with the current token
                0 => {
                    let new = make();
                    if let Ok(next) = rotate(&family, Match::Current, new, day(today)) {
                        family = next;
                        issued.push(new);
                        model.rotate(new);
                    }
                }
                // a refresh whose answer was lost, then asked again with the token of the first
                1 => {
                    let presented = family.current;
                    let lost = make();
                    if let Ok(next) = rotate(&family, Match::Current, lost, day(today)) {
                        family = next;
                        issued.push(lost);
                        model.rotate(lost);
                        // the caller asks again with `presented`
                        let m = classify(&family, &presented);
                        assert_eq!(m, Match::LostAnswer, "the retry of a lost answer");
                        let new = make();
                        if let Ok(next) = rotate(&family, m, new, day(today)) {
                            family = next;
                            issued.push(new);
                            model.swap(new);
                            // the swap: the caller's token stays the newest, the token that was
                            // never presented goes before it, and the caller can ask once more
                            assert_eq!(family.used.newest(), Some(&presented));
                            assert_eq!(classify(&family, &presented), Match::LostAnswer);
                            assert_eq!(classify(&family, &lost), Match::Reused);
                        }
                    }
                }
                // a token-issuing answer was lost
                2 => {
                    let new = make();
                    match reissue_unused(&family, new, day(today)) {
                        Ok(next) => {
                            assert!(!family.current_used);
                            family = next;
                            issued.push(new);
                            model.rotate(new);
                        }
                        Err(error) => assert_eq!(error, FamilyError::AlreadyUsed),
                    }
                }
                // the current token is presented without rotating
                3 => {
                    family = mark_used(&family, day(today));
                    model.mark_used();
                }
                // a replay of an earlier token
                _ => {
                    let pick = rng.below(issued.len() as u64) as usize;
                    let replay = issued[pick];
                    let m = classify(&family, &replay);
                    if replay == family.current {
                        assert_eq!(m, Match::Current);
                    } else {
                        assert_ne!(m, Match::Current, "an older token is never the current one");
                    }
                }
            }
            // the family is what the rules make of the same steps (the model is plain vectors)
            assert_eq!(family.current, model.current, "the current hash");
            assert_eq!(
                family.used.as_slice(),
                model.used.as_slice(),
                "the used hashes, oldest first"
            );
            assert_eq!(
                family.current_used, model.current_used,
                "the current token was used"
            );
            // the invariants, over every hash ever made
            assert!(family.used.len() <= 20);
            let newest = family.used.newest().copied();
            let mut currents = 0;
            for hash in &issued {
                let m = classify(&family, hash);
                let in_used = family.used.as_slice().contains(hash);
                match m {
                    Match::Current => {
                        currents += 1;
                        assert_eq!(*hash, family.current);
                    }
                    Match::LostAnswer => {
                        assert!(in_used && Some(*hash) == newest && !family.current_used);
                    }
                    Match::Previous => {
                        assert!(in_used && Some(*hash) == newest && family.current_used);
                    }
                    Match::Reused => {
                        assert!(in_used && Some(*hash) != newest);
                    }
                    Match::Unknown => assert!(!in_used && *hash != family.current),
                }
                // a hash in `used` is only ever accepted as the lost answer of the newest
                if in_used && *hash != family.current {
                    let accepted = matches!(m, Match::LostAnswer | Match::Previous);
                    assert_eq!(accepted, Some(*hash) == newest, "{m:?}");
                }
                checked += 1;
            }
            assert_eq!(
                currents, 1,
                "exactly one hash is accepted as the current token"
            );
        }
    }
    assert!(checked > 100_000, "{checked} classifications checked");
}
