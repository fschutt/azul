//! The chain: what opens it, and everything that must not.

use super::*;
use crate::{
    list::{Form, Rollout},
    testkit::{
        bundle, file, list, release, release_key, root, statement, step, trust, trust_in, Keys,
        DAY, NOW,
    },
};

fn open(bundle: &Bundle) -> Result<Opened, Refusal> {
    bundle.open(&trust(), &Marks::default(), "stable", NOW)
}

fn why(bundle: &Bundle) -> Why {
    open(bundle).expect_err("a client took it").why
}

fn good() -> Bundle {
    bundle(&list(vec![release("azwriter", "0.3.0")]))
}

#[test]
fn a_good_file_opens_and_survives_its_wrapping() {
    let made = good();
    let opened = open(&made).unwrap();
    assert_eq!((opened.root.number, opened.key_number), (1, 1));
    assert_eq!(opened.list.releases[0].version, "0.3.0");
    let read = Bundle::from_bytes(&made.to_bytes()).unwrap();
    assert_eq!(read, made);
    assert_eq!(open(&read).unwrap(), opened);
}

/// Everything a source could do to the file, with the reason a client gives.
#[test]
fn a_hostile_file_is_refused_with_its_reason() {
    let stranger = Keys::new(50);
    let old_key = Keys::new(51);
    let one = || list(vec![release("azwriter", "0.3.0")]);
    let key_1 = || root().signed(statement(1, &root(), &release_key()).text());
    let with_list = |list: &List| bundle(list);
    let mut cases: Vec<(&str, Bundle, Why)> = Vec::new();

    // the list
    let mut b = good();
    b.list.text = b.list.text.replacen("0.3.0", "0.9.0", 1);
    cases.push(("another version under the old signature", b, Why::Unsigned));
    cases.push((
        "a list signed by a stranger",
        Bundle::new(vec![], key_1(), stranger.signed(one().text())),
        Why::Unsigned,
    ));
    cases.push((
        "a list signed by the root itself",
        Bundle::new(vec![], key_1(), root().signed(one().text())),
        Why::Unsigned,
    ));
    let mut b = good();
    b.list.signature = String::new();
    cases.push(("a list without a signature", b, Why::Unsigned));
    let mut b = good();
    b.list.signature.clone_from(&b.key.signature);
    cases.push(("the signature of the other text", b, Why::Unsigned));
    let mut b = good();
    b.list = release_key().signed(statement(1, &root(), &release_key()).text());
    cases.push(("a statement in the place of the list", b, Why::Unreadable));
    cases.push((
        "the list of the beta",
        with_list(&List {
            channel: "beta".into(),
            ..one()
        }),
        Why::WrongChannel,
    ));
    cases.push((
        "a list that ran out",
        with_list(&List {
            issued: NOW - 500 * DAY,
            until: NOW - 1,
            ..one()
        }),
        Why::RanOut,
    ));
    cases.push((
        "a list of next week",
        with_list(&List {
            issued: NOW + 7 * DAY,
            ..one()
        }),
        Why::Clock,
    ));
    let mut b = good();
    b.list = release_key().signed(
        one()
            .text()
            .replacen("azlin-app-list 1", "azlin-app-list 2", 1),
    );
    cases.push(("a list in a newer form", b, Why::Newer));
    let mut b = good();
    b.list = release_key().signed(one().text().replace('\n', "\r\n"));
    cases.push(("a signed list in another spelling", b, Why::Unreadable));

    // the release key
    let statement_by = |root_named: &Keys, key: &Keys, signer: &Keys| {
        signer.signed(statement(1, root_named, key).text())
    };
    cases.push((
        "a key that a stranger names",
        Bundle::new(
            vec![],
            statement_by(&stranger, &old_key, &stranger),
            old_key.signed(one().text()),
        ),
        Why::Unsigned,
    ));
    cases.push((
        "a stranger who writes our root into his text",
        Bundle::new(
            vec![],
            statement_by(&root(), &old_key, &stranger),
            old_key.signed(one().text()),
        ),
        Why::Unsigned,
    ));
    let mut b = good();
    b.key.signature = String::new();
    cases.push(("a key statement without a signature", b, Why::Unsigned));
    let late = KeyStatement {
        until: NOW - 1,
        ..statement(1, &root(), &release_key())
    };
    cases.push((
        "a key that ran out",
        Bundle::new(
            vec![],
            root().signed(late.text()),
            release_key().signed(one().text()),
        ),
        Why::RanOut,
    ));
    let early = KeyStatement {
        issued: NOW + 3 * DAY,
        ..statement(1, &root(), &release_key())
    };
    cases.push((
        "a key of the day after tomorrow",
        Bundle::new(
            vec![],
            root().signed(early.text()),
            release_key().signed(one().text()),
        ),
        Why::Clock,
    ));

    // the roots
    let next = Keys::new(2);
    let under_next = |steps: Vec<SignedRoot>| {
        Bundle::new(
            steps,
            next.signed(statement(1, &next, &release_key()).text()),
            release_key().signed(one().text()),
        )
    };
    cases.push((
        "a new root without the step to it",
        under_next(vec![]),
        Why::Unsigned,
    ));
    cases.push((
        "a step that starts at a stranger",
        under_next(vec![step(2, &stranger, &next)]),
        Why::Unsigned,
    ));
    cases.push((
        "a step that leaves one out",
        under_next(vec![step(3, &root(), &next)]),
        Why::Unsigned,
    ));
    let good_step = step(2, &root(), &next);
    cases.push((
        "a step the old root did not sign",
        under_next(vec![SignedRoot {
            before: next.sign(&good_step.text),
            ..good_step.clone()
        }]),
        Why::Unsigned,
    ));
    cases.push((
        "a step the new root did not sign",
        under_next(vec![SignedRoot {
            root: root().sign(&good_step.text),
            ..good_step.clone()
        }]),
        Why::Unsigned,
    ));
    cases.push((
        "the old root after the step away from it",
        Bundle::new(
            vec![good_step.clone()],
            key_1(),
            release_key().signed(one().text()),
        ),
        Why::Unsigned,
    ));
    let fork = step(2, &root(), &stranger);
    cases.push((
        "two steps from one root",
        under_next(vec![fork, good_step]),
        Why::Unsigned,
    ));

    assert!(cases.len() >= 20, "{} cases", cases.len());
    for (what, bundle, expected) in &cases {
        assert_eq!(why(bundle), *expected, "{what}");
        // and the same after the way through a file
        assert_eq!(
            why(&Bundle::from_bytes(&bundle.to_bytes()).unwrap()),
            *expected,
            "{what}, read from its bytes"
        );
    }
}

#[test]
fn what_is_no_list_of_updates_is_unreadable() {
    let read = |bytes: &[u8]| Bundle::from_bytes(bytes).unwrap_err().why;
    let good = String::from_utf8(good().to_bytes()).unwrap();
    for wrong in [
        "",
        "<html>captive portal</html>",
        "[]",
        "{}",
        r#"{"kind": "azlin-app-updates", "schema": 1}"#,
        r#"{"latest": {"version": "9.9"}}"#,
    ] {
        assert_eq!(read(wrong.as_bytes()), Why::Unreadable, "{wrong:?}");
    }
    assert_eq!(
        read(
            good.replacen("azlin-app-updates", "azlin-downloads", 1)
                .as_bytes()
        ),
        Why::Unreadable
    );
    assert_eq!(
        read(&good.as_bytes()[..good.len() / 2]),
        Why::Unreadable,
        "a file that was cut off"
    );
    assert_eq!(
        read(br#"{"kind": "azlin-app-updates", "schema": 2, "new": true}"#),
        Why::Newer
    );
    assert_eq!(read(&vec![b' '; FILE_MAX as usize + 1]), Why::Unreadable);
    let many = Bundle::new(
        vec![SignedRoot::default(); ROOTS_MAX + 1],
        Signed::default(),
        Signed::default(),
    );
    assert_eq!(read(&many.to_bytes()), Why::Unreadable);
}

#[test]
fn a_build_of_any_age_finds_its_way_from_root_to_root_to_the_third() {
    let (second, third) = (Keys::new(2), Keys::new(3));
    let steps = || vec![step(2, &root(), &second), step(3, &second, &third)];
    let text = list(vec![release("azwriter", "0.4.0")]).text();
    let made = Bundle::new(
        steps(),
        third.signed(statement(2, &third, &release_key()).text()),
        release_key().signed(text),
    );
    let pin = |number: u64, keys: &Keys| RootPin::of(number, &keys.public());
    for pins in [
        vec![pin(1, &root())],
        vec![pin(2, &second)],
        vec![pin(3, &third)],
        vec![pin(1, &root()), pin(2, &second)],
    ] {
        let opened = made
            .open(&trust_in(&pins), &Marks::default(), "stable", NOW)
            .unwrap();
        assert_eq!(opened.root, pin(3, &third), "from {pins:?}");
    }
    // a build that believes only a root the steps do not reach
    for pins in [
        vec![pin(4, &Keys::new(50))],
        vec![pin(1, &Keys::new(50))],
        vec![pin(2, &Keys::new(50))],
    ] {
        assert_eq!(
            made.open(&trust_in(&pins), &Marks::default(), "stable", NOW)
                .unwrap_err()
                .why,
            Why::Unsigned,
            "from {pins:?}"
        );
    }

    // The computer has seen root 3. What root 1 or 2 still signs does not count any more, also not with a key of a higher number.
    let seen = Marks::default().raised(
        &made
            .open(&trust(), &Marks::default(), "stable", NOW)
            .unwrap()
            .marks(),
    );
    assert_eq!(seen.root, Some(pin(3, &third)));
    let list = || release_key().signed(list(vec![release("azwriter", "9.0")]).text());
    let from_first = Bundle::new(
        vec![],
        root().signed(statement(9, &root(), &release_key()).text()),
        list(),
    );
    let from_second = Bundle::new(
        steps()[..1].to_vec(),
        second.signed(statement(9, &second, &release_key()).text()),
        list(),
    );
    for old in [&from_first, &from_second] {
        old.open(&trust(), &Marks::default(), "stable", NOW)
            .expect("good for a computer that has not seen the third root");
        assert_eq!(
            old.open(&trust(), &seen, "stable", NOW).unwrap_err().why,
            Why::RetiredKey
        );
    }
    // another root under the same number is a fork
    let forked = Keys::new(52);
    let fork = Bundle::new(
        vec![step(2, &root(), &second), step(3, &second, &forked)],
        forked.signed(statement(9, &forked, &release_key()).text()),
        list(),
    );
    assert_eq!(
        fork.open(&trust(), &seen, "stable", NOW).unwrap_err().why,
        Why::Unsigned
    );
}

#[test]
fn a_replaced_release_key_does_not_come_back() {
    let new_key = Keys::new(101);
    let text = list(vec![release("azwriter", "0.4.0")]).text();
    let second = Bundle::new(
        vec![],
        root().signed(statement(2, &root(), &new_key).text()),
        new_key.signed(text),
    );
    let seen = Marks::default().raised(&open(&second).unwrap().marks());
    assert_eq!(seen.key, 2);
    // The thief of the first key signs a newer version, with the statement that has not run out.
    let mut later = list(vec![release("azwriter", "0.9.0")]);
    later.issued = NOW;
    let stolen = bundle(&later);
    open(&stolen).expect("good for a computer that has not seen the second key");
    assert_eq!(
        stolen.open(&trust(), &seen, "stable", NOW).unwrap_err().why,
        Why::RetiredKey
    );
    // A build that came after the change does not take it either, without having seen anything.
    let floor = Trust::parse(&trust().pins()[0].to_string(), 2).unwrap();
    assert_eq!(
        stolen
            .open(&floor, &Marks::default(), "stable", NOW)
            .unwrap_err()
            .why,
        Why::RetiredKey
    );
}

#[test]
fn a_clock_that_was_set_back_revives_nothing_and_one_that_ran_ahead_blocks_nothing() {
    let short = KeyStatement {
        until: NOW - 10 * DAY,
        ..statement(1, &root(), &release_key())
    };
    let mut early = list(vec![release("azwriter", "0.3.0")]);
    early.issued = NOW - 20 * DAY;
    let ended = Bundle::new(
        vec![],
        root().signed(short.text()),
        release_key().signed(early.text()),
    );
    let set_back = NOW - 15 * DAY;
    ended
        .open(&trust(), &Marks::default(), "stable", set_back)
        .expect("then it counted");
    // The computer has seen a list of five days ago, so it is later than its clock says.
    let seen = Marks {
        issued: NOW - 5 * DAY,
        ..Marks::default()
    };
    assert_eq!(
        ended
            .open(&trust(), &seen, "stable", set_back)
            .unwrap_err()
            .why,
        Why::RanOut
    );

    // A clock that is a year ahead: the marks hold the date of the list, not the one of the clock.
    let opened = good()
        .open(&trust(), &Marks::default(), "stable", NOW + 360 * DAY)
        .unwrap();
    let marks = opened.marks();
    assert_eq!(marks.issued, opened.list.issued);
    good()
        .open(&trust(), &marks, "stable", NOW)
        .expect("the right time again");
    // Clocks far off are told as such.
    assert_eq!(
        good()
            .open(&trust(), &Marks::default(), "stable", 0)
            .unwrap_err()
            .why,
        Why::Clock
    );
    assert_eq!(
        good()
            .open(&trust(), &Marks::default(), "stable", u64::MAX)
            .unwrap_err()
            .why,
        Why::RanOut
    );
}

#[test]
fn nothing_older_than_what_this_computer_has_had_is_installed() {
    let made = bundle(&list(vec![
        release("azwriter", "0.3.0"),
        release("azsheets", "0.3.0"),
    ]));
    let ask = |app, version| Ask {
        app,
        version,
        channel: "stable",
    };
    let (taken, marks) = made
        .release(&trust(), &Marks::default(), &ask("azwriter", "0.3.0"), NOW)
        .unwrap();
    assert_eq!(
        (taken.version.as_str(), marks.version.as_str()),
        ("0.3.0", "0.3.0")
    );
    made.release(&trust(), &marks, &ask("azwriter", "0.3.0"), NOW)
        .expect("the same version again: a repair");
    let had = Marks {
        version: "0.3.1".into(),
        ..Marks::default()
    };
    assert_eq!(
        made.release(&trust(), &had, &ask("azwriter", "0.3.0"), NOW)
            .unwrap_err()
            .why,
        Why::Older
    );
    // A version that the list does not have, and an app that it does not have.
    assert_eq!(
        made.release(&trust(), &Marks::default(), &ask("azwriter", "0.4.0"), NOW)
            .unwrap_err()
            .why,
        Why::Unreadable
    );
    assert_eq!(
        made.release(&trust(), &Marks::default(), &ask("azmail", "0.3.0"), NOW)
            .unwrap_err()
            .why,
        Why::Unreadable
    );

    let opened = open(&made).unwrap();
    check_age(&opened, &Marks::default(), "azwriter").unwrap();
    let seen = |issued, version: &str| Marks {
        issued,
        version: version.into(),
        ..Marks::default()
    };
    check_age(&opened, &seen(NOW - DAY, "0.3.0"), "azwriter").unwrap();
    assert_eq!(
        check_age(&opened, &seen(NOW - DAY + 1, ""), "azwriter")
            .unwrap_err()
            .why,
        Why::Older,
        "a list from before the one that was seen"
    );
    assert_eq!(
        check_age(&opened, &seen(0, "0.3.1"), "azwriter")
            .unwrap_err()
            .why,
        Why::Older,
        "a list without the version that was installed"
    );
    check_age(&opened, &seen(0, "0.3.1"), "azmail")
        .expect("an app that is not in the list has nothing to go back to");
}

/// 0.3.1 was installed here and is taken back. Only the list that says so, and no older one, lets 0.3.0 be installed.
#[test]
fn a_version_that_was_taken_back_lets_the_one_before_it_in() {
    let listed = |issued: u64, rollout: Rollout| {
        let mut newest = release("azwriter", "0.3.1");
        newest.rollout = rollout;
        let mut made = list(vec![newest, release("azwriter", "0.3.0")]);
        made.issued = issued;
        bundle(&made)
    };
    let halted = || Rollout::Steps(vec![(1, NOW + 9_999 * DAY)]);
    let ask = |version| Ask {
        app: "azwriter",
        version,
        channel: "stable",
    };
    let marks = Marks {
        issued: NOW - DAY,
        version: "0.3.1".into(),
        ..Marks::default()
    };
    let install = |bundle: &Bundle, marks: &Marks, version| {
        bundle.release(&trust(), marks, &ask(version), NOW)
    };
    let (taken, after) = install(&listed(NOW - DAY, halted()), &marks, "0.3.0").unwrap();
    assert_eq!(taken.version, "0.3.0");
    let after = marks.clone().raised(&after);
    assert_eq!(after.version, "0.3.1", "the mark does not go down");

    let refused = |bundle: &Bundle, marks: &Marks| install(bundle, marks, "0.3.0").unwrap_err().why;
    assert_eq!(
        refused(&listed(NOW - DAY, Rollout::Everyone), &marks),
        Why::Older,
        "0.3.1 is good"
    );
    assert_eq!(
        refused(&listed(NOW - 2 * DAY, halted()), &marks),
        Why::Older,
        "a newer list was seen here"
    );
    let newer = Marks {
        version: "0.3.2".into(),
        ..marks
    };
    assert_eq!(
        refused(&listed(NOW - DAY, halted()), &newer),
        Why::Older,
        "0.3.2 was not taken back"
    );
}

#[test]
fn a_file_of_another_app_or_system_is_not_the_file_of_this_one() {
    let mut writer = release("azwriter", "0.3.0");
    writer.files = vec![
        file("linux-x86_64", Form::Program, b"writer", "AzWriter"),
        file(
            "windows-x86_64",
            Form::Program,
            b"writer.exe",
            "AzWriter.exe",
        ),
    ];
    let mut sheets = release("azsheets", "0.3.0");
    sheets.files = vec![file("linux-x86_64", Form::Program, b"sheets", "AzSheets")];
    let opened = open(&bundle(&list(vec![writer, sheets]))).unwrap();
    let hash = |app: &str, platform: &str| {
        opened
            .list
            .newest(app)
            .unwrap()
            .file_for(platform)
            .unwrap()
            .sha384
    };
    let hashes = [
        hash("azwriter", "linux-x86_64"),
        hash("azwriter", "windows-x86_64"),
        hash("azsheets", "linux-x86_64"),
    ];
    assert!(
        hashes[0] != hashes[1] && hashes[0] != hashes[2] && hashes[1] != hashes[2],
        "each file is known by its own hash"
    );
    assert!(opened
        .list
        .newest("azsheets")
        .unwrap()
        .file_for("windows-x86_64")
        .is_none());
}
