//! Those who must stay out: somebody who was removed, one contact alone, whoever runs the servers, a colleague,
//! a paper that was replaced, and a friend whom a thief made an owner yesterday.
//!
//! And the other half of it: Anna hears of each try that stands in the log, and somebody can end it in the
//! time that the plan names.

use std::collections::BTreeMap;

use azlin_escalate_e2::account::{add, is_told, remove_all, remove_one, signer_of, Account, Draft};
use azlin_escalate_e2::order;
use azlin_escalate_e2::people::{
    read_cards, Device, Dice, HasKey, OpenWay, Passkey, Service, Signs,
};
use azlin_escalate_e2::world::{
    joins, new_set, next_key, team, team_that_trusts, AnnaIs, Has, People, Someone,
};
use azlin_escalate_e2::{check, Fault};
use azlin_regbase::Way;
use azlin_seams::{AccountKind, DeviceId, MemberId, Span};
use azlin_teamlog::{
    AppName, EscrowReason, MemberState, Op, OpName, PasskeyRefusal, Refusal, Role, Signer, Subject,
    Which, Wipe,
};

/// Everything that somebody could send to get into the account of `of`, or to keep her out.
fn ways_in(account: &mut Account, of: &Someone) -> Result<(Device, Vec<(OpName, Op)>), Fault> {
    let new = Device::draw(of.id, account.dice())?;
    let set = new_set(account, of.id)?;
    let key = next_key(account, of.id)?;
    let orders = [
        add(&new),
        remove_one(of.device.id),
        remove_all(of.id),
        set.order,
        key,
        Op::PasskeysSet {
            member: of.id,
            passkeys: BTreeMap::new(),
        },
        Op::MemberRole {
            member: of.id,
            role: Role::Guest,
            admin_scope: None,
        },
        Op::MemberSuspend { member: of.id },
        Op::MemberRemove { member: of.id },
    ];
    let orders = orders.into_iter().map(|order| (order.name(), order));
    Ok((new, orders.collect()))
}

/// Tries each of `ways_in` with this key, and none of them counts, today or in 60 days.
fn has_no_way_in(
    account: &mut Account,
    of: &Someone,
    who: Signer,
    key: &dyn HasKey,
) -> Result<(), Fault> {
    let (new, orders) = ways_in(account, of)?;
    for (name, order) in orders {
        let what = format!("{name} by {who:?}");
        account.refuses(&what, Draft::in_the_name_of(who, key, order))?;
    }
    account.passes(Span::days(60))?;
    check("the refused device stays out", account.is_out(&new))
}

/// Emil has kept his laptop, his paper and his cards. He tries for himself and for Anna.
fn stays_out(account: &mut Account, people: &People, emil: &Someone) -> Result<(), Fault> {
    let paper = emil.paper.typed()?;
    let contacts = emil.two_cards()?;
    let kept: [&dyn Signs; 3] = [&paper, &contacts, &emil.device];
    for key in kept {
        let name = signer_of(key.by());
        has_no_way_in(account, emil, name, key)?;
        has_no_way_in(account, &people.anna, name, key)?;
        // And beside the signature of somebody who may: it helps with nothing.
        let set = new_set(account, people.anna.id)?;
        let draft = Draft::new(&people.anna.device, set.order).with(key);
        if let Ok(sent) = account.send("a set with a removed admin beside it", draft)? {
            account.waits_until(&sent, OpName::RecoverySet, order::DEVICE_ALONE)?;
            let (carl, dora) = (people.other(0)?, people.other(1)?);
            let stop = Draft::new(&carl.device, sent.stop()).with(&dora.device);
            account.takes("Carl and Dora say stop", stop)?;
        }
    }
    account.a_sleeper_reads_the_same()
}

#[test]
fn a_removed_admin_has_no_way_in() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, 2001)?;
    let (carl, dora, emil) = (people.other(0)?, people.other(1)?, people.other(2)?);
    let draft = Draft::new(&carl.device, Op::MemberRemove { member: emil.id })
        .seen_by(&carl.passkey)
        .with(&dora.device)
        .seen_by(&dora.passkey);
    account.takes("Emil has to go", draft)?;
    stays_out(&mut account, &people, emil)
}

#[test]
fn a_suspended_admin_has_no_way_in() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, 2002)?;
    let (carl, dora, emil) = (people.other(0)?, people.other(1)?, people.other(2)?);
    let draft = Draft::new(&carl.device, Op::MemberSuspend { member: emil.id })
        .seen_by(&carl.passkey)
        .with(&dora.device)
        .seen_by(&dora.passkey);
    account.takes("Emil is suspended", draft)?;
    stays_out(&mut account, &people, emil)
}

/// He saw it coming. The day before, his paper began to bring in another laptop.
#[test]
fn what_somebody_had_begun_ends_when_he_is_removed() -> Result<(), Fault> {
    for (number, last_order) in [(2003, Last::Remove), (2004, Last::Suspend)] {
        let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, number)?;
        let friend = people.friend()?;
        let carl = &people.other(0)?.device;
        let new = Device::draw(friend.id, account.dice())?;
        let paper = friend.paper.typed()?;
        account.takes("his paper", Draft::new(&paper, add(&new)))?;
        let member = friend.id;
        let order = match last_order {
            Last::Remove => Op::MemberRemove { member },
            Last::Suspend => Op::MemberSuspend { member },
        };
        account.takes("he has to go", Draft::new(carl, order))?;
        account.passes(Span::days(60))?;
        check("his other laptop signs nothing", !account.works(&new)?)?;
        let is = account.state().member(&member).map(|row| row.state);
        let should = match last_order {
            Last::Remove => MemberState::Removed,
            Last::Suspend => MemberState::Suspended,
        };
        check("he is still out", is == Some(should))?;
        account.a_sleeper_reads_the_same()?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Last {
    Remove,
    Suspend,
}

/// One contact has one card. He has an account of his own as well, and that helps him with nothing.
#[test]
fn one_contact_alone_has_no_way_in() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, 2005)?;
    let friend = people.friend()?;
    let [first, second, _] = &people.anna.cards;
    let [his_own, _, _] = &friend.cards;
    check(
        "one card opens nothing",
        read_cards(&[first]).is_err() && read_cards(&[first, first]).is_err(),
    )?;
    // A card of Anna and one of his own. If they fit together at all, the key is nobody's.
    if let Ok(mixed) = read_cards(&[first, his_own]) {
        let name = signer_of(mixed.by());
        has_no_way_in(&mut account, &people.anna, name, &mixed)?;
    }
    let name = Signer::Device(friend.device.id);
    has_no_way_in(&mut account, &people.anna, name, &friend.device)?;

    // His signature beside the one of Anna's laptop makes no wait shorter.
    let set = new_set(&mut account, people.anna.id)?;
    let draft = Draft::new(&people.anna.device, set.order)
        .with(&friend.device)
        .seen_by(&friend.passkey);
    if let Ok(sent) = account.send("a friend signs along", draft)? {
        account.waits_until(&sent, OpName::RecoverySet, order::DEVICE_ALONE)?;
    }
    // Two are enough: the refusals above were not about something else.
    let two = read_cards(&[first, second])?;
    check(
        "two contacts throw a laptop out",
        account.way_counts(&two, &people.anna.device)?,
    )
}

/// Whoever runs the servers has the key that signs what somebody has paid for, and can write any name under any
/// entry.
#[test]
fn the_operator_alone_has_no_way_in() -> Result<(), Fault> {
    let mut dice = Dice::new(2006);
    let service = Service::draw(&mut dice)?;
    let (mut account, people) = team_that_trusts(
        AnnaIs::OneOfTwoOwners,
        Has::OnlyALaptop,
        2006,
        AccountKind::Team,
        vec![service.public.clone()],
    )?;
    let anna = &people.anna;
    let member = anna.id;
    let names = [
        Signer::PaymentsKey,
        Signer::DelegateKey(service.public.id()),
        Signer::Device(anna.device.id),
        Signer::Device(people.other(0)?.device.id),
        Signer::Recovery {
            member,
            way: Way::Code,
        },
        Signer::Recovery {
            member,
            way: Way::Contacts,
        },
    ];
    for name in names {
        has_no_way_in(&mut account, anna, name, &service)?;
    }
    // A device that signs for itself is as little.
    let his = Device::draw(member, &mut dice)?;
    let name = Signer::Device(his.id);
    has_no_way_in(&mut account, anna, name, &his)?;

    // He is asked to stop something for the thief of the paper, and he cannot do that either.
    let new = Device::draw(member, account.dice())?;
    let paper = anna.paper.typed()?;
    let sent = account.takes("the paper", Draft::new(&paper, add(&new)))?;
    for name in names {
        let draft = Draft::in_the_name_of(name, &service, sent.stop());
        account.refuses("the operator says stop", draft)?;
    }
    check("the paper still counts", account.waits(&sent))?;
    account.a_sleeper_reads_the_same()
}

/// A new set of ways brings Anna's key along, sealed to the new paper. Only her devices have that key. So a set
/// that no device of hers has signed is refused, whoever else signs.
#[test]
fn only_a_device_of_hers_makes_a_new_set() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, 2007)?;
    let paper = people.anna.paper.typed()?;
    let contacts = people.anna.two_cards()?;
    let (carl, dora) = (people.other(0)?, people.other(1)?);
    let nobody: &[&Passkey] = &[];
    let carls = &[&carl.passkey];
    let signers: [(&dyn Signs, &[&Passkey], &dyn Signs); 4] = [
        (&paper, nobody, &contacts),
        (&contacts, nobody, &paper),
        (&carl.device, carls, &dora.device),
        (&carl.device, carls, &paper),
    ];
    for (signer, fingers, helper) in signers {
        let set = new_set(&mut account, people.anna.id)?;
        let alone = Draft::new(signer, set.order.clone());
        let two = Draft::new(signer, set.order).with(helper);
        for (what, draft) in [("one signs", alone), ("two sign", two)] {
            let draft = fingers.iter().copied().fold(draft, Draft::seen_by);
            account.refuses(&format!("{what}, and no device of hers"), draft)?;
        }
    }
    // Her laptop, waiting to come in, is not her device yet.
    let new = Device::draw(people.anna.id, account.dice())?;
    account.takes("the paper", Draft::new(&paper, add(&new)))?;
    let set = new_set(&mut account, people.anna.id)?;
    account.refuses(
        "a set by a device that waits",
        Draft::new(&new, set.order.clone()).with(&paper),
    )?;
    account.passes(order::PAPER)?;
    account.takes("and now it is", Draft::new(&new, set.order))?;
    Ok(())
}

/// The code from the paper brings a device in, throws devices out and says stop. It is no key for anything else
/// in the account, and it is only Anna's.
#[test]
fn a_way_back_in_does_nothing_else() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 2008)?;
    let anna = &people.anna;
    let bob = people.other(0)?;
    let friend = people.friend()?;
    let ways: [OpenWay; 2] = [anna.paper.typed()?, anna.two_cards()?];
    for way in &ways {
        let key = next_key(&mut account, anna.id)?;
        let new_for_bob = Device::draw(bob.id, account.dice())?;
        let new_for_friend = Device::draw(friend.id, account.dice())?;
        let his_set = new_set(&mut account, bob.id)?;
        let orders = [
            key,
            Op::PasskeysSet {
                member: anna.id,
                passkeys: BTreeMap::new(),
            },
            Op::MemberRole {
                member: friend.id,
                role: Role::Owner,
                admin_scope: None,
            },
            Op::MemberRemove { member: bob.id },
            Op::MemberSuspend { member: friend.id },
            Op::App {
                name: AppName::new("tasks").map_err(Fault::at("the name of an app"))?,
                body: b"milk".to_vec(),
            },
            Op::AccountDelete,
            add(&new_for_bob),
            add(&new_for_friend),
            remove_one(bob.device.id),
            remove_all(friend.id),
        ];
        for order in orders {
            let what = format!("{} by {:?}", order.name(), way.by());
            account.refuses(&what, Draft::new(way, order))?;
        }
        // Beside Bob's laptop, Anna's paper is not Bob's paper.
        let draft = Draft::new(&bob.device, his_set.order).with(way);
        if let Ok(sent) = account.send("a set for Bob with Anna's way beside it", draft)? {
            account.waits_until(&sent, OpName::RecoverySet, order::DEVICE_ALONE)?;
            account.takes("Anna says stop", Draft::new(&anna.device, sent.stop()))?;
        }
    }
    account.a_sleeper_reads_the_same()
}

/// A paper that somebody has printed and that no entry names. *Example:* the program was closed before the last
/// button.
#[test]
fn a_paper_that_no_entry_names_opens_nothing() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::OnlyALaptop, 2009)?;
    let printed = new_set(&mut account, people.anna.id)?;
    let new = Device::draw(people.anna.id, account.dice())?;
    let draft = |way| Draft::new(way, add(&new));
    let paper = printed.paper.typed()?;
    let why = account.refuses("the paper that was never named", draft(&paper))?;
    check(
        "its signature is a stranger's",
        why == Refusal::BadSignature,
    )?;
    let [first, second, _] = &printed.cards;
    let cards = read_cards(&[first, second])?;
    let why = account.refuses("and its cards", draft(&cards))?;
    check("theirs too", why == Refusal::BadSignature)
}

/// The thief of a phone makes a friend an owner, and a minute later the friend would stand above Anna's paper.
/// So nobody counts in the order before he has been in his role for seven days.
#[test]
fn who_became_an_owner_yesterday_does_not_count_yet() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, 2010)?;
    let anna = &people.anna;
    let friend = people.friend()?;
    let role = Op::MemberRole {
        member: friend.id,
        role: Role::Owner,
        admin_scope: None,
    };
    // The thief knows the PIN, so he has the passkey too.
    let draft = Draft::new(people.phone()?, role).seen_by(&anna.passkey);
    account.takes("the thief makes a friend an owner", draft)?;
    check("he is one", account.is_owner(&friend.id))?;

    let paper = anna.paper.typed()?;
    let hers = Device::draw(anna.id, account.dice())?;
    let his = Device::draw(anna.id, account.dice())?;
    let out = remove_one(people.phone()?.id);
    account.takes("Anna throws the phone out", Draft::new(&paper, out))?;
    let sent = account.takes("Anna's new laptop", Draft::new(&paper, add(&hers)))?;
    let young = |why: &Refusal| matches!(why, Refusal::TooNewInTheRole { .. });
    for time in [Span::ZERO, Span::hours(47)] {
        account.passes(time)?;
        let stop = Draft::new(&friend.device, sent.stop()).seen_by(&friend.passkey);
        let why = account.refuses("the friend stops the paper", stop)?;
        check("he is too new for that", young(&why))?;
        let help = Draft::new(&friend.device, add(&his)).seen_by(&friend.passkey);
        let why = account.refuses("the friend lets the thief in", help)?;
        check("and for that", young(&why))?;
        let set = new_set(&mut account, anna.id)?;
        let along = Draft::new(&anna.device, set.order)
            .with(&friend.device)
            .seen_by(&friend.passkey);
        if let Ok(sent) = account.send("the friend signs a set along", along)? {
            account.waits_until(&sent, OpName::RecoverySet, order::DEVICE_ALONE)?;
            account.takes("the paper stops it", Draft::new(&paper, sent.stop()))?;
        }
    }
    account.passes(Span::hours(1))?;
    check("Anna is in", account.works(&hers)?)?;

    // Seven days, to the second. 48 hours of them are over.
    let left = order::IN_THE_ROLE.as_secs() - order::PAPER.as_secs();
    account.passes(Span::secs(left - 1))?;
    let help = |device: &Device| Draft::new(&friend.device, add(device)).seen_by(&friend.passkey);
    account.refuses("one second too early", help(&his))?;
    account.passes(Span::secs(1))?;
    account.takes("after seven days he is an owner like Bob", help(&his))?;
    Ok(())
}

/// A program runs on Anna's laptop while she makes coffee. Letting a device in needs her finger.
#[test]
fn a_device_of_hers_lets_nobody_in_without_her_finger() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 2011)?;
    let anna = &people.anna;
    let bob = people.other(0)?;
    let his = Device::draw(anna.id, account.dice())?;

    let why = account.refuses("no finger", Draft::new(&anna.device, add(&his)))?;
    check("a finger is missing", why == Refusal::AssertionMissing)?;

    let made_up = Passkey::draw(account.dice())?;
    let not_listed = |why: &Refusal| *why == Refusal::Passkey(PasskeyRefusal::NotListed);
    for (whose, passkey) in [("a made-up one", &made_up), ("Bob's", &bob.passkey)] {
        let draft = Draft::new(&anna.device, add(&his)).seen_by(passkey);
        let why = account.refuses(whose, draft)?;
        check(whose, not_listed(&why))?;
    }

    // Her finger, for something else. She said yes to a harmless order, and the program copies the answer.
    let note = Op::App {
        name: AppName::new("tasks").map_err(Fault::at("the name of an app"))?,
        body: b"milk".to_vec(),
    };
    let harmless = account.signed(&Draft::new(&anna.device, note).seen_by(&anna.passkey))?;
    let mut stolen = account.signed(&Draft::new(&anna.device, add(&his)))?;
    stolen.passkeys = harmless.passkeys;
    let answer = account.offer("a finger for another entry", stolen)?;
    check(
        "the finger was for another entry",
        matches!(answer, Err(Refusal::Passkey(PasskeyRefusal::Answer(_)))),
    )?;
    check("he is out", account.is_out(&his))?;

    account.takes(
        "Anna herself",
        Draft::new(&anna.device, add(&his)).seen_by(&anna.passkey),
    )?;
    check("her own laptop is in at once", account.works(&his)?)
}

/// The order after which these passkeys are the whole list.
fn list_of(member: MemberId, stay: &[&Passkey]) -> Result<Op, Fault> {
    let passkeys = stay
        .iter()
        .map(|passkey| passkey.listed())
        .collect::<Result<_, Fault>>()?;
    Ok(Op::PasskeysSet { member, passkeys })
}

/// The program is cleverer: it takes the passkey out of the list, which nobody has to confirm, and a second later
/// there seems to be none that could be asked for. So for a day a passkey that went without a finger is still an
/// answer to "has she one?". It is an answer to nothing else.
#[test]
fn an_empty_list_of_passkeys_opens_no_door() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::LaptopAndPhone, 2012)?;
    let anna = &people.anna;
    let empty = list_of(anna.id, &[])?;
    account.takes("an empty list", Draft::new(&anna.device, empty))?;
    account.passes(Span::secs(1))?;

    let his = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("a device", Draft::new(&anna.device, add(&his)))?;
    account.waits_until(&sent, OpName::DeviceAdd, order::WITHOUT_PASSKEY)?;
    check("it is not in", !account.works(&his)?)?;
    account.takes(
        "the phone says stop",
        Draft::new(people.phone()?, sent.stop()),
    )?;

    // The passkey may be stolen, so from the moment it is out it confirms nothing.
    let again = Device::draw(anna.id, account.dice())?;
    let draft = Draft::new(&anna.device, add(&again)).seen_by(&anna.passkey);
    let why = account.refuses("the passkey that was taken out", draft)?;
    check(
        "it is in no list",
        why == Refusal::Passkey(PasskeyRefusal::NotListed),
    )?;

    account.passes(order::WITHOUT_PASSKEY)?;
    account.takes("a day later", Draft::new(&anna.device, add(&again)))?;
    check("nobody asks any more", account.works(&again)?)
}

/// The same in small steps: three passkeys, and one goes after the other.
#[test]
fn a_list_of_passkeys_that_gets_shorter_step_by_step_opens_no_door() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::LaptopAndPhone, 2013)?;
    let anna = &people.anna;
    let second = Passkey::draw(account.dice())?;
    let third = Passkey::draw(account.dice())?;
    let three = list_of(anna.id, &[&anna.passkey, &second, &third])?;
    let draft = Draft::new(&anna.device, three).seen_by(&anna.passkey);
    account.takes("two more, and the first says yes", draft)?;
    for stay in [&[&second, &third] as &[&Passkey], &[&third], &[]] {
        let shorter = list_of(anna.id, stay)?;
        account.takes("one less", Draft::new(&anna.device, shorter))?;
        account.passes(Span::secs(1))?;
    }
    let his = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("a device", Draft::new(&anna.device, add(&his)))?;
    account.waits_until(&sent, OpName::DeviceAdd, order::WITHOUT_PASSKEY)
}

/// Anna has no passkey at all, so nobody can ask for one, and her laptop lets a device in by itself. The program
/// lets its own device in, and that one brings its own passkey along. If this list counted at once, every order
/// that asks for a finger would have one a second later. So the list waits a day, and the phone can end it.
#[test]
fn a_passkey_that_a_new_device_brings_is_nobodys_finger_yet() -> Result<(), Fault> {
    for (number, end) in [(2041, End::ThePhoneSaysStop), (2042, End::NobodyLooks)] {
        let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, number)?;
        let anna = &people.anna;
        let friend = people.friend()?;
        let none = list_of(anna.id, &[])?;
        let draft = Draft::new(&anna.device, none).seen_by(&anna.passkey);
        account.takes("Anna wants no passkey any more", draft)?;
        account.passes(Span::days(2))?;

        let his = Device::draw(anna.id, account.dice())?;
        let made = Passkey::draw(account.dice())?;
        account.takes("his device", Draft::new(&anna.device, add(&his)))?;
        check("it is in at once", account.works(&his)?)?;
        let list = list_of(anna.id, &[&made])?;
        // His own passkey says yes to its own list, and that is nobody's word.
        let draft = Draft::new(&his, list.clone()).seen_by(&made);
        let why = account.refuses("a list that confirms itself", draft)?;
        let not_listed = Refusal::Passkey(PasskeyRefusal::NotListed);
        check("the passkey is in no list yet", why == not_listed)?;
        let listed = account.takes("the list", Draft::new(&his, list))?;
        account.waits_until(&listed, OpName::PasskeysSet, order::WITHOUT_PASSKEY)?;

        account.passes(Span::secs(1))?;
        let role = Op::MemberRole {
            member: friend.id,
            role: Role::Owner,
            admin_scope: None,
        };
        let draft = Draft::new(&his, role.clone()).seen_by(&made);
        let why = account.refuses("a role, one second later", draft)?;
        check("the passkey still says nothing", why == not_listed)?;
        let given = account.takes("a role without a finger", Draft::new(&his, role))?;
        account.waits_until(&given, OpName::MemberRole, order::WITHOUT_PASSKEY)?;
        check("the friend is no owner", !account.is_owner(&friend.id))?;

        let phone = people.phone()?;
        match end {
            End::ThePhoneSaysStop => {
                for sent in [&listed, &given] {
                    account.takes("the phone says stop", Draft::new(phone, sent.stop()))?;
                }
                account.takes("his device goes", Draft::new(phone, remove_one(his.id)))?;
                account.passes(Span::days(2))?;
                check("the friend never was one", !account.is_owner(&friend.id))?;
                check("his device is out", account.is_out(&his))?;
            }
            End::NobodyLooks => {
                account.passes(order::WITHOUT_PASSKEY)?;
                check("a day later both count", account.is_owner(&friend.id))?;
                check("the list too", !account.waits(&listed))?;
            }
        }
        account.a_sleeper_reads_the_same()?;
    }
    Ok(())
}

/// How the day after such an order ends.
#[derive(Clone, Copy)]
enum End {
    ThePhoneSaysStop,
    NobodyLooks,
}

/// Anna herself takes a passkey out, with her finger. She waits for nothing.
#[test]
fn a_passkey_that_goes_with_a_finger_leaves_no_wait() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::OnlyALaptop, 2014)?;
    let anna = &people.anna;
    let second = Passkey::draw(account.dice())?;
    let two = list_of(anna.id, &[&anna.passkey, &second])?;
    let draft = Draft::new(&anna.device, two).seen_by(&anna.passkey);
    account.takes("a second one", draft)?;
    let one = list_of(anna.id, &[&second])?;
    let draft = Draft::new(&anna.device, one).seen_by(&second);
    account.takes("the first one goes, and the second says yes", draft)?;
    let phone = Device::draw(anna.id, account.dice())?;
    let why = account.refuses("no finger", Draft::new(&anna.device, add(&phone)))?;
    check("one is listed", why == Refusal::AssertionMissing)?;
    let draft = Draft::new(&anna.device, add(&phone)).seen_by(&second);
    account.takes("the second one says yes", draft)?;
    check("the phone is in at once", account.works(&phone)?)?;

    let none = list_of(anna.id, &[])?;
    let draft = Draft::new(&anna.device, none).seen_by(&second);
    account.takes("the last one goes, and it says yes itself", draft)?;
    let tablet = Device::draw(anna.id, account.dice())?;
    account.takes("a tablet", Draft::new(&anna.device, add(&tablet)))?;
    check("the tablet is in at once", account.works(&tablet)?)
}

/// Her laptop burned, and the passkey with it. Whoever comes back does not stand in front of the old passkey for
/// ever: the paper brings the laptop in, and the laptop takes the passkey out.
#[test]
fn a_burned_passkey_locks_nobody_out() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::OnlyALaptop, 2015)?;
    let anna = &people.anna;
    let paper = anna.paper.typed()?;
    let laptop = Device::draw(anna.id, account.dice())?;
    let empty = list_of(anna.id, &[])?;
    account.takes("the paper", Draft::new(&paper, add(&laptop)))?;
    account.passes(order::PAPER)?;
    check("the laptop is in as ever", account.works(&laptop)?)?;
    account.takes("the old passkey goes", Draft::new(&laptop, empty))?;

    // The paper brings in a second one, and that waits as long as ever.
    let other = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("the paper again", Draft::new(&paper, add(&other)))?;
    account.waits_until(&sent, OpName::DeviceAdd, order::PAPER)?;

    account.passes(order::WITHOUT_PASSKEY)?;
    let phone = Device::draw(anna.id, account.dice())?;
    account.takes("a day later a phone", Draft::new(&laptop, add(&phone)))?;
    check("the phone is in", account.works(&phone)?)
}

/// The thief has the paper, and his laptop waits. Anna makes a new set of ways with Bob beside her. From then on
/// the old paper is worth nothing, and so is what it had begun.
#[test]
fn what_an_old_paper_had_begun_ends_with_the_old_paper() -> Result<(), Fault> {
    for (number, whose) in [(2016, Way::Code), (2030, Way::Contacts)] {
        let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, number)?;
        let anna = &people.anna;
        let bob = people.other(0)?;
        let thief = match whose {
            Way::Code => anna.paper.typed()?,
            Way::Contacts => anna.two_cards()?,
        };
        let his = Device::draw(anna.id, account.dice())?;
        let sent = account.takes("the thief", Draft::new(&thief, add(&his)))?;
        check("he waits", account.waits(&sent))?;
        let set = new_set(&mut account, anna.id)?;
        let draft = Draft::new(&anna.device, set.order)
            .seen_by(&anna.passkey)
            .with(&bob.device)
            .seen_by(&bob.passkey);
        account.takes("a new paper", draft)?;
        check("he waits no more", !account.waits(&sent))?;
        account.passes(Span::days(60))?;
        check("he is out", !account.works(&his)? && account.is_out(&his))?;
        account.a_sleeper_reads_the_same()?;
    }
    Ok(())
}

/// One person, a family, a team, a business: whatever the account was opened as, the second owner helps.
#[test]
fn a_second_owner_helps_in_every_kind_of_account() -> Result<(), Fault> {
    for (number, kind) in (2020..).zip(AccountKind::ALL) {
        let (mut account, people) = team_that_trusts(
            AnnaIs::OneOfTwoOwners,
            Has::OnlyALaptop,
            number,
            *kind,
            Vec::new(),
        )?;
        let bob = people.other(0)?;
        let new = Device::draw(people.anna.id, account.dice())?;
        let draft = Draft::new(&bob.device, add(&new)).seen_by(&bob.passkey);
        account.takes(&format!("Bob helps in a {kind} account"), draft)?;
        check("Anna is in at once", account.works(&new)?)?;
    }
    Ok(())
}

/// A thief has the phone of an owner, and the other owner is the first whom he removes. That takes 48 hours, and
/// Anna can say no, with a device or with her paper.
#[test]
fn an_owner_who_is_being_removed_can_say_no() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 2017)?;
    let anna = &people.anna;
    let bob = people.other(0)?;
    let paper = anna.paper.typed()?;
    let removed = || Op::MemberRemove { member: anna.id };
    let says_no: [(&str, &dyn Signs); 2] = [("the laptop", &anna.device), ("the paper", &paper)];

    account.refuses(
        "without a finger nobody removes an owner",
        Draft::new(&bob.device, removed()),
    )?;
    for (what, who) in says_no {
        let draft = Draft::new(&bob.device, removed()).seen_by(&bob.passkey);
        let sent = account.takes("Bob's phone removes Anna", draft)?;
        account.waits_until(&sent, OpName::MemberRemove, order::OWNER_SAYS_NO)?;
        account.passes(Span::hours(47))?;
        check("she is still an owner", account.is_owner(&anna.id))?;
        account.takes(what, Draft::new(who, sent.stop()))?;
        account.passes(Span::days(60))?;
        check("she stays one", account.is_owner(&anna.id))?;
    }

    let draft = Draft::new(&bob.device, removed()).seen_by(&bob.passkey);
    account.takes("once more, and nobody says no", draft)?;
    account.passes(order::OWNER_SAYS_NO)?;
    check("then she is out", !account.is_owner(&anna.id))?;
    check("and signs nothing", !account.works(&anna.device)?)?;
    account.a_sleeper_reads_the_same()
}

/// Anna has a laptop and a phone, and Bob lets a second laptop of hers in. A year later that one is stolen. It is a
/// device like the others: a paper that it makes alone waits 30 days, also when it has thrown the others out first.
/// Only a device that came because the others were gone makes the first paper at once.
#[test]
fn a_device_that_was_helped_in_is_no_new_beginning_for_ever() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, 2050)?;
    let anna = &people.anna;
    let bob = people.other(0)?;
    let before = account.set_that_counts(&anna.id);
    let stolen = Device::draw(anna.id, account.dice())?;
    let draft = Draft::new(&bob.device, add(&stolen)).seen_by(&bob.passkey);
    account.takes("Bob lets a second laptop in", draft)?;
    account.passes(Span::days(365))?;

    let first = new_set(&mut account, anna.id)?;
    let sent = account.takes("a paper of the thief", Draft::new(&stolen, first.order))?;
    account.waits_until(&sent, OpName::RecoverySet, order::DEVICE_ALONE)?;
    let lock = Op::DeviceRemove {
        which: Which::AllBut {
            member: anna.id,
            device: stolen.id,
        },
        wipe: Wipe::Keep,
    };
    account.takes("he throws the others out", Draft::new(&stolen, lock))?;
    let second = new_set(&mut account, anna.id)?;
    let sent = account.takes("another paper", Draft::new(&stolen, second.order))?;
    account.waits_until(&sent, OpName::RecoverySet, order::DEVICE_ALONE)?;

    let paper = anna.paper.typed()?;
    account.takes(
        "Anna's paper ends it",
        Draft::new(&paper, remove_all(anna.id)),
    )?;
    check("his paper goes with him", !account.waits(&sent))?;
    account.passes(Span::days(60))?;
    check(
        "the set is the one from before",
        account.set_that_counts(&anna.id) == before,
    )?;
    account.a_sleeper_reads_the_same()
}

/// A program on Anna's laptop removes the admin Dora, without a finger. That waits a day. In this day Dora becomes an
/// owner, and an owner is not removed without a finger and 48 hours. So the old order does not reach her.
#[test]
fn an_order_against_an_admin_does_not_count_against_an_owner() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OwnerWithAdmins, Has::OnlyALaptop, 2051)?;
    let anna = &people.anna;
    let dora = people.other(0)?;
    let gone = Op::MemberRemove { member: dora.id };
    let sent = account.takes("Dora has to go", Draft::new(&anna.device, gone))?;
    account.waits_until(&sent, OpName::MemberRemove, order::WITHOUT_PASSKEY)?;
    account.passes(Span::hours(1))?;
    let role = Op::MemberRole {
        member: dora.id,
        role: Role::Owner,
        admin_scope: None,
    };
    let draft = Draft::new(&anna.device, role).seen_by(&anna.passkey);
    account.takes("Dora becomes an owner", draft)?;
    account.passes(order::WITHOUT_PASSKEY)?;
    check("the old order is over", !account.waits(&sent))?;
    check("Dora is an owner", account.is_owner(&dora.id))?;
    check("and her laptop signs", account.works(&dora.device)?)?;
    account.a_sleeper_reads_the_same()
}

/// What happens in the three days before the admins may open what belongs to Anna.
#[derive(Clone, Copy)]
enum Before {
    NobodyActs,
    AnnaSaysStop,
    EmilIsThrownOut,
}

/// In a company two admins together can open what a colleague has sealed, for example after an accident. She hears of
/// it, and it waits. At the end of the wait it is asked once more who has signed: Emil was thrown out because his
/// computer was hacked, and one admin alone opens nothing.
#[test]
fn two_admins_open_nothing_when_one_of_them_is_out_by_then() -> Result<(), Fault> {
    let ends = [
        (2052, Before::NobodyActs),
        (2053, Before::AnnaSaysStop),
        (2054, Before::EmilIsThrownOut),
    ];
    for (number, before) in ends {
        let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, number)?;
        let anna = &people.anna;
        let (carl, dora, emil) = (people.other(0)?, people.other(1)?, people.other(2)?);
        let managed = Op::MemberManaged {
            member: anna.id,
            managed: true,
        };
        let draft = Draft::new(&carl.device, managed).with(&anna.device);
        account.takes("Anna agrees that the company may", draft)?;
        let open = Op::EscrowOpen {
            member: anna.id,
            reason: EscrowReason::Other,
        };
        let why = account.refuses(
            "one admin alone",
            Draft::new(&dora.device, open.clone()).seen_by(&dora.passkey),
        )?;
        check(
            "one is too few",
            matches!(why, Refusal::QuorumShort { have: 1, need: 2 }),
        )?;
        let draft = Draft::new(&dora.device, open)
            .seen_by(&dora.passkey)
            .with(&emil.device)
            .seen_by(&emil.passkey);
        let sent = account.takes("Dora and Emil", draft)?;
        is_told(&sent, OpName::EscrowOpen, &Subject::Member(anna.id))?;
        let wait = account.state().policy().escrow_open_wait;
        account.waits_until(&sent, OpName::EscrowOpen, wait)?;
        account.passes(Span::hours(1))?;
        let opens = match before {
            Before::NobodyActs => true,
            Before::AnnaSaysStop => {
                let stop = Draft::new(&anna.device, sent.stop());
                account.takes("Anna says stop", stop)?;
                false
            }
            Before::EmilIsThrownOut => {
                let draft = Draft::new(&carl.device, Op::MemberRemove { member: emil.id })
                    .seen_by(&carl.passkey)
                    .with(&dora.device)
                    .seen_by(&dora.passkey);
                account.takes("Emil has to go", draft)?;
                false
            }
        };
        account.passes(wait)?;
        check("the wait is over", !account.waits(&sent))?;
        let mut open = account.state().pending_escrow_opens();
        check(
            "whether it may be opened",
            open.any(|row| row.member == anna.id) == opens,
        )?;
        account.a_sleeper_reads_the_same()?;
    }
    Ok(())
}

/// A laptop that was locked comes back like a new one or not at all: neither its old keys nor its old name open
/// the door by themselves.
#[test]
fn a_locked_device_does_not_come_back_by_itself() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, 2018)?;
    let anna = &people.anna;
    let phone = people.phone()?;
    let lock = Op::DeviceRemove {
        which: Which::AllBut {
            member: anna.id,
            device: anna.device.id,
        },
        wipe: Wipe::Keep,
    };
    account.takes("everything else is locked", Draft::new(&anna.device, lock))?;
    let name = Signer::Device(phone.id);
    has_no_way_in(&mut account, anna, name, phone)?;
    // Not even with everybody's yes under the same id: a stopped device needs new keys.
    let draft = Draft::new(&anna.device, add(phone)).seen_by(&anna.passkey);
    account.refuses("the same id and the same keys", draft)?;
    // With the old keys under another id it would be the same phone.
    let mut renamed = add(phone);
    if let Op::DeviceAdd { device, .. } = &mut renamed {
        *device = DeviceId::generate(account.dice().entropy())
            .map_err(Fault::at("the id of a device"))?;
    }
    let draft = Draft::new(&anna.device, renamed).seen_by(&anna.passkey);
    account.refuses("another id and the same keys", draft)?;
    account.a_sleeper_reads_the_same()
}

/// The key of one account opens no other one, even when the same person stands in both.
#[test]
fn a_paper_opens_only_its_own_account() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 2019)?;
    let host = &people.anna;
    let guest = joins(&mut account, host, Role::Guest)?;
    let (_, elsewhere) = team(AnnaIs::Alone, Has::OnlyALaptop, 2020)?;
    for (whose, way) in [
        ("a guest's", guest.paper.typed()?),
        ("a stranger's", elsewhere.anna.paper.typed()?),
    ] {
        let new = Device::draw(host.id, account.dice())?;
        account.refuses(whose, Draft::new(&way, add(&new)))?;
        let name = Signer::Recovery {
            member: host.id,
            way: Way::Code,
        };
        account.refuses(whose, Draft::in_the_name_of(name, &way, add(&new)))?;
    }
    Ok(())
}
