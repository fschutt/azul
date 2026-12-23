//! RF19 step 3 (ARCH28, REVIEW28 X-AR2-A8, B2-6): a node-signed row is opened in one place, and the
//! four tables that signed by hand before sign the very bytes they signed.

use super::*;
use crate::keys::{ed, Seed};
use crate::rowsig::Msg;

fn pubkey(seed: &Seed) -> String {
    crate::b64(seed.identity().verifying_key().as_bytes())
}

fn frozen(node_id: u64) -> FrozenRecord {
    FrozenRecord {
        node_id,
        bucket: "d-abc".into(),
        sealed: "c2VhbGVk".into(),
        at: crate::units::UnixSecs::new(1_790_000_000),
    }
}

/// Node 2 signs a record that names node 3, and node 3 a record that names itself.
#[test]
fn x_ar2_a8_node_2s_signature_does_not_verify_as_node_3s_row() {
    let (two, three) = (Seed([2; 32]), Seed([3; 32]));
    // node 3's own record, opened with node 3's key
    let own = NodeSigned::sign(frozen(3), &three);
    assert_eq!(own.clone().verify(3, &pubkey(&three)), Ok(frozen(3)));
    // node 2's key does not open a record node 3 signed
    assert_eq!(
        own.verify(3, &pubkey(&two)),
        Err(Refused::BadSignature),
        "node 3's row under node 2's key"
    );
    // node 2 writes a row that says it is node 3: signed by node 2, so the signature holds under
    // node 2's key - and the row is not node 2's word, it names node 3
    let forged = NodeSigned::sign(frozen(3), &two);
    assert_eq!(
        forged.clone().verify(2, &pubkey(&two)),
        Err(Refused::NamesAnotherNode),
        "a signature that verifies as node 2's, on a row about node 3"
    );
    assert_eq!(
        forged.verify(3, &pubkey(&two)),
        Ok(frozen(3)),
        "the check is the caller's key against the caller's node: a reader who looked up node 3's key got node 3's"
    );
}

/// Every field a reader acts on is covered: the bucket, the sealed bytes, the time and the node.
#[test]
fn b2_6_a_frozen_record_is_covered_in_every_field() {
    let seed = Seed([9; 32]);
    let key = pubkey(&seed);
    let signed = NodeSigned::sign(frozen(4), &seed);
    let sig = signed.sig().to_string();
    assert_eq!(signed.verify(4, &key), Ok(frozen(4)));
    type Tamper = fn(&mut FrozenRecord);
    let tamper: [(&str, Tamper); 3] = [
        ("bucket", |r| r.bucket = "d-other".into()),
        ("sealed", |r| r.sealed = "b3RoZXI=".into()),
        ("at", |r| r.at = crate::units::UnixSecs::new(r.at.get() + 1)),
    ];
    for (field, change) in tamper {
        let mut r = frozen(4);
        change(&mut r);
        assert_eq!(
            NodeSigned::new(r, sig.as_str()).verify(4, &key),
            Err(Refused::BadSignature),
            "{field} is not covered by the signature"
        );
    }
    // the node is covered too: the same signature on a record naming node 5 fails
    assert_eq!(
        NodeSigned::new(frozen(5), sig.as_str()).verify(5, &key),
        Err(Refused::BadSignature)
    );
    // no signature, and one that is not base64 or not a signature
    for bad in ["", "not base64!", "AAAA"] {
        assert_eq!(
            NodeSigned::new(frozen(4), bad).verify(4, &key),
            Err(Refused::BadSignature),
            "{bad:?}"
        );
    }
}

/// A signature is for one table: the same fields signed as another table's row do not open as a
/// `bucket_frozen` row.
#[test]
fn a_signature_over_another_tables_message_is_no_signature_of_this_one() {
    let seed = Seed([6; 32]);
    let r = frozen(4);
    let as_disk_state = ed::sign_b64(
        &seed.identity(),
        &keyed_message("disk_states", r.node_id, &r.bucket, r.at, &r.sealed),
    );
    assert_eq!(
        NodeSigned::new(r.clone(), as_disk_state).verify(4, &pubkey(&seed)),
        Err(Refused::BadSignature)
    );
    // the record's own message is the common layout under its own table tag
    assert_eq!(
        r.message(),
        Msg::new("bucket_frozen")
            .int(4)
            .text("d-abc")
            .int(1_790_000_000)
            .text("c2VhbGVk")
            .bytes()
    );
    assert_eq!(FrozenRecord::TABLE, "bucket_frozen");
}

/// The four tables that signed by hand sign the bytes they signed before, so a row an older node
/// wrote verifies in a newer reader and the other way round: each signature is checked against the
/// message built the old way, written out again here.
#[test]
fn x_ar2_a8_the_four_older_tables_sign_the_bytes_they_signed() {
    use crate::acme::node::{request_msg, TlsRequest};
    use crate::disklife::{row_msg, DiskRow, Lifecycle};
    use crate::inventory::{
        inventory_msg, BurnInRecord, BurnInResult, Inventory, InventoryRow, SmartSummary,
    };

    let seed = Seed([5; 32]);
    let (key, _) = seed.public_keys();

    // node_inventory: the node, the time, the body and the sealed serials
    let inv = Inventory {
        node_id: 5,
        reported_at: 1_790_000_000,
        release: "v1".into(),
        boot_slot: None,
        process_mode: false,
        virtual_disks: false,
        disks: Vec::new(),
        nics: Vec::new(),
        ram_bytes: 1,
        ecc: None,
        cpus: 1,
        clock_synced: None,
        firewall: None,
        arch: None,
        cpu_level: None,
        devices: Vec::new(),
    };
    let row = InventoryRow::sign(&seed, &inv, Some("sealed".into())).expect("signs");
    let old = Msg::new("node_inventory")
        .int(5)
        .int(1_790_000_000)
        .text(&row.body)
        .opt_text(Some("sealed"))
        .bytes();
    assert_eq!(
        old,
        inventory_msg(5, 1_790_000_000, &row.body, Some("sealed"))
    );
    ed::verify_b64(&key, &old, &row.sig).expect("an older reader opens it");
    assert!(row.verify(&key).is_ok(), "and the new one");

    // disk_states: the node, the disk's tag, the time and the body
    assert_eq!(
        row_msg(5, "ab12cd34", 1_790_000_100, "{}"),
        Msg::new("disk_states")
            .int(5)
            .text("ab12cd34")
            .int(1_790_000_100)
            .text("{}")
            .bytes(),
        "the common layout of a node-signed row is the layout disk_states always had"
    );
    let disk = DiskRow {
        node_id: 5,
        tag: "ab12cd34".into(),
        label: "azlin-data1".into(),
        dev: "sdb".into(),
        slot: String::new(),
        map_disk: None,
        map_state: None,
        lifecycle: Lifecycle::Ready,
        burnin: None,
        health: None,
        assessment: None,
        live: None,
        live_bytes: None,
        updated_at: 1_790_000_100,
    };
    let signed = disk.sign(&seed).expect("signs");
    ed::verify_b64(
        &key,
        &row_msg(5, "ab12cd34", 1_790_000_100, &signed.body),
        &signed.sig,
    )
    .expect("an older reader opens it");
    assert!(signed.verify(&key).is_ok(), "and the new one");

    // burnin_records: every field of the record, in the record's own order
    let rec = BurnInRecord {
        serial: "SER1".into(),
        tag: "ab12cd34".into(),
        model: "WDC".into(),
        capacity_bytes: 16_000_000_000_000,
        node_id: 5,
        run_id: "br_1".into(),
        started_at: 1,
        finished_at: 2,
        result: BurnInResult::Passed,
        smart_before: SmartSummary::default(),
        smart_after: SmartSummary::default(),
        reason: String::new(),
    };
    let sig = rec.sign(&seed);
    ed::verify_b64(&key, &rec.msg(), &sig).expect("an older reader opens it");
    assert!(rec.verifies(&key, &sig));
    assert!(
        !rec.verifies(&Seed([4; 32]).public_keys().0, &sig),
        "another node's key does not"
    );
    let mut other = rec.clone();
    other.node_id = 6;
    assert!(!other.verifies(&key, &sig), "the node is covered");

    // tls_requests: the node, the CSR's hash, its key hash, the names and the time
    let csr = include_str!("../../../../fixtures/acme/csr-p256.pem");
    let names = [
        "n1.s3-trial.azlin.io".to_string(),
        "b1.s3-trial.azlin.io".to_string(),
    ];
    let req = TlsRequest::sign(&seed, 5, csr, &names, 1_790_000_200).expect("signs");
    let old = request_msg(5, csr, &req.key_sha256, &req.names, 1_790_000_200);
    ed::verify_b64(&key, &old, &req.sig).expect("an older reader opens it");
    assert!(req.verify(&key).is_ok(), "and the new one");
    let mut negative = req.clone();
    negative.node_id = -1;
    assert!(
        negative.verify(&key).is_err(),
        "a request naming no node is refused"
    );
}

// ---- B2-6 / X-AR2-A9: the freeze record is a signed row, and a reader judges each -------------------

use crate::control::FrozenBytes;
use crate::hrana::Value;

/// The row the control database would hold after `stmt` (`frozen_insert`'s statement), as a reader
/// of the snapshot sees it.
fn row_of(stmt: &crate::hrana::Stmt) -> FrozenBytes {
    let text = |i: usize| match &stmt.args[i] {
        Value::Text(t) => t.clone(),
        other => panic!("argument {i} is no text: {other:?}"),
    };
    let int = |i: usize| match &stmt.args[i] {
        Value::Integer(n) => *n,
        other => panic!("argument {i} is no integer: {other:?}"),
    };
    FrozenBytes {
        bucket: text(0),
        sealed: text(1),
        at: Some(crate::units::UnixSecs::new(int(2))),
        node_id: Some(int(3)),
        sig: Some(text(4)),
    }
}

fn leader_row(seed: &Seed, node_id: u64, bucket: &str) -> FrozenBytes {
    row_of(&frozen_insert(
        seed,
        node_id,
        bucket,
        "c2VhbGVk",
        crate::units::UnixSecs::new(1_790_000_000),
    ))
}

/// The statement the leader writes: its columns in order, written once, signed over the record.
#[test]
fn b2_6_the_leader_records_a_freeze_with_its_node_and_its_signature() {
    let seed = Seed([3; 32]);
    let stmt = frozen_insert(
        &seed,
        3,
        "d-abc",
        "c2VhbGVk",
        crate::units::UnixSecs::new(1_790_000_000),
    );
    assert_eq!(
        stmt.sql,
        "insert or ignore into bucket_frozen(bucket, sealed, at, node_id, sig) values(?1, ?2, ?3, ?4, ?5)"
    );
    let row = row_of(&stmt);
    assert_eq!(
        (
            row.bucket.as_str(),
            row.sealed.as_str(),
            row.at,
            row.node_id
        ),
        (
            "d-abc",
            "c2VhbGVk",
            Some(crate::units::UnixSecs::new(1_790_000_000)),
            Some(3)
        )
    );
    let judged = judge_frozen(std::slice::from_ref(&row), |n| {
        (n == 3).then(|| pubkey(&seed))
    });
    assert_eq!(judged.verified, vec![row]);
    assert!(judged.refused.is_empty(), "{:?}", judged.refused);
}

/// Every row a node token could write is refused: no signature at all, a node the cluster does not
/// list, node 2's record claimed as node 3's, a record moved to another bucket, bytes or a time swapped
/// under a good signature, and a signature of another key under the right node. The good rows beside
/// them are kept and the refused ones are named by bucket for the leader to rewrite.
#[test]
fn b2_6_x_ar2_a9_a_reader_takes_only_the_rows_a_node_of_the_cluster_signed() {
    let (two, three, other) = (Seed([2; 32]), Seed([3; 32]), Seed([9; 32]));
    let keys = |n: u64| match n {
        2 => Some(pubkey(&two)),
        3 => Some(pubkey(&three)),
        _ => None,
    };
    let good = leader_row(&three, 3, "d-good");
    // no signature, no node, no time, a node that cannot be a node
    let mut unsigned = leader_row(&three, 3, "d-unsigned");
    unsigned.sig = None;
    let mut no_node = leader_row(&three, 3, "d-no-node");
    no_node.node_id = None;
    let mut no_time = leader_row(&three, 3, "d-no-time");
    no_time.at = None;
    let mut negative = leader_row(&three, 3, "d-negative");
    negative.node_id = Some(-1);
    // a row from before the columns, as the snapshot reads it
    let old = FrozenBytes {
        bucket: "d-old".into(),
        sealed: "c2VhbGVk".into(),
        node_id: None,
        at: None,
        sig: None,
    };
    // a node the cluster does not list
    let stranger = leader_row(&other, 7, "d-stranger");
    // node 2's record, claimed by node 3 (the signature is node 2's, over node 2)
    let mut claimed = leader_row(&two, 2, "d-claimed");
    claimed.node_id = Some(3);
    // a good record moved to another bucket, its bytes swapped, its time moved
    let mut moved = leader_row(&three, 3, "d-a");
    moved.bucket = "d-b".into();
    let mut swapped = leader_row(&three, 3, "d-swapped");
    swapped.sealed = "b3RoZXI=".into();
    let mut later = leader_row(&three, 3, "d-later");
    later.at = Some(crate::units::UnixSecs::new(1_790_000_001));
    // node 3's name under another key's signature
    let forged = leader_row(&other, 3, "d-forged");
    let rows = vec![
        good.clone(),
        unsigned,
        no_node,
        no_time,
        negative,
        old,
        stranger,
        claimed,
        moved,
        swapped,
        later,
        forged,
    ];
    let judged = judge_frozen(&rows, keys);
    assert_eq!(judged.verified, vec![good], "only the leader's own row");
    let refused: std::collections::BTreeMap<&str, FrozenRefused> = judged
        .refused
        .iter()
        .map(|(b, why)| (b.as_str(), *why))
        .collect();
    let bad = FrozenRefused::Signature(Refused::BadSignature);
    assert_eq!(
        refused,
        [
            ("d-unsigned", FrozenRefused::Unsigned),
            ("d-no-node", FrozenRefused::Unsigned),
            ("d-no-time", FrozenRefused::Unsigned),
            ("d-negative", FrozenRefused::Unsigned),
            ("d-old", FrozenRefused::Unsigned),
            ("d-stranger", FrozenRefused::UnknownSigner),
            ("d-claimed", bad),
            // the bucket the record was moved to is the one named
            ("d-b", bad),
            ("d-swapped", bad),
            ("d-later", bad),
            ("d-forged", bad),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>(),
        "{:?}",
        judged.refused
    );
    // and no row at all is nothing, not an error
    assert_eq!(judge_frozen(&[], |_| None), FrozenJudged::default());
}

/// What a refusal says, for the log line a node writes once per row.
#[test]
fn b2_6_a_refused_freeze_record_says_why() {
    assert_eq!(
        FrozenRefused::Unsigned.to_string(),
        "the record carries no signature"
    );
    assert!(FrozenRefused::UnknownSigner
        .to_string()
        .contains("does not list"));
    assert!(FrozenRefused::Signature(Refused::BadSignature)
        .to_string()
        .contains("does not verify"));
}

/// The `nodes` rows a verification of a snapshot kept: `(id, sign_pubkey)` each. A stand-in: every row counts as judged
/// (a `Verified` is made by `verify_snapshot` alone, X-DELTA-NODE8-5; `rowsig`'s own test goes through it).
fn verified_with(nodes: &[(i64, String)]) -> crate::rowsig::Verified {
    use crate::control::{ControlSnapshot, Node};
    crate::rowsig::Verified::for_test(ControlSnapshot {
        nodes: nodes
            .iter()
            .map(|(id, key)| Node {
                id: *id,
                block_id: 1,
                slot: 0,
                name: format!("n{id}"),
                sign_pubkey: key.clone(),
                mesh_id: String::new(),
                box_pubkey: String::new(),
                cluster_addr: String::new(),
                public_url: String::new(),
                desired_release: None,
                created_at: 0,
                ipv4: None,
                ipv6: None,
                site: None,
                profile: None,
                datacenter: None,
            })
            .collect(),
        ..Default::default()
    })
}

/// X-DELTA-NODE6-6: the key a boot row is opened with is made from the `nodes` rows a verification kept and carries the
/// node it belongs to - `verify(signed, node_id, &str)` took any string and any id. A row that names another node
/// than the key's is refused, and a node the rows do not hold, or hold without a key, has no key at all.
#[test]
fn x_delta_node6_6_a_node_sign_key_is_made_from_the_verified_nodes_rows_and_binds_the_node() {
    let (one, two) = (Seed([1; 32]), Seed([2; 32]));
    let v = verified_with(&[(1, pubkey(&one)), (2, pubkey(&two)), (3, "  ".to_string())]);
    let k1 = NodeSignKey::of(&v, 1).expect("node 1's key");
    let k2 = NodeSignKey::of(&v, 2).expect("node 2's key");
    assert_eq!((k1.node_id(), k2.node_id()), (1, 2));
    assert!(
        NodeSignKey::of(&v, 9).is_none(),
        "a node the rows do not hold"
    );
    assert!(NodeSignKey::of(&v, 3).is_none(), "a row without a key");
    let boot = crate::alerts::BootFacts {
        boot_id: "boot-1".into(),
        started_at: 1_790_000_000,
        updated_at: 1_790_000_060,
        phase: "serving".into(),
        release: "v2".into(),
        upgrade: None,
        clock_ok: true,
        dropped: 0,
    };
    let report = |node_id: u64| BootReport {
        node_id,
        boot: boot.clone(),
    };
    // node 1's own row, opened with node 1's key
    let proof = VerifiedBoot::verify(NodeSigned::sign(report(1), &one), &k1).expect("its own row");
    assert_eq!(proof.node_id(), 1);
    assert_eq!(proof.boot(), &boot);
    // node 2 signs a row that names node 1: its signature holds under node 2's key and the row is not node 2's word
    assert_eq!(
        VerifiedBoot::verify(NodeSigned::sign(report(1), &two), &k2),
        Err(Refused::NamesAnotherNode)
    );
    // node 1's row opened with node 2's key: the signature does not verify
    assert_eq!(
        VerifiedBoot::verify(NodeSigned::sign(report(1), &one), &k2),
        Err(Refused::BadSignature)
    );
}
