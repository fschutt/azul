//! The list of a release folder.

use azul_storage::testing::TempDir;

use super::*;
use crate::list::Audience;
use crate::testkit::{package, DAY, NOW};

fn plan(version: &str) -> Plan {
    let folder = |app: &str, folder: &str| (app.to_string(), folder.to_string());
    Plan {
        channel: "stable".into(),
        version: version.into(),
        tag: version.into(),
        issued: NOW,
        days: 400,
        rollout: Rollout::Everyone,
        safe_from: BTreeMap::new(),
        notes: BTreeMap::from([(
            "*".to_string(),
            vec![("en".to_string(), "Faster start.".to_string())],
        )]),
        folders: BTreeMap::from([folder("azwriter", "docs"), folder("azsheets", "sheets")]),
    }
}

fn asset(
    folder: &Path,
    name: &str,
    app: &str,
    column: &str,
    files: &[crate::testkit::Packed<'_>],
) -> Asset {
    std::fs::write(folder.join(name), package(files)).unwrap();
    Asset {
        name: name.into(),
        app: app.into(),
        column: column.into(),
    }
}

/// The files of AzWriter as scripts/demo_publish.py packs them.
fn writer(folder: &Path) -> Vec<Asset> {
    vec![
        asset(
            folder,
            "AzWriter-linux.tar.gz",
            "AzWriter",
            "linux",
            &[
                ("AzWriter-linux", 0o755, b"elf"),
                ("share/applications/io.azlin.docs.desktop", 0o644, b"d"),
            ],
        ),
        asset(
            folder,
            "AzWriter-macos.tar.gz",
            "AzWriter",
            "macos-arm64",
            &[
                (
                    "Azlin Docs.app/Contents/MacOS/liblocalai.dylib",
                    0o755,
                    b"l",
                ),
                ("Azlin Docs.app/Contents/MacOS/AzWriter", 0o755, b"mac"),
                ("unquarantine.sh", 0o755, b"#!"),
            ],
        ),
        asset(
            folder,
            "AzWriter-windows.exe.tar.gz",
            "AzWriter",
            "windows",
            &[("AzWriter-windows.exe", 0o755, b"MZ")],
        ),
    ]
}

#[test]
fn a_release_folder_becomes_a_list_that_a_client_reads() {
    let dir = TempDir::new("sign");
    let mut assets = writer(dir.path());
    assets.push(Asset {
        name: "AzWriter-android-arm64.apk".into(),
        app: "AzWriter".into(),
        column: "android-arm64".into(),
    });
    let list = list_of(dir.path(), &assets, &plan("0.3.0"), None).unwrap();
    assert_eq!(list.releases.len(), 1);
    let release = &list.releases[0];
    assert_eq!(
        (
            release.app.as_str(),
            release.folder.as_str(),
            release.tag.as_str()
        ),
        ("azwriter", "docs", "0.3.0")
    );
    let programs: Vec<(&str, &str)> = release
        .files
        .iter()
        .map(|f| (f.platform.as_str(), f.program.as_str()))
        .collect();
    assert_eq!(
        programs,
        [
            ("linux-x86_64", "AzWriter-linux"),
            ("macos-aarch64", "Azlin Docs.app/Contents/MacOS/AzWriter"),
            ("windows-x86_64", "AzWriter-windows.exe")
        ],
        "a phone gets its app from its store"
    );
    assert_eq!(release.notes_in("en"), "Faster start.");
    assert_eq!(list.until, NOW + 400 * DAY);
    let shown = preview(&list, None);
    assert!(
        shown.contains("azwriter")
            && shown.contains("(was new)")
            && shown.contains("ends 2028-02-19"),
        "{shown}"
    );
}

#[test]
fn a_file_that_a_client_would_refuse_is_not_signed() {
    let dir = TempDir::new("sign-bad");
    let check = |files: &[crate::testkit::Packed<'_>], app: &str| {
        let asset = asset(dir.path(), "a.tar.gz", app, "linux", files);
        list_of(dir.path(), &[asset], &plan("0.3.0"), None)
            .unwrap_err()
            .why
    };
    assert_eq!(
        check(&[("other", 0o755, b"x")], "AzWriter"),
        Why::BadPackage,
        "no program of the app"
    );
    assert_eq!(
        check(&[("AzWriter-linux", 0o644, b"x")], "AzWriter"),
        Why::BadPackage,
        "a program that does not run"
    );
    assert_eq!(
        check(
            &[("AzWriter-linux", 0o755, b"x"), ("AzWriter", 0o755, b"x")],
            "AzWriter"
        ),
        Why::BadPackage,
        "two programs"
    );
    assert_eq!(
        check(
            &[("AzWriter-linux", 0o755, b"x"), ("../x", 0o644, b"x")],
            "AzWriter"
        ),
        Why::BadPackage
    );
    assert_eq!(
        check(&[("AzMail-linux", 0o755, b"x")], "AzMail"),
        Why::Unreadable,
        "an app without a folder"
    );
    let missing = Asset {
        name: "gone.tar.gz".into(),
        app: "AzWriter".into(),
        column: "linux".into(),
    };
    assert!(list_of(dir.path(), &[missing], &plan("0.3.0"), None).is_err());
    assert!(
        list_of(dir.path(), &[], &plan("0.3.0"), None).is_err(),
        "a folder without apps"
    );
    let two = [writer(dir.path()).remove(0), writer(dir.path()).remove(0)];
    assert!(
        list_of(dir.path(), &two, &plan("0.3.0"), None).is_err(),
        "one system twice"
    );
}

#[test]
fn the_list_before_goes_on_where_it_has_to() {
    let dir = TempDir::new("sign-before");
    let assets = writer(dir.path());
    let mut both = assets.clone();
    both.push(asset(
        dir.path(),
        "AzSheets-linux.tar.gz",
        "AzSheets",
        "linux",
        &[("AzSheets-linux", 0o755, b"elf")],
    ));
    let before = list_of(
        dir.path(),
        &both,
        &Plan {
            issued: NOW - 10 * DAY,
            ..plan("0.3.0")
        },
        None,
    )
    .unwrap();

    let versions = |list: &List| {
        list.releases
            .iter()
            .map(|r| format!("{} {}", r.app, r.version))
            .collect::<Vec<_>>()
    };
    // 0.3.1 of AzWriter goes out step by step: 0.3.0 stays for the others. AzSheets is not in this release and stays.
    let slow = Plan {
        rollout: Rollout::four_days(NOW),
        ..plan("0.3.1")
    };
    let after = list_of(dir.path(), &assets, &slow, Some(&before)).unwrap();
    assert_eq!(
        versions(&after),
        ["azsheets 0.3.0", "azwriter 0.3.1", "azwriter 0.3.0"]
    );
    let shown = preview(&after, Some(&before));
    assert!(
        shown.contains("(was 0.3.0)") && shown.contains("0 % now"),
        "{shown}"
    );
    // for everyone at once: 0.3.0 stays as well, for the day when 0.3.1 has to be taken back
    let after = list_of(dir.path(), &assets, &plan("0.3.1"), Some(&before)).unwrap();
    assert_eq!(
        versions(&after),
        ["azsheets 0.3.0", "azwriter 0.3.1", "azwriter 0.3.0"]
    );
    // a version that clients would refuse, another channel, a clock that is behind
    assert_eq!(
        list_of(dir.path(), &assets, &plan("0.2.9"), Some(&before))
            .unwrap_err()
            .why,
        Why::Older
    );
    assert!(list_of(
        dir.path(),
        &assets,
        &Plan {
            channel: "beta".into(),
            ..plan("0.4.0")
        },
        Some(&before)
    )
    .is_err());
    assert!(list_of(
        dir.path(),
        &assets,
        &Plan {
            issued: NOW - 11 * DAY,
            ..plan("0.4.0")
        },
        Some(&before)
    )
    .is_err());
    // the same version again, to change its rollout
    let again = list_of(
        dir.path(),
        &assets,
        &Plan {
            issued: NOW + 1,
            rollout: Rollout::four_days(NOW),
            ..plan("0.3.1")
        },
        Some(&after),
    )
    .unwrap();
    assert_eq!(versions(&again), versions(&after));
    // Steps that end below 100 percent are not signed.
    let short = Plan {
        issued: NOW + 1,
        rollout: Rollout::Steps(vec![(10, NOW), (90, NOW + DAY)]),
        ..plan("0.3.1")
    };
    let refusal = list_of(dir.path(), &assets, &short, Some(&after)).unwrap_err();
    assert!(refusal.detail.contains("below 100 percent"), "{refusal:?}");
    // Only the version right before stays.
    let third = Plan {
        issued: NOW + DAY,
        ..plan("0.3.2")
    };
    let third = list_of(dir.path(), &assets, &third, Some(&after)).unwrap();
    assert_eq!(
        versions(&third),
        ["azsheets 0.3.0", "azwriter 0.3.2", "azwriter 0.3.1"]
    );
}

/// 0.3.0, then 0.3.1, which is broken and halted, then 0.3.2.
#[test]
fn a_halted_version_leaves_the_one_before_it_on_offer() {
    let dir = TempDir::new("sign-halted");
    let assets = writer(dir.path());
    let made = |version: &str, day: u64, rollout: Rollout, before: Option<&List>| {
        let plan = Plan {
            issued: NOW + day * DAY,
            rollout,
            ..plan(version)
        };
        list_of(dir.path(), &assets, &plan, before).unwrap()
    };
    let first_install = |list: &List, day: u64| {
        let found = list.offer(
            "azwriter",
            "0",
            "linux-x86_64",
            Audience::All,
            NOW + day * DAY,
        );
        found.unwrap().map(|r| r.version.clone())
    };
    let first = made("0.3.0", 0, Rollout::Everyone, None);
    let second = made("0.3.1", 1, Rollout::Everyone, Some(&first));
    assert_eq!(first_install(&second, 1).as_deref(), Some("0.3.1"));

    let stopped = made("0.3.1", 2, Rollout::Halted, Some(&second));
    assert_eq!(first_install(&stopped, 2).as_deref(), Some("0.3.0"));
    let shown = preview(&stopped, Some(&second));
    assert!(
        shown.contains("halted") && shown.contains("new people get 0.3.0"),
        "{shown}"
    );
    assert!(!shown.contains("not-yet"), "0.3.1 closed no hole: {shown}");

    // 0.3.2 goes out step by step. Until everyone may have it, somebody with 0.3.1 still hears that it was taken back.
    let slow = Rollout::four_days(NOW + 3 * DAY);
    let third = made("0.3.2", 3, slow, Some(&stopped));
    let versions: Vec<&str> = third.releases.iter().map(|r| r.version.as_str()).collect();
    assert_eq!(versions, ["0.3.2", "0.3.1", "0.3.0"]);
    assert!(third.is_halted("azwriter", "0.3.1"));
    let fourth = made("0.3.3", 9, Rollout::Everyone, Some(&third));
    let versions: Vec<&str> = fourth.releases.iter().map(|r| r.version.as_str()).collect();
    assert_eq!(versions, ["0.3.3", "0.3.2"]);

    // The very first version is halted: there is nothing to fall back to, and the preview says so.
    let alone = made("0.3.0", 1, Rollout::Halted, Some(&first));
    assert_eq!(first_install(&alone, 1), None);
    assert!(preview(&alone, Some(&first)).contains("nobody can install the app"));
}

/// Two apps in one release: the hole of one of them is closed at once, the other one goes out step by step.
#[test]
fn a_closed_hole_goes_to_everyone_at_once_and_stays_in_the_lists_after() {
    let dir = TempDir::new("sign-hole");
    let mut assets = writer(dir.path());
    assets.push(asset(
        dir.path(),
        "AzSheets-linux.tar.gz",
        "AzSheets",
        "linux",
        &[("AzSheets-linux", 0o755, b"elf")],
    ));
    let made = |version: &str,
                day: u64,
                rollout: Rollout,
                safe: &[(&str, &str)],
                before: Option<&List>| {
        let named =
            |(app, value): &(&str, &str)| (app.to_string(), SafeFrom::parse(value).unwrap());
        let plan = Plan {
            issued: NOW + day * DAY,
            rollout,
            safe_from: safe.iter().map(named).collect(),
            ..plan(version)
        };
        list_of(dir.path(), &assets, &plan, before)
    };
    let slow = |day: u64| Rollout::four_days(NOW + day * DAY);
    let first = made("0.3.0", 0, Rollout::Everyone, &[], None).unwrap();
    assert_eq!(first.safe_from("azwriter"), &SafeFrom::NoHoleKnown);

    let fix = made("0.3.1", 1, slow(1), &[("azwriter", "0.3.1")], Some(&first)).unwrap();
    let safe = SafeFrom::Version("0.3.1".into());
    assert_eq!(
        (fix.safe_from("azwriter"), fix.safe_from("azsheets")),
        (&safe, &SafeFrom::NoHoleKnown)
    );
    assert_eq!(fix.newest("azwriter").unwrap().rollout, Rollout::Everyone);
    assert_eq!(fix.newest("azsheets").unwrap().rollout, slow(1));
    assert!(preview(&fix, Some(&first)).contains("closes a hole"));

    // The next release says nothing of it: the hole of 0.3.0 stays known, and 0.3.1 stays in the list for the ones who wait for 0.3.2.
    let next = made("0.3.2", 2, slow(2), &[], Some(&fix)).unwrap();
    assert_eq!(next.safe_from("azwriter"), &safe);
    assert_eq!(next.newest("azwriter").unwrap().rollout, slow(2));
    assert!(next.of("azwriter").any(|r| r.version == "0.3.1"));

    // The fix is broken and halted. 0.3.0 is on offer again, with the hole, so nobody has a fix. AzSheets had no hole and has none now.
    let stopped = made("0.3.1", 2, Rollout::Halted, &[], Some(&fix)).unwrap();
    assert_eq!(stopped.newest("azwriter").unwrap().rollout, Rollout::Halted);
    assert_eq!(
        (stopped.safe_from("azwriter"), stopped.safe_from("azsheets")),
        (&SafeFrom::NotYet, &SafeFrom::NoHoleKnown)
    );
    let shown = preview(&stopped, Some(&fix));
    assert!(
        shown.contains(
            "safe-from goes from 0.3.1 to not-yet: the version on offer, 0.3.0, has the hole again"
        ),
        "{shown}"
    );
    // Only a newer version ends that.
    let named = [("azwriter", "0.3.1")];
    let back = made("0.3.1", 3, Rollout::Everyone, &named, Some(&stopped));
    assert_eq!(back.unwrap_err().why, Why::Older);
    let named = [("azwriter", "0.3.2")];
    let fixed = made("0.3.2", 3, slow(3), &named, Some(&stopped)).unwrap();
    assert_eq!(
        fixed.safe_from("azwriter"),
        &SafeFrom::Version("0.3.2".into())
    );

    // 0.3.2 closes no hole and is halted: 0.3.1 is on offer again and is the fix, so the hole stays closed.
    let stopped = made("0.3.2", 7, Rollout::Halted, &[], Some(&next)).unwrap();
    assert_eq!(stopped.safe_from("azwriter"), &safe);
    assert!(!preview(&stopped, Some(&next)).contains("not-yet"));

    // One value for all apps of the release.
    let all = made("0.3.3", 3, slow(3), &[("*", "0.3.3")], Some(&next)).unwrap();
    for app in ["azwriter", "azsheets"] {
        let newest = all.newest(app).unwrap();
        assert_eq!(
            (newest.version.as_str(), &newest.rollout),
            ("0.3.3", &Rollout::Everyone)
        );
    }

    // 0.3.3 has a hole that nobody can close yet. The list after it remembers that, until a newer version is the fix.
    let open = made(
        "0.3.3",
        4,
        Rollout::Everyone,
        &[("azwriter", "not-yet")],
        Some(&all),
    )
    .unwrap();
    assert!(preview(&open, Some(&all)).contains("no fix"));
    let still = made("0.3.4", 5, slow(5), &[], Some(&open)).unwrap();
    assert_eq!(still.safe_from("azwriter"), &SafeFrom::NotYet);
    assert_eq!(
        still.newest("azwriter").unwrap().rollout,
        slow(5),
        "it closes nothing"
    );
    let same = made("0.3.3", 5, slow(5), &[("azwriter", "0.3.3")], Some(&open));
    assert_eq!(
        same.unwrap_err().why,
        Why::Older,
        "0.3.3 cannot be its own fix"
    );
    let closed = made("0.3.5", 6, slow(6), &[("azwriter", "0.3.5")], Some(&still)).unwrap();
    assert_eq!(
        closed.newest("azwriter").unwrap().rollout,
        Rollout::Everyone
    );

    let refused =
        |safe: &[(&str, &str)]| made("0.3.2", 2, slow(2), safe, Some(&fix)).unwrap_err().why;
    assert_eq!(
        refused(&[("azwriter", "0.3.0")]),
        Why::Older,
        "it goes backwards"
    );
    assert_eq!(
        refused(&[("azwriter", "none")]),
        Why::Older,
        "it is forgotten"
    );
    assert_eq!(
        refused(&[("*", "none")]),
        Why::Older,
        "it is forgotten for all apps"
    );
    assert_eq!(
        refused(&[("azwriter", "0.3.3")]),
        Why::Unreadable,
        "above the version offered"
    );
    assert_eq!(
        refused(&[("azmail", "0.3.2")]),
        Why::Unreadable,
        "an app that is not in the release"
    );
}

#[test]
fn the_dates_are_the_ones_of_the_calendar() {
    for (unix, text) in [
        (0, "1970-01-01"),
        (951_782_400, "2000-02-29"),
        (1_798_675_200, "2026-12-31"),
        (NOW, "2027-01-15"),
    ] {
        assert_eq!(date(unix), text);
    }
}

#[test]
fn the_columns_of_the_release_page_are_systems() {
    assert_eq!(platform_of("macos-arm64"), Some("macos-aarch64"));
    assert_eq!(platform_of("android-arm64"), None);
    let here = crate::platform();
    let known = [
        "linux",
        "linux-arm64",
        "macos-arm64",
        "macos-intel",
        "windows",
        "windows-arm64",
    ]
    .iter()
    .any(|c| platform_of(c) == Some(here.as_str()));
    assert!(
        known,
        "no column of the release page is this computer: {here}"
    );
}
