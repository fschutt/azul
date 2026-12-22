//! GitHub's REST API for the release work, against a stand-in server: what is asked, with which
//! token, and what each answer means. Nothing here runs `gh` or git, or reaches GitHub.

use std::io::Write;

use serde_json::json;

use super::super::stub_http::{Reply, Seen, StubServer};
use super::*;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn client(base: &str) -> GitHub {
    let http = super::super::http::client(std::time::Duration::from_secs(10)).unwrap();
    GitHub::new(base, "acme/azul-apps", "ghp_test_token", http)
}

/// A ZIP of `files` (name, contents), as GitHub hands out an artifact.
fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut out);
        for (name, data) in files {
            w.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }
    out.into_inner()
}

#[tokio::test]
async fn a_tags_commit_is_asked_of_github_with_the_token() {
    let server = StubServer::start(|r: &Seen| match r.path.as_str() {
        "/repos/acme/azul-apps/commits/tags/v1.2" => Reply::text(200, SHA),
        _ => Reply::text(404, "{}"),
    });
    let commit = client(&server.base).tag_commit("v1.2").await.unwrap();
    assert_eq!(commit.as_deref(), Some(SHA));
    let seen = server.seen();
    assert_eq!(seen[0].method, "GET");
    assert_eq!(
        seen[0].header("authorization"),
        Some("Bearer ghp_test_token")
    );
    assert_eq!(seen[0].header("accept"), Some("application/vnd.github.sha"));
    assert!(seen[0].header("x-github-api-version").is_some());
}

#[tokio::test]
async fn a_tag_github_does_not_know_is_no_tag_in_a_repository_it_shows() {
    let server = StubServer::start(|r: &Seen| match r.path.as_str() {
        "/repos/acme/azul-apps/commits/tags/v9" => {
            Reply::json(422, json!({"message": "No commit found for SHA: tags/v9"}))
        }
        "/repos/acme/azul-apps" => Reply::json(200, json!({"full_name": "acme/azul-apps"})),
        _ => Reply::text(500, ""),
    });
    assert_eq!(client(&server.base).tag_commit("v9").await.unwrap(), None);
}

#[tokio::test]
async fn a_repository_github_does_not_show_to_the_token_is_an_error_not_a_missing_tag() {
    // GitHub answers 404 for a private repository the token may not read, so the tag's 404
    // alone says nothing
    let server = StubServer::start(|_: &Seen| Reply::json(404, json!({"message": "Not Found"})));
    let e = client(&server.base)
        .tag_commit("v1")
        .await
        .expect_err("an error");
    let text = format!("{e:#}");
    assert!(text.contains("acme/azul-apps"), "{text}");
}

#[tokio::test]
async fn a_refused_token_is_the_error_it_is() {
    let server =
        StubServer::start(|_: &Seen| Reply::json(401, json!({"message": "Bad credentials"})));
    let e = client(&server.base)
        .tag_commit("v1")
        .await
        .expect_err("an error");
    let body = super::super::out::error_body(&e).error;
    assert_eq!(body.kind, super::super::out::DENIED);
    assert!(body.message.contains("Bad credentials"), "{}", body.message);
}

#[tokio::test]
async fn a_runs_artifact_is_found_by_name_downloaded_and_unpacked() {
    let zip = zip_of(&[
        ("kernel", b"the kernel"),
        ("manifest.json", b"{}"),
        ("SHA256SUMS", b"sums"),
    ]);
    let server = StubServer::start(move |r: &Seen| match r.path.as_str() {
        "/repos/acme/azul-apps/actions/runs/77/artifacts?name=image-generic-x86-v1-v1.2" => {
            Reply::json(
                200,
                json!({"total_count": 1, "artifacts": [
                    {"id": 5, "name": "image-generic-x86-v1-v1.2", "size_in_bytes": 300, "expired": false}
                ]}),
            )
        }
        "/repos/acme/azul-apps/actions/artifacts/5/zip" => Reply::redirect("/blob/artifact-5.zip"),
        "/blob/artifact-5.zip" => Reply::bytes(200, zip.clone()),
        _ => Reply::text(404, ""),
    });
    let stage = tempfile::tempdir().unwrap();
    let gh = client(&server.base);
    let artifact = gh
        .run_artifact("77", "image-generic-x86-v1-v1.2")
        .await
        .unwrap();
    assert_eq!(artifact.id, 5);
    let files = gh.download_artifact(&artifact, stage.path()).await.unwrap();
    assert_eq!(files.len(), 3, "{files:?}");
    assert_eq!(
        std::fs::read(stage.path().join("kernel")).unwrap(),
        b"the kernel"
    );
    assert_eq!(
        std::fs::read(stage.path().join("SHA256SUMS")).unwrap(),
        b"sums"
    );
    let left: Vec<_> = std::fs::read_dir(stage.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left.len(), 3, "the ZIP itself is gone: {left:?}");
    let seen = server.seen();
    assert!(seen
        .iter()
        .take(2)
        .all(|r| r.header("authorization") == Some("Bearer ghp_test_token")));
}

#[tokio::test]
async fn a_missing_or_expired_artifact_is_named() {
    let server = StubServer::start(|r: &Seen| {
        if r.path.contains("/runs/78/") {
            Reply::json(200, json!({"total_count": 0, "artifacts": []}))
        } else {
            Reply::json(
                200,
                json!({"total_count": 1, "artifacts": [
                    {"id": 6, "name": "image-x", "size_in_bytes": 1, "expired": true}
                ]}),
            )
        }
    });
    let gh = client(&server.base);
    let e = gh.run_artifact("78", "image-x").await.expect_err("none");
    let body = super::super::out::error_body(&e).error;
    assert_eq!(body.kind, super::super::out::NOT_FOUND);
    assert!(
        body.message.contains("78") && body.message.contains("image-x"),
        "{}",
        body.message
    );
    let e = gh.run_artifact("79", "image-x").await.expect_err("expired");
    assert!(format!("{e:#}").contains("expired"), "{e:#}");
}

#[test]
fn a_zip_member_that_would_land_outside_the_staging_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("stage");
    std::fs::create_dir_all(&stage).unwrap();
    let zip_path = dir.path().join("evil.zip");
    std::fs::write(&zip_path, zip_of(&[("kernel", b"k"), ("../outside", b"x")])).unwrap();
    let e = unzip(&zip_path, &stage).expect_err("refused");
    assert!(format!("{e:#}").contains("../outside"), "{e:#}");
    assert!(!dir.path().join("outside").exists());
}

#[test]
fn the_github_repository_of_a_remote_is_read_in_every_form_git_writes() {
    for url in [
        "https://github.com/acme/azul-apps.git",
        "https://github.com/acme/azul-apps",
        "git@github.com:acme/azul-apps.git",
        "ssh://git@github.com/acme/azul-apps.git",
        "https://someone:ghp_secret@github.com/acme/azul-apps.git",
    ] {
        assert_eq!(
            repo_of_remote(url).as_deref(),
            Some("acme/azul-apps"),
            "{url}"
        );
    }
    assert_eq!(
        repo_of_remote("https://gitlab.com/acme/azul-apps.git"),
        None
    );
    assert_eq!(repo_of_remote("git@github.com:acme"), None);
}

fn manifest(channel: azlin_proto::image::Channel) -> azlin_proto::image::ImageManifest {
    azlin_proto::image::ImageManifest {
        format: azlin_proto::image::FORMAT.into(),
        image_slug: "generic-x86-v1".into(),
        version: "v1.2".into(),
        arch: "x86".into(),
        cpu_baseline: "x86-64-v3".into(),
        commit: SHA.into(),
        source_date_epoch: 0,
        inputs: Default::default(),
        channel,
        approvers_min: 0,
        trust: None,
        floor: None,
        min_from: None,
        drivers: vec![],
        firmware: vec![],
        profiles: vec![],
        artifacts: vec![],
    }
}

#[test]
fn a_release_images_tag_that_could_not_be_looked_up_fails_its_check_with_the_reason_not_as_no_tag()
{
    use azlin_proto::image::Channel;
    let release = manifest(Channel::Release);
    assert_eq!(
        super::super::image::tag_check(&release, Ok(Some(SHA.into()))),
        Ok(SHA.to_string())
    );
    let other = super::super::image::tag_check(&release, Ok(Some("f".repeat(40))));
    assert!(other.unwrap_err().contains("the manifest says"));
    let none = super::super::image::tag_check(&release, Ok(None)).unwrap_err();
    assert!(none.contains("no tag v1.2"), "{none}");
    let failed =
        super::super::image::tag_check(&release, Err(anyhow::anyhow!("GitHub did not answer")))
            .unwrap_err();
    assert!(
        failed.contains("could not be looked up") && failed.contains("GitHub did not answer"),
        "{failed}"
    );
    // a dev image is built from a commit: no tag is needed
    let dev = manifest(Channel::Dev);
    assert!(super::super::image::tag_check(&dev, Ok(None)).is_ok());
}

#[test]
fn without_a_repository_or_a_token_the_error_says_what_to_set() {
    let dir = tempfile::tempdir().unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test");
    let (_run, _entered) = crate::ctx::begin(io);
    let mut cfg = super::super::config::CtlConfig::default();
    cfg.ci.repo = Some("acme/azul-apps".into());
    let e = GitHub::from_config(&cfg, None).err().expect("no token");
    let body = super::super::out::error_body(&e).error;
    assert_eq!(body.kind, super::super::out::NOT_CONFIGURED);
    assert!(body.message.contains(TOKEN_SECRET), "{}", body.message);
    cfg.ci.repo = None;
    let e = GitHub::from_config(&cfg, None)
        .err()
        .expect("no repository");
    assert!(format!("{e:#}").contains("ci.repo"), "{e:#}");
}

/// The Setup page's "Build in CI": GitHub starts the workflow on the repository's default
/// branch with the tag and the hardware types as its inputs; a refusal says why.
#[tokio::test]
async fn the_image_build_is_started_on_the_default_branch_with_the_tag_as_its_input() {
    let server = StubServer::start(|r: &Seen| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/repos/acme/azul-apps") => Reply::json(
            200,
            json!({"full_name": "acme/azul-apps", "default_branch": "trunk"}),
        ),
        ("POST", "/repos/acme/azul-apps/actions/workflows/iso-image.yml/dispatches") => {
            Reply::text(204, "")
        }
        _ => Reply::text(404, "{}"),
    });
    client(&server.base)
        .start_build("iso-image.yml", "v1.2.0", "all non-draft")
        .await
        .unwrap();
    let seen = server.seen();
    let post = seen
        .iter()
        .find(|s| s.method == "POST")
        .expect("the dispatch");
    assert_eq!(post.header("authorization"), Some("Bearer ghp_test_token"));
    let body = post.json();
    assert_eq!(body["ref"], "trunk");
    assert_eq!(body["inputs"]["tag"], "v1.2.0");
    assert_eq!(body["inputs"]["profile"], "all non-draft");

    let refused = StubServer::start(|r: &Seen| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/repos/acme/azul-apps") => Reply::json(200, json!({"default_branch": "main"})),
        _ => Reply::json(
            422,
            json!({"message": "Workflow does not have 'workflow_dispatch' trigger"}),
        ),
    });
    let e = client(&refused.base)
        .start_build("iso-image.yml", "v1.2.0", "all non-draft")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("workflow_dispatch"), "{e}");
    assert!(
        client(&refused.base)
            .start_build("../x", "v1", "all")
            .await
            .is_err(),
        "no workflow file name"
    );
}

// ---- REVIEW28 C2-15: an artifact is held to its size and a ZIP to a ratio ---------------------------

/// A run's artifact whose download is longer than GitHub lists it is refused, as soon as it is seen
/// to be (its `content-length`, or the bytes that arrive), and nothing stays in the staging folder.
/// The download wrote chunks to disk without a cap: a hostile run's artifact filled the disk before
/// any check ran.
#[tokio::test]
async fn c2_15_a_download_longer_than_the_listed_size_is_refused_and_leaves_nothing() {
    let server = StubServer::start(|r: &Seen| match r.path.as_str() {
        "/repos/acme/azul-apps/actions/artifacts/9/zip" => {
            // 2 MiB: more than the 10 bytes GitHub lists and the megabyte of slack
            Reply::bytes(200, vec![7u8; 2 * 1024 * 1024])
        }
        _ => Reply::text(404, ""),
    });
    let artifact = Artifact {
        id: 9,
        name: "image-x".into(),
        expired: false,
        size: Some(azlin_proto::units::ByteSize::new(10)),
    };
    assert_eq!(artifact.download_cap(), 10 + 1024 * 1024);
    let stage = tempfile::tempdir().unwrap();
    let e = client(&server.base)
        .download_artifact(&artifact, stage.path())
        .await
        .expect_err("longer than listed");
    let text = format!("{e:#}");
    assert!(text.contains("longer than the"), "{text}");
    let left: Vec<_> = std::fs::read_dir(stage.path()).unwrap().flatten().collect();
    assert!(left.is_empty(), "the partial ZIP stays: {left:?}");
}

/// The cap is the listed size and a little more, never more than the absolute one, and without a
/// listed size the absolute one.
#[test]
fn c2_15_the_download_cap_is_the_listed_size_and_never_past_the_absolute_one() {
    let a = |n: Option<u64>| Artifact {
        id: 1,
        name: "x".into(),
        expired: false,
        size: n.map(azlin_proto::units::ByteSize::new),
    };
    assert_eq!(a(None).download_cap(), DOWNLOAD_MAX);
    assert_eq!(a(Some(0)).download_cap(), 1024 * 1024);
    assert_eq!(a(Some(u64::MAX)).download_cap(), DOWNLOAD_MAX);
}

/// A ZIP that unpacks to far more than itself is refused before a byte is written: 8 MiB of zeros
/// deflate to a few kilobytes.
#[test]
fn c2_15_a_zip_bomb_is_refused_by_its_ratio_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("stage");
    std::fs::create_dir_all(&stage).unwrap();
    let zip_path = dir.path().join("bomb.zip");
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut out);
        let deflated = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file("zeros", deflated).unwrap();
        w.write_all(&vec![0u8; 8 * 1024 * 1024]).unwrap();
        w.finish().unwrap();
    }
    let bytes = out.into_inner();
    assert!(
        (bytes.len() as u64) * UNZIP_RATIO + 1024 * 1024 < 8 * 1024 * 1024,
        "the test's ZIP must be a bomb by the ratio: {} bytes",
        bytes.len()
    );
    std::fs::write(&zip_path, &bytes).unwrap();
    let e = unzip(&zip_path, &stage).expect_err("a bomb");
    assert!(
        format!("{e:#}").contains("refused, nothing was unpacked"),
        "{e:#}"
    );
    assert_eq!(
        std::fs::read_dir(&stage).unwrap().count(),
        0,
        "nothing of a refused ZIP is written"
    );
}

/// The members of a ZIP that add up to more than the absolute cap are refused, by the sizes it
/// declares; a ZIP within both caps unpacks.
#[test]
fn c2_15_members_that_add_up_past_the_cap_are_refused_and_a_zip_within_it_unpacks() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("stage");
    std::fs::create_dir_all(&stage).unwrap();
    let zip_path = dir.path().join("two.zip");
    std::fs::write(&zip_path, zip_of(&[("a", &[1u8; 600]), ("b", &[2u8; 600])])).unwrap();
    let e = unzip_capped(&zip_path, &stage, 1000, 20).expect_err("1200 bytes past a cap of 1000");
    assert!(format!("{e:#}").contains("more than"), "{e:#}");
    assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 0);
    let ok = unzip_capped(&zip_path, &stage, 2000, 20).unwrap();
    assert_eq!(ok.len(), 2);
    assert_eq!(std::fs::read(stage.join("b")).unwrap(), vec![2u8; 600]);
}
