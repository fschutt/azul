use super::*;

#[test]
fn cli_arg_builders_match_exact_azproxy_contract() {
    let plan = BindPlan {
        host: "wp.azlin.io".to_string(),
        alias: "main".to_string(),
        engine: Engine::Postgres,
        url: "postgres://db.example.net:5432/wp".to_string(),
        access: DbAccess::ReadWrite,
        secret_name: Some("WP_DB_PASS".to_string()),
    };
    assert_eq!(
        plan.args(),
        [
            "relay",
            "bind",
            "--site",
            "wp.azlin.io",
            "--alias",
            "main",
            "--engine",
            "postgres",
            "--url",
            "postgres://db.example.net:5432/wp",
            "--access",
            "rw",
            "--secret",
            "WP_DB_PASS"
        ]
    );
    let no_secret = BindPlan { secret_name: None, access: DbAccess::ReadOnly, ..plan };
    assert_eq!(
        no_secret.args(),
        [
            "relay",
            "bind",
            "--site",
            "wp.azlin.io",
            "--alias",
            "main",
            "--engine",
            "postgres",
            "--url",
            "postgres://db.example.net:5432/wp",
            "--access",
            "ro"
        ]
    );
    assert_eq!(BindPlan::set_secret_args("wp.azlin.io", "WP_DB_PASS"), ["set", "--site", "wp.azlin.io", "--secret", "WP_DB_PASS"]);
    assert_eq!(BindPlan::check_args("wp.azlin.io", "main"), ["relay", "check", "--site", "wp.azlin.io", "--alias", "main", "--json"]);
    assert_eq!(BindPlan::statements_args("wp.azlin.io"), ["relay", "statements", "--site", "wp.azlin.io", "--json"]);
    assert_eq!(BindPlan::approve_args("wp.azlin.io", "stmt-1"), ["relay", "approve", "--site", "wp.azlin.io", "--id", "stmt-1"]);
    assert_eq!(BindPlan::disable_args("wp.azlin.io", "stmt-1"), ["relay", "disable", "--site", "wp.azlin.io", "--id", "stmt-1"]);
    assert_eq!(BindPlan::audit_args("wp.azlin.io", 50), ["relay", "audit", "--site", "wp.azlin.io", "--limit", "50", "--json"]);
    assert_eq!(BindPlan::audit_verify_args("wp.azlin.io"), ["relay", "audit", "--site", "wp.azlin.io", "--verify", "--json"]);
    assert_eq!(BindPlan::audit_export_args("wp.azlin.io", AuditFormat::Json), ["relay", "audit", "--site", "wp.azlin.io", "--export", "json"]);
    assert_eq!(BindPlan::audit_export_args("wp.azlin.io", AuditFormat::Csv), ["relay", "audit", "--site", "wp.azlin.io", "--export", "csv"]);
}

#[test]
fn fake_bind_set_secret_and_check_never_record_secret_values() {
    let fake = FakeDatabases::new(1_800_000_000);
    assert!(fake.is_sample());
    let plan = BindPlan {
        host: "wp.azlin.io".to_string(),
        alias: "main".to_string(),
        engine: Engine::Postgres,
        url: "postgres://db.example.net:5432/wp".to_string(),
        access: DbAccess::ReadOnly,
        secret_name: Some("WP_PASS".to_string()),
    };
    let delivery = fake.bind(&plan).expect("bound");
    assert!(delivery.complete());
    assert_eq!(delivery.done, vec!["wp.azlin.io"]);

    let secret = Secret::new("super-secret-value-42");
    fake.set_secret("wp.azlin.io", "WP_PASS", &secret).expect("secret set");
    assert!(fake.has_secret("wp.azlin.io", "WP_PASS"));
    assert!(fake.calls().iter().all(|c| !c.contains("super-secret-value-42")));

    let health = fake.check("wp.azlin.io", "main").expect("checked");
    assert!(health.ok);
    assert_eq!(health.latency_ms, Some(15));

    fake.set_health("wp.azlin.io", "main", false, None, Some("connection refused".to_string()));
    let down = fake.check("wp.azlin.io", "main").expect("checked");
    assert!(!down.ok);
    assert_eq!(down.message.as_deref(), Some("connection refused"));

    let missing = fake.check("wp.azlin.io", "none").expect("checked");
    assert!(!missing.ok);

    let mut leaky = plan;
    leaky.url = "postgres://user:hunter2@db.example.net/wp".to_string();
    assert_eq!(fake.bind(&leaky), Err(DatabasesError::Refused(Words::new("azworkspace-databases-address-secret"))));
}

#[test]
fn fake_statements_approve_disable_and_audit_chain_verification_work() {
    let fake = FakeDatabases::sample(1_800_000_000);
    let stmts = fake.statements("wp.azlin.io").expect("statements");
    assert_eq!(stmts.len(), 3);
    assert_eq!(stmts[1].state, StatementState::Pending);

    fake.approve_statement("wp.azlin.io", "stmt-2").expect("approved");
    fake.disable_statement("wp.azlin.io", "stmt-1").expect("disabled");
    let updated = fake.statements("wp.azlin.io").expect("statements");
    assert_eq!(updated[0].state, StatementState::Disabled);
    assert_eq!(updated[1].state, StatementState::Approved);

    let summary = fake.audit_read("wp.azlin.io", 2).expect("audit");
    assert_eq!(summary.chain_intact_up_to, Some(5));
    assert_eq!(summary.broken_at, None);
    assert_eq!(summary.entries.len(), 2);
    assert_eq!((summary.entries[0].seq, summary.entries[1].seq), (4, 5));

    let verified = fake.audit_verify("wp.azlin.io").expect("verify");
    assert!(verified.ok);
    assert_eq!((verified.chain_intact_up_to, verified.broken_at, verified.checked), (Some(5), None, 5));

    let json = fake.audit_export("wp.azlin.io", AuditFormat::Json).expect("json");
    let parsed: AuditSummary = serde_json::from_str(&json).expect("valid json");
    assert_eq!(parsed.entries.len(), 5);
    assert!(!json.contains("sample-not-real"));

    let csv = fake.audit_export("wp.azlin.io", AuditFormat::Csv).expect("csv");
    assert!(csv.starts_with("seq,at,action,alias,statement_id,actor,outcome,prev_hash,hash\n"));
    assert_eq!(csv.lines().count(), 6);

    fake.tamper_audit("wp.azlin.io", 3);
    let broken = fake.audit_verify("wp.azlin.io").expect("verify");
    assert!(!broken.ok);
    assert_eq!((broken.chain_intact_up_to, broken.broken_at), (Some(2), Some(3)));
    let after = fake.audit_read("wp.azlin.io", 50).expect("audit");
    assert_eq!((after.chain_intact_up_to, after.broken_at), (Some(2), Some(3)));
}

#[test]
fn fake_fail_next_returns_error_once() {
    let fake = FakeDatabases::new(100);
    fake.fail_next(DatabasesError::Unreachable);
    assert_eq!(fake.statements("wp.azlin.io"), Err(DatabasesError::Unreachable));
    assert!(fake.statements("wp.azlin.io").is_ok());
}

#[test]
fn errors_map_to_expected_word_keys() {
    assert_eq!(DatabasesError::Unreachable.words().key, "azworkspace-databases-backend-unreachable");
    assert_eq!(DatabasesError::NotBuilt("azproxy").words().key, "azworkspace-databases-backend-not-built");
    assert_eq!(DatabasesError::Failed("boom".to_string()).words().key, "azworkspace-databases-backend-failed");
    assert_eq!(DatabasesError::Refused(Words::new("custom")).words().key, "custom");
}
