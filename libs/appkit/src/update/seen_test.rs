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
    assert_eq!(hole_of(&paths, "0.3.0"), Hole::NotKnown, "no list was seen");
    web.publish(&Publish::stable("0.3.1"), &["AzWriter"]);
    assert_eq!(
        look(&web, &paths, Channel::Stable, "0.3.1"),
        Check::UpToDate
    );
    assert_eq!(hole_of(&paths, "0.3.0"), Hole::NoneKnown);

    web.publish(&signed_again(), &["AzWriter"]);
    assert_eq!(
        look(&web, &paths, Channel::Stable, "0.3.1"),
        Check::UpToDate
    );
    assert_eq!(hole_of(&paths, "0.3.0"), Hole::Known);
    assert_eq!(hole_of(&paths, "0.3.1"), Hole::NoneKnown);

    // A newer list of the other channel, without the app, takes nothing back.
    let beta = Publish {
        channel: "beta",
        issued: NOW - 60,
        ..Publish::stable("0.4.0")
    };
    web.publish(&beta, &["AzMail"]);
    look(&web, &paths, Channel::Beta, "0.3.1");
    assert!(file(&paths.marks(Channel::Beta)).is_file());
    assert_eq!(hole_of(&paths, "0.3.0"), Hole::Known);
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
    assert_eq!(hole_of(&paths, "0.3.0"), Hole::NotKnown);
    std::fs::write(file(&place), "{").unwrap();
    assert_eq!(hole_of(&paths, "0.3.0"), Hole::NotKnown);
    std::fs::remove_file(file(&place)).unwrap();
    assert_eq!(hole_of(&paths, "0.3.0"), Hole::NotKnown);

    look(&web, &paths, Channel::Stable, "0.3.1");
    assert_eq!(
        hole_of(&paths, "0.3.0"),
        Hole::Known,
        "the next look keeps it again"
    );
}
