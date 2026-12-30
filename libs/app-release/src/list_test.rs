//! The list of a channel.

use super::*;
use crate::testkit::{file, list, release, DAY, NOW};

fn two_versions() -> List {
    let mut new = release("azwriter", "0.3.1");
    new.rollout = Rollout::four_days(NOW - DAY);
    new.files.push(file(
        "macos-aarch64",
        Form::Package,
        b"mac",
        "Azlin Docs.app/Contents/MacOS/AzWriter",
    ));
    list(vec![
        new,
        release("azwriter", "0.3.0"),
        release("azsheets", "0.3.0"),
    ])
}

#[test]
fn a_list_is_read_back_from_its_text() {
    let made = two_versions();
    let text = made.text();
    assert_eq!(List::parse(&text), Ok(made));
    assert!(
        text.contains("\nfile macos-aarch64 package AzWriter-macos-aarch64.tar.gz 3 "),
        "{text}"
    );
    assert!(text.ends_with(" AzWriter\n"));
    assert_eq!(
        List::parse(&list(Vec::new()).text())
            .unwrap()
            .releases
            .len(),
        0,
        "a channel without releases"
    );
}

#[test]
fn a_list_may_name_the_level_of_the_documents() {
    let mut made = two_versions();
    assert!(
        !made.text().contains("document-level"),
        "a list without one has the bytes of before"
    );
    made.document_level = 2;
    let text = made.text();
    assert!(text.contains("\ndocument-level 2\napp "), "{text}");
    assert_eq!(List::parse(&text), Ok(made));
    for wrong in ["0", "1", "02", "65536", "two", ""] {
        let text = text.replacen("document-level 2", &format!("document-level {wrong}"), 1);
        let refusal = List::parse(&text).unwrap_err();
        assert_eq!(refusal.why, Why::Unreadable, "{wrong:?}");
    }
}

#[test]
fn every_line_has_to_be_in_form_whatever_app_it_is_about() {
    let text = two_versions().text();
    let digits = text::hex(&two_versions().releases[0].files[1].sha384);
    let wrong: Vec<(&str, String)> = vec![
        (
            "no version",
            text.replacen("app azsheets 0.3.0", "app azsheets", 1),
        ),
        (
            "a version that climbs",
            text.replacen("app azsheets 0.3.0", "app azsheets 0.3.0/../../x", 1),
        ),
        (
            "an app that climbs",
            text.replacen("app azsheets", "app ../azsheets", 1),
        ),
        (
            "an app in capitals",
            text.replacen("app azsheets", "app AzSheets", 1),
        ),
        (
            "one version twice",
            text.replacen("app azwriter 0.3.1", "app azwriter 0.3.0", 1),
        ),
        (
            "a folder that climbs",
            text.replacen("folder docs", "folder ../x", 1),
        ),
        (
            "a tag with a slash",
            text.replacen("tag 0.3.0", "tag 0.3.0/x", 1),
        ),
        ("no rollout", text.replacen("rollout everyone\n", "", 1)),
        (
            "a rollout that goes back",
            text.replacen("rollout everyone", "rollout 30@5 10@6", 1),
        ),
        (
            "a rollout back in time",
            text.replacen("rollout everyone", "rollout 10@6 30@5", 1),
        ),
        (
            "more than all",
            text.replacen("rollout everyone", "rollout 101@5", 1),
        ),
        (
            "a rollout of nobody",
            text.replacen("rollout everyone", "rollout 0@5", 1),
        ),
        (
            "no line safe-from",
            text.replacen("safe-from none\n", "", 1),
        ),
        (
            "a safe-from without a version",
            text.replacen("safe-from none", "safe-from yes", 1),
        ),
        (
            "a safe-from above the version",
            text.replacen("safe-from none", "safe-from 0.3.2", 1),
        ),
        (
            "a newer version that forgets the hole of an older one",
            text.replacen(
                "tag 0.3.0\nrollout everyone\nsafe-from none",
                "tag 0.3.0\nrollout everyone\nsafe-from 0.3.0",
                1,
            ),
        ),
        (
            "a note without a language",
            text.replacen("note en ", "note ", 1),
        ),
        (
            "a long note",
            text.replacen("note en Tables", &format!("note en {}", "x".repeat(301)), 1),
        ),
        (
            "two files of one system",
            text.replacen("macos-aarch64 package", "linux-x86_64 package", 1),
        ),
        (
            "a system in capitals",
            text.replacen("file linux-x86_64", "file Linux-x86_64", 1),
        ),
        (
            "a name with a slash",
            text.replacen(" AzWriter-macos-aarch64.tar.gz ", " a/b ", 1),
        ),
        (
            "a name that is hidden",
            text.replacen(" AzWriter-macos-aarch64.tar.gz ", " .bashrc ", 1),
        ),
        ("no size", text.replacen(".tar.gz 3 ", ".tar.gz 0 ", 1)),
        (
            "a size over the limit",
            text.replacen(".tar.gz 3 ", ".tar.gz 2147483649 ", 1),
        ),
        (
            "a hash that is too long",
            text.replacen(".tar.gz 3 ", ".tar.gz 3 ab", 1),
        ),
        ("a SHA-256", text.replacen(&digits, &digits[..64], 1)),
        ("another form", text.replacen(" package ", " archive ", 1)),
        (
            "a program outside",
            text.replacen("Azlin Docs.app/Contents", "../Contents", 1),
        ),
        (
            "an absolute program",
            text.replacen("Azlin Docs.app/Contents", "/Contents", 1),
        ),
        (
            "a bare program in a folder",
            text.replacen(" AzWriter\n", " bin/AzWriter\n", 1),
        ),
        (
            "a line nobody knows",
            text.replacen("rollout everyone", "rollout everyone\nmandatory yes", 1),
        ),
        (
            "a list that ended before",
            text.replacen(&format!("until {}", NOW + 399 * DAY), "until 5", 1),
        ),
        (
            "lines in another order",
            text.replacen("folder docs\ntag 0.3.1", "tag 0.3.1\nfolder docs", 1),
        ),
        (
            "no file",
            text.lines()
                .filter(|l| !l.starts_with("file "))
                .fold(String::new(), |t, l| t + l + "\n"),
        ),
    ];
    for (what, text) in wrong {
        assert_ne!(
            text,
            two_versions().text(),
            "{what}: the test changed nothing"
        );
        assert_eq!(
            List::parse(&text).unwrap_err().why,
            Why::Unreadable,
            "{what}"
        );
    }
}

#[test]
fn a_list_counts_for_its_channel_and_its_time() {
    let list = list(vec![release("azwriter", "0.3.0")]);
    list.counts("stable", NOW).unwrap();
    assert_eq!(list.counts("beta", NOW).unwrap_err().why, Why::WrongChannel);
    assert_eq!(
        list.counts("stable", list.until).unwrap_err().why,
        Why::RanOut
    );
    list.counts("stable", list.until - 1).unwrap();
    assert_eq!(
        list.counts("stable", 0).unwrap_err().why,
        Why::Clock,
        "a clock that starts in 1970"
    );
}

#[test]
fn the_rollout_opens_step_by_step_and_a_halted_one_stays() {
    let steps = Rollout::four_days(NOW);
    let open: Vec<u8> = (0..6).map(|day| steps.percent(NOW + day * DAY)).collect();
    assert_eq!(open, [0, 10, 30, 50, 100, 100]);
    let halted = Rollout::Halted;
    assert_eq!(halted.percent(NOW + 1000 * DAY), 0);
    assert_eq!(Rollout::Everyone.percent(0), 100);
    assert!(halted.is_halted());
    assert!(!steps.is_halted() && !Rollout::Everyone.is_halted());
}

#[test]
fn a_computer_gets_the_newest_version_it_may_have() {
    let list = two_versions();
    let offer = |installed: &str, audience, now| {
        list.offer("azwriter", installed, "linux-x86_64", audience, now)
            .unwrap()
            .map(|r| r.version.as_str())
    };
    // 0.3.1 is at 10 percent since a day after NOW - DAY
    assert_eq!(offer("0.2.0", Audience::Cohort(5), NOW), Some("0.3.1"));
    assert_eq!(
        offer("0.2.0", Audience::Cohort(10), NOW),
        Some("0.3.0"),
        "not yet, so the one before"
    );
    assert_eq!(offer("0.3.0", Audience::Cohort(10), NOW), None);
    assert_eq!(
        offer("0.3.0", Audience::Cohort(99), NOW + 3 * DAY),
        Some("0.3.1")
    );
    assert_eq!(offer("0.2.0", Audience::Told, NOW), Some("0.3.0"));
    assert_eq!(offer("0", Audience::All, NOW), Some("0.3.1"));
    assert_eq!(offer("0.3.1", Audience::All, NOW), None);
    assert_eq!(offer("9.0", Audience::All, NOW), None);
    // the mac has a file of 0.3.1 only
    let mac = |audience| {
        list.offer("azwriter", "0", "macos-aarch64", audience, NOW)
            .unwrap()
            .map(|r| r.version.as_str())
    };
    assert_eq!(mac(Audience::Cohort(50)), None);
    assert_eq!(mac(Audience::All), Some("0.3.1"));
    assert_eq!(
        list.offer("azwriter", "0", "windows-aarch64", Audience::All, NOW)
            .unwrap_err()
            .why,
        Why::NoBuild
    );
    assert_eq!(
        list.offer("azpaint", "0", "linux-x86_64", Audience::All, NOW),
        Ok(None),
        "an app that is not in the list"
    );
}

/// 0.3.1 closed a hole, 0.3.2 closes none. Who has 0.3.0 still has the hole, who has 0.3.1 has not.
#[test]
fn the_list_says_which_installed_versions_have_a_hole() {
    let mut fix = release("azwriter", "0.3.1");
    fix.safe_from = SafeFrom::Version("0.3.1".into());
    let mut next = release("azwriter", "0.3.2");
    next.safe_from = fix.safe_from.clone();
    next.rollout = Rollout::four_days(NOW);
    let made = list(vec![next, fix, release("azsheets", "0.3.0")]);
    assert!(made
        .text()
        .contains("\nrollout everyone\nsafe-from 0.3.1\nnote "));
    let read = List::parse(&made.text()).unwrap();
    assert_eq!(read, made);

    let holes = |app: &str, installed: &str| read.safe_from(app).has_hole(installed);
    assert!(holes("azwriter", "0.3.0"));
    assert!(
        holes("azwriter", "0.3.1-beta.1"),
        "a beta comes before its version"
    );
    assert!(!holes("azwriter", "0.3.1"));
    assert!(!holes("azwriter", "0.3.2"));
    assert!(!holes("azsheets", "0.1.0"), "no hole of AzSheets is known");
    assert!(!holes("azpaint", "0.1.0"), "an app that is not in the list");
    // Nobody waits for the fix, also where a package manager installs the app. 0.3.2 comes in its turn.
    for who in [Audience::Cohort(99), Audience::Told] {
        let offer = read
            .offer("azwriter", "0.3.0", "linux-x86_64", who, NOW)
            .unwrap();
        assert_eq!(offer.map(|r| r.version.as_str()), Some("0.3.1"), "{who:?}");
    }
}

/// A slip of the hand is no way to take a version back: that opens the way to an older one.
#[test]
fn only_the_word_halted_takes_a_version_back() {
    let mut stopped = release("azwriter", "0.3.1");
    stopped.rollout = Rollout::Halted;
    let made = list(vec![stopped, release("azwriter", "0.3.0")]);
    let text = made.text();
    assert!(text.contains("\nrollout halted\n"), "{text}");
    assert_eq!(List::parse(&text), Ok(made));

    for steps in ["90@5", "10@5 90@6"] {
        let short = text.replacen("rollout halted", &format!("rollout {steps}"), 1);
        let refusal = List::parse(&short).unwrap_err();
        assert_eq!(refusal.why, Why::Unreadable);
        assert!(refusal.detail.contains("below 100 percent"), "{refusal:?}");
        let whole = text.replacen("rollout halted", &format!("rollout {steps} 100@7"), 1);
        assert!(!List::parse(&whole).unwrap().is_halted("azwriter", "0.3.1"));
    }
}

/// 0.3.1 is taken back. Nobody gets it any more, also not by a first install or as a tester, and whoever has it is told.
#[test]
fn a_halted_version_is_offered_to_nobody_and_its_owners_can_go_back() {
    let halted = |version: &str, safe: &str| {
        let mut r = release("azwriter", version);
        r.rollout = Rollout::Halted;
        r.safe_from = SafeFrom::parse(safe).unwrap();
        r
    };
    let made = list(vec![
        halted("0.3.1", "0.2.5"),
        release("azwriter", "0.3.0"),
        release("azwriter", "0.2.4"),
        release("azsheets", "0.3.0"),
    ]);
    let linux = "linux-x86_64";
    for who in [Audience::Cohort(0), Audience::Told, Audience::All] {
        let offer = |installed: &str| {
            let found = made.offer("azwriter", installed, linux, who, NOW);
            found.unwrap().map(|r| r.version.as_str())
        };
        assert_eq!(offer("0"), Some("0.3.0"), "{who:?}");
        assert_eq!(offer("0.3.0"), None, "{who:?}");
        assert_eq!(offer("0.3.1"), None, "{who:?}");
    }
    let old = made.of("azwriter").find(|r| r.version == "0.3.0").unwrap();
    assert_eq!(
        made.recalled("azwriter", "0.3.1", linux),
        Recall::GoBack(old)
    );
    assert_eq!(made.recalled("azwriter", "0.3.0", linux), Recall::No);
    assert_eq!(made.recalled("azsheets", "0.3.0", linux), Recall::No);
    assert_eq!(made.recalled("azpaint", "0.3.1", linux), Recall::No);
    assert_eq!(
        made.recalled("azwriter", "0.3.1", "windows-x86_64"),
        Recall::Wait,
        "no older file for this system"
    );

    // The older one has a known hole: the person is told, and nobody recommends the hole.
    for safe in ["0.3.1", "not-yet"] {
        let made = list(vec![halted("0.3.1", safe), release("azwriter", "0.3.0")]);
        assert_eq!(
            made.recalled("azwriter", "0.3.1", linux),
            Recall::Wait,
            "{safe}"
        );
    }
}

#[test]
fn the_notes_come_in_the_language_or_in_english() {
    let release = release("azwriter", "0.3.0");
    assert_eq!(
        release.notes_in("de"),
        "Tabellen behalten ihre Spaltenbreiten."
    );
    assert_eq!(release.notes_in("fr"), "Tables keep their column widths.");
}
