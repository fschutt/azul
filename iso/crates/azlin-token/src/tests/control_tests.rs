//! The control plane's trust in Turso (RCONTROL17, iso/docs/REVIEW-CONTROL-2026-10.md): what the
//! token server seals, mints and answers only follows rows a token master signed or MAC'd, so a
//! Turso writer can neither have a secret sealed to itself nor send a client elsewhere.

use azlin_proto::keys::BoxKey;
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, writes, T};
use crate::tests::{ready, scripted_sent, Row};

/// The scripted server's master (generation 0, `[7; 32]`).
fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// `master_generations` with the scripted server's master as the root.
fn generations() -> (&'static str, Vec<Row>) {
    let m = master();
    let root: Row = vec![
        ("gen", json!(0)),
        ("pubkey", json!(m.public_b64())),
        ("vouched_by", J::Null),
        ("vouch", J::Null),
        ("activated_at", json!(T - 86_400)),
        ("created_at", json!(T - 86_400)),
    ];
    ("from master_generations", vec![root])
}

/// A `blocks` row with `key` as its box key, signed by `by` (none: unsigned).
fn block_row(id: i64, key: &str, by: Option<&MasterKey>) -> Row {
    let b = azlin_proto::control::Block {
        id,
        name: format!("b{id}"),
        endpoint: "http://127.0.0.1:9000".into(),
        box_pubkey: key.to_string(),
        k: 2,
        m: 1,
        created_at: T - 86_400,
        backend: "local".into(),
    };
    let sig = by.map(|m| m.sign_row(&rowsig::block_msg(&b)));
    vec![
        ("id", json!(b.id)),
        ("name", json!(b.name)),
        ("endpoint", json!(b.endpoint)),
        ("box_pubkey", json!(b.box_pubkey)),
        ("k", json!(2)),
        ("m", json!(1)),
        ("created_at", json!(b.created_at)),
        ("backend", json!("local")),
        ("sig", sig.map(J::from).unwrap_or(J::Null)),
    ]
}

/// The `block_id` of every `block_secrets` row the server wrote.
fn sealed_blocks(sent: &std::sync::Mutex<Vec<J>>) -> Vec<i64> {
    let sent = sent.lock().unwrap();
    sent.iter()
        .filter(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .contains("into block_secrets")
        })
        .filter_map(|s| s["args"][0]["value"].as_str()?.parse().ok())
        .collect()
}

#[test]
fn the_upkeep_seals_block_secrets_only_to_blocks_a_master_signed() {
    let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
    let blocks = vec![
        block_row(1, &k1.public_b64(), Some(&master())),
        block_row(2, &k2.public_b64(), None),
    ];
    let (svc, _, sent) = scripted_sent(vec![generations(), ("from blocks", blocks)]);
    ready(svc.upkeep(T));
    let sealed = sealed_blocks(&sent);
    assert!(!sealed.is_empty(), "the signed block gets its epochs");
    assert!(
        sealed.iter().all(|b| *b == 1),
        "nothing sealed to the unsigned block 2: {sealed:?}"
    );
}

#[test]
fn a_block_whose_box_key_a_writer_swapped_gets_no_block_secret() {
    let real = BoxKey::generate();
    let mut swapped = block_row(1, &real.public_b64(), Some(&master()));
    let writer = BoxKey::generate();
    for (col, v) in swapped.iter_mut() {
        if *col == "box_pubkey" {
            *v = json!(writer.public_b64());
        }
    }
    let (svc, _, sent) = scripted_sent(vec![generations(), ("from blocks", vec![swapped])]);
    ready(svc.upkeep(T));
    assert_eq!(sealed_blocks(&sent), Vec::<i64>::new());
}

#[test]
fn a_long_lived_key_is_not_sealed_to_a_block_row_no_master_signed() {
    let key = BoxKey::generate();
    let mut answers = vec![generations()];
    for (needle, found) in rows("owner", false) {
        if needle == "from blocks where id" {
            answers.push((needle, vec![block_row(1, &key.public_b64(), None)]));
        } else {
            answers.push((needle, found));
        }
    }
    let (svc, seen, _) = scripted_sent(answers);
    let body = r#"{"perms": "rw", "expires_days": 30}"#;
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/keys", body), T));
    let out = body_of(&r);
    assert_eq!(r.status, 503, "{out}");
    assert_eq!(out["error"], "not_verified", "{out}");
    assert!(out.get("secret_access_key").is_none(), "{out}");
    let inserted: Vec<String> = writes(&seen)
        .into_iter()
        .filter(|s| s.contains("into access_keys"))
        .collect();
    assert!(inserted.is_empty(), "{inserted:#?}");
}
