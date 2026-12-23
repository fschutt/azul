//! A device that leaves a drive by itself, and the bridge that a device makes.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_storage::{config::DrivesFile, testing::TempDir, Method};

use super::{
    account::{answer, factory},
    header, json as reply, keyring_holding, Fake, Shared, TOKEN,
};
use crate::{
    account::{read_grant, store_grant, Account, AccountFile, JoinCode, Leaving, Left},
    state::StateDir,
    token::TokenServer,
};

/// A device `bridge-k7m2p9qx-m_1` of the drive `d_k3f9`, in a state folder of its own.
fn device(dir: &TempDir) -> StateDir {
    let state = StateDir::open(dir.path()).unwrap();
    let grant = read_grant(&answer("dt_f.0.a"), TOKEN, "bridge-k7m2p9qx-m_1", 100).unwrap();
    store_grant(&state, &grant).unwrap();
    state
}

/// A token server that answers every call with the first of `answers`, and nothing when there is none.
fn server(answers: &[(u16, &str)]) -> Arc<Fake> {
    let left: Mutex<Vec<(u16, String)>> = Mutex::new(answers.iter().rev().map(|(s, b)| (*s, b.to_string())).collect());
    Fake::new(move |_, _| match left.lock().unwrap().pop() {
        Some((status, body)) => Ok(reply(status, &body)),
        None => Err(String::from("no network")),
    })
}

fn of(state: &StateDir, fake: &Arc<Fake>) -> Account {
    Account::open(state, TOKEN, factory(fake), Some("d_k3f9")).unwrap()
}

#[test]
fn a_device_leaves_with_its_own_session_and_nothing_of_the_drive_stays() {
    let dir = TempDir::new("kit-leave");
    let state = device(&dir);
    Account::mark_leaving(&state, "d_k3f9", Leaving::NotAsked).unwrap();
    let fake = server(&[(200, r#"{"removed": "bridge-k7m2p9qx-m_1"}"#)]);
    assert_eq!(of(&state, &fake).leave().unwrap(), Left::Now);
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Delete);
    assert_eq!(calls[0].url, format!("{TOKEN}/v1/drives/d_k3f9/members/bridge-k7m2p9qx-m_1"));
    assert_eq!(header(&calls[0], "authorization"), Some("Bearer dt_f.0.a"));
    assert!(AccountFile::load(&state.account_file()).unwrap().drives.is_empty());
    assert!(DrivesFile::load(&state.drives_file()).unwrap().get("d_k3f9").is_none());
    assert_eq!(state.secrets().get(&crate::secrets::drive_token_entry("d_k3f9")).unwrap(), None);
    assert_eq!(state.secrets().get(&crate::secrets::credentials_entry("d_k3f9")).unwrap(), None);
}

#[test]
fn a_session_that_the_token_server_takes_no_more_has_left() {
    for (status, body) in [
        (401, r#"{"error": "credentials_revoked", "message": "this device was removed from the drive"}"#),
        (404, r#"{"error": "no_such_member", "message": "no such device"}"#),
    ] {
        let dir = TempDir::new("kit-left-before");
        let state = device(&dir);
        assert_eq!(of(&state, &server(&[(status, body)])).leave().unwrap(), Left::Before);
        assert!(AccountFile::load(&state.account_file()).unwrap().drives.is_empty(), "{body}");
    }
}

#[test]
fn without_a_final_word_the_device_still_leaves_and_nothing_opens_the_drive() {
    let dir = TempDir::new("kit-leaving");
    let state = device(&dir);
    Account::mark_leaving(&state, "d_k3f9", Leaving::NotAsked).unwrap();
    assert!(Account::open(&state, TOKEN, factory(&server(&[])), None).is_err(), "it is not the drive of this device");
    // Refused for another reason: that is not "ended".
    let refused = of(&state, &server(&[(409, r#"{"error": "own_member", "message": "its own"}"#)])).leave();
    assert!(refused.is_err());
    Account::mark_leaving(&state, "d_k3f9", Leaving::NotEnded(String::from("its own"))).unwrap();
    let leaving = Account::leaving(&state).unwrap();
    assert_eq!(leaving.len(), 1);
    assert_eq!(leaving[0].leaving, Some(Leaving::NotEnded(String::from("its own"))));
    // It does not become the current one again either.
    Account::go_back_to(&state, "d_k3f9").unwrap();
    assert_eq!(AccountFile::load(&state.account_file()).unwrap().current, None);
    // A refresh of before that ends now does not take the drive back.
    let late = read_grant(&answer("dt_f.1.b"), TOKEN, "bridge-k7m2p9qx-m_1", 200).unwrap();
    store_grant(&state, &late).unwrap();
    let file = AccountFile::load(&state.account_file()).unwrap();
    assert!(file.get(None).is_none());
    assert_eq!(Account::leaving(&state).unwrap().len(), 1);
    // The session is needed to leave: a new one of the same drive does not push it out.
    let code = JoinCode {
        drive_id: String::from("d_k3f9"),
        drive_token: String::from("dt_m.0.joins"),
        member: String::from("bridge-aaaaaaaa-m_1"),
        name: String::from("Photos"),
        token_url: String::from(TOKEN),
        key_seal: None,
        key_id: None,
    };
    let fake = server(&[]);
    assert!(Account::join(&state, TOKEN, factory(&fake), &code).is_err());
    assert!(fake.calls().is_empty(), "the code is not spent");
    // The token server answers: it has the newest token.
    let fake = server(&[(200, r#"{"removed": "bridge-k7m2p9qx-m_1"}"#)]);
    assert_eq!(of(&state, &fake).leave().unwrap(), Left::Now);
    assert_eq!(header(&fake.calls()[0], "authorization"), Some("Bearer dt_f.1.b"));
}

#[test]
fn a_bridge_is_made_as_one_and_a_server_that_makes_a_device_of_it_takes_it_out_again() {
    let dir = TempDir::new("kit-bridge");
    let keyring = keyring_holding(&dir, "dt_f.0.aaa");
    let fake = server(&[(201, r#"{"member": "bridge-k7m2p9qx-m_1", "drive_token": "dt_m.0.joins"}"#)]);
    let transport = Shared(fake.clone());
    let there = TokenServer::new(TOKEN, &transport).unwrap().with_retry_pause(Duration::ZERO);
    let code = keyring.invite_bridge(&there, "d_1", "Azlin Bridge").unwrap();
    assert_eq!((code.member.as_str(), code.drive_token.as_str()), ("bridge-k7m2p9qx-m_1", "dt_m.0.joins"));
    let asked: serde_json::Value = serde_json::from_slice(&fake.calls()[0].body).unwrap();
    assert_eq!(asked, serde_json::json!({ "kind": "bridge" }));

    let old = server(&[(201, r#"{"member": "m_2", "drive_token": "dt_m.0.joins"}"#), (200, r#"{"removed": "m_2"}"#)]);
    let transport = Shared(old.clone());
    let there = TokenServer::new(TOKEN, &transport).unwrap().with_retry_pause(Duration::ZERO);
    assert!(keyring.invite_bridge(&there, "d_1", "Azlin Bridge").is_err());
    let last = old.calls().pop().unwrap();
    assert_eq!((last.method, last.url), (Method::Delete, format!("{TOKEN}/v1/drives/d_1/members/m_2")));
}
