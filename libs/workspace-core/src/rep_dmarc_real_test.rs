//! A report as a real Stalwart 1.2.4 printed it (`stalwart-cli get DmarcExternalReport <id> --json`,
//! run by `azworkspace-vmrelay`, case 6, on 2026-12-10), one of 1.3.2 with two rows (2026-12-21), and the same rows as an array.

use super::*;
use crate::rep_dmarc::summarise;

/// The text of the tool, as it came: the rows are an object with the places as keys.
const REAL: &str = r#"{"report":{"version":0.0,"orgName":"reporter.example","email":"noreply-dmarc@reporter.example","extraContactInfo":null,"reportId":"azvmrelay-1796871780","dateRangeStart":"2026-12-09T03:03:00Z","dateRangeEnd":"2026-12-10T03:02:59Z","errors":{},"policyDomain":"example.test","policyVersion":null,"policyAdkim":"relaxed","policyAspf":"relaxed","policyDisposition":"none","policySubdomainDisposition":"none","policyTestingMode":false,"policyFailureReportingOptions":{},"records":{"0":{"sourceIp":"198.51.100.23","count":7,"evaluatedDisposition":"none","evaluatedDkim":"fail","evaluatedSpf":"fail","policyOverrideReasons":{},"envelopeTo":null,"envelopeFrom":"","headerFrom":"example.test","dkimResults":{},"spfResults":{"0":{"domain":"example.test","scope":"unspecified","result":"fail","humanResult":null}},"extensions":{}}},"extensions":{},"generator":null,"policyNp":"unspecified","policyDiscoveryMethod":"unspecified"},"from":"noreply-dmarc@reporter.example","subject":"Report Domain: example.test Submitter: reporter.example Report-ID: azvmrelay-1796871780","to":{"postmaster@example.test":true},"receivedAt":"2026-12-10T03:03:01Z","expiresAt":"2027-01-09T03:03:01Z","memberTenantId":null,"id":"jssn0cjsafqa"}"#;

/// The text of 1.3.2: the same form.
const REAL_1_3_2: &str = r#"{"report":{"version":0.0,"orgName":"reporter.example","email":"noreply-dmarc@reporter.example","extraContactInfo":null,"reportId":"fn-1797888986","dateRangeStart":"2026-12-20T21:36:26Z","dateRangeEnd":"2026-12-21T21:36:25Z","errors":{},"policyDomain":"example.test","policyVersion":null,"policyAdkim":"relaxed","policyAspf":"relaxed","policyDisposition":"none","policySubdomainDisposition":"none","policyTestingMode":false,"policyFailureReportingOptions":{},"records":{"0":{"sourceIp":"192.0.2.9","count":3,"evaluatedDisposition":"none","evaluatedDkim":"fail","evaluatedSpf":"fail","policyOverrideReasons":{},"envelopeTo":null,"envelopeFrom":"","headerFrom":"example.test","dkimResults":{},"spfResults":{"0":{"domain":"example.test","scope":"unspecified","result":"fail","humanResult":null}},"extensions":{}},"1":{"sourceIp":"198.51.100.7","count":41,"evaluatedDisposition":"none","evaluatedDkim":"pass","evaluatedSpf":"pass","policyOverrideReasons":{},"envelopeTo":null,"envelopeFrom":"","headerFrom":"example.test","dkimResults":{},"spfResults":{"0":{"domain":"example.test","scope":"unspecified","result":"pass","humanResult":null}},"extensions":{}}},"extensions":{},"generator":null,"policyNp":"unspecified","policyDiscoveryMethod":"unspecified"},"from":"noreply-dmarc@reporter.example","subject":"Report Domain: example.test Submitter: reporter.example Report-ID: fn-1797888986","to":{"postmaster@example.test":true},"receivedAt":"2026-12-21T21:36:26Z","expiresAt":"2027-01-20T21:36:26Z","memberTenantId":null,"id":"jupccl9iacaa"}"#;

fn answer(blocks: &[&str]) -> String {
    let mut text = String::from("AZ-DMARC-QUERY=ok\n");
    for block in blocks {
        text.push_str(&format!("{BEGIN}\n{block}\n\n{END}\n"));
    }
    text
}

#[test]
fn the_report_the_real_server_printed_is_read_with_its_row() {
    let read = parse_reports(&answer(&[REAL]), "example.test", &Limits::default());
    assert!(read.asked);
    assert_eq!(read.unreadable, 0);
    assert_eq!(read.reports.len(), 1);
    let report = &read.reports[0];
    assert_eq!((report.reporter.as_str(), report.id.as_str(), report.domain.as_str()), ("reporter.example", "azvmrelay-1796871780", "example.test"));
    assert_eq!(report.rows.len(), 1);
    let row = &report.rows[0];
    assert_eq!((row.source_ip.as_str(), row.count, row.dkim_pass, row.spf_pass, row.disposition.as_str()), ("198.51.100.23", 7, false, false, "none"));
    assert_eq!(report.end - report.begin, 86_399, "one day, from the text of the dates");
    assert!(report.begin > 1_700_000_000);
}

#[test]
fn the_places_of_the_rows_are_read_as_numbers() {
    let row = |ip: &str| format!(r#"{{"sourceIp":"{ip}","count":1,"evaluatedDisposition":"none","evaluatedDkim":"pass","evaluatedSpf":"pass"}}"#);
    let json = format!(
        r#"{{"report":{{"orgName":"r","reportId":"x","policyDomain":"example.test","dateRangeStart":"2026-12-09T00:00:00Z","dateRangeEnd":"2026-12-09T23:59:59Z","records":{{"10":{},"9":{},"0":{}}}}}}}"#,
        row("192.0.2.10"),
        row("192.0.2.9"),
        row("192.0.2.0")
    );
    let read = parse_reports(&answer(&[json.as_str()]), "example.test", &Limits::default());
    let ips: Vec<&str> = read.reports[0].rows.iter().map(|r| r.source_ip.as_str()).collect();
    assert_eq!(ips, ["192.0.2.0", "192.0.2.9", "192.0.2.10"]);
}

#[test]
fn rows_that_are_neither_an_array_nor_an_object_leave_the_report_without_rows() {
    for rows in ["null", "\"none\"", "7", "[]", "{}"] {
        let json = format!(r#"{{"report":{{"orgName":"r","reportId":"x","policyDomain":"example.test","records":{rows}}}}}"#);
        let read = parse_reports(&answer(&[json.as_str()]), "example.test", &Limits::default());
        assert_eq!(read.reports.len(), 1, "{rows}");
        assert!(read.reports[0].rows.is_empty(), "{rows}");
    }
}

#[test]
fn the_real_report_sums_up_as_a_report_that_failed_both_checks() {
    let read = parse_reports(&answer(&[REAL]), "example.test", &Limits::default());
    let sum = summarise(&read.reports);
    assert_eq!((sum.reports, sum.messages), (1, 7));
    assert_eq!(sum.passed, 0);
}

#[test]
fn a_report_of_1_3_2_is_read_with_both_rows() {
    let read = parse_reports(&answer(&[REAL_1_3_2]), "example.test", &Limits::default());
    assert_eq!((read.unreadable, read.reports.len()), (0, 1));
    let rows: Vec<_> = read.reports[0].rows.iter().map(|r| (r.source_ip.as_str(), r.count, r.dkim_pass, r.spf_pass)).collect();
    assert_eq!(rows, [("192.0.2.9", 3, false, false), ("198.51.100.7", 41, true, true)]);
    let sum = summarise(&read.reports);
    assert_eq!((sum.reports, sum.messages, sum.passed), (1, 44, 41));
}
