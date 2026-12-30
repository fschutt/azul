//! Which releases are in use, and which images count for a new list of approvers.

use azlin_proto::server_word::Facts;

use super::super::words::tests::{says, with_two_servers, write};
use super::*;

fn runs(release: &str) -> impl FnOnce(&mut Facts) + '_ {
    move |facts| facts.release = release.to_string()
}

async fn refused(ctl: &Ctl) -> String {
    let e = releases(ctl).await.expect_err("a server is unknown");
    assert_eq!(out::kind_of(&e), out::REFUSED);
    format!("{e:#}")
}

/// The files of v40 are about to be deleted. Server 2 runs v40, and somebody deleted its report, wrote another one, or deleted the
/// row of the server.
#[test]
fn a_server_whose_row_is_gone_still_counts() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        says(&ctl, 1, runs("v41")).await;
        assert!(refused(&ctl).await.contains("n2 (it has not reported)"));

        says(&ctl, 2, runs("v40")).await;
        let both = releases(&ctl).await.expect("both are known");
        assert_eq!(both, BTreeSet::from(["v40".into(), "v41".into()]));

        write(&ctl, "update node_status set facts = replace(facts, 'v40', 'v41'), release = 'v41' where node_id = 2").await;
        assert!(refused(&ctl).await.contains("n2"));

        says(&ctl, 2, runs("v40")).await;
        write(&ctl, "delete from node_status where node_id = 2").await;
        write(&ctl, "delete from nodes where id = 2").await;
        assert!(refused(&ctl).await.contains("server number 2"));
    });
}

/// A server that was switched off yesterday starts again with the release of yesterday.
#[test]
fn the_release_of_a_server_that_is_off_is_in_use() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        says(&ctl, 1, runs("v41")).await;
        says(&ctl, 2, |facts| {
            facts.release = "v39".to_string();
            facts.said_at -= 86_400;
        })
        .await;
        ctl.node_change(1, |n| n.desired_release = Some("v42".to_string()))
            .await
            .expect("a change");
        let all = releases(&ctl).await.expect("both are known");
        assert_eq!(
            all,
            BTreeSet::from(["v39".into(), "v41".into(), "v42".into()])
        );
    });
}

#[test]
fn the_images_that_count_are_those_in_use_those_that_wait_and_the_newest_of_each_line() {
    let image = |slug: &str, version: &str, state: ImageState| Image {
        slug: slug.to_string(),
        version: version.to_string(),
        state,
        manifest: String::new(),
    };
    let images = [
        image("x86", "v1", ImageState::Retired),
        image("x86", "v2", ImageState::Retired),
        image("x86", "v3", ImageState::Active { at: 10 }),
        image("x86", "v4", ImageState::Active { at: 20 }),
        image("arm64", "v3", ImageState::Active { at: 5 }),
        image("x86", "v5", ImageState::Waiting),
    ];
    let of = |releases: &[&str]| -> Vec<String> {
        let releases = releases.iter().map(|r| r.to_string()).collect();
        counting(&images, &releases)
            .iter()
            .map(|i| format!("{} {}", i.slug, i.version))
            .collect()
    };
    assert_eq!(of(&[]), ["x86 v4", "arm64 v3", "x86 v5"]);
    // server 9 still runs v1, although the image is retired
    assert_eq!(of(&["v1"]), ["x86 v1", "x86 v4", "arm64 v3", "x86 v5"]);
}

#[test]
fn a_state_that_no_image_has_is_an_error() {
    assert_eq!(
        ImageState::read("active", Some(7)),
        Ok(ImageState::Active { at: 7 })
    );
    assert!(ImageState::read("gone", None).is_err());
}
