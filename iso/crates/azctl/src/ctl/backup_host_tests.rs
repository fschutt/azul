//! The two files of a backup host: their text, their mode, and what they never do.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use azlin_proto::creds::Perms;

fn key(rights: &KeyRights) -> HostKey<'_> {
    HostKey {
        endpoint: "https://s1.example.net",
        bucket: "d-abc123",
        rights,
        access_key_id: "AZKTESTTESTTESTTEST",
        secret_access_key: "not-a-real-secret",
        expires_at: azlin_proto::units::UnixSecs::new(1_800_000_000),
    }
}

fn web1() -> KeyRights {
    KeyRights::new(Perms::Wo, Some("backups/web1")).unwrap()
}

/// The sample azul's `libs/cloud-kit/src/token/keys_test.rs` holds its own files to, letter for
/// letter: a change here is a change there, or `azdrive` reads two forms.
#[test]
fn the_two_files_are_the_written_sample() {
    let rights = web1();
    assert_eq!(
        link_text(&key(&rights)),
        r#"{
  "version": 1,
  "drive": "d_abc123",
  "endpoint": "https://s1.example.net",
  "region": "us-east-1",
  "bucket": "d-abc123",
  "path_style": true,
  "prefix": "backups/web1/",
  "rights": "wo"
}
"#
    );
    assert_eq!(
        credentials_text(&key(&rights)),
        r#"{
  "access_key_id": "AZKTESTTESTTESTTEST",
  "secret_access_key": "not-a-real-secret",
  "expire": 1800000000
}
"#
    );
    assert!(!link_text(&key(&rights)).contains("secret"));
}

#[test]
fn the_files_are_the_owner_s_alone_and_replace_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("web1");
    let rights = web1();
    let place = Place::new(&dir).unwrap();
    let [link, creds] = place.write(&key(&rights)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&link).unwrap(),
        link_text(&key(&rights))
    );
    #[cfg(unix)]
    for (path, want) in [(&dir, 0o700), (&link, 0o600), (&creds, 0o600)] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, want, "{}: {mode:o}", path.display());
    }
    // a second run into the same folder is refused before a key is made
    let err = Place::new(&dir).unwrap_err().to_string();
    assert!(err.contains("is there already"), "{err}");
    // one file alone is enough, and a dangling link counts
    for name in [LINK_FILE, CREDENTIALS_FILE] {
        let other = tmp.path().join(format!("only-{name}"));
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join(name), "mine").unwrap();
        assert!(Place::new(&other).is_err(), "{name}");
        assert_eq!(std::fs::read_to_string(other.join(name)).unwrap(), "mine");
    }
    #[cfg(unix)]
    {
        let linked = tmp.path().join("linked");
        std::fs::create_dir(&linked).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("nowhere"), linked.join(CREDENTIALS_FILE))
            .unwrap();
        assert!(Place::new(&linked).is_err());
    }
}

/// A file that appears between the look and the write stays as it is, and the half that was
/// written is taken away, so that nobody finds a key without its link.
#[test]
fn a_file_that_appears_meanwhile_stays_and_the_other_half_goes() {
    let tmp = tempfile::tempdir().unwrap();
    let rights = web1();
    let place = Place::new(tmp.path()).unwrap();
    std::fs::write(tmp.path().join(LINK_FILE), "mine").unwrap();
    assert!(place.write(&key(&rights)).is_err());
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(LINK_FILE)).unwrap(),
        "mine"
    );
    assert!(!tmp.path().join(CREDENTIALS_FILE).exists());
}
