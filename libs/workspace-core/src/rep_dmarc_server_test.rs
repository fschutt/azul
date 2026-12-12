//! The DMARC reports that the server has read: the script, the shapes the tool may print, and what
//! is left out. The JSON follows the reference page of the object `DmarcExternalReport`.

use super::*;
use crate::rep_dmarc::summarise;

fn limits() -> Limits {
    Limits::default()
}

fn record(ip: &str, count: u64, dkim: &str, spf: &str) -> String {
    format!(
        r#"{{"sourceIp":"{ip}","count":{count},"evaluatedDisposition":"none","evaluatedDkim":"{dkim}","evaluatedSpf":"{spf}","envelopeFrom":"example.org","headerFrom":"example.org","dkimResults":[],"spfResults":[]}}"#
    )
}

fn report(id: &str, domain: &str, records: &[String]) -> String {
    format!(
        r#"{{"version":1.0,"orgName":"google.com","email":"noreply@google.com","reportId":"{id}","dateRangeStart":"2026-12-08T00:00:00Z","dateRangeEnd":"2026-12-08T23:59:59Z","policyDomain":"{domain}","policyAdkim":"relaxed","policyAspf":"relaxed","policyDisposition":"none","records":[{}]}}"#,
        records.join(",")
    )
}

fn answer(blocks: &[String]) -> String {
    let mut text = String::from("AZ-DMARC-QUERY=ok\n");
    for block in blocks {
        text.push_str(&format!("{BEGIN}\n{block}\n\n{END}\n"));
    }
    text
}

#[test]
fn the_script_asks_for_the_newest_reports_and_holds_no_secret() {
    let script = dmarc_script("example.org").expect("a script");
    // the real server refuses a filter on the domain (`unsupportedFilter`): the reader keeps the domain
    assert!(script.contains("cli query DmarcExternalReport --json --fields id 2>/dev/null"));
    assert!(!script.contains("--where"));
    assert!(script.contains("cli get DmarcExternalReport \"$ID\""));
    assert!(script.contains("AZ-DMARC-QUERY=ok") && script.contains("AZ-DMARC-QUERY=failed"));
    assert!(script.contains(&format!("head -n {MAX_REPORTS}")), "the newest ids, which the server lists first");
    assert!(script.contains("sudo -n"), "a user that is not root asks with sudo, as the other scripts do");
    // the administrator's secret comes from the file on the server, by its name only
    assert!(script.contains("/etc/stalwart/cli.env"));
    for text in ["STALWART_PASSWORD=", "secret", "token", "--password", "--secret"] {
        assert!(!script.to_ascii_lowercase().contains(&text.to_ascii_lowercase()), "{text}");
    }
}

#[test]
fn a_name_that_is_no_domain_goes_into_no_script() {
    let long = "a".repeat(300);
    for text in ["", "a b", "x;rm -rf /", "a'b", "$(id)", "a\nb", long.as_str()] {
        assert_eq!(dmarc_script(text), None, "{text:?}");
    }
    assert!(dmarc_script("mail.example-corp.org").is_some());
}

#[test]
fn a_report_is_read_with_its_dates_its_rows_and_the_result_the_receiver_decided() {
    let json = report("r-1", "example.org", &[record("203.0.113.7", 12, "pass", "pass"), record("198.51.100.4", 3, "fail", "pass"), record("192.0.2.9", 2, "fail", "fail")]);
    let read = parse_reports(&answer(&[json]), "example.org", &limits());
    assert!(read.asked);
    assert_eq!(read.unreadable, 0);
    let [report] = &read.reports[..] else { panic!("one report: {:?}", read.reports) };
    assert_eq!((report.reporter.as_str(), report.id.as_str(), report.domain.as_str()), ("google.com", "r-1", "example.org"));
    let day = days_from_civil(2026, 12, 8) * 86_400;
    assert_eq!((report.begin, report.end), (day, day + 86_399));
    assert_eq!(report.rows.len(), 3);
    assert_eq!((report.rows[0].count, report.rows[0].passes(), report.rows[0].disposition.as_str()), (12, true, "none"));
    assert!(report.rows[1].passes() && !report.rows[2].passes());
    let sum = summarise(&read.reports);
    assert_eq!((sum.messages, sum.passed), (17, 15));
}

#[test]
fn the_tool_may_print_the_object_the_object_with_its_id_or_a_list() {
    let body = report("r-2", "example.org", &[record("203.0.113.7", 4, "pass", "fail")]);
    let shapes = [
        format!(r#"{{"report":{body}}}"#),
        format!(r#"{{"id":"b","receivedAt":"2026-12-09T01:02:03Z","report":{body}}}"#),
        format!(r#"{{"list":[{{"id":"b","report":{body}}}]}}"#),
        body.clone(),
    ];
    for shape in shapes {
        let read = parse_reports(&answer(std::slice::from_ref(&shape)), "example.org", &limits());
        assert_eq!(read.reports.len(), 1, "{shape}");
        assert_eq!(read.reports[0].rows.len(), 1);
    }
}

#[test]
fn a_count_written_as_text_and_a_time_written_as_seconds_are_read() {
    let json = r#"{"report":{"reportId":"r-3","orgName":"x","policyDomain":"example.org","dateRangeStart":1700000000,"dateRangeEnd":"1700086399","records":[{"sourceIp":"203.0.113.7","count":"7","evaluatedDkim":"PASS","evaluatedSpf":"fail"}]}}"#;
    let read = parse_reports(&answer(&[json.to_string()]), "example.org", &limits());
    let report = &read.reports[0];
    assert_eq!(report.begin, 1_700_000_000, "a number is seconds");
    assert_eq!(report.end, 0, "a text that is no date is no time");
    assert_eq!((report.rows[0].count, report.rows[0].dkim_pass, report.rows[0].spf_pass, report.rows[0].disposition.as_str()), (7, true, false, "none"));
}

#[test]
fn a_tool_that_did_not_run_gives_no_answer_and_no_numbers() {
    for stdout in ["AZ-DMARC-QUERY=failed\n", "", "AZ-DMARC-QUERY=ok-ish\n", "nothing here"] {
        let read = parse_reports(stdout, "example.org", &limits());
        assert_eq!(read, Read::default(), "{stdout:?}");
    }
}

#[test]
fn a_list_that_is_empty_is_an_answer_with_no_reports_yet() {
    let read = parse_reports("AZ-DMARC-QUERY=ok\n", "example.org", &limits());
    assert!(read.asked);
    assert!(read.reports.is_empty());
    assert_eq!(read.unreadable, 0);
}

#[test]
fn an_answer_that_is_no_report_is_counted_and_never_turned_into_numbers() {
    let good = report("r-4", "example.org", &[record("203.0.113.7", 5, "pass", "pass")]);
    let blocks = [
        "ID: b\nreportId: r-x\ncount: 99".to_string(),
        "{not json at all".to_string(),
        r#"{"report":{"orgName":"x"}}"#.to_string(),
        r#"[1,2,3]"#.to_string(),
        good,
    ];
    let read = parse_reports(&answer(&blocks), "example.org", &limits());
    assert_eq!(read.unreadable, 4);
    assert_eq!(read.reports.len(), 1);
    assert_eq!(summarise(&read.reports).messages, 5);
}

#[test]
fn a_report_about_another_domain_and_a_second_copy_are_left_out_and_the_case_of_the_name_does_not_matter() {
    let mine = report("r-5", "Example.ORG.", &[record("203.0.113.7", 5, "pass", "pass")]);
    let other = report("r-6", "other.example", &[record("203.0.113.7", 50, "fail", "fail")]);
    let read = parse_reports(&answer(&[mine.clone(), other, mine]), "example.org", &limits());
    assert_eq!(read.reports.len(), 1);
    assert_eq!(read.reports[0].id, "r-5");
    assert_eq!(read.unreadable, 0);
}

#[test]
fn a_row_without_a_sending_address_is_left_out_and_too_many_rows_are_cut() {
    let mut records = vec![r#"{"count":5,"evaluatedDkim":"pass","evaluatedSpf":"pass"}"#.to_string()];
    records.extend((0..MAX_ROWS + 5).map(|i| format!(r#"{{"sourceIp":"10.0.{}.{}","count":1,"evaluatedDkim":"pass","evaluatedSpf":"pass"}}"#, i / 250, i % 250)));
    let read = parse_reports(&answer(&[report("r-7", "example.org", &records)]), "example.org", &limits());
    let report = &read.reports[0];
    assert!(report.cut);
    assert!(report.rows.len() <= MAX_ROWS);
    assert!(report.rows.iter().all(|r| !r.source_ip.is_empty()));
}

#[test]
fn more_reports_than_the_cap_are_not_read_and_a_huge_answer_is_unreadable() {
    let one = |i: usize| report(&format!("r-{i}"), "example.org", &[record("203.0.113.7", 1, "pass", "pass")]);
    let blocks: Vec<String> = (0..MAX_REPORTS + 10).map(one).collect();
    let read = parse_reports(&answer(&blocks), "example.org", &limits());
    assert_eq!(read.reports.len(), MAX_REPORTS);

    let huge = format!(r#"{{"report":{{"reportId":"r-big","policyDomain":"example.org","pad":"{}"}}}}"#, "x".repeat(MAX_REPORT_BYTES + 10));
    let read = parse_reports(&answer(&[huge]), "example.org", &limits());
    assert_eq!((read.reports.len(), read.unreadable), (0, 1));
}

#[test]
fn a_long_name_in_a_report_is_cut_at_the_cap() {
    let long = "a".repeat(5000);
    let json = format!(r#"{{"report":{{"reportId":"{long}","orgName":"{long}","policyDomain":"example.org","records":[]}}}}"#);
    let read = parse_reports(&answer(&[json]), "example.org", &limits());
    let report = &read.reports[0];
    assert!(report.id.chars().count() <= limits().name_chars);
    assert!(report.reporter.chars().count() <= limits().domain_chars);
}
