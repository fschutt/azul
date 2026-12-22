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
    chain_from(k, "", actions)
}

/// [`chain`], its first row following `first` (a chain's start: '' or a `pre:` digest).
fn chain_from(k: &AuditKey, first: &str, actions: &[&str]) -> Vec<ChainRow> {
    let mut out: Vec<ChainRow> = Vec::new();
    for (i, action) in actions.iter().enumerate() {
        let prev = out
            .last()
            .and_then(|r| r.hash.clone())
            .unwrap_or_else(|| first.to_string());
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

/// An unsigned row of the trail from before the chain.
fn unsigned(id: i64, at: i64, action: &str) -> ChainRow {
    ChainRow {
        id,
        at,
        actor: "ctl".into(),
        action: action.into(),
        detail: None,
        key_id: None,
        prev_hash: None,
        hash: None,
        sig: None,
    }
}

/// TESTREVIEW27 (audit_tests.rs:149): the database writer controls `at`, so an unsigned row
/// slipped in with a low id and stamped before the chain began passed the chain check as one
/// from before it. The chain's first row now commits to the rows from before it: one slipped
/// in, changed or removed breaks the start, while the old check still passes it.
#[test]
fn a_backdated_unsigned_row_breaks_the_chain() {
    let k = key(1);
    let before = vec![unsigned(1, 10, "rollout"), unsigned(2, 20, "rollout")];
    let start = pre_chain_digest(&before);
    assert!(start.starts_with(PRE_CHAIN), "{start}");
    let mut rows = before.clone();
    for mut r in chain_from(&k, &start, &["a", "b"]) {
        r.id += 2;
        rows.push(r);
    }
    assert_eq!(check_chain(&rows, &keys(&k)), Ok(()));
    assert_eq!(check_pre_chain(&rows), Ok(()));
    // slipped in later, with a free low id and a time before the chain
    let mut slipped = rows.clone();
    slipped.push(unsigned(0, 5, "rollout"));
    assert_eq!(
        check_chain(&slipped, &keys(&k)),
        Ok(()),
        "what the time rule alone lets through"
    );
    let e = check_pre_chain(&slipped).unwrap_err();
    assert!(e.contains("row 3") && e.contains("commit"), "{e}");
    // changed or removed
    let mut changed = rows.clone();
    changed[1].action = "drives-ban".into();
    assert!(
        check_pre_chain(&changed).is_err(),
        "a row from before changed"
    );
    let removed: Vec<ChainRow> = rows.iter().filter(|r| r.id != 1).cloned().collect();
    assert!(
        check_pre_chain(&removed).is_err(),
        "a row from before removed"
    );
    // a second start slipped in
    let mut twice = rows.clone();
    let mut other = chain_from(&k, &pre_chain_digest(&[]), &["x"]);
    other[0].id = 9;
    twice.extend(other);
    assert!(check_pre_chain(&twice)
        .unwrap_err()
        .contains("each start a chain"));
    // a chain begun before the digest (its first prev empty) has nothing to check
    assert_eq!(check_pre_chain(&chain(&k, &["a"])), Ok(()));
}

/// The same through azctl on the stand-in database: the chain's first row commits to the rows
/// written before it, `azctl audit` says ok, and a backdated unsigned row inserted afterwards
/// makes it say where the start breaks, whatever the window.
#[test]
fn ctl_s_chain_start_commits_to_the_rows_before_it() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "insert into rollout_log(id, at, actor, action) values(5, 100, 'ctl', 'rollout')",
            "insert into rollout_log(id, at, actor, action) values(6, 200, 'ctl', 'rollout')",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        ctl.rollout_log("ctl", "node-add", None).await.unwrap();
        ctl.rollout_log("ctl", "creds", None).await.unwrap();
        let first = ctl
            .client
            .query(
                "select prev_hash from rollout_log where hash is not null order by id limit 1",
                vec![],
            )
            .await
            .unwrap();
        let prev = first
            .first()
            .map(|r| r.str("prev_hash"))
            .unwrap_or_default();
        assert!(prev.starts_with(PRE_CHAIN), "{prev}");
        let day = azlin_proto::units::Days::new(1);
        assert_eq!(audit(&ctl, day, None).await.unwrap().chain, "ok");
        ctl.client
            .execute(
                "insert into rollout_log(id, at, actor, action) values(1, 50, 'ctl', 'drives-unban')",
                vec![],
            )
            .await
            .unwrap();
        let d = audit(&ctl, day, None).await.unwrap();
        assert!(d.chain.contains("does not commit"), "{}", d.chain);
    });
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

/// ARCH27 C42 (LEFTOVERS27): in live, the page about an operator's grant on a customer's bucket
/// (`operator-credential`) was a second write after the audit row, best effort: a lost one left
/// the grant made and nobody told. It now goes in with the audit row or neither does, and without
/// the row nothing is granted.
#[test]
fn c42_the_page_about_an_operators_grant_goes_in_with_its_audit_row_or_neither_does() {
    use azlin_proto::hrana::Stmt;
    use azlin_proto::watcher::OPERATOR_CREDENTIAL_EVENT;
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let count = |sql: &'static str| {
            let ctl = &ctl;
            async move {
                ctl.client
                    .query(sql, vec![])
                    .await
                    .unwrap()
                    .first()
                    .map(|r| r.i64("n"))
            }
        };
        let page =
            azlin_proto::stmts::node_event(0, 1_000, "info", OPERATOR_CREDENTIAL_EVENT, "creds", 1);
        ctl.audit_first_with("creds", Some("bucket d-1"), &[page])
            .await
            .unwrap();
        assert_eq!(
            count("select count(*) as n from rollout_log where action = 'creds'").await,
            Some(1)
        );
        assert_eq!(
            count("select count(*) as n from node_events where kind = 'operator_credential' and node_id = 0").await,
            Some(1),
            "the page beside its row"
        );
        assert_eq!(OPERATOR_CREDENTIAL_EVENT, "operator_credential");
        // a page that does not go in: no audit row either, and the grant is refused
        let lost = Stmt::new("insert into node_events(node_id) values(0)", vec![]);
        let err = ctl
            .audit_first_with("key-create", Some("bucket d-2"), &[lost])
            .await
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("nothing was changed"),
            "{err:#}"
        );
        assert_eq!(
            count("select count(*) as n from rollout_log where action = 'key-create'").await,
            Some(0),
            "the row went with the page"
        );
    });
}
