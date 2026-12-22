use std::sync::Mutex;

use azproxy::server_program::DOMAIN;
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, sign, SigningKeys},
    Policy,
};
use azul_storage::{testing::TempDir, transport::HttpReply};

use super::*;

const NOW: i64 = 1_797_900_000;

fn keys() -> SigningKeys {
    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1
}

fn hex(keys: &SigningKeys) -> String {
    keys.verify_keys().to_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

fn list(serial: u64) -> String {
    let mut text = format!("azlin-mail-server 1\nprogram stalwart\nserial {serial}\nissued {NOW}\nversion v1.9.0\ntool v2.0.1\n");
    for triple in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        for program in ["server", "tool"] {
            text.push_str(&format!("file {program} {triple} {} 10 https://github.com/x/{program}\n", "a".repeat(64)));
        }
    }
    text
}

fn signature(keys: &SigningKeys, text: &str) -> Vec<u8> {
    sign(&Policy::strongest(), keys, DOMAIN, text.as_bytes(), &mut OsRng).unwrap().to_bytes()
}

/// The host of the list: the two files, and the addresses that were asked.
struct Host {
    text: String,
    signature: Vec<u8>,
    asked: Mutex<Vec<String>>,
}

impl Host {
    fn new(keys: &SigningKeys, text: &str) -> Host {
        Host { text: text.to_string(), signature: signature(keys, text), asked: Mutex::new(Vec::new()) }
    }
}

impl Transport for Host {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        let body = match call.url.as_str() {
            "https://tools.azlin.io/install/stalwart/manifest" => self.text.clone().into_bytes(),
            "https://tools.azlin.io/install/stalwart/manifest.sig" => self.signature.clone(),
            other => return Err(format!("not asked for: {other}")),
        };
        Ok(HttpReply { status: 200, headers: Vec::new(), body })
    }
}

#[test]
fn a_signed_list_is_taken_kept_and_checked_again_from_the_disk() {
    let (dir, keys) = (TempDir::new("mail-release"), keys());
    let key = hex(&keys);
    let got = fetch_with(Some(&key), &Host::new(&keys, &list(5)), dir.path(), 0, NOW).unwrap();
    assert_eq!((got.serial, got.release.stalwart.as_str()), (5, "v1.9.0"));
    assert_eq!(load_with(Some(&key), dir.path(), NOW), Some(got));
    // a list that was changed on the disk is no list
    let path = dir.path().join(LIST_FILE);
    std::fs::write(&path, list(5).replace("v1.9.0", "v1.9.1")).unwrap();
    assert_eq!(load_with(Some(&key), dir.path(), NOW), None);
}

#[test]
fn a_list_of_another_key_or_with_a_lower_serial_changes_nothing() {
    let (dir, own, other) = (TempDir::new("mail-release"), keys(), keys());
    let key = hex(&own);
    assert_eq!(fetch_with(Some(&key), &Host::new(&other, &list(5)), dir.path(), 0, NOW), None);
    assert_eq!(fetch_with(Some(&key), &Host::new(&own, &list(5)), dir.path(), 6, NOW), None, "6 was seen");
    let mut changed = Host::new(&own, &list(5));
    changed.text = list(5).replace("v1.9.0", "v1.8.0");
    assert_eq!(fetch_with(Some(&key), &changed, dir.path(), 0, NOW), None, "the text is not the signed one");
    assert!(!dir.path().join(LIST_FILE).exists() && load_with(Some(&key), dir.path(), NOW).is_none());
}

#[test]
fn a_build_without_the_release_key_asks_nothing() {
    let (dir, keys) = (TempDir::new("mail-release"), keys());
    let host = Host::new(&keys, &list(5));
    assert_eq!(fetch_with(None, &host, dir.path(), 0, NOW), None);
    assert!(host.asked.lock().unwrap().is_empty());
}

#[test]
fn the_list_is_at_our_own_host_and_only_the_way_to_our_own_hosts_goes_there() {
    use azul_storage::trust::{admits, TrustClass};
    for url in addresses() {
        assert!(admits(TrustClass::Azlin, &url, false).is_ok(), "{url}");
        assert!(admits(TrustClass::Foreign, &url, false).is_err(), "{url}: the transport of the other requests refuses it");
    }
}
