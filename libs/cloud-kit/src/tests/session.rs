//! What an app keeps for an Azlin drive: the drives-file entry (no secret) and the keyring's
//! session (the drive token and the current credentials).

use azul_storage::{
    config::{DriveAuth, DriveLocation},
    Credentials,
};

use super::{bundle, S3, TOKEN};
use crate::{AzlinSession, DriveBundle};

/// 2026-10-08T21:15:00Z in seconds since 1970.
const EXPIRES: u64 = 1_791_494_100;

fn parsed() -> DriveBundle {
    DriveBundle::parse(&bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa")).unwrap()
}

#[test]
fn a_bundle_is_a_drives_file_entry_under_the_users_name_without_a_secret() {
    let drive = parsed();
    let entry = drive.entry_named("My cloud", "http://ignored.example");
    assert_eq!(entry.id, "d_1");
    assert_eq!(entry.name, "My cloud");
    match &entry.location {
        DriveLocation::S3 {
            endpoint,
            bucket,
            path_style,
            auth,
            ..
        } => {
            assert_eq!(endpoint, S3);
            assert_eq!(bucket, "d-1");
            assert!(*path_style);
            assert_eq!(
                auth,
                &DriveAuth::Azlin {
                    drive_id: "d_1".to_string(),
                    account_url: TOKEN.to_string(),
                    encrypted: false,
                    key_id: None,
                }
            );
        }
        other => panic!("not an S3 drive: {other:?}"),
    }
    let text = format!("{entry:?}");
    assert!(!text.contains("secret-of-AKID1") && !text.contains("dt_f.0.aaa"), "{text}");
}

#[test]
fn a_bundle_keeps_the_node_list_and_the_failover_without_duplicates() {
    let text = bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa").replace(
        r#""failover": [], "nodes": []"#,
        r#""failover": ["http://127.0.0.1:9001", "http://127.0.0.1:9002"],
           "nodes": [{"name": "n1", "url": "http://127.0.0.1:9001", "ready": true},
                     {"name": "n3", "public_url": "http://127.0.0.1:9003"}]"#,
    );
    let drive = DriveBundle::parse(&text).unwrap();
    assert_eq!(drive.nodes.len(), 2);
    assert_eq!(drive.nodes[0]["name"], "n1");
    assert_eq!(drive.failover.len(), 2);
    assert_eq!(
        drive.node_urls(),
        vec![
            "http://127.0.0.1:9001",
            "http://127.0.0.1:9003",
            "http://127.0.0.1:9002"
        ]
    );
    assert!(parsed().node_urls().is_empty());
}

#[test]
fn a_bundle_without_its_token_servers_address_gets_the_one_it_came_from() {
    let text = bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa")
        .replace(&format!("\"account_url\": \"{TOKEN}\""), "\"account_url\": \"\"");
    let drive = DriveBundle::parse(&text).unwrap();
    let entry = drive.entry_named("Cloud", "http://127.0.0.1:8081");
    // The id only: the address the entry carries is read by the one resolver (X-DELTA-STRUCT3-11).
    assert_eq!(entry.azlin(), Some("d_1"));
}

#[test]
fn the_session_round_trips_through_the_keyring_and_reads_as_plain_credentials() {
    let session = parsed().session();
    assert_eq!(session.drive_id, "d_1");
    assert_eq!(session.drive_token.as_str(), "dt_f.0.aaa");
    assert_eq!(session.expires_at, Some(EXPIRES));
    let secret = session.to_keyring_secret();
    assert_eq!(AzlinSession::from_keyring_secret(&secret).unwrap(), session);
    // An app without the kit (azlin-storage alone) opens the bucket with what the session holds.
    assert_eq!(
        Credentials::from_keyring_secret(&secret).unwrap(),
        Credentials::new("AKID1", "secret-of-AKID1").with_session_token("session-of-AKID1")
    );
    assert_eq!(session.credentials(), Credentials::from_keyring_secret(&secret).unwrap());
    let text = format!("{session:?}");
    assert!(
        !text.contains("dt_f.0.aaa")
            && !text.contains("secret-of-AKID1")
            && !text.contains("session-of-AKID1"),
        "{text}"
    );
    assert!(AzlinSession::from_keyring_secret("not a session").is_err());
}

#[test]
fn credentials_are_refreshed_an_hour_before_they_run_out() {
    let session = parsed().session();
    assert!(!session.needs_refresh(EXPIRES - 2 * 3600));
    assert!(session.needs_refresh(EXPIRES - 1800));
    assert!(session.needs_refresh(EXPIRES + 1));
    assert!(session.is_valid_at(EXPIRES - 1800));
    assert!(!session.is_valid_at(EXPIRES));
}

#[test]
fn long_lived_keys_never_need_a_refresh() {
    let mut session = parsed().session();
    session.expires_at = None;
    assert!(!session.needs_refresh(u64::MAX / 2));
    assert!(session.is_valid_at(u64::MAX / 2));
}

/// A drive being recovered keeps only its drive token while the token server's notice runs:
/// the entry reads back as that token for finishing the recovery, and never as credentials.
#[test]
fn a_recovering_drives_entry_reads_back_its_drive_token_alone() {
    let pending = AzlinSession {
        drive_id: String::from("d_1"),
        drive_token: crate::DriveToken::new("dt_f.0.aaa"),
        access_key_id: String::new(),
        secret_access_key: String::new(),
        session_token: None,
        expires_at: Some(0),
        grant: crate::Grant::ReadWrite,
    };
    let secret = pending.to_keyring_secret();
    assert!(
        AzlinSession::from_keyring_secret(&secret).is_err(),
        "no credentials: the entry opens no bucket"
    );
    let read = AzlinSession::from_keyring_secret_without_credentials(&secret).unwrap();
    assert_eq!((read.drive_id.as_str(), read.drive_token.as_str()), ("d_1", "dt_f.0.aaa"));
    assert!(AzlinSession::from_keyring_secret_without_credentials("not a session").is_err());
}
