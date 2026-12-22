//! "Backup servers...": the form, the list, and what is written where.

use azcloud_kit::{DriveKey, HostKey};
use azul_storage::testing::TempDir;
use zeroize::Zeroizing;

use super::*;

fn key(id: &str, rights: &str, prefix: &str, expires: Option<u64>) -> DriveKey {
    DriveKey {
        access_key_id: id.to_string(),
        rights: rights.to_string(),
        prefix: prefix.to_string(),
        created: None,
        expires,
    }
}

fn files(secret: &str) -> HostFiles {
    let entry = DriveEntry {
        id: String::from("s3-1"),
        name: String::from("Team"),
        location: DriveLocation::S3 {
            endpoint: String::from("https://s3.example.net"),
            region: String::from("auto"),
            bucket: String::from("team"),
            path_style: true,
            auth: DriveAuth::Keyring,
        },
    };
    let key = HostKey {
        access_key_id: String::from("AK"),
        secret_access_key: Zeroizing::new(secret.to_string()),
        prefix: String::from("backups/web1/"),
        expires: None,
    };
    host_files(&entry, &key).expect("a bucket")
}

#[test]
fn the_list_holds_the_servers_and_no_other_key() {
    let hosts = hosts_of(&[
        key("K3", "wo", "backups/web2/", Some(9)),
        key("K1", "rw", "", Some(9)),
        key("K2", "wo", "backups/web1/", Some(5)),
        key("K4", "ro", "backups/web3/", Some(9)),
        key("K5", "wo", "backups/", Some(9)),
    ]);
    let names: Vec<_> = hosts
        .iter()
        .map(|h| (h.name.as_str(), h.key_id.as_str()))
        .collect();
    assert_eq!(names, [("web1", "K2"), ("web2", "K3")]);
}

#[test]
fn the_newest_backup_of_a_server_is_the_one_with_the_latest_name() {
    let dir = TempDir::new("backup-host-last");
    let raw = azul_storage::LocalDrive::without_manifest(dir.path().to_path_buf());
    assert_eq!(last_backup(&raw, "web1"), None);
    for key in [
        "backups/web1/shop/20261220T031500Z.pgdump.azb",
        "backups/web1/shop/20261221T031500Z.pgdump.azb",
        "backups/web1/www/20261219T031500Z.dir.azb",
        // a pack, a record and another server's say nothing of this one
        "backups/web1/www/data/20261222T031500Z-1-ab.azb",
        "backups/web1/shop/20261222T031500Z.pgdump.0123456789abcdef.by",
        "backups/web2/shop/20261223T031500Z.pgdump.azb",
    ] {
        raw.put(key, b"AZBK").expect("stored");
    }
    let last = last_backup(&raw, "web1").map(iso8601);
    assert_eq!(last.as_deref(), Some("2026-12-21T03:15:00Z"));
    assert_eq!(last_backup(&raw, "../web2"), None);
}

#[test]
fn the_form_says_what_is_missing_before_a_key_is_made() {
    let mut d = HostsDialog::new("d1", false);
    assert_eq!(d.folder(), Err("azdrive-hosts-bad-name"));
    d.name = String::from("../web1");
    assert_eq!(d.folder(), Err("azdrive-hosts-bad-name"));
    d.name = String::from(" web1 ");
    assert_eq!(d.folder().as_deref(), Ok("backups/web1/"));
    // two servers with one name would share a folder, and one could not tell its backups from the other's
    d.hosts = Some(hosts_of(&[key("K", "wo", "backups/Web1/", None)]));
    assert_eq!(d.folder(), Err("azdrive-hosts-name-taken"));

    let mut foreign = HostsDialog::new("d2", true);
    foreign.name = String::from("web1");
    assert_eq!(foreign.folder(), Err("azdrive-hosts-key-missing"));
    foreign.key_id = String::from("AK");
    foreign.secret = Zeroizing::new(String::from(" "));
    assert_eq!(foreign.folder(), Err("azdrive-hosts-key-missing"));
    foreign.secret = Zeroizing::new(String::from("s"));
    assert_eq!(foreign.folder().as_deref(), Ok("backups/web1/"));
}

#[test]
fn the_files_go_into_a_new_folder_that_only_this_user_reads() {
    let dir = TempDir::new("backup-host-files");
    let folder = write_files(dir.path(), "web1", &files("not-a-real-secret")).expect("written");
    assert_eq!(folder, dir.path().join("web1"));
    let mut names: Vec<_> = std::fs::read_dir(&folder)
        .expect("the folder")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["credentials.json", "drive.json"],
        "and nothing half written beside them"
    );
    let link = std::fs::read_to_string(folder.join("drive.json")).expect("drive.json");
    assert!(
        link.contains("\"rights\": \"wo\"") && !link.contains("not-a-real-secret"),
        "{link}"
    );
    #[cfg(unix)]
    for (path, want) in [
        (folder.clone(), 0o700),
        (folder.join("drive.json"), 0o600),
        (folder.join("credentials.json"), 0o600),
    ] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .expect("there")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, want, "{}: {mode:o}", path.display());
    }

    // a folder that is there is somebody's, also an empty one: nothing in it changes
    let again = write_files(dir.path(), "web1", &files("another"));
    assert_eq!(again, Err("azdrive-hosts-folder-there"));
    let kept = std::fs::read_to_string(folder.join("credentials.json")).expect("credentials.json");
    assert!(
        kept.contains("not-a-real-secret"),
        "the first server's key is still its own"
    );
    let nowhere = write_files(&dir.path().join("gone"), "web1", &files("x"));
    assert_eq!(nowhere, Err("azdrive-hosts-not-written"));
}

/// The menu offers it for buckets of the user's own, not for a folder of this computer and not for a
/// share, whose keys are its owner's to give.
#[test]
fn only_a_bucket_of_one_s_own_has_backup_servers() {
    let entry = |location| DriveEntry {
        id: String::from("x"),
        name: String::from("x"),
        location,
    };
    let s3 = |auth| {
        entry(DriveLocation::S3 {
            endpoint: String::from("https://s3.example.net"),
            region: String::from("auto"),
            bucket: String::from("b"),
            path_style: true,
            auth,
        })
    };
    assert!(offered(&s3(DriveAuth::Keyring)));
    let link = DriveAuth::AccessLink {
        link: String::from("l"),
        prefix: String::from("p/"),
        can_write: true,
    };
    assert!(!offered(&s3(link)));
    assert!(!offered(&entry(DriveLocation::Local {
        root: String::from("/x")
    })));
}
