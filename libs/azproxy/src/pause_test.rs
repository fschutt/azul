use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands,
    control::trust,
    proxylist::{accept as take_list, sign as sign_list, Member, ProxyList},
    records::{fingerprint, generate_control_key, public_text},
};

const NOW: u64 = 1_800_000_000;
const HOST: &str = "site.example.org";
const DAYS: u64 = 30;

fn word(paused: bool, issued: u64) -> Pause {
    Pause { network: "main".to_string(), host: HOST.to_string(), paused, issued }
}

/// A server that trusts the owner and is in the network `main`. It has no site.
fn bench() -> (TempDir, Store, SigningKeys) {
    let dir = TempDir::new("azproxy-pause");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = Store::new(dir.path().join("a"));
    commands::keygen(store.root(), &mut Vec::new()).unwrap();
    trust(&store, &public_text(&public), false).unwrap();
    let id = fingerprint(&store.bridge_public().unwrap());
    let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: vec![Member { name: "a".to_string(), id, addresses: vec!["203.0.113.1".parse().unwrap()], place: None, port: None }] };
    take_list(&store, &sign_list(&list, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    (dir, store, owner)
}

fn take(store: &Store, owner: &SigningKeys, pause: &Pause) -> Result<Option<Pause>, Failure> {
    accept(store, &sign(pause, owner, NOW, &mut OsRng).unwrap(), NOW, DAYS)
}

fn code(result: Result<Option<Pause>, Failure>) -> String {
    result.err().map_or_else(|| "taken".to_string(), |failure| failure.code.to_string())
}

#[test]
fn the_text_is_read_back_and_no_other_way_to_write_it_is() {
    let body = word(true, NOW).body();
    assert_eq!(Pause::parse_body(&body).unwrap(), word(true, NOW));
    for bad in [body.replace("yes", "maybe"), body.replace("yes", "YES"), body.replace("issued 1", "issued 01"), format!("{body}x\n"), body.replace(HOST, "../etc"), body.replace("main", "a b"), body.replace("azproxy-pause 1", "azproxy-pause 2"), body.trim_end().to_string(), String::new()] {
        assert!(Pause::parse_body(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_server_without_the_site_keeps_the_word_and_the_later_one_counts() {
    let (_dir, store, owner) = bench();
    assert_eq!(since(store.root(), HOST), None);
    assert_eq!(take(&store, &owner, &word(true, NOW)).unwrap(), Some(word(true, NOW)));
    assert_eq!(since(store.root(), HOST), Some(NOW));
    let log = |store: &Store| std::fs::read_dir(store.proxy_root()).unwrap().filter_map(|entry| std::fs::read_to_string(entry.unwrap().path()).ok()).filter(|text| text.contains("\"pause\"") && text.contains(HOST)).count();
    assert_eq!(log(&store), 1, "the log of the changes says it");
    assert_eq!(take(&store, &owner, &word(true, NOW)).unwrap(), None, "held already");
    // an older end of a pause, and one of the same second, that somebody kept
    assert_eq!(code(take(&store, &owner, &word(false, NOW - 5))), "pause-older");
    assert_eq!(code(take(&store, &owner, &word(false, NOW))), "pause-older");
    assert_eq!(since(store.root(), HOST), Some(NOW));
    take(&store, &owner, &word(false, NOW + 1)).unwrap();
    assert_eq!(since(store.root(), HOST), None);
    assert_eq!(code(take(&store, &owner, &word(true, NOW))), "pause-older", "the pause from before does not come back");
}

#[test]
fn nobody_but_the_owner_pauses_or_ends_a_pause() {
    let (_dir, store, owner) = bench();
    take(&store, &owner, &word(true, NOW)).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    assert_eq!(code(take(&store, &stranger, &word(false, NOW + 1))), "pause-signature");
    let text = sign(&word(true, NOW + 1), &owner, NOW, &mut OsRng).unwrap();
    assert_eq!(code(accept(&store, &text.replace("paused yes", "paused no"), NOW, DAYS)), "pause-signature");
    // what the owner signed for something else is no pause
    let body = word(false, NOW + 1).body();
    let set = sig::sign(&Policy::strongest().at(NOW), &owner, crate::released::DOMAIN, body.as_bytes(), &mut OsRng).unwrap();
    assert_eq!(code(accept(&store, &format!("{body}sig {}\n", hex(&set.to_bytes())), NOW, DAYS)), "pause-signature");
    assert_eq!(code(take(&store, &owner, &Pause { network: "other".to_string(), ..word(false, NOW + 1) })), "pause-network");
    assert_eq!(code(take(&store, &owner, &word(false, NOW + MAX_SKEW_SECONDS + 60))), "pause-future");
    assert_eq!(since(store.root(), HOST), Some(NOW), "it is paused still");
}

#[test]
fn a_pause_does_not_end_by_getting_old_and_an_old_text_is_not_taken() {
    let (_dir, store, owner) = bench();
    let old = word(true, NOW - 40 * 86_400);
    assert_eq!(code(take(&store, &owner, &old)), "pause-expired");
    take(&store, &owner, &word(true, NOW - 86_400)).unwrap();
    // nothing looks at the clock when it is asked whether the site is paused
    assert_eq!(since(store.root(), HOST), Some(NOW - 86_400));
}

#[test]
fn a_site_that_was_taken_away_comes_back_without_its_pause() {
    let (_dir, store, owner) = bench();
    store.ensure_site(HOST).unwrap();
    take(&store, &owner, &word(true, NOW)).unwrap();
    assert_eq!(list_text(&store, "main"), format!("{HOST} {NOW}\n"));
    assert_eq!(list_text(&store, "other"), "");
    crate::released::forget(&store, HOST, NOW + 5).unwrap();
    forget(&store, HOST).unwrap();
    assert_eq!(since(store.root(), HOST), None);
    assert_eq!(code(take(&store, &owner, &word(true, NOW))), "pause-older", "a server that kept the text hands it out in vain");
}

#[test]
fn the_page_says_when_to_come_back_and_nobody_keeps_it() {
    for (language, words, lang) in [(None, "Back soon", "en"), (Some("de-AT,de;q=0.9"), "Gleich wieder da", "de"), (Some("fr"), "Back soon", "en")] {
        let answer = page(language, false, NOW);
        let crate::http::Body::Bytes(body) = &answer.body else { panic!("a page") };
        let body = String::from_utf8_lossy(body);
        assert!(answer.status == 503 && body.contains(words) && body.contains(&format!("<html lang=\"{lang}\">")), "{body}");
        let header = |name: &str| answer.headers.iter().find(|(have, _)| *have == name).map(|(_, value)| value.as_str());
        assert_eq!((header("Retry-After"), header("Cache-Control")), (Some("600"), Some("no-store")));
    }
    assert!(!page(None, true, NOW).send_body);
}
