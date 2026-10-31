//! M13: the operator's audit trail names its operator, is signed with the operator's audit key
//! and chained, so a row that was changed, removed or slipped in shows; the table refuses
//! updates and deletes.

use std::collections::BTreeMap;

use azlin_proto::hrana::Value;

use super::*;

fn key(n: u8) -> AuditKey {
    AuditKey::of(Seed([n; 32]))
}

/// Rows as `append_stmts` writes them, one after the other, signed by `k`.
fn chain(k: &AuditKey, actions: &[&str]) -> Vec<ChainRow> {
    let mut out: Vec<ChainRow> = Vec::new();
    for (i, action) in actions.iter().enumerate() {
        let prev = out.last().and_then(|r| r.hash.clone()).unwrap_or_default();
        let stmts = append_stmts(k, "felix", &prev, 100 + i as i64, "ctl:felix", action, None);
        let a = &stmts[1].args;
        let text = |v: &Value| match v {
            Value::Text(s) => Some(s.clone()),
            _ => None,
        };
        out.push(ChainRow {
            id: i as i64 + 1,
            at: a[0].as_i64().unwrap(),
            actor: text(&a[1]).unwrap(),
            action: text(&a[2]).unwrap(),
            detail: text(&a[3]),
            key_id: text(&a[4]),
            prev_hash: text(&a[5]),
            hash: text(&a[6]),
            sig: text(&a[7]),
        });
    }
    out
}

fn keys(k: &AuditKey) -> BTreeMap<String, String> {
    BTreeMap::from([(k.id.clone(), k.pubkey.clone())])
}

#[test]
fn a_chain_as_azctl_writes_it_checks_and_names_its_operator_and_key() {
    let k = key(1);
    let rows = chain(&k, &["node-add", "bucket-set", "creds"]);
    assert_eq!(check_chain(&rows, &keys(&k)), Ok(()));
    assert_eq!(
        rows[0].prev_hash.as_deref(),
        Some(""),
        "the first follows nothing"
    );
    assert_eq!(rows[1].prev_hash, rows[0].hash);
    assert_eq!(rows[2].actor, "ctl:felix");
    assert_eq!(rows[2].key_id.as_deref(), Some(k.id.as_str()));
    assert_eq!(k.id.len(), 16, "8 bytes, hex");
    assert_ne!(key(2).id, k.id, "each operator's key its own id");
    let stmts = append_stmts(&k, "felix", "", 1, "ctl:felix", "x", None);
    assert!(
        stmts[0]
            .sql
            .starts_with("insert or ignore into operator_keys"),
        "{}",
        stmts[0].sql
    );
}

#[test]
fn a_changed_a_removed_and_a_slipped_in_row_break_the_chain() {
    let k = key(1);
    let rows = chain(&k, &["a", "b", "c"]);
    let mut changed = rows.clone();
    changed[1].detail = Some("not what was done".into());
    assert!(check_chain(&changed, &keys(&k))
        .unwrap_err()
        .contains("row 2 was changed"));
    let removed = vec![rows[0].clone(), rows[2].clone()];
    assert!(check_chain(&removed, &keys(&k))
        .unwrap_err()
        .contains("row 3 does not follow"));
    let mut slipped = rows.clone();
    slipped.push(ChainRow {
        id: 4,
        at: 200,
        actor: "ctl:someone".into(),
        action: "creds".into(),
        detail: None,
        key_id: None,
        prev_hash: None,
        hash: None,
        sig: None,
    });
    assert!(check_chain(&slipped, &keys(&k))
        .unwrap_err()
        .contains("row 4 is not signed"));
    let other = key(9);
    let mut forged = rows.clone();
    forged[2].key_id = Some(other.id.clone());
    forged[2].hash = Some(entry_hash(
        forged[2].prev_hash.as_deref().unwrap(),
        forged[2].at,
        &forged[2].actor,
        &forged[2].action,
        None,
        &other.id,
    ));
    let both = BTreeMap::from([
        (k.id.clone(), k.pubkey.clone()),
        (other.id.clone(), other.pubkey.clone()),
    ]);
    assert!(
        check_chain(&forged, &both)
            .unwrap_err()
            .contains("does not verify"),
        "the hash redone, the signature not"
    );
    assert!(check_chain(&rows, &BTreeMap::new())
        .unwrap_err()
        .contains("not in operator_keys"));
}

#[test]
fn rows_from_before_the_chain_are_no_break() {
    let k = key(1);
    let old = ChainRow {
        id: 1,
        at: 1,
        actor: "ctl".into(),
        action: "rollout".into(),
        detail: None,
        key_id: None,
        prev_hash: None,
        hash: None,
        sig: None,
    };
    let mut rows = vec![old];
    for mut r in chain(&k, &["a", "b"]) {
        r.id += 1;
        rows.push(r);
    }
    assert_eq!(check_chain(&rows, &keys(&k)), Ok(()));
}

/// TESTREVIEW27 (audit_tests.rs:125): an unsigned row inserted with a low id but stamped after
/// the chain began passed as "from before the chain".
#[test]
fn an_unsigned_row_newer_than_the_first_signed_one_breaks_the_chain() {
    let k = key(1);
    let slipped = ChainRow {
        id: 1,
        at: 5_000,
        actor: "ctl".into(),
        action: "rollout".into(),
        detail: None,
        key_id: None,
        prev_hash: None,
        hash: None,
        sig: None,
    };
    let mut rows = vec![slipped];
    for mut r in chain(&k, &["a", "b"]) {
        r.id += 1;
        rows.push(r);
    }
    let e = check_chain(&rows, &keys(&k)).unwrap_err();
    assert!(e.contains("row 1"), "{e}");
}

#[test]
fn ctl_writes_a_chained_signed_trail_the_database_will_not_change() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.rollout_log("ctl", "node-add", None).await.unwrap();
        ctl.rollout_log("ctl", "creds", Some("b1 d1 rw"))
            .await
            .unwrap();
        let d = audit(&ctl, azlin_proto::units::Days::new(1), None)
            .await
            .unwrap();
        assert_eq!(d.chain, "ok", "{d:?}");
        assert_eq!(d.entries.len(), 2);
        assert!(d.entries[0].actor.starts_with("ctl:"), "{:?}", d.entries[0]);
        assert!(d.entries.iter().all(|e| e.key_id.is_some()));
        for sql in [
            "update rollout_log set detail = 'other'",
            "delete from rollout_log",
        ] {
            let e = ctl.client.execute(sql, vec![]).await.unwrap_err();
            assert!(e.to_string().contains("append-only"), "{sql}: {e}");
        }
        assert!(audit_text(&d).contains("creds"));
    });
}
