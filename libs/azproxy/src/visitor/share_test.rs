use serde_json::json;

use super::*;
use crate::{
    fixtures::HOST,
    visitor::{
        owner::Change,
        testbed::{users, Bed, NOW},
    },
};

#[test]
fn a_server_that_was_off_has_everything_after_one_round_and_nothing_new_after_the_next() {
    let bed = Bed::new(2, &users());
    let ids = bed.ids();
    let proxy = Store::new(bed.nodes[1].store.proxy_root());
    let next = bed.signed(&Change::Rotate);
    bed.give(0, &next);
    journal::update(&bed.nodes[0].store, |journal| Ok(journal.end_person("anna", NOW, NOW))).unwrap().0.unwrap();
    let bytes = export(&bed.nodes[0].store, &ids[1], NOW).unwrap();
    let lines = take(&proxy, HOST, &bytes, NOW).unwrap();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(digest(&export(&bed.nodes[1].store, &ids[0], NOW).unwrap()), digest(&bytes));
    assert!(take(&proxy, HOST, &bytes, NOW).unwrap().is_empty());
    // Two servers get the same settings with two signatures: neither is newer, and nobody has to ask for them.
    let held = || [0, 1].map(|node| digest(&export(&bed.nodes[node].store, &ids[1 - node], NOW).unwrap()));
    let (one, other) = bed.signed_twice(&Change::SignOutAll);
    assert_ne!(one, other);
    bed.give(0, &one);
    assert_ne!(held()[0], held()[1], "other settings are something new");
    bed.give(1, &other);
    assert_eq!(held()[0], held()[1]);
    journal::update(&bed.nodes[0].store, |journal| Ok(journal.end_person("bob", NOW, NOW))).unwrap().0.unwrap();
    assert_ne!(held()[0], held()[1], "a sign-out is something new");
}

#[test]
fn the_keys_of_a_site_go_to_its_servers_only() {
    let bed = Bed::new(2, &users());
    let ids = bed.ids();
    assert!(export(&bed.nodes[0].store, &ids[0], NOW).is_some() && export(&bed.nodes[0].store, &ids[1], NOW).is_some());
    for stranger in ["", "00112233445566778899aabbccddeeff"] {
        assert!(export(&bed.nodes[0].store, stranger, NOW).is_none());
    }
}

#[test]
fn a_peer_cannot_make_settings_and_an_older_file_changes_nothing() {
    let bed = Bed::new(2, &users());
    let ids = bed.ids();
    let proxy = Store::new(bed.nodes[1].store.proxy_root());
    let old = export(&bed.nodes[0].store, &ids[1], NOW).unwrap();
    bed.give(1, &bed.signed(&Change::Rotate));
    assert!(take(&proxy, HOST, &old, NOW).unwrap().is_empty());
    let text = access::held_text(&bed.nodes[0].store).unwrap().unwrap();
    let forged = json!({"v": 1, "access": text.replace("\"serial\":1", "\"serial\":7"), "visitors": "azproxy-visitors 1\n", "proof": "x"}).to_string();
    assert_eq!(take(&proxy, HOST, forged.as_bytes(), NOW).unwrap_err().code, "access-signature");
    // The good file of one site, handed over as the one of another.
    proxy.ensure_site("other.example.org").unwrap();
    assert!(take(&proxy, "other.example.org", &old, NOW).is_err());
    assert!(access::held(&proxy.site("other.example.org").unwrap(), NOW).unwrap().is_none());
    for bad in ["", "{}", "{\"v\":2}", "{\"v\":1}", "{\"v\":1,\"visitors\":\"nonsense\"}"] {
        assert!(take(&proxy, HOST, bad.as_bytes(), NOW).is_err(), "{bad}");
    }
}

#[test]
fn a_passkey_that_somebody_on_the_way_puts_in_is_not_taken() {
    let bed = Bed::new(2, &users());
    let ids = bed.ids();
    let proxy = Store::new(bed.nodes[1].store.proxy_root());
    let thief = journal::Passkey { subject: "anna".to_string(), public: vec![1; 91], made: NOW, invite: "-".to_string(), name: "thief".to_string() };
    let mut journal = Journal::default();
    journal.add_passkey(b"thief", thief, NOW).unwrap();
    let real: Value = serde_json::from_slice(&export(&bed.nodes[0].store, &ids[1], NOW).unwrap()).unwrap();
    let mine = |proof: Value| {
        let mut forged = real.clone();
        forged["visitors"] = json!(journal.to_text());
        forged["proof"] = proof;
        take(&proxy, HOST, forged.to_string().as_bytes(), NOW).map_err(|failure| failure.code)
    };
    // The answer of a peer is sealed to a public key: everybody can make one. The proof of another list, one under other keys, none.
    let other = Bed::new(1, &users());
    let ring = Ring::new(&access::held(&other.nodes[0].store, NOW).unwrap().unwrap()).unwrap();
    let strange = ring.seal(Purpose::Share, &json!({"h": hex(&blake3_256(journal.to_text().as_bytes())), "t": NOW}), NOW).unwrap();
    for proof in [real["proof"].clone(), json!(strange), json!("")] {
        assert_eq!(mine(proof), Err("access-proof".to_string()));
    }
    assert_eq!(mine(Value::Null), Err("access-share".to_string()));
    assert!(journal::load(&bed.nodes[1].store).unwrap().passkey(b"thief").is_none());
    // An answer that somebody kept is good for a day.
    assert!(take(&proxy, HOST, real.to_string().as_bytes(), NOW + PROOF_SECONDS).is_ok());
    assert_eq!(take(&proxy, HOST, real.to_string().as_bytes(), NOW + PROOF_SECONDS + 1).unwrap_err().code, "access-proof");
}

#[test]
fn a_new_control_key_does_not_stop_the_sign_outs() {
    let bed = Bed::new(2, &users());
    let ids = bed.ids();
    let (one, other) = bed.signed_twice(&Change::Rotate);
    bed.give(0, &one);
    bed.give(1, &other);
    let (public, _) = crate::records::generate_control_key(&mut azul_crypto::rng::OsRng).unwrap();
    for node in &bed.nodes {
        crate::control::trust(&Store::new(node.store.proxy_root()), &crate::records::public_text(&public), true).unwrap();
    }
    let proxy = Store::new(bed.nodes[1].store.proxy_root());
    let out = |subject: &str| journal::load(&bed.nodes[1].store).unwrap().is_out("s", subject, NOW);
    journal::update(&bed.nodes[0].store, |journal| Ok(journal.end_person("anna", NOW, NOW))).unwrap().0.unwrap();
    take(&proxy, HOST, &export(&bed.nodes[0].store, &ids[1], NOW).unwrap(), NOW).unwrap();
    assert!(out("anna"), "the same settings with another signature");
    // Settings that this server cannot take: it says so, and joins the sign-outs all the same.
    let next = access::held(&bed.nodes[0].store, NOW).unwrap().unwrap().rotated(NOW + 7_200, &mut azul_crypto::rng::OsRng).unwrap();
    let ring = Ring::new(&next).unwrap();
    let mut journal = Journal::default();
    journal.end_person("bob", NOW, NOW);
    let visitors = journal.to_text();
    let text = access::sign(&next, &bed.keys, NOW, &mut azul_crypto::rng::OsRng).unwrap();
    let proof = ring.seal(Purpose::Share, &json!({"h": hex(&blake3_256(visitors.as_bytes())), "t": NOW}), NOW).unwrap();
    let bytes = json!({"v": 1, "access": text.as_str(), "visitors": visitors, "proof": proof}).to_string();
    assert_eq!(take(&proxy, HOST, bytes.as_bytes(), NOW).unwrap_err().code, "access-signature");
    assert!(out("bob"));
}
