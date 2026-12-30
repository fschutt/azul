//! The bridge leaves a drive: it says "ended" only after the token server did. Nothing here turns a bridge off that is on:
//! that would touch the login items of the computer.

use std::{cell::RefCell, io::Read as _};

use azcloud_kit::account::{read_grant, store_grant};
use azul_storage::testing::TempDir;

use super::*;

/// A token server that answers every call with `status` and `body`: its address.
fn token_server(status: u16, body: &'static str) -> String {
    let listener = net::bind_loopback(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let (mut head, mut byte) = (Vec::new(), [0u8]);
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let answer = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            // drop: a client that has gone away reads no answer
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// A bridge in `dir` that is a device of each of `drives`, the last one served.
fn device_of_drives(dir: &TempDir, drives: &[&str], token_url: &str) -> (Options, StateDir) {
    let options = Options { state_dir: Some(dir.0.clone()), ..Default::default() };
    let state = StateDir::open(&dir.0).unwrap();
    for drive in drives {
        let answer = serde_json::json!({
            "drive": {"id": drive, "name": "Ann's drive", "location": {"kind": "s3", "endpoint": "http://127.0.0.1:9000",
                "region": "us-east-1", "bucket": "d-1", "path_style": true,
                "auth": {"type": "azlin", "drive_id": drive, "account_url": ""}}},
            "credentials": {"access_key_id": "AZTKEY", "secret_access_key": "sesame", "session_token": "st",
                "expires_at": "2026-10-08T21:00:00Z"},
            "failover": [], "nodes": [], "quota_bytes": 1, "read_only": false, "drive_token": "dt_f.0.a", "tier": "100GB",
        });
        store_grant(&state, &read_grant(&answer, token_url, "bridge-k7m2p9qx-m_1", 100).unwrap()).unwrap();
    }
    (options, state)
}

fn nobody(_: &DriveRecord) -> DeviceEnd {
    DeviceEnd::Failed(String::from("this computer has no session of the drive"))
}

#[test]
fn a_bridge_that_was_never_set_up_leaves_nothing_and_makes_no_folder() {
    let dir = TempDir::new("bridge-leave-none");
    let state = dir.0.join("not-there");
    let options = Options { state_dir: Some(state.clone()), ..Default::default() };
    assert_eq!(leave(&options, "d_1", OffWith::NoMail, &nobody), Ok(Leave::NotThere));
    assert_eq!(leaving(&options), Ok(Vec::new()));
    assert!(leave_again(&options, &nobody).is_ok());
    assert!(!state.exists());
}

#[test]
fn it_has_left_when_the_token_server_says_so() {
    for (status, body) in [
        (200, r#"{"removed": "bridge-k7m2p9qx-m_1"}"#),
        (401, r#"{"error": "credentials_revoked", "message": "this device was removed from the drive"}"#),
    ] {
        let dir = TempDir::new("bridge-leave");
        let (options, state) = device_of_drives(&dir, &["d_1", "d_2"], &token_server(status, body));
        // d_1 is not the one it serves: it is on, and stays so.
        let swaps = SwapRecords::folder_of(&dir.0, &swaps_label("d_1"));
        std::fs::create_dir_all(&swaps).unwrap();
        assert_eq!(leave(&options, "d_1", OffWith::NoMail, &nobody), Ok(Leave::Ended), "{status}");
        let file = AccountFile::load(&state.account_file()).unwrap();
        assert_eq!(file.drives.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["d_2"]);
        assert_eq!(file.get(None).map(|d| d.id.as_str()), Some("d_2"));
        assert!(!swaps.exists());
    }
}

#[test]
fn without_an_answer_it_is_still_leaving_and_asks_again() {
    let dir = TempDir::new("bridge-leaving");
    let nobody_there = net::bind_loopback(0).unwrap().local_addr().unwrap().port();
    let (options, state) = device_of_drives(&dir, &["d_1", "d_2"], &format!("http://127.0.0.1:{nobody_there}"));
    let asked = RefCell::new(0);
    let by_device = |_: &DriveRecord| {
        *asked.borrow_mut() += 1;
        DeviceEnd::NotAsked
    };
    let Ok(Leave::Pending(why)) = leave(&options, "d_1", OffWith::NoMail, &by_device) else { panic!("it has not ended") };
    assert_eq!(*asked.borrow(), 0, "the device has the same network");
    let waits = leaving(&options).unwrap();
    assert_eq!(waits.len(), 1);
    assert_eq!((waits[0].id.as_str(), &waits[0].leaving), ("d_1", &Some(Leaving::NotEnded(why))));
    assert!(state.secrets().get(&azcloud_kit::secrets::drive_token_entry("d_1")).unwrap().is_some(), "it can still ask");
    assert_eq!(AccountFile::load(&state.account_file()).unwrap().get(None).map(|d| d.id.as_str()), Some("d_2"));
    assert_eq!(device_of(&options, "d_1"), Device::OfAnother(String::from("d_2")));
}

/// A session that is refused for another reason: the device the bridge belongs to takes it out, or it stays "leaving".
#[test]
fn its_device_ends_what_its_own_session_cannot() {
    let refused = r#"{"error": "own_member", "message": "this device's own member"}"#;
    let dir = TempDir::new("bridge-leave-by-device");
    let (options, _) = device_of_drives(&dir, &["d_1", "d_2"], &token_server(409, refused));
    let Ok(Leave::Pending(why)) = leave(&options, "d_1", OffWith::NoMail, &nobody) else { panic!("it has not ended") };
    assert!(why.contains("own member") && why.contains("no session of the drive"), "{why}");
    let asked = RefCell::new(Vec::new());
    let by_device = |record: &DriveRecord| {
        asked.borrow_mut().push((record.id.clone(), record.member.clone()));
        DeviceEnd::Ended
    };
    assert!(leave_again(&options, &by_device).is_ok());
    assert_eq!(*asked.borrow(), [(String::from("d_1"), String::from("bridge-k7m2p9qx-m_1"))]);
    assert_eq!(leaving(&options), Ok(Vec::new()));
}

/// Nobody could be asked: that is not "it is no device", which would make a second one.
#[test]
fn what_the_bridge_is_to_a_drive_can_be_unknown() {
    let dir = TempDir::new("bridge-device-of");
    let nobody_there = net::bind_loopback(0).unwrap().local_addr().unwrap().port();
    let nobody_there = format!("http://127.0.0.1:{nobody_there}");
    let (options, _) = device_of_drives(&dir, &["d_1"], &nobody_there);
    assert!(matches!(device_at(&options, "d_1", Some(nobody_there)), Device::NotKnown(why) if !why.is_empty()));
    let removed = token_server(401, r#"{"error": "credentials_revoked", "message": "removed"}"#);
    assert_eq!(device_at(&options, "d_1", Some(removed)), Device::No);
    let empty = TempDir::new("bridge-device-of-none");
    assert_eq!(device_of(&Options { state_dir: Some(empty.0.clone()), ..Default::default() }, "d_1"), Device::No);
}

/// A new drive that does not come to be: the bridge has the drive of before again. Nothing serves here, so nothing starts.
#[test]
fn a_set_up_that_fails_leaves_the_drive_of_before() {
    let dir = TempDir::new("bridge-set-up-fails");
    let nobody_there = net::bind_loopback(0).unwrap().local_addr().unwrap().port();
    let token_url = format!("http://127.0.0.1:{nobody_there}");
    let (options, state) = device_of_drives(&dir, &["d_1"], &token_url);
    let options = Options { keyring: Some(String::from("file")), ..options };
    let code = JoinCode {
        drive_id: String::from("d_2"),
        drive_token: String::from("dt_m.0.joins"),
        member: String::from("bridge-aaaaaaaa-m_1"),
        name: String::from("Azlin Bridge"),
        token_url: token_url.clone(),
        key_seal: None,
        key_id: None,
    };
    assert!(set_up_at(&options, Some(&code), &nobody, Some(token_url)).is_err());
    assert_eq!(AccountFile::load(&state.account_file()).unwrap().get(None).map(|d| d.id.as_str()), Some("d_1"));
}

#[test]
fn a_port_of_another_program_is_changed_and_the_free_ones_stay() {
    let mut config = BridgeConfig::new("ann@example.org");
    let (free, theirs) = (net::bind_loopback(0).unwrap(), net::bind_loopback(0).unwrap());
    let number = |listener: &std::net::TcpListener| listener.local_addr().unwrap().port();
    let (kept, taken) = (number(&free), number(&theirs));
    drop(free);
    (config.imap_port, config.smtp_port) = (kept, taken);
    let changed = free_ports(&mut config);
    assert!(changed.contains(&NewPort { server: Server::Smtp, before: taken, now: config.smtp_port }), "{changed:?}");
    assert!(changed.iter().all(|port| port.server != Server::Imap), "{changed:?}");
    assert_eq!(config.imap_port, kept);
    assert_ne!(config.smtp_port, taken);
    let mut all = vec![config.imap_port, config.smtp_port, config.dav_port, config.pim_port];
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 4, "{config:?}");
}

/// Anna signs the bridge out before she sells the computer. A bridge that serves has the account open, so it ends first.
#[test]
fn a_bridge_signs_out_only_when_none_serves() {
    let dir = TempDir::new("bridge-sign-out");
    let options = Options {
        command: String::from("sign-out"),
        state_dir: Some(dir.0.clone()),
        keyring: Some(String::from("file")),
        ..Options::default()
    };
    let serves = single::claim(&dir.0).unwrap();
    assert!(run(&options).is_err());
    drop(serves);
    assert_eq!(run(&options).is_ok(), cfg!(feature = "encryption"), "it is in no account, so there is nothing to end");
}
