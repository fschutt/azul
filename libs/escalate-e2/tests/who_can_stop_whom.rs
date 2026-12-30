//! One order, and the higher one wins, always. Every pair of it, in both directions.
//!
//! Anna works at a company. Carl owns it, Dora and Emil are admins. She has a laptop, a phone, a paper and
//! three contacts. Something about her account waits: a new device, or a new set of ways back in. Somebody
//! says stop. `order.rs` says whether he may, and the log has to say the same.

use azlin_escalate_e2::account::{add, remove_all, remove_one, Account, Draft, Sent};
use azlin_escalate_e2::order::{self, Beside, Counts, Passkey, Row, SecondYes};
use azlin_escalate_e2::people::{Device, OpenWay, Signs};
use azlin_escalate_e2::world::{new_set, team, AnnaIs, Has, NewSet, People};
use azlin_escalate_e2::{check, Fault};
use azlin_seams::Span;
use azlin_teamlog::{Op, OpName, Refusal, Which, Wipe};

/// The ways of Anna, opened. The story decides whether she or a thief did it.
struct Ways {
    paper: OpenWay,
    contacts: OpenWay,
}

impl Ways {
    fn of(people: &People) -> Result<Ways, Fault> {
        Ok(Ways {
            paper: people.anna.paper.typed()?,
            contacts: people.anna.two_cards()?,
        })
    }
}

/// This row signs an order against something that `begun` has begun. For row 1 it is Carl, who had no part in
/// anything that waits here, and as many admins with him as it takes.
fn by_row<'a>(
    people: &'a People,
    ways: &'a Ways,
    row: Row,
    begun: Row,
    order: Op,
) -> Result<Draft<'a>, Fault> {
    Ok(match row {
        Row::Above => by_carl(people, begun, order)?,
        Row::Paper => Draft::new(&ways.paper, order),
        Row::Contacts => Draft::new(&ways.contacts, order),
        // The laptop signs what waits, so the phone is another device of hers.
        Row::OwnDevice => Draft::new(people.phone()?, order),
    })
}

/// Carl signs, and Dora with him where one of them is not enough. The rule asks for two, and three stand above
/// Anna.
fn by_carl(people: &People, begun: Row, order: Op) -> Result<Draft<'_>, Fault> {
    let carl = Draft::new(&people.other(0)?.device, order);
    Ok(match order::needed_to_stop(begun, 2, 3) {
        1 => carl,
        _ => carl.with(&people.other(1)?.device),
    })
}

/// Somebody of this row begins to bring in a new device for Anna.
fn begins_a_device(
    account: &mut Account,
    people: &People,
    ways: &Ways,
    row: Row,
) -> Result<(Device, Sent), Fault> {
    let new = Device::draw(people.anna.id, account.dice())?;
    let draft = match row {
        // Without a finger, else it would count at once.
        Row::Above => {
            Draft::new(&people.other(1)?.device, add(&new)).with(&people.other(2)?.device)
        }
        Row::Paper => Draft::new(&ways.paper, add(&new)),
        Row::Contacts => Draft::new(&ways.contacts, add(&new)),
        Row::OwnDevice => return Err(Fault::new("a device lets another one in at once")),
    };
    let sent = account.takes("a new device", draft)?;
    Ok((new, sent))
}

/// Anna's laptop begins a new set of ways, and this row signs along. For `OwnDevice` nobody does.
fn begins_a_set(
    account: &mut Account,
    people: &People,
    ways: &Ways,
    row: Row,
) -> Result<(NewSet, Sent), Fault> {
    let set = new_set(account, people.anna.id)?;
    let draft = Draft::new(&people.anna.device, set.order.clone()).seen_by(&people.anna.passkey);
    let draft = match row {
        Row::Above => draft
            .with(&people.other(1)?.device)
            .with(&people.other(2)?.device),
        Row::Paper => draft.with(&ways.paper),
        Row::Contacts => draft.with(&ways.contacts),
        Row::OwnDevice => draft,
    };
    let sent = account.takes("a new set of ways", draft)?;
    Ok((set, sent))
}

fn may_not_stop(why: &Refusal) -> bool {
    matches!(
        why,
        Refusal::RoleMaySignNo {
            op: OpName::Stop,
            ..
        }
    )
}

/// This row says stop to what `begun` has begun, and the log says what `order.rs` says. In the end it is stopped.
fn somebody_says_stop(
    account: &mut Account,
    people: &People,
    ways: &Ways,
    row: Row,
    begun: Row,
    sent: &Sent,
) -> Result<(), Fault> {
    let stop = by_row(people, ways, row, begun, sent.stop())?;
    if order::stops(row, begun) {
        account.takes("a stop", stop)?;
        return Ok(());
    }
    let why = account.refuses("a stop by somebody who stands lower", stop)?;
    check(
        "the refusal says that he may not stop it",
        may_not_stop(&why),
    )?;
    check("it still waits", account.waits(sent))?;
    account.takes("a stop from above", by_carl(people, begun, sent.stop())?)?;
    Ok(())
}

/// Everybody tries to stop a device that `begun` brings in.
fn a_device_of(begun: Row, number: u64) -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, number)?;
    let ways = Ways::of(&people)?;
    for row in Row::ALL {
        let (new, sent) = begins_a_device(&mut account, &people, &ways, begun)?;
        check("the new device waits", account.waits(&sent))?;
        somebody_says_stop(&mut account, &people, &ways, row, begun, &sent)?;
        check("it waits no more", !account.waits(&sent))?;
        account.passes(Span::days(60))?;
        check(
            "a stopped device never comes in",
            !account.works(&new)? && account.is_out(&new),
        )?;
    }
    account.a_sleeper_reads_the_same()
}

/// Everybody tries to stop a set of ways that the laptop makes with `begun` beside it.
fn a_set_of(begun: Row, number: u64) -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, number)?;
    let ways = Ways::of(&people)?;
    let before = account.set_that_counts(&people.anna.id);
    for row in Row::ALL {
        let (_, sent) = begins_a_set(&mut account, &people, &ways, begun)?;
        check("the new set waits", account.waits(&sent))?;
        somebody_says_stop(&mut account, &people, &ways, row, begun, &sent)?;
        check("it waits no more", !account.waits(&sent))?;
        account.passes(Span::days(60))?;
        check(
            "a stopped set never counts",
            account.set_that_counts(&people.anna.id) == before,
        )?;
    }
    account.a_sleeper_reads_the_same()
}

#[test]
fn who_stops_a_device_that_two_admins_bring_without_a_passkey() -> Result<(), Fault> {
    a_device_of(Row::Above, 1001)
}

#[test]
fn who_stops_a_device_that_comes_with_the_paper() -> Result<(), Fault> {
    a_device_of(Row::Paper, 1002)
}

#[test]
fn who_stops_a_device_that_two_contacts_bring() -> Result<(), Fault> {
    a_device_of(Row::Contacts, 1003)
}

#[test]
fn who_stops_a_set_that_two_admins_sign_along_without_a_passkey() -> Result<(), Fault> {
    a_set_of(Row::Above, 1004)
}

#[test]
fn who_stops_a_set_that_the_paper_signs_along() -> Result<(), Fault> {
    a_set_of(Row::Paper, 1005)
}

#[test]
fn who_stops_a_set_that_two_contacts_sign_along() -> Result<(), Fault> {
    a_set_of(Row::Contacts, 1006)
}

#[test]
fn who_stops_a_set_that_one_device_makes_alone() -> Result<(), Fault> {
    a_set_of(Row::OwnDevice, 1007)
}

/// The order itself, as somebody would say it in a sentence. If a line of `order.rs` is changed by mistake,
/// this one is red, and not only the comparison with the log.
#[test]
fn nobody_stops_what_stands_as_high_or_higher() {
    for (place, begun) in Row::ALL.into_iter().enumerate() {
        for (other, stopper) in Row::ALL.into_iter().enumerate() {
            let expected = match begun {
                Row::Above => true,
                Row::Paper | Row::Contacts | Row::OwnDevice => other < place,
            };
            assert_eq!(
                order::stops(stopper, begun),
                expected,
                "{stopper:?} against {begun:?}"
            );
        }
    }
}

/// Somebody has a copy of Anna's paper. Without the bar he would begin again a second after each stop, until nobody looks
/// for one weekend. So one stop is enough: for a month the way does nothing but say no.
#[test]
fn one_stop_from_above_bars_the_way_for_a_month() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, 1024)?;
    let ways = Ways::of(&people)?;
    let all_but_a_second = Span::secs(order::BARRED.as_secs() - 1);
    for (begun, stopper) in [
        (Row::Paper, Row::Above),
        (Row::Contacts, Row::Above),
        (Row::Contacts, Row::Paper),
    ] {
        let what = format!("{stopper:?} stops {begun:?}");
        let (barred, other) = match begun {
            Row::Contacts => (&ways.contacts, &ways.paper),
            Row::Above | Row::Paper | Row::OwnDevice => (&ways.paper, &ways.contacts),
        };
        let phone = people.phone()?;
        check(&what, account.way_counts(barred, phone)?)?;
        let (_, sent) = begins_a_device(&mut account, &people, &ways, begun)?;
        let stop = by_row(&people, &ways, stopper, begun, sent.stop())?;
        account.takes(&what, stop)?;
        check(
            "it says for how long",
            account.is_barred(barred, phone, order::BARRED)?,
        )?;
        check("the other way goes on", account.way_counts(other, phone)?)?;
        account.passes(all_but_a_second)?;
        check("one second is left", !account.way_counts(barred, phone)?)?;
        account.passes(Span::secs(1))?;
        check("the month is over", account.way_counts(barred, phone)?)?;
    }
    account.a_sleeper_reads_the_same()
}

/// For an owner only another owner stands above. The admins hear of it, and they stop nothing.
#[test]
fn an_admin_does_not_stop_the_paper_of_an_owner() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OwnerWithAdmins, Has::OnlyALaptop, 1010)?;
    let paper = people.anna.paper.typed()?;
    let new = Device::draw(people.anna.id, account.dice())?;
    let sent = account.takes("the paper", Draft::new(&paper, add(&new)))?;
    for admin in &people.others {
        let draft = Draft::new(&admin.device, sent.stop()).seen_by(&admin.passkey);
        let why = account.refuses("an admin stops the paper of an owner", draft)?;
        check("he may not", may_not_stop(&why))?;
    }
    account.passes(order::PAPER)?;
    check("the owner is in again", account.works(&new)?)
}

/// The last second, and the one after it.
#[test]
fn a_stop_counts_until_the_last_second_and_not_after_it() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 1011)?;
    let paper = people.anna.paper.typed()?;
    let bob = people.other(0)?;
    let almost = Span::secs(order::PAPER.as_secs() - 1);

    let first = Device::draw(people.anna.id, account.dice())?;
    let sent = account.takes("the paper", Draft::new(&paper, add(&first)))?;
    account.passes(almost)?;
    account.takes("Bob says stop", Draft::new(&bob.device, sent.stop()))?;
    account.passes(Span::secs(1))?;
    check("the first one is out", !account.works(&first)?)?;

    // The paper brings nobody in for a month now. Then it tries once more.
    account.passes(order::BARRED)?;
    let second = Device::draw(people.anna.id, account.dice())?;
    let sent = account.takes("the paper again", Draft::new(&paper, add(&second)))?;
    account.passes(order::PAPER)?;
    account.refuses("Bob is too late", Draft::new(&bob.device, sent.stop()))?;
    check("the second one is in", account.works(&second)?)?;
    // Too late for a stop, and never too late to throw it out.
    account.takes(
        "Bob throws it out",
        Draft::new(&bob.device, remove_one(second.id)),
    )?;
    check("the second one is out", !account.works(&second)?)
}

/// A `stop` is not the only word that ends a wait. Whoever may not stop a device may not throw it out while it
/// waits either, whichever order he takes. *Example:* the thief has the phone, and Anna's paper brings in her
/// new laptop.
#[test]
fn who_may_not_stop_a_device_cannot_throw_it_out_either() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, 1012)?;
    let ways = Ways::of(&people)?;
    let phone = people.phone()?;
    let anna = people.anna.id;
    let (new, sent) = begins_a_device(&mut account, &people, &ways, Row::Paper)?;

    let all_but_the_phone = Op::DeviceRemove {
        which: Which::AllBut {
            member: anna,
            device: phone.id,
        },
        wipe: Wipe::Keep,
    };
    let refused_keys = Op::DeviceRefuse {
        device: new.id,
        key: new.keys.public.signer_id(),
    };
    let tries: [(&str, &dyn Signs, Op); 6] = [
        ("the phone, this one", phone, remove_one(new.id)),
        ("the phone, all but itself", phone, all_but_the_phone),
        ("the phone refuses the keys", phone, refused_keys.clone()),
        ("two contacts, this one", &ways.contacts, remove_one(new.id)),
        ("two contacts, all", &ways.contacts, remove_all(anna)),
        ("two contacts refuse the keys", &ways.contacts, refused_keys),
    ];
    for (what, who, order) in tries {
        // Some of them take out other devices of Anna, and that is right. The new one stays.
        let _ = account.send(what, Draft::new(who, order))?;
        check(what, account.waits(&sent) && !account.is_out(&new))?;
    }
    account.passes(order::PAPER)?;
    check("the new laptop is in", account.works(&new)?)?;
    account.a_sleeper_reads_the_same()
}

/// And the other way round: whoever stands higher needs no `stop`, he throws it out.
#[test]
fn who_may_stop_a_device_may_throw_it_out() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, 1013)?;
    let ways = Ways::of(&people)?;
    let throws_out = [
        (Row::Contacts, "the paper", Row::Paper),
        (Row::Contacts, "Carl and Dora", Row::Above),
        (Row::Paper, "Carl and Dora", Row::Above),
    ];
    for (begun, what, row) in throws_out {
        let (new, sent) = begins_a_device(&mut account, &people, &ways, begun)?;
        let out = by_row(&people, &ways, row, begun, remove_one(new.id))?;
        account.takes(what, out)?;
        check(what, !account.waits(&sent) && account.is_out(&new))?;
        account.passes(Span::days(60))?;
        check(what, !account.works(&new)?)?;
    }
    account.a_sleeper_reads_the_same()
}

/// Who signs beside a phone that begins a new set of ways, without reaching a row of the order.
#[derive(Clone, Copy, Debug)]
enum TooFew {
    /// Nobody.
    Nobody,
    /// Another device of the same person. *Example:* the thief has the phone and lets his own laptop in.
    AnotherDeviceOfHers,
    /// One admin, and the rule asks for two.
    OneAdmin,
    /// Somebody without any right in the account.
    AFriend,
}

/// The thief has the phone, and it has begun a new set of ways. Then Anna throws the phone out, and what it had
/// begun has to end with it. Signatures that are worth no more than a single device do not change that.
#[test]
fn what_a_device_alone_had_begun_ends_with_it() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, 1014)?;
    let ways = Ways::of(&people)?;
    let anna = people.anna.id;
    let before = account.set_that_counts(&anna);
    for beside in [
        TooFew::Nobody,
        TooFew::AnotherDeviceOfHers,
        TooFew::OneAdmin,
        TooFew::AFriend,
    ] {
        // Anna's laptop goes on. The stolen phone is another one each time.
        let phone = Device::draw(anna, account.dice())?;
        let his_laptop = Device::draw(anna, account.dice())?;
        for (device, by) in [(&phone, &people.anna.device), (&his_laptop, &phone)] {
            let draft = Draft::new(by, add(device)).seen_by(&people.anna.passkey);
            account.takes("a device lets another one in", draft)?;
        }
        let set = new_set(&mut account, anna)?;
        let draft = Draft::new(&phone, set.order.clone()).seen_by(&people.anna.passkey);
        let draft = match beside {
            TooFew::Nobody => draft,
            TooFew::AnotherDeviceOfHers => draft.with(&his_laptop),
            TooFew::OneAdmin => {
                let dora = people.other(1)?;
                draft.with(&dora.device).seen_by(&dora.passkey)
            }
            TooFew::AFriend => {
                let friend = people.friend()?;
                draft.with(&friend.device).seen_by(&friend.passkey)
            }
        };
        // Refused is as good as a wait of 30 days: what counts is that it never does.
        let sent = account.send("the set of the thief", draft)?;
        if let Ok(sent) = &sent {
            check("a set that nobody helps with waits", account.waits(sent))?;
        }
        let lock = Op::DeviceRemove {
            which: Which::AllBut {
                member: anna,
                device: people.anna.device.id,
            },
            wipe: Wipe::Keep,
        };
        account.takes(
            "lock everything else",
            Draft::new(&people.anna.device, lock),
        )?;
        if let Ok(sent) = &sent {
            check(&format!("{beside:?}: it ends"), !account.waits(sent))?;
        }
        account.passes(Span::days(60))?;
        check(
            &format!("{beside:?}: the set of a thief counts"),
            account.set_that_counts(&anna) == before,
        )?;
        check(
            "the paper of Anna is as good as before",
            account.way_counts(&ways.paper, &people.anna.device)?,
        )?;
    }
    account.a_sleeper_reads_the_same()
}

/// The rule asks for two admins to let somebody in, and it asks for two to keep somebody out. *Example:* Dora does
/// not like Anna. Alone she ends neither Anna's paper nor her contacts, with a `stop` or by throwing the new laptop
/// out. Only what waits because nobody was behind the signature she ends alone, and that is for Anna's good.
#[test]
fn one_admin_of_two_keeps_nobody_out() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, 1018)?;
    let ways = Ways::of(&people)?;
    let dora = people.other(1)?;
    let too_few = |why: &Refusal| matches!(why, Refusal::QuorumShort { have: 1, need: 2 });
    assert_eq!(order::needed_to_stop(Row::Paper, 2, 3), 2);
    assert_eq!(order::needed_to_stop(Row::Above, 2, 3), 1);
    for begun in [Row::Paper, Row::Contacts] {
        let (new, sent) = begins_a_device(&mut account, &people, &ways, begun)?;
        for order in [sent.stop(), remove_one(new.id)] {
            let draft = Draft::new(&dora.device, order).seen_by(&dora.passkey);
            let why = account.refuses("Dora alone", draft)?;
            check("one is too few", too_few(&why))?;
        }
        account.passes(order::CONTACTS)?;
        check("Anna is in", account.works(&new)?)?;
    }
    for begun in [Row::Paper, Row::Contacts, Row::OwnDevice] {
        let (_, sent) = begins_a_set(&mut account, &people, &ways, begun)?;
        let draft = Draft::new(&dora.device, sent.stop()).seen_by(&dora.passkey);
        let why = account.refuses("Dora alone", draft)?;
        check("one is too few for a set", too_few(&why))?;
        account.takes("Carl and Dora", by_carl(&people, begun, sent.stop())?)?;
    }
    let (_, sent) = begins_a_device(&mut account, &people, &ways, Row::Above)?;
    let stop = Draft::new(&dora.device, sent.stop());
    account.takes("Dora alone, and nobody was behind it", stop)?;
    account.a_sleeper_reads_the_same()
}

/// What the paper signed along is the word of the paper, and it goes on without the laptop. *Example:* Anna is
/// about to replace her paper, and the thief of her phone throws the laptop out.
#[test]
fn a_set_with_the_paper_beside_it_outlives_the_laptop() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, 1015)?;
    let ways = Ways::of(&people)?;
    let (set, sent) = begins_a_set(&mut account, &people, &ways, Row::Paper)?;
    account.takes(
        "the thief throws the laptop out",
        Draft::new(people.phone()?, remove_one(people.anna.device.id)),
    )?;
    check("the set still waits", account.waits(&sent))?;
    account.passes(order::PAPER)?;
    check(
        "the new paper throws the phone out",
        account.way_counts(&set.paper.typed()?, people.phone()?)?,
    )
}

/// As many as the rule asks for, and never more than there are. Carl is the only one above Dora's paper after
/// Emil has left, and the rule still says two.
#[test]
fn a_rule_of_two_does_not_lock_anybody_out_when_one_is_left() -> Result<(), Fault> {
    assert_eq!(order::needed(2, 3), 2);
    assert_eq!(order::needed(2, 1), 1);
    let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, 1016)?;
    let (carl, dora, emil) = (people.other(0)?, people.other(1)?, people.other(2)?);
    let gone = Op::MemberRemove { member: emil.id };
    let draft = Draft::new(&carl.device, gone)
        .seen_by(&carl.passkey)
        .with(&dora.device)
        .seen_by(&dora.passkey);
    account.takes("Emil leaves", draft)?;
    // Above Dora, who is an admin, stands Carl and nobody else.
    let new = Device::draw(dora.id, account.dice())?;
    let draft = Draft::new(&carl.device, add(&new)).seen_by(&carl.passkey);
    account.takes("Carl helps Dora alone", draft)?;
    check("Dora is in", account.works(&new)?)?;
    // Above Anna there are two, Carl and Dora, so one of them is still not enough.
    let new = Device::draw(people.anna.id, account.dice())?;
    let draft = Draft::new(&carl.device, add(&new)).seen_by(&carl.passkey);
    let why = account.refuses("Carl helps Anna alone", draft)?;
    check(
        "the refusal counts the people",
        matches!(why, Refusal::QuorumShort { have: 1, need: 2 }),
    )
}

/// Somebody says yes to a device that waits already. Whoever stands higher makes it come in sooner. Everybody else
/// would only make it easier to stop, and the first order goes on without him.
#[test]
fn a_second_yes_never_makes_a_waiting_device_easier_to_stop() -> Result<(), Fault> {
    let seconds = [
        (Row::Above, Passkey::With),
        (Row::Above, Passkey::Without),
        (Row::Paper, Passkey::Without),
        (Row::Contacts, Passkey::Without),
        (Row::OwnDevice, Passkey::With),
    ];
    for (number, begun) in [
        (1021, Row::Above),
        (1022, Row::Paper),
        (1023, Row::Contacts),
    ] {
        let (mut account, people) = team(AnnaIs::Colleague, Has::LaptopAndPhone, number)?;
        let ways = Ways::of(&people)?;
        for (by, passkey) in seconds {
            let (new, first) = begins_a_device(&mut account, &people, &ways, begun)?;
            account.passes(Span::secs(1))?;
            let (dora, emil) = (people.other(1)?, people.other(2)?);
            let yes = match (by, passkey) {
                (Row::Above, Passkey::With) => Draft::new(&dora.device, add(&new))
                    .seen_by(&dora.passkey)
                    .with(&emil.device)
                    .seen_by(&emil.passkey),
                (Row::Above, Passkey::Without) => {
                    Draft::new(&dora.device, add(&new)).with(&emil.device)
                }
                (Row::Paper, _) => Draft::new(&ways.paper, add(&new)),
                (Row::Contacts, _) => Draft::new(&ways.contacts, add(&new)),
                (Row::OwnDevice, _) => {
                    Draft::new(&people.anna.device, add(&new)).seen_by(&people.anna.passkey)
                }
            };
            let what = format!("{by:?}, {passkey:?} a passkey, after {begun:?}");
            match order::second_yes(begun, by, passkey) {
                SecondYes::AtOnce => {
                    account.takes(&what, yes)?;
                    check("the first order waits no more", !account.waits(&first))?;
                    check("the device is in", account.works(&new)?)?;
                    let out = Draft::new(people.phone()?, remove_one(new.id));
                    account.takes("Anna takes it out again", out)?;
                }
                SecondYes::Sooner(wait) => {
                    let second = account.takes(&what, yes)?;
                    check("the first order waits no more", !account.waits(&first))?;
                    account.waits_until(&second, OpName::DeviceAdd, wait)?;
                    // It has the rank of the second one: what could stop the first does not stop it now.
                    let stop = Draft::new(&ways.contacts, second.stop());
                    let why = account.refuses("the contacts say stop", stop)?;
                    check("they stand lower", may_not_stop(&why))?;
                    let stop = by_carl(&people, by, second.stop())?;
                    account.takes("a stop from above", stop)?;
                }
                SecondYes::Refused => {
                    let why = account.refuses(&what, yes)?;
                    check(&what, why == Refusal::AnotherOneWaits)?;
                    check("the first order still waits", account.waits(&first))?;
                    let stop = by_carl(&people, begun, first.stop())?;
                    account.takes("a stop from above", stop)?;
                }
            }
            // A stop from above bars the paper and the contacts, and the next try begins with them.
            account.passes(order::BARRED)?;
        }
        account.a_sleeper_reads_the_same()?;
    }
    Ok(())
}

/// The waits of the order for a set, asked of the log. The pairs in `ways_back.rs` play the whole stories; here
/// stand the four beside each other.
#[test]
fn how_long_a_new_set_waits_is_decided_by_who_signs_beside_the_laptop() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Colleague, Has::OnlyALaptop, 1017)?;
    let ways = Ways::of(&people)?;
    for row in Row::ALL {
        let beside = match row {
            Row::OwnDevice => Beside::Nobody,
            Row::Above | Row::Paper | Row::Contacts => Beside::Helper(row, Passkey::Without),
        };
        let Counts::After(wait) = order::new_set(beside) else {
            return Err(Fault::new("without a passkey each of them waits"));
        };
        let (_, sent) = begins_a_set(&mut account, &people, &ways, row)?;
        account.waits_until(&sent, OpName::RecoverySet, wait)?;
        let stop = by_carl(&people, row, sent.stop())?;
        account.takes("a stop from above", stop)?;
    }
    Ok(())
}
