//! A hole that becomes known after the update, over the engine and a server that is a folder.

use std::sync::Mutex;

use azul_app_release::safe_from::SafeFrom;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    anchors::UpdatePolicy,
    update::{
        engine::ListEngine,
        testkit::{roots, Publish, Web, LIST, NOW},
        Audience, Check, CheckRequest,
    },
};

/// AzWriter `installed` asks for updates.
fn look(web: &Web, paths: &AppPaths, channel: Channel, installed: &str) -> Check {
    let (kept, marks) = (Mutex::default(), paths.marks(channel));
    let q = CheckRequest {
        app: "azwriter",
        manifest_url: &LIST.replace("{channel}", channel.name()),
        policy: &UpdatePolicy::Signed(roots()),
        current_version: installed,
        channel,
        marks: &marks,
        cohort: 0,
        audience: Audience::Tester,
    };
    ListEngine::new(web, &kept).check(&q, &roots(), NOW)
}

fn computer(what: &str) -> (TempDir, Web, AppPaths) {
    let dir = TempDir::new(what);
    let home = dir.path().join(".azlin");
    let web = Web::at(&dir.path().join("web"));
    (
        dir,
        web,
        AppPaths::new(&home, &home.join("apps"), "azwriter"),
    )
}

/// The hole of `version`, that came from the stable channel.
fn hole(paths: &AppPaths, version: &str) -> Hole {
    let back = Release {
        version: version.into(),
        channel: "stable".into(),
        ..Release::default()
    };
    hole_of(paths, &back)
}

/// The list of 0.3.1 as it is signed again when the hole of the versions below it is found.
fn signed_again() -> Publish<'static> {
    Publish {
        issued: NOW - 3600,
        safe_from: Some(SafeFrom::Version("0.3.1".into())),
        ..Publish::stable("0.3.1")
    }
}

#[test]
fn a_hole_that_is_found_after_the_update_is_known_although_nothing_is_newer() {
    let (_dir, web, paths) = computer("seen-later");
    assert_eq!(hole(&paths, "0.3.0"), Hole::NotKnown, "no list was seen");
    web.publish(&Publish::stable("0.3.1"), &["AzWriter"]);
    assert_eq!(
        look(&web, &paths, Channel::Stable, "0.3.1"),
        Check::UpToDate
    );
    assert_eq!(hole(&paths, "0.3.0"), Hole::NoneKnown);

    web.publish(&signed_again(), &["AzWriter"]);
    assert_eq!(
        look(&web, &paths, Channel::Stable, "0.3.1"),
        Check::UpToDate
    );
    assert_eq!(hole(&paths, "0.3.0"), Hole::Known);
    assert_eq!(hole(&paths, "0.3.1"), Hole::NoneKnown);

    // A newer list of the other channel, without the app, takes nothing back.
    let beta = Publish {
        channel: "beta",
        issued: NOW - 60,
        ..Publish::stable("0.4.0")
    };
    web.publish(&beta, &["AzMail"]);
    look(&web, &paths, Channel::Beta, "0.3.1");
    assert!(file(&paths.marks(Channel::Beta)).is_file());
    assert_eq!(hole(&paths, "0.3.0"), Hole::Known);
}

#[test]
fn an_older_list_does_not_say_that_there_is_no_hole() {
    let (_dir, web, paths) = computer("seen-older");
    let place = paths.marks(Channel::Stable);
    web.publish(&Publish::stable("0.3.1"), &["AzWriter"]);
    look(&web, &paths, Channel::Stable, "0.3.1");
    let older = std::fs::read(file(&place)).unwrap();
    web.publish(&signed_again(), &["AzWriter"]);
    look(&web, &paths, Channel::Stable, "0.3.1");

    // The newest one could not be kept, or is damaged, or gone.
    std::fs::write(file(&place), older).unwrap();
    assert_eq!(hole(&paths, "0.3.0"), Hole::NotKnown);
    std::fs::write(file(&place), "{").unwrap();
    assert_eq!(hole(&paths, "0.3.0"), Hole::NotKnown);
    std::fs::remove_file(file(&place)).unwrap();
    assert_eq!(hole(&paths, "0.3.0"), Hole::NotKnown);

    look(&web, &paths, Channel::Stable, "0.3.1");
    assert_eq!(
        hole(&paths, "0.3.0"),
        Hole::Known,
        "the next look keeps it again"
    );
}

/// Both channels have the same hole, and each has a fix of its own.
#[test]
fn the_fix_of_the_other_channel_makes_no_hole_in_a_version_that_has_one() {
    let (_dir, web, paths) = computer("seen-two-fixes");
    let fix = |channel: &'static str, version: &'static str, closed: &str, issued: u64| {
        let list = Publish {
            channel,
            issued,
            safe_from: Some(SafeFrom::Version(closed.into())),
            ..Publish::stable(version)
        };
        web.publish(&list, &["AzWriter"]);
    };
    fix("beta", "0.4.0-beta.2", "0.4.0-beta.2", NOW - 7200);
    fix("stable", "0.3.3", "0.3.2", NOW - 3600);
    look(&web, &paths, Channel::Beta, "0.4.0-beta.2");
    look(&web, &paths, Channel::Stable, "0.3.3");
    assert_eq!(
        hole(&paths, "0.3.2"),
        Hole::NoneKnown,
        "stable was signed after beta and has answered it"
    );
    assert_eq!(hole(&paths, "0.3.1"), Hole::Known);

    fix("beta", "0.4.0-beta.4", "0.4.0-beta.3", NOW - 60);
    look(&web, &paths, Channel::Beta, "0.4.0-beta.4");
    assert_eq!(
        hole(&paths, "0.3.2"),
        Hole::NotKnown,
        "a new hole of beta, and stable has said nothing yet"
    );

    // a hole that beta names within reach of stable is one of stable too
    fix("beta", "0.4.0-beta.5", "0.3.3", NOW - 30);
    look(&web, &paths, Channel::Beta, "0.4.0-beta.5");
    assert_eq!(hole(&paths, "0.3.2"), Hole::Known);
}

#[test]
fn a_newer_list_of_the_other_channel_does_not_stand_in_for_a_lost_one() {
    let (_dir, web, paths) = computer("seen-lost");
    web.publish(&Publish::stable("0.3.1"), &["AzWriter"]);
    let Check::Available(installed) = look(&web, &paths, Channel::Stable, "0.3.0") else {
        panic!("0.3.1 is not offered");
    };
    write_bytes(
        &paths.current().join(RELEASE_FILE),
        &serde_json::to_vec(&installed).unwrap(),
    )
    .unwrap();
    web.publish(&signed_again(), &["AzWriter"]);
    look(&web, &paths, Channel::Stable, "0.3.1");
    std::fs::write(file(&paths.marks(Channel::Stable)), "{").unwrap();
    assert_eq!(hole(&paths, "0.3.0"), Hole::NotKnown);

    let beta = Publish {
        channel: "beta",
        issued: NOW - 60,
        ..Publish::stable("0.4.0")
    };
    web.publish(&beta, &["AzMail"]);
    look(&web, &paths, Channel::Beta, "0.3.1");
    assert!(file(&paths.marks(Channel::Beta)).is_file());
    assert_eq!(
        hole(&paths, "0.3.0"),
        Hole::NotKnown,
        "the list with the hole was seen and is gone"
    );
}
