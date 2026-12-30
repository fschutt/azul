use super::*;

/// What version 1.3.2 answered for one report, without the parts that nobody reads.
const REAL: &str = r#"{"report":{"version":0.0,"orgName":"reporter.example","email":"noreply-dmarc@reporter.example","reportId":"fn-1797888986","dateRangeStart":"2026-12-20T21:36:26Z","errors":{},"policyDomain":"example.test","policyVersion":null,"records":{"0":{"sourceIp":"192.0.2.9","count":3,"evaluatedDisposition":"none","evaluatedDkim":"fail","evaluatedSpf":"fail","envelopeTo":null,"spfResults":{"0":{"domain":"example.test","scope":"unspecified","result":"fail","humanResult":null}},"extensions":{}},"1":{"sourceIp":"198.51.100.7","count":41,"evaluatedDisposition":"none","evaluatedDkim":"pass","evaluatedSpf":"pass"}},"extensions":{}},"id":"jssn0cjsafqa"}"#;

fn domain(name: &str) -> DnsName {
    DnsName::try_from(name.to_string()).unwrap()
}

fn report(id: &str, domain: &str, records: &Value) -> Value {
    json!({ "report": { "orgName": "r.example", "reportId": id, "policyDomain": domain, "records": records } })
}

fn row(address: &str, count: u64, dkim: &str, spf: &str) -> Value {
    json!({ "sourceIp": address, "count": count, "evaluatedDkim": dkim, "evaluatedSpf": spf })
}

#[test]
fn a_real_report_is_added_up() {
    let found = sum(vec![serde_json::from_str(REAL).unwrap()], &domain("example.test"));
    let sender = |address: &str, messages, passed| Sender { address: address.parse().unwrap(), messages, passed };
    assert_eq!(found, Reports { reports: 1, unreadable: 0, messages: 44, passed: 41, senders: vec![sender("198.51.100.7", 41, 41), sender("192.0.2.9", 3, 0)] });
}

#[test]
fn a_report_counts_once_and_only_for_its_own_domain() {
    let one = report("1", "Example.org.", &json!([row("192.0.2.1", 5, "fail", "pass"), row("192.0.2.1", 2, "fail", "fail"), { "sourceIp": null, "count": 9 }]));
    let all = vec![one.clone(), one, report("2", "example.net", &json!([row("192.0.2.2", 7, "pass", "pass")])), report("3", "example.org", &json!({}))];
    let found = sum(all, &domain("example.org"));
    assert_eq!((found.reports, found.unreadable, found.messages, found.passed), (2, 0, 7, 5));
    assert_eq!(found.senders.len(), 1);
}

/// Anybody can send a report. A bad one is counted as that, and the others are still added up.
#[test]
fn a_bad_report_is_not_turned_into_numbers() {
    let good = report("1", "example.org", &json!([row("2001:db8::1", u64::MAX, "pass", "fail"), row("2001:db8::1", 5, "pass", "fail")]));
    let all = vec![
        good,
        json!({ "id": "x" }),
        json!("text"),
        report("2", "example.org", &json!("none")),
        report("3", "example.org", &json!([row("192.0.2.1; id", 1, "pass", "pass")])),
        report("4", "example.org", &json!([{ "sourceIp": "192.0.2.1", "count": -1 }])),
    ];
    let found = sum(all, &domain("example.org"));
    assert_eq!((found.reports, found.unreadable, found.messages, found.passed), (1, 5, u64::MAX, u64::MAX));
}

#[test]
fn the_list_of_senders_has_an_end() {
    let rows: Vec<Value> = (0..Reports::SENDERS_MOST + 50).map(|number| row(&format!("10.0.{}.{}", number / 256, number % 256), number as u64, "pass", "pass")).collect();
    let found = sum(vec![report("1", "example.org", &json!(rows))], &domain("example.org"));
    assert_eq!(found.senders.len(), Reports::SENDERS_MOST);
    assert_eq!(found.senders[0].messages, (Reports::SENDERS_MOST + 49) as u64);
}
