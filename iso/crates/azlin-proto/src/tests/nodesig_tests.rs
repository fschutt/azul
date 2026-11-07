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
        at: 1_790_000_000,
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
        ("at", |r| r.at += 1),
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
