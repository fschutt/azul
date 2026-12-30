use azlin_orders::{OsRng, Unsure};
use azlin_root::mail::{
    ways::{EndedWays, Id, Mailboxes, Registered},
    DriveCopy, Mark, WaysIn,
};

use super::*;
use crate::server_orders::server_orders_test::{own, with, Answer};

fn mail(done: Done) -> Answer {
    Ended::Done(azlin_root::Done::Mail(done))
}

fn id(text: &str) -> Id {
    text.to_string().try_into().unwrap()
}

fn app_password(number: &str) -> Way {
    Way::AppPassword { mailbox: id("a"), id: id(number) }
}

fn mailbox(address: &str, ways: Read<Vec<Found>>) -> Mailbox {
    Mailbox { address: address.into(), lock: Lock::None, ways, sends: Read::Known(Vec::new()) }
}

fn page(list: Vec<Mailbox>, next: Next) -> Answer {
    mail(Done::Mailboxes(Mailboxes { list, next }))
}

fn server(contact: &str) -> WholeServer {
    let program = Registered { id: id("c1"), name: "Web mail".into(), contacts: vec![contact.into()], made: Read::NotKnown };
    let hook = Sender { name: "h1".into(), to: vec!["hook.example".into()] };
    let relay = Sender { name: "by-hand".into(), to: vec!["mail.elsewhere.example".into()] };
    let copies = ["https://storage.example.org/copies", "key 0123"].map(|to| Sender { name: "d-1".into(), to: vec![to.into()] });
    let mut sends: BTreeMap<Kind, Read<Vec<Sender>>> = Kind::ALL.into_iter().map(|kind| (kind, Read::Known(Vec::new()))).collect();
    sends.extend([(Kind::Hook, Read::Known(vec![hook])), (Kind::Milter, Read::NotKnown), (Kind::Relay, Read::Known(vec![relay])), (Kind::Copy, Read::Known(copies.into()))]);
    WholeServer { registered: Read::Known(vec![program]), sends }
}

fn locked(programs: Read<usize>) -> Locked {
    let ways_in = Read::Known(WaysIn { app_passwords: 0, api_keys: 0, passkeys: 0, kept: 0 });
    Locked { mark: Mark::made(&[1; 8]), ways_in, programs, notices: Read::Known(0), sends: Read::Known(0), copy: DriveCopy::NoCopy }
}

fn ended(still: Read<BTreeSet<Way>>) -> Answer {
    mail(Done::EndedWays(EndedWays { still }))
}

fn look(answers: Vec<Answer>) -> Result<Seen, Off> {
    with(answers.into_iter().map(own).collect(), |owned, known| owned.look_at_mail(known, &mut OsRng))
}

fn take(address: &str, items: &[Ref], whole: bool, answers: Vec<Answer>) -> Taken {
    with(answers.into_iter().map(own).collect(), |owned, known| owned.take_from_mail(known, Some(address), items, whole, &mut OsRng))
}

fn ids(items: &[Ref]) -> Vec<&str> {
    items.iter().map(|item| item.id.as_str()).collect()
}

#[test]
fn a_look_goes_through_all_pages() {
    let found = Found { way: app_password("1"), name: "phone".into(), made: Read::Known("1970-01-01T00:01:00Z".into()) };
    let mut anna = mailbox("anna@example.org", Read::Known(vec![found]));
    anna.lock = Lock::With(Mark::made(&[1; 8]));
    anna.sends = Read::Known(vec![Sends::Rule { to: vec!["eve@elsewhere.example".into()] }, Sends::Script { name: "mine".into() }]);
    let ben = mailbox("ben@example.org", Read::Known(Vec::new()));
    let seen = look(vec![page(vec![anna], Next::At(1)), page(vec![ben.clone()], Next::End), mail(Done::WholeServer(server("anna@example.org")))]).unwrap();
    assert!(!seen.cut);
    let entries: Vec<_> = seen.entries.iter().map(|entry| (entry.item.kind, entry.item.id.as_str(), entry.item.label.as_str(), entry.made_at)).collect();
    assert_eq!(
        entries,
        [
            (RefKind::Mailbox, "anna@example.org", "azlin-locked-0101010101010101", None),
            (RefKind::AppPassword, "a/1", "phone (anna@example.org)", Some(60)),
            (RefKind::Mailbox, "ben@example.org", "", None),
            (RefKind::MailApp, "c1", "Web mail", None),
        ]
    );
    let outside = [
        "MtaRoute by-hand \u{2192} mail.elsewhere.example",
        "azdrive d-1 \u{2192} https://storage.example.org/copies",
        "azdrive d-1 \u{2192} key 0123",
        "MtaHook h1 \u{2192} hook.example",
        "MtaMilter?",
        "anna@example.org \u{2192} eve@elsewhere.example",
        "anna@example.org: Sieve mine",
    ];
    assert_eq!(seen.outside, outside);
    // an older server says nothing about the copies in the drive, and that does not look like a server without them
    let mut old = server("anna@example.org");
    old.sends.remove(&Kind::Copy);
    let seen = look(vec![page(vec![ben.clone()], Next::End), mail(Done::WholeServer(old))]).unwrap();
    assert_eq!(seen.outside[1], "azdrive?");
    // a long name does not hide where the mail goes, and neither do many rules
    let mut long = server("anna@example.org");
    long.sends.insert(Kind::Relay, Read::Known(vec![Sender { name: "mail ".repeat(50).as_str().into(), to: vec!["mail.elsewhere.example".into()] }]));
    let mut many = ben.clone();
    many.sends = Read::Known(vec![Sends::Script { name: "mine".into() }; 200]);
    let seen = look(vec![page(vec![many], Next::End), mail(Done::WholeServer(long))]).unwrap();
    assert!(seen.outside[0].ends_with("\u{2192} mail.elsewhere.example"), "{:?}", seen.outside[0]);
    // a mailbox that could not be read proves nothing about anybody
    let unread = mailbox("anna@example.org", Read::NotKnown);
    assert!(look(vec![page(vec![unread], Next::End), mail(Done::WholeServer(server("")))]).unwrap().cut);
    // a server that leads in a circle
    for next in [0, 1, 7] {
        let ways = vec![page(vec![ben.clone()], Next::At(1)), page(vec![ben.clone()], Next::At(next))];
        assert_eq!(look(ways).unwrap_err().why.key, "azworkspace-orders-no-answer", "{next}");
    }
}

#[test]
fn a_person_who_leaves_has_no_way_in_any_more() {
    let items = [
        Ref::new(RefKind::Mailbox, "Team@example.org", ""),
        Ref::new(RefKind::AppPassword, "a/1", "phone"),
        Ref::new(RefKind::AppPassword, "a/2", "tablet"),
        Ref::new(RefKind::MailGrant, "no id", "odd"),
    ];
    let answers = vec![
        mail(Done::Locked(locked(Read::Known(1)))),
        mail(Done::Locked(locked(Read::NotKnown))),
        mail(Done::WholeServer(server("ANNA@example.org"))),
        ended(Read::Known(BTreeSet::from([app_password("2"), Way::Program { mailbox: id("b"), id: id("g") }]))),
    ];
    let taken = take("anna@example.org", &items, true, answers);
    assert_eq!(ids(&taken.gone), ["Team@example.org", "a/1", "c1"]);
    // a program of Anna may still be signed in, the tablet did not end, one has no id, and a sign-in is left of the registered program
    assert_eq!(ids(&taken.left), ["anna@example.org", "no id", "a/2", "b/g"]);
    let mark = "azlin-locked-0101010101010101".to_string();
    assert_eq!(taken.marks, [("team@example.org".to_string(), mark.clone()), ("anna@example.org".to_string(), mark)]);
}

/// Each order fails once. What it was for stays with the reason, and the others are closed in the same round.
#[test]
fn a_way_in_that_cannot_be_closed_does_not_keep_the_others_open() {
    let items = [Ref::new(RefKind::Mailbox, "team@example.org", ""), Ref::new(RefKind::AppPassword, "a/1", "phone")];
    let all = || {
        let locked = || mail(Done::Locked(locked(Read::Known(0))));
        vec![locked(), locked(), mail(Done::WholeServer(server("anna@example.org"))), ended(Read::Known(BTreeSet::new()))]
    };
    for (silent, gone, stays) in [
        (0, &["anna@example.org", "a/1", "c1"][..], &["team@example.org"][..]),
        (1, &["team@example.org", "a/1", "c1"][..], &["anna@example.org"][..]),
        // nobody knows whether one of the registered programs is Anna's
        (2, &["team@example.org", "anna@example.org", "a/1"][..], &[][..]),
        (3, &["team@example.org", "anna@example.org"][..], &["a/1", "c1"][..]),
    ] {
        let answers = all().into_iter().enumerate().map(|(at, answer)| if at == silent { Ended::NotKnown(Unsure::NoAnswer) } else { answer }).collect();
        let taken = take("anna@example.org", &items, true, answers);
        assert_eq!((ids(&taken.gone), taken.left.len(), taken.stuck.len()), (gone.to_vec(), 0, 1), "{silent}");
        assert_eq!((ids(&taken.stuck[0].items), taken.stuck[0].off.again), (stays.to_vec(), true), "{silent}");
    }
}

#[test]
fn a_mailbox_that_is_not_there_is_gone() {
    let gone = |no| Ended::No(azlin_root::No::Mail(no));
    let items = [Ref::new(RefKind::Mailbox, "anna@example.org", "")];
    let taken = take("anna@example.org", &items, false, vec![gone(No::NoMailbox)]);
    assert_eq!((ids(&taken.gone), taken.left.len()), (vec!["anna@example.org"], 0));
    // the mail of the person is at another provider
    let nobody = || mail(Done::WholeServer(server("somebody@example.org")));
    assert_eq!(take("anna@gmail.example", &[], true, vec![gone(No::NoDomain), nobody()]), Taken::default());
    let list = |address| page(vec![mailbox(address, Read::Known(Vec::new()))], Next::End);
    assert_eq!(take("o'brien@gmail.example", &[], true, vec![list("anna@example.org"), nobody()]), Taken::default());
    // a mailbox here that no order can name is not called gone
    let here = take("o'brien@example.org", &[], true, vec![list("o'brien@example.org"), nobody()]);
    assert_eq!((ids(&here.stuck[0].items), here.stuck[0].off.why.key.as_str()), (vec!["o'brien@example.org"], "azworkspace-mail-failed"));
}

#[test]
fn what_nobody_could_look_at_again_is_not_gone() {
    let items = [Ref::new(RefKind::AppPassword, "a/1", "phone")];
    for (answer, key) in [
        (ended(Read::NotKnown), "azworkspace-orders-no-answer"),
        (Ended::NotKnown(Unsure::NoAnswer), "azworkspace-orders-no-answer"),
        (Ended::No(azlin_root::No::Mail(No::NotUp)), "azworkspace-mail-admin-nobody"),
    ] {
        let taken = take("anna@example.org", &items, false, vec![answer]);
        let stuck = &taken.stuck[0];
        assert_eq!((taken.gone.len(), ids(&stuck.items), stuck.off.why.key.as_str(), stuck.off.again), (0, vec!["a/1"], key, true));
    }
    let mailbox = [Ref::new(RefKind::Mailbox, "anna@example.org", "")];
    assert_eq!(take("anna@example.org", &mailbox, false, vec![Ended::NotKnown(Unsure::NoAnswer)]).stuck[0].off.why.key, UNSURE);
}
