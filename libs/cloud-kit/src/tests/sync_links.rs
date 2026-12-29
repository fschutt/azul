//! Links as entries of their own: a relative link whose target stays inside the folder syncs as
//! a link - never followed, its target its content - and any other link is never made here,
//! never followed and never sent.

use std::{fs, os::unix::fs::symlink};

use azul_storage::testing::TempDir;
use serde_json::json;

use super::{
    fake_s3::S3Bucket,
    sync::{index_of, Device, PREFIX},
};
use crate::sync::{
    local::hash_bytes,
    problems::Code,
    remote::{blob_key, index_key},
};

/// The target of the link `key` of `device`, when it is a link.
fn link_target(device: &Device, key: &str) -> Option<String> {
    let path = device.path().join(key);
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_symlink() {
        return None;
    }
    fs::read_link(path)
        .ok()
        .map(|target| target.to_string_lossy().into_owned())
}

/// Another member writes these links into the index of the drive, in place of what is there.
fn put_links(store: &S3Bucket, links: &[(&str, &str)]) {
    let mut index = serde_json::to_value(index_of(store)).unwrap();
    let generation = index["generation"].as_u64().unwrap() + 1;
    for (key, target) in links {
        let hash = hash_bytes(target.as_bytes());
        store.write(&blob_key(PREFIX, &hash), target.as_bytes().to_vec());
        index["files"][*key] = json!({
            "hash": hash,
            "size": target.len(),
            "mtime": 1,
            "gen": generation,
            "device": "peer",
            "link": target
        });
    }
    index["generation"] = json!(generation);
    store.write(&index_key(PREFIX), serde_json::to_vec(&index).unwrap());
}

#[test]
fn a_relative_link_inside_the_folder_syncs_as_a_link_and_is_never_followed() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a-link");
    let b = Device::new("dev-b-link");
    a.write("notes/2026/report.md", b"the report");
    symlink("notes/2026/report.md", a.path().join("latest.md")).unwrap();
    // A link to a folder inside: never walked into.
    symlink("2026", a.path().join("notes/current")).unwrap();
    a.sync(&store);
    let index = serde_json::to_value(index_of(&store)).unwrap();
    assert_eq!(index["files"]["latest.md"]["link"], "notes/2026/report.md");
    assert_eq!(index["files"]["notes/current"]["link"], "2026");
    assert!(index["files"].get("notes/current/report.md").is_none(), "never followed");
    b.sync(&store);
    assert_eq!(link_target(&b, "latest.md").as_deref(), Some("notes/2026/report.md"));
    assert_eq!(link_target(&b, "notes/current").as_deref(), Some("2026"));
    assert_eq!(b.read("notes/2026/report.md").as_deref(), Some(&b"the report"[..]));
    let again = b.sync(&store);
    assert_eq!((again.files_up, again.files_down), (0, 0), "{}", again.summary());
    // A link pointed elsewhere on one device is pointed there on the other.
    fs::remove_file(a.path().join("latest.md")).unwrap();
    symlink("notes/2026", a.path().join("latest.md")).unwrap();
    a.sync(&store);
    b.sync(&store);
    assert_eq!(link_target(&b, "latest.md").as_deref(), Some("notes/2026"));
}

/// A link from the drive (another device, a share participant, a hostile server) that would
/// point out of the folder, at an absolute path or into its bookkeeping is never made here, as
/// a link or as a file.
#[test]
fn a_link_from_the_drive_that_would_leave_the_folder_is_never_made() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a-badlink");
    let b = Device::new("dev-b-badlink");
    a.write("keep.txt", b"kept");
    a.sync(&store);
    let bad = [
        ("escape", "../../outside"),
        ("abs", "/etc/passwd"),
        ("deep/up", "../../.."),
        ("into", ".azlin/sync/root-id"),
        ("drive", "C:/Windows"),
        ("loop", "deep/../.."),
    ];
    put_links(&store, &bad);
    b.sync(&store);
    for (key, _) in bad {
        assert!(
            fs::symlink_metadata(b.path().join(key)).is_err(),
            "{key}: nothing is made here for it"
        );
    }
    assert_eq!(b.read("keep.txt").as_deref(), Some(&b"kept"[..]));
    // The entries stay on the drive as they are.
    let after = serde_json::to_value(index_of(&store)).unwrap();
    assert_eq!(after["files"]["escape"]["link"], "../../outside");
}

/// `d/up` goes to the folder itself, and `d/up/..` is then one step above it, where the words of the link say `d`. Each of the two
/// links is inside by its words. Together they lead to any file of the person, and a program that follows links (a preview, a copy, a save)
/// goes there.
#[test]
fn two_links_of_the_drive_that_lead_out_only_together_are_never_both_made() {
    let (up, secret) = (("d/up", ".."), ("report.txt", "d/up/../.ssh/id_ed25519"));
    for (nth, order) in [vec![vec![up, secret]], vec![vec![up], vec![secret]], vec![vec![secret], vec![up]]].into_iter().enumerate() {
        let store = S3Bucket::new();
        let (a, b) = (Device::new("dev-a-two"), Device::new("dev-b-two"));
        a.write("d/keep.txt", b"kept");
        a.sync(&store);
        for links in &order {
            put_links(&store, links);
            b.sync(&store);
        }
        assert_eq!(link_target(&b, "d/up").as_deref(), Some(".."), "order {nth}: alone it is harmless");
        assert_eq!(link_target(&b, "report.txt"), None, "order {nth}");
        assert!(fs::symlink_metadata(b.path().join("report.txt")).is_err(), "order {nth}: no file in its place either");
    }
    // A link that is there and harmless is not replaced by one that leads out.
    let store = S3Bucket::new();
    let (a, b) = (Device::new("dev-a-swap"), Device::new("dev-b-swap"));
    a.write("d/keep.txt", b"kept");
    a.sync(&store);
    put_links(&store, &[up, ("report.txt", "d/keep.txt")]);
    b.sync(&store);
    put_links(&store, &[secret]);
    b.sync(&store);
    assert_eq!(link_target(&b, "report.txt").as_deref(), Some("d/keep.txt"));
}

/// The folder can hold a link that the user made to another place. It is not synced, and no member sees it, but a member can guess
/// its name.
#[test]
fn a_link_of_the_drive_does_not_go_through_a_link_of_the_user_to_another_place() {
    let store = S3Bucket::new();
    let (a, b) = (Device::new("dev-a-through"), Device::new("dev-b-through"));
    a.write("notes/one.txt", b"1");
    a.sync(&store);
    b.sync(&store);
    let private = TempDir::new("azcloud-links-private");
    fs::write(private.path().join("tax.pdf"), "private").unwrap();
    symlink(private.path(), b.path().join("photos")).unwrap();
    symlink("photos", b.path().join("pictures")).unwrap();
    symlink("/no/such/disk", b.path().join("usb")).unwrap();
    symlink(b.path().join("notes"), b.path().join("same")).unwrap();
    put_links(
        &store,
        &[
            ("a.pdf", "photos/tax.pdf"),
            ("b.pdf", "pictures/tax.pdf"),
            ("notes/c.pdf", "../usb/tax.pdf"),
            ("d.pdf", "photos/not-there-yet.pdf"),
            ("fine.txt", "notes/one.txt"),
            ("later.txt", "notes/not-there-yet.txt"),
            ("round.txt", "same/one.txt"),
        ],
    );
    let report = b.sync(&store);
    for key in ["a.pdf", "b.pdf", "notes/c.pdf", "d.pdf"] {
        assert!(fs::symlink_metadata(b.path().join(key)).is_err(), "{key}");
        assert!(report.problems.iter().any(|p| p.key == key && p.code == Code::LinkRefused), "{key}: {:?}", report.problems);
    }
    for key in ["fine.txt", "later.txt", "round.txt"] {
        assert!(link_target(&b, key).is_some(), "{key}: {:?}", report.problems);
    }
}
