//! The four stories of the plan, each with the thief or the disloyal friends on the other side
//! (planning/architecture.md section 7.5). They try what they can at every step, and the story goes on.

use azlin_escalate_e2::account::{add, remove_all, remove_one, Account, Draft};
use azlin_escalate_e2::order;
use azlin_escalate_e2::people::{Device, Signs};
use azlin_escalate_e2::world::{new_set, next_key, team, AnnaIs, Has, NewSet};
use azlin_escalate_e2::{check, Fault};
use azlin_seams::Span;
use azlin_teamlog::{Op, OpName, Which, Wipe};

/// Everything but this device goes.
fn lock_all_but(stays: &Device) -> Op {
    Op::DeviceRemove {
        which: Which::AllBut {
            member: stays.of,
            device: stays.id,
        },
        wipe: Wipe::Keep,
    }
}

/// The new laptop makes a new set of ways and a new key, as the program does it in the first minute. The set
/// comes first: with the key the laptop has made its first change, and after that a set waits.
fn makes_a_new_paper(account: &mut Account, laptop: &Device) -> Result<NewSet, Fault> {
    let set = new_set(account, laptop.of)?;
    account.takes("a new paper", Draft::new(laptop, set.order.clone()))?;
    let key = next_key(account, laptop.of)?;
    account.takes("a new key", Draft::new(laptop, key))?;
    Ok(set)
}

/// The thief has the phone and its PIN, so he has the passkey too. Anna has her paper at home.
#[test]
fn the_thief_has_the_phone_and_anna_has_the_paper() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::LaptopAndPhone, 3001)?;
    let anna = &people.anna;
    let phone = people.phone()?;

    // 14:02. He locks her laptop, lets his own one in, and begins a new set of ways.
    let lock = Draft::new(phone, lock_all_but(phone)).seen_by(&anna.passkey);
    account.takes("14:02, he locks the laptop", lock)?;
    check("her laptop is out", !account.works(&anna.device)?)?;
    let his = Device::draw(anna.id, account.dice())?;
    let draft = Draft::new(phone, add(&his)).seen_by(&anna.passkey);
    account.takes("his own laptop", draft)?;
    let his_set = new_set(&mut account, anna.id)?;
    let draft = Draft::new(phone, his_set.order.clone())
        .with(&his)
        .seen_by(&anna.passkey);
    let begun = account.takes("a set of his own", draft)?;
    account.waits_until(&begun, OpName::RecoverySet, order::DEVICE_ALONE)?;

    // 18:00. She types the code into a borrowed computer.
    account.passes(Span::hours(4))?;
    let paper = anna.paper.typed()?;
    account.takes(
        "18:00, all devices go",
        Draft::new(&paper, remove_all(anna.id)),
    )?;
    check("the phone is out", !account.works(phone)?)?;
    check("his laptop too", !account.works(&his)?)?;
    check("and what they had begun", !account.waits(&begun))?;
    let hers = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("her new laptop", Draft::new(&paper, add(&hers)))?;
    account.waits_until(&sent, OpName::DeviceAdd, order::PAPER)?;

    // He has 48 hours, two devices that are out, and a paper that no entry names.
    let his_paper = his_set.paper.typed()?;
    let his_keys: [&dyn Signs; 3] = [phone, &his, &his_paper];
    for who in his_keys {
        for order in [sent.stop(), remove_one(hers.id), add(&his)] {
            account.refuses("the thief", Draft::new(who, order).seen_by(&anna.passkey))?;
            account.refuses("the thief", Draft::new(who, sent.stop()))?;
        }
    }
    account.passes(Span::hours(47))?;
    check("one hour is left", !account.works(&hers)?)?;
    account.passes(Span::hours(1))?;
    check("she writes again", account.works(&hers)?)?;

    // Her new paper counts at once, and 30 days after the theft his does not.
    let set = makes_a_new_paper(&mut account, &hers)?;
    account.passes(order::DEVICE_ALONE)?;
    check(
        "her new paper counts",
        account.way_counts(&set.paper.typed()?, &hers)?,
    )?;
    check("his does not", !account.way_counts(&his_paper, &hers)?)?;
    account.a_sleeper_reads_the_same()
}

/// The same with Bob, the second owner. It takes a minute.
#[test]
fn the_thief_has_the_phone_and_a_second_owner_helps() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, 3002)?;
    let anna = &people.anna;
    let phone = people.phone()?;
    let bob = people.other(0)?;
    let lock = Draft::new(phone, lock_all_but(phone)).seen_by(&anna.passkey);
    account.takes("he locks the laptop", lock)?;

    let hers = Device::draw(anna.id, account.dice())?;
    let draft = Draft::new(&bob.device, add(&hers)).seen_by(&bob.passkey);
    account.takes("Bob lets her new laptop in", draft)?;
    check("she writes again", account.works(&hers)?)?;
    let set = makes_a_new_paper(&mut account, &hers)?;
    account.takes("the phone goes", Draft::new(&hers, lock_all_but(&hers)))?;
    check("the phone is out", !account.works(phone)?)?;
    check(
        "her new paper counts",
        account.way_counts(&set.paper.typed()?, &hers)?,
    )?;
    account.a_sleeper_reads_the_same()
}

/// The thief has the paper, and Anna has her devices. She has nobody above her. The plan says it openly: this is
/// the price of "the paper wins". What the test holds on to is that he needs the 48 hours, that she can read
/// it in the log all the time, and that her contacts do not stand above the paper either.
#[test]
fn the_thief_has_the_paper_and_nobody_stands_above() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::LaptopAndPhone, 3003)?;
    let anna = &people.anna;
    let stolen = anna.paper.typed()?;
    let his = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("the thief", Draft::new(&stolen, add(&his)))?;
    let contacts = anna.two_cards()?;
    let hers: [&dyn Signs; 3] = [&anna.device, people.phone()?, &contacts];
    for who in hers {
        account.refuses("she says stop", Draft::new(who, sent.stop()))?;
    }
    account.passes(Span::secs(order::PAPER.as_secs() - 1))?;
    check("he is not in yet", !account.works(&his)?)?;
    check("she reads that he waits", account.waits(&sent))?;
    account.passes(Span::secs(1))?;
    check("he is in", account.works(&his)?)
}

/// The thief has the paper, and Bob is an owner too. Bob ends it with one word.
#[test]
fn the_thief_has_the_paper_and_a_second_owner_stops_him() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, 3004)?;
    let anna = &people.anna;
    let bob = people.other(0)?;
    let stolen = anna.paper.typed()?;
    account.takes(
        "he locks everything",
        Draft::new(&stolen, remove_all(anna.id)),
    )?;
    check("her laptop is out", !account.works(&anna.device)?)?;
    let his = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("his laptop", Draft::new(&stolen, add(&his)))?;

    account.passes(Span::hours(20))?;
    account.takes("Bob says stop", Draft::new(&bob.device, sent.stop()))?;
    let hers = Device::draw(anna.id, account.dice())?;
    let draft = Draft::new(&bob.device, add(&hers)).seen_by(&bob.passkey);
    account.takes("Bob lets Anna in", draft)?;
    let set = makes_a_new_paper(&mut account, &hers)?;

    // From now on the stolen paper is paper.
    let again = Device::draw(anna.id, account.dice())?;
    for order in [add(&again), remove_one(hers.id), sent.stop()] {
        account.refuses("the stolen paper", Draft::new(&stolen, order))?;
    }
    account.passes(Span::days(60))?;
    check("he never came in", !account.works(&his)?)?;
    check(
        "her new paper counts",
        account.way_counts(&set.paper.typed()?, &hers)?,
    )?;
    account.a_sleeper_reads_the_same()
}

/// The two friends who keep her cards work together against Anna.
#[derive(Clone, Copy)]
enum Against {
    /// With her paper.
    ThePaper,
    /// With Bob, the second owner.
    ASecondOwner,
}

fn two_contacts_work_together(against: Against, number: u64) -> Result<(), Fault> {
    let anna_is = match against {
        Against::ThePaper => AnnaIs::Alone,
        Against::ASecondOwner => AnnaIs::OneOfTwoOwners,
    };
    let (mut account, people) = team(anna_is, Has::LaptopAndPhone, number)?;
    let anna = &people.anna;
    let contacts = anna.two_cards()?;
    account.takes("they lock her", Draft::new(&contacts, remove_all(anna.id)))?;
    for device in people.devices_of_anna() {
        check("her devices are out", !account.works(device)?)?;
    }
    let theirs = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("their laptop", Draft::new(&contacts, add(&theirs)))?;
    account.waits_until(&sent, OpName::DeviceAdd, order::CONTACTS)?;

    account.passes(Span::days(3))?;
    let hers = Device::draw(anna.id, account.dice())?;
    match against {
        Against::ThePaper => {
            let paper = anna.paper.typed()?;
            account.takes("her paper says stop", Draft::new(&paper, sent.stop()))?;
            let back = account.takes("her laptop", Draft::new(&paper, add(&hers)))?;
            for order in [back.stop(), remove_one(hers.id)] {
                account.refuses("the contacts try", Draft::new(&contacts, order))?;
            }
            account.passes(order::PAPER)?;
        }
        Against::ASecondOwner => {
            let bob = people.other(0)?;
            account.takes("Bob says stop", Draft::new(&bob.device, sent.stop()))?;
            let draft = Draft::new(&bob.device, add(&hers)).seen_by(&bob.passkey);
            account.takes("Bob lets her in", draft)?;
        }
    }
    check("she is back", account.works(&hers)?)?;
    makes_a_new_paper(&mut account, &hers)?;
    account.refuses("their cards", Draft::new(&contacts, remove_one(hers.id)))?;
    account.passes(Span::days(60))?;
    check("they never came in", !account.works(&theirs)?)?;
    account.a_sleeper_reads_the_same()
}

#[test]
fn two_contacts_work_together_and_the_paper_beats_them() -> Result<(), Fault> {
    two_contacts_work_together(Against::ThePaper, 3005)
}

#[test]
fn two_contacts_work_together_and_a_second_owner_beats_them() -> Result<(), Fault> {
    two_contacts_work_together(Against::ASecondOwner, 3006)
}

/// Anna has lost everything but two friends. Somebody who finds her old phone on the last day changes that no
/// more: the friends have thrown it out.
#[test]
fn everything_is_lost_but_two_friends_and_the_phone_turns_up() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::LaptopAndPhone, 3007)?;
    let anna = &people.anna;
    let friends = anna.two_cards()?;
    account.takes(
        "the old devices go",
        Draft::new(&friends, remove_all(anna.id)),
    )?;
    let hers = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("her laptop", Draft::new(&friends, add(&hers)))?;
    account.waits_until(&sent, OpName::DeviceAdd, order::CONTACTS)?;
    account.passes(Span::days(13))?;
    account.refuses(
        "the old phone turns up",
        Draft::new(people.phone()?, sent.stop()),
    )?;
    account.passes(Span::days(1))?;
    check("she is in", account.works(&hers)?)?;
    makes_a_new_paper(&mut account, &hers)?;
    account.a_sleeper_reads_the_same()
}

/// Two owners. The thief has Anna's phone, and he makes trouble for Bob: he locks all of Bob's devices. That
/// counts at once, like every lock. But Bob stays an owner, and his own paper brings him back.
#[test]
fn the_phone_of_one_owner_locks_the_other_one_for_two_days_and_no_longer() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, 3008)?;
    let bob = people.other(0)?;
    let lock = Draft::new(people.phone()?, remove_all(bob.id)).seen_by(&people.anna.passkey);
    account.takes("the thief locks Bob", lock)?;
    check("his laptop is out", !account.works(&bob.device)?)?;
    check("he is an owner", account.is_owner(&bob.id))?;

    let paper = bob.paper.typed()?;
    let his_new = Device::draw(bob.id, account.dice())?;
    account.takes("Bob's paper", Draft::new(&paper, add(&his_new)))?;
    account.passes(order::PAPER)?;
    check("Bob is back", account.works(&his_new)?)?;
    let out = Draft::new(&his_new, remove_one(people.phone()?.id));
    account.takes("and throws the stolen phone out", out)?;
    check("the phone is out", !account.works(people.phone()?)?)?;
    account.a_sleeper_reads_the_same()
}

/// Somebody has a copy of the paper, and Anna has the paper too. Both stand on the same step, and neither ends
/// what the other one began, with a `stop` or by throwing it out. The plan says it openly: who begins first is
/// in first. A second owner stands above both. When he says stop, the paper brings nobody in for a month, in no
/// hand, so he lets Anna in himself.
#[test]
fn two_papers_with_one_code_do_not_stop_each_other() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 3009)?;
    let anna = &people.anna;
    let bob = people.other(0)?;
    let (hers, copy) = (anna.paper.typed()?, anna.paper.typed()?);
    let his_laptop = Device::draw(anna.id, account.dice())?;
    let her_laptop = Device::draw(anna.id, account.dice())?;
    let his = account.takes("the copy", Draft::new(&copy, add(&his_laptop)))?;
    account.passes(Span::hours(2))?;
    let her = account.takes("the paper", Draft::new(&hers, add(&her_laptop)))?;

    let both = [("his", &his, &his_laptop), ("hers", &her, &her_laptop)];
    for (what, sent, laptop) in both {
        account.refuses(what, Draft::new(&hers, sent.stop()))?;
        for order in [remove_one(laptop.id), remove_all(anna.id)] {
            let _ = account.send(what, Draft::new(&hers, order))?;
            check(what, account.waits(sent) && !account.is_out(laptop))?;
        }
    }

    // The log cannot tell the two papers apart, so both laptops go.
    account.takes("Bob says stop", Draft::new(&bob.device, his.stop()))?;
    for (what, sent, laptop) in both {
        check(what, !account.waits(sent) && account.is_out(laptop))?;
    }
    let again = Device::draw(anna.id, account.dice())?;
    account.refuses("the copy tries again", Draft::new(&copy, add(&again)))?;

    let new = Device::draw(anna.id, account.dice())?;
    let draft = Draft::new(&bob.device, add(&new)).seen_by(&bob.passkey);
    account.takes("Bob knows her voice", draft)?;
    check("she is in", account.works(&new)?)?;
    let set = makes_a_new_paper(&mut account, &new)?;
    check(
        "her new paper is not barred",
        account.way_counts(&set.paper.typed()?, &new)?,
    )?;
    account.passes(Span::days(60))?;
    check("he is out", !account.works(&his_laptop)?)?;
    check(
        "the copy is worth nothing",
        !account.way_counts(&copy, &new)?,
    )?;
    account.a_sleeper_reads_the_same()
}
