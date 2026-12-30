//! By which rules a person gets a credential, over a real team log. Alice is the owner, Bob is a member, and there is
//! a group whose rules are stricter than the ones of the account.

use azlin_contract::native::Right;
use azlin_keys::Span;
use azlin_policy::{PolicyPatch, ANY_CLIENT};
use azlin_regbase::{AsksFrom, ClientVersion};
use azlin_seams::RestoreEpoch;
use azlin_teamlog::{Op, PolicyScope, Role};

use crate::apply::Applied;
use crate::check::{may, About, Asker, Known, May, Reach, Whether, Who};
use crate::dispatch::team_log::bed::{
    at, device, group, into_group, member, new_group, says, Bed, ALICE, ALICES_LAPTOP, A_DAY, BOB,
    BOBS_LAPTOP, PROGRAM,
};
use crate::dispatch::team_log::AddsAs;
use crate::error::{ApplyError, StoreError};
use crate::rows::DeviceState;
use crate::session::SsoFacts;
use crate::session::{
    apply_refresh, GrantFacts, RefreshCmd, RefreshOutcome, RefreshRefusal, RefreshSubject,
};
use crate::store::{Change, RegistryRead};
use crate::testkit::{key_proof, keys_with, signing_key, CountingRead, FaultyRead, FIRST_KEY};

use super::support::{grant_of, memory, nonce, refusal_of, settles, text};

/// The group with the stricter rules.
const FINANCE: u8 = 1;

/// A group inside of [`FINANCE`].
const BOOKING: u8 = 2;

/// The time of the questions: every order of [`team`] counts since long.
const NOW: u64 = 2 * A_DAY;

/// The account of Alice and Bob. `members` are in the group finance, and it has these rules.
fn team(members: &[u8], rules: PolicyPatch) -> Bed {
    let mut bed = Bed::with_bob();
    let mut orders = vec![new_group(FINANCE)];
    orders.extend(members.iter().map(|who| into_group(FINANCE, *who)));
    orders.push(Op::PolicySet {
        scope: PolicyScope::Group(group(FINANCE)),
        patch: rules,
    });
    ordered(&mut bed, orders, 30);
    bed
}

/// Alice orders this from her laptop.
fn ordered(bed: &mut Bed, orders: Vec<Op>, now: u64) {
    let orders = orders.into_iter().map(|op| says(ALICES_LAPTOP, op));
    let change = bed.change(orders.collect(), Vec::new(), now);
    bed.must(AddsAs::Member, change, now);
}

/// The first question of a laptop. The rows of the registry have a key of the tests for it.
fn question(bed: &mut Bed, laptop: u8) -> RefreshCmd {
    let key = signing_key(laptop);
    let laptop = device(laptop);
    let mut row = bed.fx.reg.device(&laptop).unwrap().unwrap();
    row.keys = keys_with(&key);
    row.hardware = None;
    row.state = DeviceState::Active;
    bed.fx.reg.seed(&[Change::PutDevice(row)]);
    let from = AsksFrom::Device {
        device: laptop,
        last: None,
        attempt: 1,
    };
    RefreshCmd {
        account: bed.account,
        subject: RefreshSubject::Device {
            device: laptop,
            proof: key_proof(&from, &bed.account, 1, &key),
            last: None,
            attempt: 1,
        },
        nonce: nonce(1),
        client: PROGRAM,
        restores: RestoreEpoch::ZERO,
        sso: None,
        attestation: None,
    }
}

fn answer(bed: &Bed, cmd: &RefreshCmd) -> Applied<RefreshOutcome> {
    let ctx = bed.fx.ctx(7, at(NOW).as_secs());
    apply_refresh(&bed.fx.reg, &memory(), &ctx, cmd).unwrap()
}

/// He signed in at the company so long ago.
fn signed_in(ago: Span) -> Option<SsoFacts> {
    Some(SsoFacts {
        provider: text("acme"),
        auth_time: at(NOW - ago.as_secs()),
    })
}

fn company() -> PolicyPatch {
    PolicyPatch {
        sso_required: Some(true),
        ..PolicyPatch::default()
    }
}

/// Only finance has to sign in at the company. Bob of finance gets no credential without that. When he is not in
/// finance, nobody asks him.
#[test]
fn a_rule_of_a_group_holds_for_whoever_is_in_it() {
    let mut inside = team(&[BOB], company());
    let mut cmd = question(&mut inside, BOBS_LAPTOP);
    let refused = answer(&inside, &cmd);
    assert_eq!(refusal_of(&refused), RefreshRefusal::SsoRequired);
    assert!(refused.changes.is_empty());
    cmd.sso = signed_in(Span::hours(1));
    assert_eq!(grant_of(&answer(&inside, &cmd)).facts.sso, cmd.sso);

    let mut beside = team(&[ALICE], company());
    let cmd = question(&mut beside, BOBS_LAPTOP);
    assert_eq!(grant_of(&answer(&beside, &cmd)).facts.sso, None);
}

/// Bob is in "booking", and booking is a part of finance.
#[test]
fn a_rule_of_the_group_above_holds_too() {
    let mut bed = team(&[], company());
    let booking = Op::GroupCreate {
        group: group(BOOKING),
        parent: Some(group(FINANCE)),
    };
    ordered(&mut bed, vec![booking, into_group(BOOKING, BOB)], 40);
    let cmd = question(&mut bed, BOBS_LAPTOP);
    assert_eq!(refusal_of(&answer(&bed, &cmd)), RefreshRefusal::SsoRequired);
}

/// The account asks for a sign-in of today, and finance for one of the last hour. For Bob of finance the one of
/// the last hour counts, whatever stands in the account.
#[test]
fn the_strictest_rule_counts() {
    let hour = PolicyPatch {
        sso_max_age: Some(Some(Span::hours(1))),
        ..PolicyPatch::default()
    };
    let today = PolicyPatch {
        sso_max_age: Some(Some(Span::hours(24))),
        ..company()
    };
    for (members, expected) in [
        (vec![BOB], Err(RefreshRefusal::SsoStale)),
        (vec![ALICE], Ok(())),
    ] {
        let mut bed = Bed::with_bob();
        let of_account = Op::PolicySet {
            scope: PolicyScope::Account,
            patch: today.clone(),
        };
        ordered(&mut bed, vec![of_account, new_group(FINANCE)], 30);
        let mut orders: Vec<Op> = members
            .iter()
            .map(|who| into_group(FINANCE, *who))
            .collect();
        orders.push(Op::PolicySet {
            scope: PolicyScope::Group(group(FINANCE)),
            patch: hour.clone(),
        });
        ordered(&mut bed, orders, 40);
        let mut cmd = question(&mut bed, BOBS_LAPTOP);
        cmd.sso = signed_in(Span::hours(2));
        let said = match answer(&bed, &cmd).reply {
            RefreshOutcome::Granted(_) => Ok(()),
            RefreshOutcome::Refused(why) => Err(why),
            RefreshOutcome::NotTheNewest { attempt } => panic!("the row is at {attempt}"),
        };
        assert_eq!(said, expected, "{members:?} in finance");
    }
}

/// How long a credential lives and which program still works come from the group as well.
#[test]
fn the_life_and_the_oldest_program_come_from_the_group_too() {
    let min = ClientVersion::new(2, 1, 0);
    let rules = PolicyPatch {
        credential_ttl: Some(Span::minutes(30)),
        min_client: Some(min),
        ..PolicyPatch::default()
    };
    let mut bed = team(&[ALICE, BOB], rules.clone());
    let mut cmd = question(&mut bed, BOBS_LAPTOP);
    let ends = |applied: &Applied<RefreshOutcome>| grant_of(applied).facts.expires_at;
    let half_an_hour = at(NOW + 1_800);
    assert_eq!(ends(&answer(&bed, &cmd)), half_an_hour);
    cmd.client = ClientVersion::new(2, 0, 9);
    let refused = answer(&bed, &cmd);
    assert_eq!(refusal_of(&refused), RefreshRefusal::ClientTooOld { min });

    // Alice is an owner: the program does not hold her back, and her credential is as short as Bob's
    let mut cmd = question(&mut bed, ALICES_LAPTOP);
    cmd.client = ClientVersion::new(2, 0, 9);
    assert_eq!(ends(&answer(&bed, &cmd)), half_an_hour);

    let mut beside = team(&[ALICE], rules);
    let mut cmd = question(&mut beside, BOBS_LAPTOP);
    cmd.client = ClientVersion::new(2, 0, 9);
    assert_eq!(ends(&answer(&beside, &cmd)), at(NOW + 12 * 3_600));
}

/// What this laptop gets with the program [`PROGRAM`]. The rows are the same afterwards.
fn asks(bed: &mut Bed, laptop: u8, now: u64) -> Applied<RefreshOutcome> {
    let rows = bed.fx.reg.clone();
    let cmd = question(bed, laptop);
    let ctx = bed.fx.ctx(7, at(now).as_secs());
    let applied = apply_refresh(&bed.fx.reg, &memory(), &ctx, &cmd).unwrap();
    bed.fx.reg = rows;
    applied
}

/// Somebody in the office has the newest program and asks for it in the whole account. Nobody else has it, so Bob gets
/// no credential any more. Alice is the owner. She gets one with her old program, and takes the rule back with it.
#[test]
fn an_owner_with_an_old_program_takes_the_rule_back() {
    let newest = ClientVersion::new(3, 0, 0);
    let at_least = |min: ClientVersion| Op::PolicySet {
        scope: PolicyScope::Account,
        patch: PolicyPatch {
            min_client: Some(min),
            ..PolicyPatch::default()
        },
    };
    let mut bed = Bed::with_bob();
    ordered(&mut bed, vec![at_least(newest)], 30);
    settles(&mut bed, NOW);
    let refused = asks(&mut bed, BOBS_LAPTOP, NOW);
    let too_old = RefreshRefusal::ClientTooOld { min: newest };
    assert_eq!(refusal_of(&refused), too_old);
    let granted = asks(&mut bed, ALICES_LAPTOP, NOW);
    assert_eq!(grant_of(&granted).facts.member, member(ALICE));

    let later = NOW + 60;
    let back = says(ALICES_LAPTOP, at_least(ANY_CLIENT));
    let change = bed.change(vec![back], Vec::new(), later);
    let at_the_door = bed.at_the_door(AddsAs::Member, change.clone(), later);
    assert_eq!(
        at_the_door,
        Ok(()),
        "the server lets her old program order it"
    );
    bed.must(AddsAs::Member, change, later);
    let after = later + 2 * A_DAY;
    settles(&mut bed, after);
    let granted = asks(&mut bed, BOBS_LAPTOP, after);
    assert_eq!(grant_of(&granted).facts.member, member(BOB));
}

// ---- a credential from before -------------------------------------------------------------------------

/// What a server says at `now` to the laptop that has this credential and asks for something of its own.
fn uses(bed: &Bed, credential: &GrantFacts, now: u64) -> May {
    let known = Known {
        who: Who {
            account: credential.account,
            member: credential.member,
            device: credential.device,
        },
        nonce: credential.nonce,
        signed_with: FIRST_KEY,
        rules: credential.policy_epoch,
        place: credential.place,
        reach: Reach::AllOfThePerson,
        since: credential.issued_at,
        until: credential.expires_at,
        signed_in: credential.sso.as_ref().map(|sso| sso.auth_time),
    };
    let whether = Whether {
        asker: Asker::Known(Box::new(known)),
        right: Right::Own,
        about: About::Account,
    };
    may(&bed.fx.reg, &memory(), &whether, at(now)).unwrap()
}

/// The credential that this laptop gets now, without a sign-in at the company.
fn gets(bed: &mut Bed, laptop: u8, now: u64) -> GrantFacts {
    grant_of(&asks(bed, laptop, now)).facts.clone()
}

/// The same with a sign-in one hour ago.
fn gets_after_a_sign_in(bed: &mut Bed, laptop: u8, now: u64) -> GrantFacts {
    let rows = bed.fx.reg.clone();
    let mut cmd = question(bed, laptop);
    cmd.sso = Some(SsoFacts {
        provider: text("acme"),
        auth_time: at(now - 3_600),
    });
    let ctx = bed.fx.ctx(7, at(now).as_secs());
    let applied = apply_refresh(&bed.fx.reg, &memory(), &ctx, &cmd).unwrap();
    bed.fx.reg = rows;
    grant_of(&applied).facts.clone()
}

/// Bob has his credential since the morning. At noon he comes into finance, which has to sign in at the company: he is
/// put into it, or the group in which he is becomes a part of it. No rule has changed, so the number of the rules in
/// his credential is still the right one. It ends all the same, and his laptop hears what is missing.
#[test]
fn whoever_comes_into_a_stricter_group_signs_in_at_the_company() {
    let below_finance = Op::GroupMove {
        group: group(BOOKING),
        new_parent: group(FINANCE),
    };
    for (what, comes) in [
        ("he is put into it", into_group(FINANCE, BOB)),
        ("his group becomes a part of it", below_finance),
    ] {
        let mut bed = team(&[], company());
        ordered(
            &mut bed,
            vec![new_group(BOOKING), into_group(BOOKING, BOB)],
            40,
        );
        settles(&mut bed, NOW);
        let of_bob = gets(&mut bed, BOBS_LAPTOP, NOW);
        let of_alice = gets(&mut bed, ALICES_LAPTOP, NOW);
        assert!(
            matches!(uses(&bed, &of_bob, NOW + 50), May::Yes(_)),
            "{what}"
        );

        ordered(&mut bed, vec![comes], NOW + 60);
        let noon = NOW + 120;
        assert_eq!(uses(&bed, &of_bob, noon), May::Expired, "{what}");
        assert!(matches!(uses(&bed, &of_alice, noon), May::Yes(_)), "{what}");
        let refused = asks(&mut bed, BOBS_LAPTOP, noon);
        assert_eq!(refusal_of(&refused), RefreshRefusal::SsoRequired, "{what}");

        // the next one says that he did, and goes on until its end
        let next = gets_after_a_sign_in(&mut bed, BOBS_LAPTOP, noon);
        assert_eq!(next.policy_epoch, of_bob.policy_epoch, "{what}");
        let last = noon + 12 * 3_600 - 1;
        assert!(matches!(uses(&bed, &next, last), May::Yes(_)), "{what}");
    }
}

/// The whole company signs in, and an owner gets a credential without that. When Bob is an owner no more, the one that
/// he has ends.
#[test]
fn a_former_owner_signs_in_like_everybody() {
    let becomes = |role| Op::MemberRole {
        member: member(BOB),
        role,
        admin_scope: None,
    };
    let mut bed = Bed::with_bob();
    let of_account = Op::PolicySet {
        scope: PolicyScope::Account,
        patch: company(),
    };
    ordered(&mut bed, vec![of_account], 30);
    // He is there for a while before he becomes an owner, and that has to wait as long as it has to.
    ordered(&mut bed, vec![becomes(Role::Owner)], 40 * A_DAY);
    let owner = 80 * A_DAY;
    settles(&mut bed, owner);
    let without = gets(&mut bed, BOBS_LAPTOP, owner);
    assert_eq!(without.sso, None);
    assert!(matches!(uses(&bed, &without, owner + 50), May::Yes(_)));

    ordered(&mut bed, vec![becomes(Role::Member)], owner + 60);
    let later = owner + 120;
    assert_eq!(uses(&bed, &without, later), May::Expired);
    let refused = asks(&mut bed, BOBS_LAPTOP, later);
    assert_eq!(refusal_of(&refused), RefreshRefusal::SsoRequired);
    let with = gets_after_a_sign_in(&mut bed, BOBS_LAPTOP, later);
    assert!(matches!(uses(&bed, &with, later), May::Yes(_)));
}

/// A credential lives twelve hours, and in finance half an hour. Bob comes into finance with one that he has for ten
/// minutes. It ends after half an hour, as if he had got it there.
#[test]
fn a_shorter_life_counts_for_a_credential_from_before() {
    let half_an_hour = PolicyPatch {
        credential_ttl: Some(Span::minutes(30)),
        ..PolicyPatch::default()
    };
    let mut bed = team(&[], half_an_hour);
    settles(&mut bed, NOW);
    let before = gets(&mut bed, BOBS_LAPTOP, NOW);
    ordered(&mut bed, vec![into_group(FINANCE, BOB)], NOW + 600);
    let hears = |now| uses(&bed, &before, now);
    assert!(matches!(hears(NOW + 1_799), May::Yes(_)));
    assert_eq!(hears(NOW + 1_800), May::Expired);
}

/// A server that cannot read the log does not know in which groups Bob is. It gives him no credential by the rules of
/// the account alone.
#[test]
fn a_log_that_is_not_read_is_no_missing_rule() {
    let mut bed = team(&[BOB], company());
    let cmd = question(&mut bed, BOBS_LAPTOP);
    let ctx = bed.fx.ctx(7, at(NOW).as_secs());
    let counting = CountingRead::new(&bed.fx.reg);
    let whole = apply_refresh(&counting, &memory(), &ctx, &cmd).unwrap();
    assert_eq!(refusal_of(&whole), RefreshRefusal::SsoRequired);
    for nth in 1..=counting.total() {
        let broken = FaultyRead::new(&bed.fx.reg, nth);
        assert_eq!(
            apply_refresh(&broken, &memory(), &ctx, &cmd),
            Err(ApplyError::Store(StoreError::Unavailable)),
            "read {nth}"
        );
    }
}
