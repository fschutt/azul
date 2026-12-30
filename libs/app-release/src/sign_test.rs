//! The list of a release folder.

use azul_storage::testing::TempDir;

use super::*;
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
    // for everyone at once: nobody needs the one before
    let after = list_of(dir.path(), &assets, &plan("0.3.1"), Some(&before)).unwrap();
    assert_eq!(versions(&after), ["azsheets 0.3.0", "azwriter 0.3.1"]);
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
    // the level of the documents stays when the next list says nothing of it
    let raised = List {
        document_level: 2,
        ..before.clone()
    };
    let next = list_of(dir.path(), &assets, &plan("0.3.1"), Some(&raised)).unwrap();
    assert_eq!(next.document_level, 2);
    // the same version again, to change its rollout
    let again = list_of(
        dir.path(),
        &assets,
        &Plan {
            issued: NOW + 1,
            rollout: Rollout::Steps(vec![(10, NOW)]),
            ..plan("0.3.1")
        },
        Some(&after),
    )
    .unwrap();
    assert_eq!(versions(&again), ["azsheets 0.3.0", "azwriter 0.3.1"]);
}

/// The first list with a level comes after a release that reads the line, and no version in it is from before.
#[test]
fn the_level_of_documents_waits_until_every_offered_version_reads_it() {
    let dir = TempDir::new("sign-level");
    let assets = writer(dir.path());
    let list = |version: &str| list_of(dir.path(), &assets, &plan(version), None).unwrap();
    let named = |mut new: List, before: Option<&List>, level: u16| {
        name_level(&mut new, before, level)
            .map(|()| new.document_level)
            .map_err(|refused| refused.why)
    };
    assert_eq!(READS_DOCUMENT_LEVEL, "0.3.0");
    // no list was out before, or the one that is out offers a version that cannot read the line
    assert_eq!(named(list("0.3.1"), None, 2), Err(Why::Older));
    assert_eq!(named(list("0.3.1"), Some(&list("0.2.9")), 2), Err(Why::Older));
    assert_eq!(named(list("0.3.0"), Some(&list("0.3.0-beta.1")), 2), Err(Why::Older));
    // the new list still offers one: a rollout in steps keeps the version before for the others
    assert_eq!(named(list("0.2.9"), Some(&list("0.3.0")), 2), Err(Why::Older));
    // every version reads it
    assert_eq!(named(list("0.3.1"), Some(&list("0.3.0")), 2), Ok(2));
    // no level above the one that everybody knows: there is no line, and no rule for it
    for level in [0, 1] {
        assert_eq!(named(list("0.2.9"), None, level), Ok(1));
        assert!(!list("0.2.9").text().contains("document-level"));
    }
    // a list that names the level already stays at it
    let raised = List {
        document_level: 3,
        ..list("0.3.1")
    };
    assert_eq!(named(raised, Some(&list("0.3.0")), 2), Ok(3));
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
