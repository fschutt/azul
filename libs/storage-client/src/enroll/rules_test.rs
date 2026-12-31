//! What an order of an admin needs, and that a device does not send it before it has that. The rules themselves have their
//! tests in `azlin_teamlog`. Here they are asked by a device, with real keys.

use std::collections::BTreeSet;

use azlin_policy::{AdminQuorum, PolicyPatch};
use azlin_regbase::{ClientVersion, SealPublic};
use azlin_seams::{AccountKind, Span, Stamp};
use azlin_teamlog::{EscrowReason, Op, OpName, PolicyScope, Refusal, Role, TeamState, A_DAY};
use azlin_wire::{
    values::{List, SealedNames, SealedNote, Setting},
    verbs::{TeamChange, TeamEntry},
};

use super::{
    delegate, end_delegation, open_escrow, set_admin_quorum, set_audit_key, set_escrow, set_rules,
    AdminOrder, Needs, NotOrdered, Sooner, ToSend, Until,
};
use crate::enroll::{
    company_test::{at, drawn, Company, Passkey, ANNAS, A_STRANGERS, BOBS, DAY, HOUR, LATER},
    Inside, NoEntry, OwnDevice,
};

/// The version of the program that signs here.
const MINE: ClientVersion = ClientVersion::new(2, 1, 0);

/// Whether people may come in with a browser. "No" is the stricter one.
fn browsers(allowed: bool) -> PolicyPatch {
    PolicyPatch {
        browser_devices: Some(allowed),
        ..PolicyPatch::none()
    }
}

fn rules(inside: &Inside<'_>, patch: PolicyPatch) -> Result<AdminOrder, NotOrdered> {
    set_rules(inside, PolicyScope::Account, patch, MINE, &mut drawn(30))
}

/// The order that one person is enough for a change of the rules.
fn one_is_enough(inside: &Inside<'_>) -> AdminOrder {
    set_admin_quorum(inside, AdminQuorum::new(1).unwrap(), &mut drawn(31)).unwrap()
}

fn a_day_after(now: Stamp) -> Stamp {
    now.checked_add(A_DAY).unwrap()
}

/// It counts after a day, and with passkeys at once.
fn in_a_day(now: Stamp) -> Needs {
    Needs::Time {
        until: a_day_after(now),
        sooner: Sooner::WithPasskeys,
    }
}

fn refused(why: NotOrdered) -> Option<Refusal> {
    if let NotOrdered::Entry(NoEntry::Refused(why)) = why {
        Some(why)
    } else {
        None
    }
}

impl Company {
    fn needs(&self, order: &AdminOrder, now: Stamp) -> Needs {
        self.on_the_phone(now, |inside| order.needs(inside).unwrap())
    }

    fn team(&self, now: Stamp) -> TeamState {
        self.servers.log(now).at(now)
    }

    fn lets_browsers_in(&self, now: Stamp) -> bool {
        self.team(now).policy().browser_devices
    }

    /// Reads a message with an order on Bob's device.
    fn bob_reads(&self, sent: &TeamChange, now: Stamp) -> Result<AdminOrder, NotOrdered> {
        self.servers
            .read_on(self.bobs(), now, |inside| AdminOrder::read(inside, sent))
    }

    fn signs_beside(
        &self,
        device: &OwnDevice,
        order: &AdminOrder,
        now: Stamp,
    ) -> Result<AdminOrder, NotOrdered> {
        self.servers.read_on(device, now, |inside| {
            order.sign_beside(inside, &mut drawn(32))
        })
    }

    /// Anna and Bob name the key to which the log of events is sealed. No order in these tests is about that.
    fn names_an_audit_key(&mut self, now: Stamp) {
        let key = self.laptop.public().columns();
        let key = SealPublic::new(key.suite(), key.kem_pub().to_vec()).unwrap();
        let order = self.on_the_phone(now, |inside| {
            set_audit_key(inside, key, &mut drawn(34)).unwrap()
        });
        let order = self.bob_signs(&order, now);
        self.takes(&order, now);
    }

    /// Anna and Bob sign it, and both put a finger on their passkey.
    fn both_say_yes(&self, order: &AdminOrder, now: Stamp) -> AdminOrder {
        let signed = self.bob_signs(order, now);
        self.on_the_phone(now, |inside| {
            let once = signed.confirmed_by(inside, ANNAS.confirms(&signed));
            let twice = once.unwrap().confirmed_by(inside, BOBS.confirms(&signed));
            twice.unwrap()
        })
    }
}

#[test]
fn a_looser_rule_waits_or_wants_a_passkey() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    // Whoever only makes a rule stricter needs neither.
    let stricter = company.on_the_phone(now, |inside| rules(inside, browsers(false)).unwrap());
    assert_eq!(company.needs(&stricter, now), Needs::OnlySending);
    company.takes(&stricter, now);
    assert!(!company.lets_browsers_in(now));

    // The way back is the one that a thief would take.
    let now = at(LATER + HOUR);
    let looser = company.on_the_phone(now, |inside| rules(inside, browsers(true)).unwrap());
    assert_eq!(company.needs(&looser, now), in_a_day(now));
    let seen = company.on_the_phone(now, |inside| {
        let seen = looser.confirmed_by(inside, ANNAS.confirms(&looser));
        seen.unwrap()
    });
    assert_eq!(company.needs(&seen, now), Needs::OnlySending);

    // She has no passkey with her, so she sends it without one.
    company.takes(&looser, now);
    let a_moment_before = at(LATER + HOUR + DAY - 1);
    assert!(!company.lets_browsers_in(now));
    assert!(!company.lets_browsers_in(a_moment_before));
    assert!(company.lets_browsers_in(a_day_after(now)));
}

#[test]
fn a_looser_rule_with_a_passkey_counts_at_once() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let stricter = company.on_the_phone(now, |inside| rules(inside, browsers(false)).unwrap());
    company.takes(&stricter, now);
    let seen = company.on_the_phone(now, |inside| {
        let looser = rules(inside, browsers(true)).unwrap();
        let strangers = looser.confirmed_by(inside, A_STRANGERS.confirms(&looser));
        assert!(strangers.is_err(), "a passkey that stands in no list");
        let of_the_rule_before = looser.confirmed_by(inside, ANNAS.confirms(&stricter));
        assert!(of_the_rule_before.is_err(), "it answered to another order");
        looser
            .confirmed_by(inside, ANNAS.confirms(&looser))
            .unwrap()
    });
    company.takes(&seen, now);
    assert!(company.lets_browsers_in(now));
}

/// The rule says that two people sign. A hacked laptop of one admin does not get rid of that rule.
#[test]
fn an_admin_alone_does_not_lower_the_quorum() {
    let mut company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let alone = company.on_the_phone(now, one_is_enough);
    let short = Refusal::QuorumShort { have: 1, need: 2 };
    assert_eq!(
        company.needs(&alone, now),
        Needs::People { have: 1, need: 2 }
    );
    let sent = company.on_the_phone(now, |inside| alone.change(inside).err().unwrap());
    assert_eq!(refused(sent), Some(short.clone()));

    // Her passkey and her other device do not make two people of her.
    company.on_the_phone(now, |inside| {
        let seen = alone.confirmed_by(inside, ANNAS.confirms(&alone)).unwrap();
        assert_eq!(refused(seen.change(inside).err().unwrap()), Some(short));
    });
    let again = company.signs_beside(&company.laptop, &alone, now);
    assert_eq!(again.err(), Some(NotOrdered::SignedAlready));

    let both = company.bob_signs(&alone, now);
    assert_eq!(company.needs(&both, now), in_a_day(now));
    let third = company.signs_beside(company.bobs(), &both, now);
    assert_eq!(third.err(), Some(NotOrdered::EnoughSigned));
    company.takes(&both, now);
    let quorum = |now: Stamp| company.team(now).policy().admin_quorum.get();
    assert_eq!((quorum(now), quorum(a_day_after(now))), (2, 1));
}

#[test]
fn the_signature_of_somebody_who_is_no_admin_changes_nothing() {
    let company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let alone = company.on_the_phone(now, one_is_enough);
    let carol = company.signs_beside(company.carols(), &alone, now);
    assert_eq!(carol.err(), Some(NotOrdered::DoesNotCount));
    // And she gives no such order herself.
    let hers = company.servers.read_on(company.carols(), now, |inside| {
        set_admin_quorum(inside, AdminQuorum::new(1).unwrap(), &mut drawn(33))
    });
    let no_role = |why: NoEntry| {
        matches!(
            why,
            NoEntry::Refused(Refusal::RoleMaySignNo {
                role: Some(Role::Member),
                op: OpName::AdminQuorumSet
            })
        )
    };
    assert!(hers.err().is_some_and(no_role));
}

/// Bob signs what his screen has shown him. Whoever has the message in his hands on the way cannot put another order, another
/// name or another note into it.
#[test]
fn a_second_admin_is_shown_what_the_first_one_has_signed() {
    let company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let sent = company.on_the_phone(now, |inside| one_is_enough(inside).for_another().unwrap());
    assert!(company.bob_reads(&sent, now).is_ok());
    let with = |entry: TeamEntry| TeamChange {
        entries: List::new(vec![entry]).unwrap(),
        ..sent.clone()
    };
    let [entry] = sent.entries.as_slice() else {
        panic!("one order is one entry");
    };

    let another = company.on_the_phone(now, |inside| rules(inside, browsers(false)).unwrap());
    let another = another.for_another().unwrap().entries.into_vec().remove(0);
    let bad = Some(Refusal::BadSignature);
    let other_order = with(TeamEntry {
        entry: another.entry,
        ..entry.clone()
    });
    let read = company.bob_reads(&other_order, now);
    assert_eq!(read.err().and_then(refused), bad);
    let other_names = with(TeamEntry {
        names: Setting::Is(SealedNames::new(vec![1; 160]).unwrap()),
        ..entry.clone()
    });
    let read = company.bob_reads(&other_names, now);
    assert_eq!(read.err().and_then(refused), bad);
    let with_a_note = TeamChange {
        note: Setting::Is(SealedNote::new(vec![1; 160]).unwrap()),
        ..sent.clone()
    };
    let read = company.bob_reads(&with_a_note, now);
    assert_eq!(read.err(), Some(NotOrdered::OtherNote));
    let twice = TeamChange {
        entries: List::new(vec![entry.clone(), entry.clone()]).unwrap(),
        ..sent.clone()
    };
    let read = company.bob_reads(&twice, now);
    assert_eq!(read.err(), Some(NotOrdered::NotAnOrder));
}

/// The text goes over a chat, and Bob's program shows him the order before he signs.
#[test]
fn an_order_goes_to_the_second_admin_and_back_as_text() {
    let company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let anna = company.on_the_phone(now, one_is_enough);
    let text = anna.squares().unwrap().join("\n");
    let signed = company.servers.read_on(company.bobs(), now, |inside| {
        let read = AdminOrder::from_text(inside, &text).unwrap();
        assert_eq!(read.order(), anna.order());
        assert_eq!(read.asked_by(inside), Some(company.anna.member()));
        let half = &text[..text.len() / 2];
        assert!(matches!(
            AdminOrder::from_text(inside, half),
            Err(NotOrdered::Text(_))
        ));
        read.sign_beside(inside, &mut drawn(42)).unwrap()
    });
    let back = signed.squares().unwrap().join("\n");
    let both = company.on_the_phone(now, |inside| AdminOrder::from_text(inside, &back).unwrap());
    assert_eq!(company.needs(&both, now), in_a_day(now));
}

/// Anna's copy has her passkey, and Bob's copy has his signature and his passkey.
#[test]
fn what_two_people_did_with_their_copies_is_put_together() {
    let company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let order = company.on_the_phone(now, one_is_enough);
    let confirmed = |by: &OwnDevice, order: &AdminOrder, passkey: Passkey| {
        company.servers.read_on(by, now, |inside| {
            let answer = passkey.confirms(order);
            order.confirmed_by(inside, answer).unwrap()
        })
    };
    let annas = confirmed(company.phone(), &order, ANNAS);
    let bobs = confirmed(company.bobs(), &company.bob_signs(&order, now), BOBS);
    let together =
        |other: &AdminOrder| company.on_the_phone(now, |inside| annas.together_with(inside, other));
    let both = together(&bobs).unwrap();
    assert_eq!(company.needs(&both, now), Needs::OnlySending);
    // Twice the same copy is no second person.
    let once = together(&annas).unwrap();
    assert_eq!(
        company.needs(&once, now),
        Needs::People { have: 1, need: 2 }
    );
    let another = company.on_the_phone(now, |inside| rules(inside, browsers(false)).unwrap());
    assert_eq!(together(&another).err(), Some(NotOrdered::OtherOrder));
}

/// While the order was on its way to Bob, others have written into the log. Nobody signs again: Anna's phone puts the order into
/// an entry of its own. A moment later Bob's phone does the same, and hears that it is done.
#[test]
fn an_order_is_sent_although_the_log_went_on() {
    let mut company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let order = company.on_the_phone(now, one_is_enough);
    company.names_an_audit_key(now);

    let one_of_two = Needs::People { have: 1, need: 2 };
    assert_eq!(company.needs(&order, now), one_of_two);
    let both = company.bob_signs(&order, now);
    assert_eq!(company.needs(&both, now), in_a_day(now));
    let late = company.on_the_phone(now, |inside| both.change(inside).err());
    let is_late = |why| matches!(why, Refusal::Chain(_));
    assert!(late.and_then(refused).is_some_and(is_late));

    let sends = |company: &Company, by: &OwnDevice| {
        company
            .servers
            .read_on(by, now, |inside| both.to_send(inside, &mut drawn(43)))
    };
    // Carol has seen it in the chat. She has not signed it, and so her device does not bring it in.
    let hers = sends(&company, company.carols()).err().and_then(refused);
    let no_signer = Refusal::RoleMaySignNo {
        op: OpName::OrderCarry,
        role: Some(Role::Member),
    };
    assert_eq!(hers, Some(no_signer));

    let ToSend::Change(change) = sends(&company, company.phone()).unwrap() else {
        panic!("nobody was faster");
    };
    // Whoever gets this message instead of the order is not asked to sign it.
    let read = company.bob_reads(&change, now);
    assert_eq!(read.err(), Some(NotOrdered::NotAnOrder));
    company.servers.take(&change, now);
    let quorum = |now: Stamp| company.team(now).policy().admin_quorum.get();
    assert_eq!((quorum(now), quorum(a_day_after(now))), (2, 1));

    let ToSend::InTheLog { entry } = sends(&company, company.bobs()).unwrap() else {
        panic!("Anna was faster");
    };
    assert!(company.servers.log(now).has(&both.hash()));
    let end = company.team(now).head().unwrap();
    assert_eq!((entry.seq, entry.hash), (end.seq, end.hash));
    assert_eq!(company.needs(&both, now), Needs::InTheLog { entry });
    let third = company.signs_beside(company.bobs(), &both, now);
    assert_eq!(third.err(), Some(NotOrdered::EnoughSigned));
}

/// Meanwhile the rules have changed, so the order would do something else than Anna thought. She makes it again.
#[test]
fn an_order_is_made_again_when_the_rules_changed_meanwhile() {
    let mut company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let order = company.on_the_phone(now, one_is_enough);
    let sent = order.for_another().unwrap();
    let stricter = company.on_the_phone(now, |inside| rules(inside, browsers(false)).unwrap());
    let stricter = company.bob_signs(&stricter, now);
    company.takes(&stricter, now);

    let has_ended = |why| matches!(why, Refusal::ChangedSince { .. });
    let read = company.bob_reads(&sent, now);
    assert!(read.err().and_then(refused).is_some_and(has_ended));
    let late = company.on_the_phone(now, |inside| order.to_send(inside, &mut drawn(44)).err());
    assert!(late.and_then(refused).is_some_and(has_ended));
}

/// Two admins open the files of Carol together, each with a passkey, and then three days pass in which she can say no. No
/// passkey makes these days shorter.
#[test]
fn the_files_of_a_colleague_are_opened_by_two_people_with_passkeys_and_after_days() {
    let mut company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let key = company.laptop.public().columns();
    let key = SealPublic::new(key.suite(), key.kem_pub().to_vec()).unwrap();
    let holders = BTreeSet::from([company.anna.member(), company.bob.invitation().member]);
    let named = company.on_the_phone(now, |inside| {
        set_escrow(inside, key, holders, &mut drawn(35)).unwrap()
    });
    let named = company.both_say_yes(&named, now);
    assert_eq!(company.needs(&named, now), Needs::OnlySending);
    company.takes(&named, now);

    let carol = company.carol.invitation().member;
    let opens = company.on_the_phone(now, |inside| {
        open_escrow(inside, carol, EscrowReason::LegalRequest, &mut drawn(36)).unwrap()
    });
    assert_eq!(
        company.needs(&opens, now),
        Needs::People { have: 1, need: 2 }
    );
    let both = company.bob_signs(&opens, now);
    assert_eq!(company.needs(&both, now), Needs::Passkeys);
    let with_annas = company.on_the_phone(now, |inside| {
        let seen = both.confirmed_by(inside, ANNAS.confirms(&both));
        seen.unwrap()
    });
    assert_eq!(company.needs(&with_annas, now), Needs::Passkeys);
    let seen = company.both_say_yes(&opens, now);
    let until = now.checked_add(Span::hours(72)).unwrap();
    let sooner = Sooner::No;
    assert_eq!(company.needs(&seen, now), Needs::Time { until, sooner });
}

/// Carol has a new phone. Anna lets it in, and with Anna's passkey Carol works with it in the same minute.
#[test]
fn a_device_for_somebody_else_is_in_at_once_with_a_passkey() {
    let company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let new = OwnDevice::draw(&mut drawn(37)).unwrap();
    company.on_the_phone(now, |inside| {
        let order = Op::DeviceAdd {
            member: company.carol.invitation().member,
            device: new.id(),
            keys: new.public().clone(),
            note: None,
        };
        let order = AdminOrder::make(inside, order, &mut drawn(38)).unwrap();
        assert_eq!(order.needs(inside), Ok(in_a_day(now)));
        let seen = order.confirmed_by(inside, ANNAS.confirms(&order)).unwrap();
        assert_eq!(seen.needs(inside), Ok(Needs::OnlySending));
    });
}

#[test]
fn a_program_gets_a_right_after_a_day_and_loses_it_at_once() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let program = OwnDevice::draw(&mut drawn(39)).unwrap();
    let key = program.public().signer().clone();
    let gives = |orders: BTreeSet<OpName>| {
        company.on_the_phone(now, |inside| {
            delegate(inside, key.clone(), orders, Until::Revoked, &mut drawn(40))
        })
    };
    assert_eq!(gives(BTreeSet::new()).err(), Some(NotOrdered::Empty));
    let one = gives(BTreeSet::from([OpName::MemberSuspend])).unwrap();
    assert_eq!(company.needs(&one, now), in_a_day(now));
    company.takes(&one, now);
    let holds = |company: &Company, now: Stamp| company.team(now).delegation(&key.id()).is_some();
    assert!(!holds(&company, now));
    let now = a_day_after(now);
    assert!(holds(&company, now));

    let ends = company.on_the_phone(now, |inside| {
        end_delegation(inside, key.clone(), &mut drawn(41)).unwrap()
    });
    assert_eq!(company.needs(&ends, now), Needs::OnlySending);
    company.takes(&ends, now);
    assert!(!holds(&company, now));
}

#[test]
fn a_rule_that_would_lock_everybody_out_is_not_signed() {
    let company = Company::of(AccountKind::Team);
    company.on_the_phone(at(LATER), |inside| {
        let a_second = PolicyPatch {
            credential_ttl: Some(Span::secs(1)),
            ..PolicyPatch::none()
        };
        assert!(matches!(
            rules(inside, a_second),
            Err(NotOrdered::Outside(_))
        ));
        let newer = |version: ClientVersion| PolicyPatch {
            min_client: Some(version),
            ..PolicyPatch::none()
        };
        let next = rules(inside, newer(ClientVersion::new(2, 2, 0)));
        assert!(matches!(next, Err(NotOrdered::TooNew(_))));
        assert!(rules(inside, newer(MINE)).is_ok());
        let empty = rules(inside, PolicyPatch::none());
        assert_eq!(empty.err(), Some(NotOrdered::Empty));
    });
}
