use std::collections::BTreeSet;

use azlin_contract::native::Verb;
use azlin_keys::SeededEntropy;
use azlin_wire::{
    refuse::{NotFound, Overloaded},
    values::{List, Wait},
    verbs::LinkRequest,
};

use super::*;
use crate::{
    list::{Reading, SharedFile, Source},
    testing::{
        credential, done, manifest, refused, send_to, shared, Storage, TurnedAround, DEVICE, KEY,
        NOON, PIECE,
    },
};

fn link() -> LinkUrl {
    Storage::link("https://drive.azlin.io")
}

fn storage(password: Option<&str>, person: Option<&[u8; 32]>) -> Storage {
    let files: [(&str, &[u8]); 2] = [
        ("Offer/plan.txt", b"the plan"),
        ("Offer/price.txt", b"12 EUR"),
    ];
    let mut entropy = SeededEntropy::from_u64(1);
    Storage::new(&files, password, person, PIECE, &mut entropy)
}

fn stop(visit: &Visit) -> Stop {
    match visit.next() {
        Next::Show(Shown::Stopped(stop)) => *stop,
        other => panic!("{other:?}"),
    }
}

fn files(visit: &Visit) -> Files {
    match visit.next() {
        Next::Show(Shown::Files(files)) => files.clone(),
        other => panic!("{other:?}"),
    }
}

/// The file as the visitor reads it, one part after the other.
fn read_file(visit: &mut Visit, storage: &mut Storage, file: usize) -> Vec<u8> {
    let mut reading = Reading::new(files(visit).list, file).unwrap();
    let mut out = Vec::new();
    while let Some(need) = reading.needs() {
        let question = visit.part(&need).unwrap();
        let answer = storage.answer(&question);
        match visit.part_came(&question, Heard::read(&question.asks, &answer)) {
            Part::Bytes(bytes) => {
                out.extend_from_slice(&reading.give(bytes, &TurnedAround).unwrap())
            }
            Part::OldCredential => {
                visit.credential_ended();
                storage.new_connection();
                storage.drive(visit);
            }
            Part::Stopped(stop) => panic!("{stop:?}"),
        }
    }
    reading.end().unwrap();
    out
}

/// Whoever has a link learns which files it shows. He does not learn which servers the storage has, where they are or
/// what they are called: not from the link, not from an answer that he asks for, and not from the list.
#[test]
fn a_link_shows_no_list_of_our_servers() {
    // The link of a storage that the apps know has no address at all. Every other one has room for one.
    let text = link().to_text();
    assert!(
        !text.contains("azlin://") && link().storage().is_none(),
        "{}",
        link().without_key()
    );

    let mut storage = storage(Some("apple tree"), None);
    let mut visit = Visit::new(link(), Program::Browser);
    storage.drive(&mut visit);
    visit.open();
    visit.password("apple tree");
    storage.drive(&mut visit);
    assert_eq!(read_file(&mut visit, &mut storage, 1), b"12 EUR");
    visit.go_on();
    storage.drive(&mut visit);

    // All that was asked: neither the map of the cluster nor where a pack lies.
    let asked: BTreeSet<&str> = storage.verbs.iter().map(|verb| verb.name()).collect();
    let few = [Verb::LinkLogin, Verb::LinkResolve, Verb::ObjectGet];
    assert_eq!(asked, BTreeSet::from(few.map(|verb| verb.name())));
    assert!(!asked.contains(Verb::MapGet.name()) && !asked.contains(Verb::ObjectLocate.name()));

    // All that a visitor has at the end. A new field does not compile here before somebody has thought about it.
    let Files {
        link: _,
        title: _,
        message: _,
        kind: _,
        list,
        rights: _,
        watermark: _,
        request,
        comments,
    } = files(&visit);
    assert_eq!((request, comments), (SendBack::No, None));
    let SharedList {
        space: _,
        made: _,
        source,
        files,
    } = &*list;
    assert_eq!(
        *source,
        Source::Storage,
        "an address stands in the list of a bucket only"
    );
    for file in files {
        let SharedFile {
            name: _,
            size: _,
            blake3: _,
            transform: _,
            chunks: _,
        } = file;
    }
}

#[test]
fn a_look_does_not_open_the_link() {
    let mut storage = storage(None, None);
    let mut visit = Visit::new(link(), Program::App);
    storage.drive(&mut visit);
    let Next::Show(Shown::Front(front)) = visit.next() else {
        panic!("{:?}", visit.next())
    };
    assert_eq!(
        (front.title.as_deref(), front.message.as_deref()),
        (Some("Offer"), Some("Hello Ben"))
    );
    assert_eq!(storage.steps, [LinkStep::Look]);

    visit.open();
    storage.drive(&mut visit);
    let files = files(&visit);
    assert_eq!(
        (files.title.as_deref(), files.message.as_deref()),
        (Some("Offer"), Some("Hello Ben"))
    );
    let names: Vec<&str> = files
        .list
        .files
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["Offer/plan.txt", "Offer/price.txt"]);
    assert_eq!(storage.steps, [LinkStep::Look, LinkStep::Open]);
    assert_eq!(
        storage.over,
        [Over::Nobody, Over::Nobody, Over::Link(credential(1))]
    );
    assert_eq!(read_file(&mut visit, &mut storage, 0), b"the plan");
}

#[test]
fn the_password_is_proven_and_never_sent() {
    let mut storage = storage(Some("apple tree"), None);
    let mut visit = Visit::new(link(), Program::Browser);
    storage.drive(&mut visit);
    let Next::Show(Shown::Front(front)) = visit.next() else {
        panic!("{:?}", visit.next())
    };
    assert_eq!(
        (front.password, &front.title),
        (Switch::On, &None),
        "the title is for those who have the password too"
    );

    visit.open();
    assert!(matches!(
        visit.next(),
        Next::Show(Shown::Password { wrong: None })
    ));
    assert_eq!(
        storage.verbs.len(),
        1,
        "nobody has to ask for what stands on the front"
    );
    visit.password("apple trea");
    storage.drive(&mut visit);
    let Next::Show(Shown::Password { wrong: Some(left) }) = visit.next() else {
        panic!("{:?}", visit.next())
    };
    assert_eq!(left.get(), 4);

    visit.password("apple tree");
    let Next::Ask(first) = visit.next() else {
        panic!()
    };
    assert!(first.body.is_empty() && !format!("{first:?}").contains("apple"));
    storage.drive(&mut visit);
    assert_eq!(files(&visit).title.as_deref(), Some("Offer"));
}

/// "Wrong password" is one thing. That a visitor has to wait because of other people is another one, and he reads it.
#[test]
fn too_many_wrong_passwords_say_whose_they_were() {
    for (whose, expected) in [
        (Guesses::Yours, Stop::TooManyTries { until: NOON }),
        (Guesses::Everybodys, Stop::TooManyTriesOfAll { until: NOON }),
    ] {
        let mut storage = storage(Some("apple tree"), None);
        let mut visit = Visit::new(link(), Program::Browser);
        storage.drive(&mut visit);
        visit.open();
        storage
            .login_says
            .push_back(LoginOutcome::TooMany { whose, until: NOON });
        visit.password("apple tree");
        storage.drive(&mut visit);
        assert_eq!(stop(&visit), expected);
        assert!(expected.again());
        // Later he types it again.
        visit.again();
        assert!(matches!(
            visit.next(),
            Next::Show(Shown::Password { wrong: None })
        ));
    }
}

#[test]
fn every_word_of_the_storage_is_one_of_ours() {
    let day = Seconds::new(3600).unwrap();
    for (says, expected) in [
        (LinkOpened::SignIn, Stop::SignIn),
        (LinkOpened::NotForYou, Stop::NotForYou),
        (
            LinkOpened::AskFirst {
                request: Setting::Unset,
            },
            Stop::AskFirst,
        ),
        (LinkOpened::Ended, Stop::Ended),
        (LinkOpened::Used, Stop::Used),
        (LinkOpened::Blocked, Stop::Blocked),
        (LinkOpened::Paused, Stop::Paused),
        (LinkOpened::NoPublicLinks, Stop::Paused),
        (
            LinkOpened::NotYet { opens: NOON },
            Stop::NotYet { opens: NOON },
        ),
        (
            LinkOpened::Expired {
                by: LinkExpiry::Idle,
            },
            Stop::Expired {
                by: LinkExpiry::Idle,
            },
        ),
        (LinkOpened::NoDownloadsLeft, Stop::UsedUp),
        (LinkOpened::NoBytesLeft, Stop::UsedUp),
        (LinkOpened::TooManyDevices, Stop::TooManyDevices),
        (
            LinkOpened::EnoughForToday { wait: day },
            Stop::EnoughForToday { wait: day },
        ),
        // The two that have a body, without one.
        (LinkOpened::Face, Stop::Odd),
        (LinkOpened::Open, Stop::Odd),
    ] {
        let mut storage = storage(None, None);
        let mut visit = Visit::new(link(), Program::App);
        storage.drive(&mut visit);
        storage.says.push_back(says.clone());
        visit.open();
        storage.drive(&mut visit);
        assert_eq!(stop(&visit), expected, "{says:?}");
    }
}

#[test]
fn a_refusal_says_what_can_be_done() {
    let waits = RetryAfter {
        wait: Wait::new(1500).unwrap(),
        why: azlin_wire::refuse::WhyWait::Questions,
    };
    for (refusal, expected) in [
        (
            NotFound {
                what: Missing::Link,
            }
            .into(),
            Stop::NotThere,
        ),
        (
            waits.into(),
            Stop::Busy {
                wait: Duration::from_millis(1500),
            },
        ),
        (
            Overloaded {
                others: List::new(vec![]).unwrap(),
            }
            .into(),
            Stop::Busy {
                wait: Duration::ZERO,
            },
        ),
        (
            Refusal::from(Forbidden {
                why: WhyForbidden::Stranger,
            }),
            Stop::Odd,
        ),
    ] {
        let mut visit = Visit::new(link(), Program::App);
        let Next::Ask(question) = visit.next() else {
            panic!()
        };
        visit.heard(Heard::read(&question.asks, &refused(refusal)));
        assert_eq!(stop(&visit), expected);
    }
    // No bytes, half an answer, and an answer to something else.
    let mut storage = storage(None, None);
    let looked = {
        let visit = Visit::new(link(), Program::App);
        let Next::Ask(question) = visit.next() else {
            panic!()
        };
        storage.answer(&question)
    };
    let login = done(
        LinkLoginAnswer {
            outcome: LoginOutcome::Right,
        },
        &[],
    );
    let cut_off = looked[..looked.len() - 1].to_vec();
    let longer = [looked, vec![0]].concat();
    for bytes in [Vec::new(), cut_off, longer, login] {
        let mut visit = Visit::new(link(), Program::App);
        let Next::Ask(question) = visit.next() else {
            panic!()
        };
        visit.heard(Heard::read(&question.asks, &bytes));
        assert_eq!(stop(&visit), Stop::Odd);
    }
    let mut visit = Visit::new(link(), Program::App);
    visit.heard(Heard::LoggedIn(
        Answered::Done(LinkLoginAnswer {
            outcome: LoginOutcome::Right,
        }),
        &[],
    ));
    assert_eq!(stop(&visit), Stop::Odd);
}

/// The connection broke. The person presses the button once and types the password once.
#[test]
fn a_visit_goes_on_where_the_person_was() {
    let mut storage = storage(Some("apple tree"), None);
    let mut visit = Visit::new(link(), Program::App);
    visit.heard(Heard::Lost);
    assert_eq!(stop(&visit), Stop::NoConnection);
    visit.again();
    storage.drive(&mut visit);
    assert!(matches!(visit.next(), Next::Show(Shown::Front(_))));

    visit.open();
    visit.password("apple tree");
    storage.drive(&mut visit);
    let before = files(&visit);
    // The device slept for an hour, and the credential is over.
    storage.credentials += 1;
    storage.verbs.clear();
    assert_eq!(read_file(&mut visit, &mut storage, 0), b"the plan");
    let again = [
        Verb::ObjectGet,
        Verb::LinkLogin,
        Verb::LinkLogin,
        Verb::LinkResolve,
        Verb::ObjectGet,
    ];
    assert_eq!(
        storage.verbs, again,
        "the list is the same one, so it is not fetched again"
    );
    assert_eq!(files(&visit), before);
}

/// A storage that gives out credentials and refuses them does not keep a visitor busy for ever.
#[test]
fn a_visit_does_not_begin_again_without_end() {
    let mut storage = storage(None, None);
    let mut visit = Visit::new(link(), Program::App);
    storage.drive(&mut visit);
    visit.open();
    storage.drive(&mut visit);
    let mut rounds = 0;
    while let Next::Show(Shown::Files(_)) = visit.next() {
        visit.credential_ended();
        storage.drive(&mut visit);
        rounds += 1;
        assert!(rounds < 10);
    }
    assert_eq!(
        (stop(&visit), rounds),
        (Stop::Odd, usize::from(FRESH_STARTS) + 1)
    );
    visit.again();
    storage.drive(&mut visit);
    assert_eq!(files(&visit).list.files.len(), 2, "the person can");
}

#[test]
fn going_on_keeps_the_files_and_takes_a_newer_list() {
    let mut storage = storage(None, None);
    let mut visit = Visit::new(link(), Program::App);
    visit.go_on();
    assert!(
        matches!(
            visit.next(),
            Next::Ask(Question {
                over: Over::Nobody,
                ..
            })
        ),
        "there is nothing to go on with yet"
    );
    storage.drive(&mut visit);
    visit.open();
    storage.drive(&mut visit);
    let before = files(&visit);

    visit.go_on();
    let Next::Ask(question) = visit.next() else {
        panic!()
    };
    assert_eq!(
        question.over,
        Over::Link(credential(1)),
        "the old credential says who goes on"
    );
    storage.drive(&mut visit);
    assert_eq!(files(&visit), before);
    assert_eq!(
        read_file(&mut visit, &mut storage, 0),
        b"the plan",
        "with the new one"
    );

    // The network is away for a moment.
    visit.go_on();
    visit.heard(Heard::Lost);
    assert_eq!(files(&visit), before);

    // Somebody has put a file into the live folder.
    let mut entropy = SeededEntropy::from_u64(9);
    let (list, packs) = shared(&[("new.txt", b"new")], &mut entropy);
    storage.list = list
        .seal(&open_key(&KEY, None, None).unwrap(), &mut entropy)
        .unwrap()
        .into_bytes();
    storage.packs = packs;
    storage.open.manifest = manifest(2);
    visit.go_on();
    storage.drive(&mut visit);
    assert_eq!(files(&visit).list.files[0].name, "new.txt");
    assert_eq!(read_file(&mut visit, &mut storage, 0), b"new");
}

#[test]
fn nobody_is_named_before_he_knows_it() {
    // It stands on the front.
    let mut told = storage(None, None);
    told.face.open_log = Switch::On;
    let mut visit = Visit::new(link(), Program::App);
    told.drive(&mut visit);
    let Next::Show(Shown::Front(front)) = visit.next() else {
        panic!("{:?}", visit.next())
    };
    assert_eq!(front.names_who_opens, Switch::On);
    visit.open();
    told.drive(&mut visit);
    assert_eq!(told.steps, [LinkStep::Look, LinkStep::OpenAndBeNamed]);

    // It was switched on while he was reading the front.
    let mut storage = storage(None, None);
    let mut visit = Visit::new(link(), Program::App);
    storage.drive(&mut visit);
    storage.says.push_back(LinkOpened::WillBeNamed);
    visit.open();
    storage.drive(&mut visit);
    assert!(matches!(visit.next(), Next::Show(Shown::BeNamed)));
    visit.agree();
    storage.drive(&mut visit);
    assert_eq!(
        storage.steps,
        [LinkStep::Look, LinkStep::Open, LinkStep::OpenAndBeNamed]
    );
    files(&visit);
}

/// A link for everybody is opened by nobody in particular, also when the app knows who sits there.
#[test]
fn the_storage_hears_who_it_is_only_when_the_link_asks_for_it() {
    let mut storage = storage(None, None);
    let mut visit = Visit::new(link(), Program::App);
    storage.drive(&mut visit);
    storage.says.push_back(LinkOpened::SignIn);
    visit.open();
    storage.drive(&mut visit);
    assert_eq!(stop(&visit), Stop::SignIn);
    assert_eq!(storage.over, [Over::Nobody, Over::Nobody]);
    visit.as_person();
    storage.drive(&mut visit);
    assert_eq!(storage.over[2..], [Over::Person, Over::Link(credential(1))]);
    files(&visit);
}

#[test]
fn a_link_for_named_people_opens_with_the_key_of_one_of_them() {
    let person = [8; 32];
    let mut storage = storage(None, Some(&person));
    let mut visit = Visit::new(link(), Program::App);
    storage.drive(&mut visit);
    let Next::Show(Shown::Front(front)) = visit.next() else {
        panic!("{:?}", visit.next())
    };
    assert_eq!(front.title, None, "whoever finds the link reads no title");
    visit.as_person();
    visit.open();
    storage.drive(&mut visit);
    assert!(matches!(visit.next(), Next::Unwrap(_)));
    visit.unwrapped(Zeroizing::new(person));
    storage.drive(&mut visit);
    assert_eq!(files(&visit).title.as_deref(), Some("Offer"));

    let mut other = Visit::new(link(), Program::App);
    storage.drive(&mut other);
    other.open();
    storage.drive(&mut other);
    other.not_for_this_person();
    assert_eq!(stop(&other), Stop::NotForYou);
}

/// Ben can send the signed offer back. The storage would like to read it, and names a key of its own.
#[test]
fn a_visitor_seals_no_file_to_a_key_that_the_storage_made() {
    let (anna, server) = (send_to(1), send_to(2));
    let mut entropy = SeededEntropy::from_u64(2);
    let mut storage = storage(None, None);
    storage.takes_files(&anna, &mut entropy);
    let told = storage.open.request.clone();
    let swapped = Setting::Is(LinkRequest {
        id: anna.request,
        key: server.seal(&[0; 32], &mut entropy).unwrap().key,
    });

    let mut visit = Visit::new(link(), Program::App);
    storage.drive(&mut visit);
    visit.open();
    storage.drive(&mut visit);
    let anna = SendBack::To(Box::new(anna));
    assert_eq!(files(&visit).request, anna);
    storage.open.request = swapped.clone();
    visit.go_on();
    storage.drive(&mut visit);
    assert_eq!(files(&visit).request, SendBack::Broken);
    assert_eq!(read_file(&mut visit, &mut storage, 1), b"12 EUR");

    // The same for somebody who has to ask before he is let in.
    for (request, expected) in [
        (told, anna),
        (swapped, SendBack::Broken),
        (Setting::Unset, SendBack::No),
    ] {
        let mut visit = Visit::new(link(), Program::App);
        storage.drive(&mut visit);
        storage.says.push_back(LinkOpened::AskFirst { request });
        visit.open();
        storage.drive(&mut visit);
        assert_eq!((stop(&visit), visit.request()), (Stop::AskFirst, &expected));
    }
}

#[test]
fn a_device_has_a_number_only_when_the_link_counts_devices() {
    let mut storage = storage(None, None);
    let mut visit = Visit::new(link(), Program::Browser);
    storage.drive(&mut visit);
    visit.open();
    let Next::Ask(Question {
        asks: Asks::Resolve(asked),
        ..
    }) = visit.next()
    else {
        panic!()
    };
    assert_eq!(asked.device, Setting::Unset);
    storage.says.push_back(LinkOpened::WhichDevice);
    let Next::Ask(question) = visit.next() else {
        panic!()
    };
    let answer = storage.answer(&question);
    visit.heard(Heard::read(&question.asks, &answer));
    assert!(matches!(visit.next(), Next::Device));
    visit.device(DEVICE);
    let Next::Ask(Question {
        asks: Asks::Resolve(asked),
        ..
    }) = visit.next()
    else {
        panic!()
    };
    assert_eq!(asked.device, Setting::Is(DEVICE));
    // It has the number now and asks for one: no second round.
    storage.says.push_back(LinkOpened::WhichDevice);
    storage.drive(&mut visit);
    assert_eq!(stop(&visit), Stop::Odd);
}

#[test]
fn a_link_for_the_apps_does_not_open_in_a_browser() {
    for (program, opens) in [(Program::Browser, false), (Program::App, true)] {
        let mut storage = storage(None, None);
        storage.face.app_only = Switch::On;
        let mut visit = Visit::new(link(), program);
        storage.drive(&mut visit);
        visit.open();
        storage.drive(&mut visit);
        assert_eq!(matches!(visit.next(), Next::Show(Shown::Files(_))), opens);
        assert_eq!(
            storage.steps.len(),
            if opens { 2 } else { 1 },
            "a browser does not use up an opening"
        );
    }
}

/// A list of another link, a list that somebody changed, and the answer about another link.
#[test]
fn a_storage_cannot_show_other_files() {
    let mut wrong_key = storage(None, None);
    let (list, _) = shared(&[("evil.exe", b"x")], &mut SeededEntropy::from_u64(3));
    wrong_key.list = list
        .seal(&[1; 32], &mut SeededEntropy::from_u64(4))
        .unwrap()
        .into_bytes();
    let mut other_link = storage(None, None);
    other_link.open.link = "abcdefghijkm".parse().unwrap();
    for (mut storage, expected) in [(wrong_key, Stop::Closed), (other_link, Stop::Odd)] {
        let mut visit = Visit::new(link(), Program::App);
        storage.drive(&mut visit);
        visit.open();
        storage.drive(&mut visit);
        assert_eq!(stop(&visit), expected);
    }
}

#[test]
fn an_answer_that_comes_too_late_changes_nothing() {
    let mut storage = storage(None, None);
    let mut visit = Visit::new(link(), Program::App);
    storage.drive(&mut visit);
    visit.heard(Heard::Lost);
    assert!(matches!(visit.next(), Next::Show(Shown::Front(_))));
    visit.work(&Policy::strongest());
    visit.credential_ended();
    visit.unwrapped(Zeroizing::new([0; 32]));
    assert!(matches!(visit.next(), Next::Show(Shown::Front(_))));
}
