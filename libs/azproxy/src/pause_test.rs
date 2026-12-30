use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{give_list, in_network, member_of, server_at},
    peers::takes::tests::leaves,
    records::generate_control_key,
    serverlist::ServerList,
};

const NOW: u64 = 1_800_000_000;
const HOST: &str = "site.example.org";

fn word(paused: bool, issued: u64) -> Pause {
    Pause { network: "main".to_string(), origin: crate::fixtures::ORIGIN, host: HOST.to_string(), paused, issued }
}

/// A server that trusts the owner and is in the network `main`. It has no site.
fn bench() -> (TempDir, Store, SigningKeys) {
    let dir = TempDir::new("azproxy-pause");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = Store::new(dir.path().join("a"));
    in_network("main", 1, &owner, &[("a", &store)]);
    (dir, store, owner)
}

fn take(store: &Store, owner: &SigningKeys, pause: &Pause) -> Result<Option<Pause>, Failure> {
    accept(store, &sign(pause, owner, NOW, &mut OsRng).unwrap(), NOW)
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
    assert_eq!(since(&store, HOST), None);
    assert_eq!(take(&store, &owner, &word(true, NOW)).unwrap(), Some(word(true, NOW)));
    assert_eq!(since(&store, HOST), Some(NOW));
    let log = |store: &Store| std::fs::read_to_string(store.base_root().join("control").join(crate::changes::FILE)).unwrap_or_default().lines().filter(|line| line.contains("\"pause\"") && line.contains(HOST)).count();
    assert_eq!(log(&store), 1, "the log of the changes says it");
    assert_eq!(take(&store, &owner, &word(true, NOW)).unwrap(), None, "held already");
    // an older end of a pause, and one of the same second, that somebody kept
    assert_eq!(code(take(&store, &owner, &word(false, NOW - 5))), "pause-older");
    assert_eq!(code(take(&store, &owner, &word(false, NOW))), "pause-older");
    assert_eq!(since(&store, HOST), Some(NOW));
    take(&store, &owner, &word(false, NOW + 1)).unwrap();
    assert_eq!(since(&store, HOST), None);
    assert_eq!(code(take(&store, &owner, &word(true, NOW))), "pause-older", "the pause from before does not come back");
}

#[test]
fn nobody_but_the_owner_pauses_or_ends_a_pause() {
    let (_dir, store, owner) = bench();
    take(&store, &owner, &word(true, NOW)).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    assert_eq!(code(take(&store, &stranger, &word(false, NOW + 1))), "pause-signature");
    let text = sign(&word(true, NOW + 1), &owner, NOW, &mut OsRng).unwrap();
    assert_eq!(code(accept(&store, &text.replace("paused yes", "paused no"), NOW)), "pause-signature");
    // what the owner signed for something else is no pause
    let body = word(false, NOW + 1).body();
    let set = sig::sign(&Policy::strongest().at(NOW), &owner, crate::released::DOMAIN, body.as_bytes(), &mut OsRng).unwrap();
    assert_eq!(code(accept(&store, &format!("{body}sig {}\n", hex(&set.to_bytes())), NOW)), "pause-signature");
    assert_eq!(code(take(&store, &owner, &Pause { network: "other".to_string(), origin: crate::fixtures::ORIGIN, ..word(false, NOW + 1) })), "pause-network");
    assert_eq!(code(take(&store, &owner, &word(false, NOW + MAX_SKEW_SECONDS + 60))), "pause-future");
    assert_eq!(since(&store, HOST), Some(NOW), "it is paused still");
}

#[test]
fn neither_a_pause_nor_its_end_gets_old() {
    let (_dir, store, owner) = bench();
    // a server that was off for months hears of the pause, and of its end
    take(&store, &owner, &word(true, NOW - 200 * 86_400)).unwrap();
    assert_eq!(since(&store, HOST), Some(NOW - 200 * 86_400));
    take(&store, &owner, &word(false, NOW - 100 * 86_400)).unwrap();
    assert!(since(&store, HOST).is_none() && !any(&store));
    assert_eq!(code(take(&store, &owner, &word(true, NOW - 200 * 86_400))), "pause-older");
}

/// The two networks have one name: the second was founded after the first was deleted. The pause of the first is no pause of the second, whichever was signed later, and
/// the site of the first stays paused.
#[test]
fn a_pause_stays_in_the_network_in_which_the_owner_said_it() {
    let dir = TempDir::new("azproxy-pause");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let root = dir.path().join("server");
    crate::store::rooms::Base::new(&root).begin(&mut OsRng).unwrap();
    in_network("main", 1, &owner, &[("a", &server_at(&root))]);
    let first = server_at(&root);
    take(&first, &owner, &word(true, NOW)).unwrap();
    leaves(&first, &owner);
    let founded = ServerList { origin: [0x6c; 16], ..in_no_network(&root, &owner) };
    give_list(&founded, &owner, &[&server_at(&root)]);
    let second = server_at(&root);
    assert!(since(&second, HOST).is_none() && !any(&second));
    assert_eq!(code(take(&second, &owner, &word(false, NOW + 1))), "pause-network");
    assert_eq!(take(&second, &owner, &Pause { origin: [0x6c; 16], ..word(false, NOW - 9) }).unwrap().map(|taken| taken.issued), Some(NOW - 9));
    assert_eq!((since(&first, HOST), since(&second, HOST)), (Some(NOW), None));
}

/// The list of a network with the server at `root` alone, which nobody has yet.
fn in_no_network(root: &std::path::Path, owner: &SigningKeys) -> ServerList {
    let other = Store::new(root.with_extension("other"));
    let list = in_network("main", 1, owner, &[("a", &other)]);
    ServerList { members: vec![member_of("a", &server_at(root), "203.0.113.1")], ..list }
}

#[test]
fn a_new_server_gets_the_pause_that_this_computer_signed_and_never_the_word_of_a_server() {
    let (paused, over) = (word(true, NOW), word(false, NOW));
    assert_eq!(to_bring(Some(&paused), None, "main", HOST).unwrap(), Some(true));
    assert_eq!(to_bring(Some(&over), Some("b"), "main", HOST).unwrap(), Some(false), "a server missed the end");
    assert_eq!(to_bring(None, None, "main", HOST).unwrap(), None);
    let refused = to_bring(None, Some("b"), "main", HOST).unwrap_err();
    assert!(refused.code == "pause-unknown" && refused.message.contains(&format!("azproxy site pause {HOST} --network main")), "{refused:?}");
}

#[test]
fn a_site_that_was_taken_away_comes_back_without_its_pause() {
    let (_dir, store, owner) = bench();
    store.ensure_site(HOST).unwrap();
    take(&store, &owner, &word(true, NOW)).unwrap();
    assert_eq!(list_text(&store, &crate::fixtures::no_servers("main")), format!("{HOST} {NOW}\n"));
    assert_eq!(list_text(&store, &crate::fixtures::no_servers("other")), "");
    crate::released::forget(&store, HOST, NOW + 5).unwrap();
    forget(&store, HOST).unwrap();
    assert_eq!(since(&store, HOST), None);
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
        assert_eq!((header("Retry-After"), header("Cache-Control"), header(PAUSED_HEADER)), (Some("600"), Some("no-store"), Some("1")));
        assert!(crate::webclient::desk::WORKER.contains(&format!("answer.headers.has(\"{PAUSED_HEADER}\")")), "the worker in the browser looks for it");
    }
    assert!(!page(None, true, NOW).send_body);
}
