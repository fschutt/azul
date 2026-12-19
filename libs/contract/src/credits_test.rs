use super::*;

#[test]
fn a_status_reads_with_the_optional_fields_left_out() {
    let text = r#"{"currency":"USD","month":"2026-12","balance_micros":17420000,"held_micros":300000,
        "available_micros":17120000,"account":{"monthly_micros":5000000,"on":true,"used_micros":3180000},
        "storage_writable":true}"#;
    let s: CreditsStatus = serde_json::from_str(text).expect("status");
    assert_eq!(s.owed_micros, 0);
    assert!(s.projects.is_empty() && s.last_runs.is_empty());
    assert_eq!(s.account.used_micros, 3_180_000);
}

#[test]
fn a_project_limit_is_flat_on_the_wire() {
    let p = ProjectLimitWire { name: "azul".into(), limit: LimitWire { monthly_micros: 5_000_000, on: true, used_micros: 1 } };
    assert_eq!(
        serde_json::to_string(&p).expect("json"),
        r#"{"name":"azul","monthly_micros":5000000,"on":true,"used_micros":1}"#
    );
}

#[test]
fn an_account_limit_request_leaves_the_project_out() {
    let r = LimitRequest { account: "team".into(), project: None, monthly_micros: 20_000_000, on: true };
    assert_eq!(serde_json::to_string(&r).expect("json"), r#"{"account":"team","monthly_micros":20000000,"on":true}"#);
}

#[test]
fn the_signed_message_puts_the_body_last() {
    assert_eq!(signed_message("POST", "/v1/credits/limit", 7, b"{}"), b"POST\n/v1/credits/limit\n7\n{}".to_vec());
}
