//! People of another company in a space: which keys they get, from whom, and what the group says when one of them has none.

use azlin_guest_proof::testkit::{invitation, Company};
use azlin_regbase::Again;
use azlin_seams::Epoch;
use azlin_space_log::UpTo;
use azlin_spaces::{GrantRole, GrantTo, HistoryMode, SpaceOp};
use azlin_teamlog::{Op, Role};
use azlin_wire::refuse::{Forbidden, Refusal as WireRefusal, WhyForbidden};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{
    CalledDamaged, KeyOf, KeysOf, MissingWrap, Rest, SpaceKeyGet, WrapAdded, WrapKind, WrappedKey,
};

use super::super::bed::*;
use super::super::give::{given, Given, NotGiven};
use super::super::keys::KeyRefused;
use super::super::lists::NoMemory;
use super::super::{ListSays, Refused, SpacesCmd, SpacesReply};
use super::*;
use crate::check::Who;
use crate::dispatch::Answer;
use crate::error::ApplyError;
use crate::store::PageLimit;
use crate::testkit::FaultyRead;

fn who(of: &Company, n: u8) -> Who {
    Who {
        account: of.account(),
        member: member(n),
        device: Some(device(n)),
    }
}

/// The public key of somebody of the other company, with this number.
fn key_id(of: &Company, n: u8, number: u32) -> KeyId {
    id_of(&of.member_keys(n, epoch(number)))
}

/// Key `number` of the space for Dora, sealed by Alice.
fn for_dora(theirs: &Company, number: u32) -> WrappedKey {
    wrapped(WrapKind::SpaceKey, key_id(theirs, DORA, 1), number)
}

fn asks(bed: &Bed, by: &Who, of: KeysOf) -> Given {
    let checks = checks(bed.teams, &NoMemory);
    let ask = SpaceKeyGet {
        of,
        from: Epoch::FIRST,
        after: Setting::Unset,
    };
    let given = given(&bed.reg, &checks, by, &account(), &ask, at(bed.now));
    given.expect("a registry that answers")
}

const THE_SPACE: KeysOf = KeysOf::Space { space: SPACE };

/// The numbers of the keys that a guest gets when he asks for the keys of the space.
fn gets(bed: &Bed, by: &Who) -> Vec<(u32, WrapKind)> {
    match asks(bed, by, THE_SPACE) {
        Given::Keys(part) => {
            assert_eq!(part.rest, Rest::End);
            let keys = part.keys.iter();
            keys.map(|key| (key.epoch.get(), key.kind)).collect()
        }
        other => panic!("no keys: {other:?}"),
    }
}

fn misses(recipient: KeyId) -> MissingWrap {
    MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient,
    }
}

/// Dora is let in. A laptop that has the key hears for whom one is missing, seals it to the key that the log of her company names, and she gets it. A
/// colleague of hers gets nothing, and she gets nothing any more when her company takes her out: nobody had to change the list of the space for that.
#[test]
fn a_guest_opens_the_space() {
    let mut theirs = doras();
    let mut bed = with_dora(&theirs);
    let dora = who(&theirs, DORA);
    assert_eq!(gets(&bed, &dora), []);
    let hers = key_id(&theirs, DORA, 1);
    let nobody_else = Ok((vec![misses(hers)], Rest::End));
    assert_eq!(bed.who_misses(None, None, 10), nobody_else);

    let key = for_dora(&theirs, 1);
    assert_eq!(bed.brings(ALICE, vec![key.clone()]), [WrapAdded::Stored]);
    assert_eq!(gets(&bed, &dora), [(1, WrapKind::SpaceKey)]);
    assert_eq!(bed.who_misses(None, None, 10), Ok((Vec::new(), Rest::End)));
    let again = bed.brings(ALICE, vec![key]);
    assert_eq!(again, [WrapAdded::AlreadyThere]);

    let no_right = Given::Not(NotGiven::NoRight);
    assert_eq!(asks(&bed, &who(&theirs, FRED), THE_SPACE), no_right);
    // Bob has this number in the account of the space. In her company nobody has it.
    bed.lets_in(person(BOB), GrantRole::Editor);
    assert_eq!(asks(&bed, &who(&theirs, BOB), THE_SPACE), no_right);
    // A guest seals nothing for others, so he does not hear who has none.
    let who_has_none = KeysOf::Missing {
        of: KeyOf::Space { space: SPACE },
    };
    assert_eq!(asks(&bed, &dora, who_has_none), no_right);

    theirs.takes_out(DORA);
    bed.reads(&theirs, &[FRED]);
    let list = bed.list();
    let right = list.grant(&guest(&theirs, DORA));
    assert!(right.is_some_and(|right| right.is_active()));
    assert_eq!(asks(&bed, &dora, THE_SPACE), no_right);
}

/// Dora has lost her laptop, and the new one asks in which spaces she is. This one is among them until her right ends. Her colleague hears nothing of it.
#[test]
fn a_guest_finds_the_space_by_the_number_of_her_own_account() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    let found = |bed: &Bed, n| {
        let hers = theirs.account();
        bed.reg
            .spaces_as_guest(&hers, &member(n), None, PageLimit::ONE)
    };
    assert_eq!(found(&bed, DORA), Ok(vec![SPACE]));
    assert_eq!(found(&bed, FRED), Ok(Vec::new()));
    bed.does(ALICE, revoke(guest(&theirs, DORA)), Vec::new());
    assert_eq!(found(&bed, DORA), Ok(Vec::new()));
}

/// Bob is taken out, and the next key does not wait for the guest: whoever makes it could not read the log of her company. She is named as somebody who has
/// none, and gets hers later. The other time her wrap comes with the key.
#[test]
fn a_space_with_a_guest_gets_a_new_key() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    let dora = who(&theirs, DORA);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.does(ALICE, revoke(person(BOB)), Vec::new());

    let without_her = bed.keys_of(2);
    assert_eq!(without_her.len(), 2, "Alice, and the old key");
    bed.does(ALICE, rekey(2, UpTo::Nothing), without_her);
    assert_eq!(gets(&bed, &dora), [(1, WrapKind::Older)]);
    let missing = Ok((vec![misses(key_id(&theirs, DORA, 1))], Rest::End));
    assert_eq!(bed.who_misses(None, None, 10), missing);

    let mut with_her = bed.keys_of(3);
    with_her.push(for_dora(&theirs, 3));
    bed.does(ALICE, rekey(3, UpTo::Nothing), with_her);
    let all = [
        (1, WrapKind::Older),
        (2, WrapKind::Older),
        (3, WrapKind::SpaceKey),
    ];
    assert_eq!(gets(&bed, &dora), all);
    assert_eq!(bed.who_misses(None, None, 10), Ok((Vec::new(), Rest::End)));
}

/// A wrap for a guest has to be for her newest key. Dora has made a new one, or she has left her company: the wrap for the old one is refused, and the
/// device reads that log again. Nobody knows the key of the third case.
#[test]
fn a_wrap_for_a_guest_is_for_the_newest_key() {
    let next = || rekey(2, UpTo::Nothing);
    for leaves in [false, true] {
        let mut theirs = doras();
        let mut bed = with_dora(&theirs);
        if leaves {
            theirs.takes_out(DORA);
        } else {
            let op = theirs.member_rekey(DORA);
            theirs.adds(DORA, &[], op);
        }
        bed.reads(&theirs, &[DORA, FRED]);
        let mut keys = bed.keys_of(2);
        keys.push(for_dora(&theirs, 2));
        let refused = bed.is_refused(ALICE, next(), keys);
        assert_eq!(refused, Refused::ReadOn(bed.places()), "leaves: {leaves}");
        // Later it is refused in the same way.
        let old = for_dora(&theirs, 1);
        assert_eq!(bed.brings(ALICE, vec![old]), [WrapAdded::NoClaim]);

        let mut keys = bed.keys_of(2);
        if !leaves {
            let new = key_id(&theirs, DORA, 2);
            keys.push(wrapped(WrapKind::SpaceKey, new, 2));
        }
        bed.does(ALICE, next(), keys);
    }
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    let mut keys = bed.keys_of(2);
    keys.push(wrapped(WrapKind::SpaceKey, key_id(&theirs, FRED, 1), 2));
    let refused = bed.is_refused(ALICE, next(), keys);
    let not_needed = KeyRefused::NotNeeded { epoch: epoch(2) };
    assert_eq!(refused, Refused::Key(not_needed));
}

/// Dora's laptop is gone, and with it her newest key. The next key of the space comes without her. Whoever tries to seal it to the old one all the same
/// hears why, and not that she has no right.
#[test]
fn a_guest_who_lost_a_laptop_waits_for_her_own_new_key() {
    const PHONE: u8 = 0x93;
    let mut theirs = doras();
    theirs.gets_a_device(DORA, PHONE);
    let mut bed = with_dora(&theirs);
    theirs.takes_out_device(DORA, DORA);
    bed.reads(&theirs, &[DORA, FRED]);
    let keys = bed.keys_of(2);
    bed.does(ALICE, rekey(2, UpTo::Nothing), keys);
    let old = for_dora(&theirs, 2);
    assert_eq!(bed.brings(ALICE, vec![old]), [WrapAdded::KeyDue]);
    assert_eq!(bed.who_misses(None, None, 10), Ok((Vec::new(), Rest::End)));

    let op = theirs.member_rekey(DORA);
    theirs.adds(PHONE, &[], op);
    bed.reads(&theirs, &[DORA, FRED]);
    let new = key_id(&theirs, DORA, 2);
    assert_eq!(
        bed.who_misses(None, None, 10),
        Ok((vec![misses(new)], Rest::End))
    );
    let new = wrapped(WrapKind::SpaceKey, new, 2);
    assert_eq!(bed.brings(ALICE, vec![new]), [WrapAdded::Stored]);
}

/// Only the group "sales" manages the space, and its own key is due. The wrap for the guest is the only one that can come. Without it the new key would be
/// lost with the laptop that made it.
#[test]
fn a_new_key_can_be_kept_by_a_guest_alone() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    bed.does(ALICE, grant(team_of(SALES), GrantRole::Manager), Vec::new());
    bed.now += A_DAY;
    bed.does_the_regular_work();
    bed.does(ALICE, revoke(person(ALICE)), Vec::new());
    bed.puts(BOB, SALES, false);

    let next = || rekey(2, UpTo::Nothing);
    let link = sealed_by(CAROL, link(1));
    let refused = bed.is_refused(CAROL, next(), vec![link.clone()]);
    let nobody = KeyRefused::NobodyOpens { epoch: epoch(2) };
    assert_eq!(refused, Refused::Key(nobody));
    let hers = sealed_by(CAROL, for_dora(&theirs, 2));
    bed.does(CAROL, next(), vec![link, hers]);
}

/// The company of a guest writes into its log what it wants, also the public key of Bob as the one of Dora. Her wrap lies there. Bob has none, and is named
/// all the same.
#[test]
fn a_guest_with_the_key_of_bob_does_not_hide_that_he_has_none() {
    let mut theirs = Company::new(2);
    theirs.adds(ALICE, &[], invitation(DORA, Role::Member, [].into()));
    let Op::MemberJoin {
        member,
        device,
        member_keys: _,
        device_keys,
        secret,
    } = theirs.join(DORA, DORA)
    else {
        panic!("somebody joins with another order");
    };
    let join = Op::MemberJoin {
        member,
        device,
        member_keys: keys(200 + BOB),
        device_keys,
        secret,
    };
    theirs.adds(DORA, &[ALICE], join);
    let mut bed = with_dora(&theirs);
    let the_key = bed.key_for(&person(BOB), 1);
    assert_eq!(
        bed.brings(ALICE, vec![the_key.clone()]),
        [WrapAdded::Stored]
    );
    bed.makes_a_manager(BOB);
    assert_eq!(bed.numbers_for(&person(BOB)), []);
    let missing = Ok((vec![misses(the_key.recipient)], Rest::End));
    assert_eq!(bed.who_misses(None, None, 10), missing);
    assert_eq!(bed.brings(ALICE, vec![the_key]), [WrapAdded::Stored]);
    assert_eq!(bed.numbers_for(&person(BOB)), [1]);
}

/// Dora says that her wrap does not open, and Bob's laptop brings another one. Her colleague has no say in it, and she brings nothing for others.
#[test]
fn a_guest_calls_only_her_own_wrap_damaged() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let hers = for_dora(&theirs, 1);
    assert_eq!(bed.brings(ALICE, vec![hers.clone()]), [WrapAdded::Stored]);
    let bobs = bed.key_for(&person(BOB), 1);

    let mut says = |by: &Who, at| {
        let said = bed.says(by, Vec::new(), vec![at]);
        said.damaged.into_vec()
    };
    let (dora, fred) = (who(&theirs, DORA), who(&theirs, FRED));
    assert_eq!(says(&fred, hers.at()), [CalledDamaged::NotYours]);
    assert_eq!(says(&dora, bobs.at()), [CalledDamaged::NotYours]);
    assert_eq!(says(&dora, hers.at()), [CalledDamaged::Noted]);

    let by_dora = sealed_by(DORA, hers.clone());
    let said = bed.says(&dora, vec![by_dora], Vec::new());
    assert_eq!(said.outcomes.as_slice(), [WrapAdded::NoClaim]);
    // Alice sealed the one that does not open, so the next one comes from somebody else.
    let by_alice = bed.brings(ALICE, vec![hers.clone()]);
    assert_eq!(by_alice, [WrapAdded::AlreadyThere]);
    let by_bob = bed.brings(BOB, vec![sealed_by(BOB, hers)]);
    assert_eq!(by_bob, [WrapAdded::Stored]);
}

/// Another metadata group keeps the account of the guest, or nobody has such an account. Nobody here would see when he leaves it, so he is not let in. A place
/// of the log of his company that this server has not read yet is another thing: the same order is taken a moment later.
#[test]
fn a_guest_whose_company_is_not_here_is_not_let_in() {
    let mut theirs = doras();
    let mut bed = Bed::new(HistoryMode::Full);
    for role in [GrantRole::Viewer, GrantRole::Editor, GrantRole::Manager] {
        let refused = bed.is_refused(ALICE, invites(&theirs, DORA, role), Vec::new());
        assert_eq!(refused, Refused::OtherAccount);
        let not_yet = WireRefusal::from(Forbidden {
            why: WhyForbidden::NotYet,
        });
        assert_eq!(refused.told().0, not_yet);
    }
    bed.reads(&theirs, &[DORA, FRED]);
    theirs.takes_out(FRED);
    let order = invites(&theirs, DORA, GrantRole::Editor);
    let refused = bed.is_refused(ALICE, order.clone(), Vec::new());
    assert_eq!(refused, Refused::List(ListSays::NotKnown));
    bed.reads(&theirs, &[DORA]);
    bed.does(ALICE, order, Vec::new());
}

/// Dora left her company in June. A manager lets her in, once with the place of the log from May and once with the newest one. And one names the first entry of
/// another company: a server showed him a wrong one.
#[test]
fn a_guest_who_left_his_company_is_not_let_in() {
    let mut theirs = doras();
    let in_may = invites(&theirs, DORA, GrantRole::Editor);
    theirs.takes_out(DORA);
    let mut bed = Bed::new(HistoryMode::Full);
    bed.reads(&theirs, &[FRED]);
    for order in [in_may, invites(&theirs, DORA, GrantRole::Editor)] {
        let refused = bed.is_refused(ALICE, order, Vec::new());
        assert_eq!(refused, Refused::List(ListSays::NoSuchPerson));
    }
    let SpaceOp::Grant {
        to: GrantTo::Guest { log, .. },
        role,
        cap_bytes,
        payer,
    } = invites(&theirs, FRED, GrantRole::Editor)
    else {
        panic!("a guest is let in with another order");
    };
    let with_a_wrong_first_entry = SpaceOp::Grant {
        to: GrantTo::Guest {
            account: theirs.account(),
            member: member(FRED),
            first_entry: Company::new(3).first_entry(),
            log,
        },
        role,
        cap_bytes,
        payer,
    };
    let refused = bed.is_refused(ALICE, with_a_wrong_first_entry, Vec::new());
    assert_eq!(refused, Refused::List(ListSays::NoEntry));
}

/// One server's disk fails while it reads the log of a guest's company. It gives the step up. "Dora has no key" would make other rows than the other servers
/// have, and a laptop that hears it would seal nothing for her.
#[test]
fn a_company_that_cannot_be_read_is_no_answer() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    // She has written, so the check of the newest entry reads her log as well.
    bed.a_guest_moves_the_head(&theirs, DORA, 1);
    // Nothing is in the memory of this server, so it reads both logs from the rows.
    bed.teams = Box::leak(Box::new(crate::dispatch::team_log::RecentTeams::new(1)));
    let op = rekey(2, UpTo::Nothing);
    let mut keys = bed.keys_of(2);
    keys.push(for_dora(&theirs, 2));
    let entry = bed.entry(ALICE, op.clone());
    let cmd = SpacesCmd::Change(sent(&op, entry, keys));
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = bed.applies(&rows, &NoMemory, &cmd);
        if rows.calls() < nth {
            let reply = said.map(|applied| applied.reply);
            let Ok(Answer::Spaces(SpacesReply::Added(added))) = reply else {
                panic!("the key is not taken: {reply:?}");
            };
            assert_eq!(added.again, Again::Now);
            break;
        }
        let failed = ApplyError::Store(StoreError::Unavailable);
        assert_eq!(said.err(), Some(failed), "read {nth}");
        nth += 1;
    }
    let checks = checks(bed.teams, &NoMemory);
    let ask = SpaceKeyGet {
        of: KeysOf::Missing {
            of: KeyOf::Space { space: SPACE },
        },
        from: Epoch::FIRST,
        after: Setting::Unset,
    };
    let alice = Who {
        account: account(),
        member: member(ALICE),
        device: Some(device(ALICE)),
    };
    let ask = |rows: &dyn RegistryRead| given(rows, &checks, &alice, &account(), &ask, at(bed.now));
    let whole = ask(&bed.reg);
    let hers = vec![misses(key_id(&theirs, DORA, 1))];
    let rest = Rest::End;
    assert_eq!(whole, Ok(Given::Missing { wraps: hers, rest }));
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = ask(&rows);
        if rows.calls() < nth {
            assert_eq!(said, whole);
            break;
        }
        assert_eq!(said, Err(StoreError::Unavailable), "read {nth}");
        nth += 1;
    }
}
