use super::*;

fn limits() -> Limits {
    Limits::default()
}

fn record(ip: &str, count: u64, dkim: &str, spf: &str) -> String {
    format!(
        "<record><row><source_ip>{ip}</source_ip><count>{count}</count><policy_evaluated><disposition>none</disposition><dkim>{dkim}</dkim><spf>{spf}</spf></policy_evaluated></row>\
         <identifiers><header_from>example.org</header_from></identifiers>\
         <auth_results><dkim><domain>example.org</domain><result>fail</result></dkim><spf><domain>example.org</domain><result>fail</result></spf></auth_results></record>"
    )
}

fn xml(records: &[String]) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" ?><feedback><report_metadata><org_name>google.com</org_name><email>noreply@google.com</email><report_id>1234</report_id>\
         <date_range><begin>1700000000</begin><end>1700086399</end></date_range></report_metadata>\
         <policy_published><domain>example.org</domain><adkim>r</adkim><aspf>r</aspf><p>none</p><pct>100</pct></policy_published>{}</feedback>",
        records.concat()
    )
}

#[test]
fn a_report_is_read_row_by_row_and_the_result_is_the_one_the_receiver_decided() {
    let report = parse_report(&xml(&[record("203.0.113.7", 12, "pass", "pass"), record("198.51.100.4", 3, "fail", "pass"), record("192.0.2.9", 2, "fail", "fail")]), &limits()).unwrap();
    assert_eq!((report.reporter.as_str(), report.id.as_str(), report.domain.as_str()), ("google.com", "1234", "example.org"));
    assert_eq!((report.begin, report.end), (1_700_000_000, 1_700_086_399));
    assert_eq!(report.rows.len(), 3);
    assert_eq!((report.rows[0].count, report.rows[0].passes()), (12, true));
    assert!(report.rows[1].passes(), "SPF alone is enough");
    assert!(!report.rows[2].passes());
    // the dkim and spf of auth_results (both fail in the fixture) are not the evaluated result
    assert!(report.rows[0].dkim_pass && report.rows[0].spf_pass);
}

#[test]
fn text_that_is_no_report_is_unreadable() {
    for text in ["", "hello", "<feedback></feedback>", "<html><body>feedback</body></html>"] {
        assert_eq!(parse_report(text, &limits()).unwrap_err().key, "azworkspace-rep-dmarc-unreadable", "{text:?}");
    }
}

#[test]
fn a_row_with_a_source_that_is_no_address_is_left_out() {
    let report = parse_report(&xml(&[record("not-an-ip", 5, "pass", "pass"), record("203.0.113.7", 1, "pass", "pass")]), &limits()).unwrap();
    assert_eq!(report.rows.len(), 1);
}

#[test]
fn a_dtd_and_entities_are_not_followed() {
    let hostile = "<?xml version=\"1.0\"?><!DOCTYPE feedback [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><feedback><report_metadata><org_name>&xxe;</org_name></report_metadata>".to_string()
        + &record("203.0.113.7", 1, "pass", "pass")
        + "</feedback>";
    let report = parse_report(&hostile, &limits()).unwrap();
    assert_eq!(report.reporter, "&xxe;", "an entity that is not one of the five is plain text");
    assert_eq!(report.rows.len(), 1);
    let escaped = xml(&[record("203.0.113.7", 1, "pass", "pass")]).replace("google.com", "a &amp; b &lt;c&gt;");
    assert_eq!(parse_report(&escaped, &limits()).unwrap().reporter, "a & b <c>");
}

#[test]
fn a_huge_report_is_cut_with_a_flag() {
    let compact = |ip: String| format!("<record><row><source_ip>{ip}</source_ip><count>1</count><policy_evaluated><dkim>pass</dkim><spf>pass</spf></policy_evaluated></row></record>");
    let many: Vec<String> = (0..MAX_ROWS + 10).map(|i| compact(format!("10.0.{}.{}", i / 250, i % 250 + 1))).collect();
    let report = parse_report(&xml(&many), &limits()).unwrap();
    assert_eq!(report.rows.len(), MAX_ROWS);
    assert!(report.cut);
    let padded = xml(&[record("203.0.113.7", 1, "pass", "pass")]) + &" ".repeat(MAX_REPORT_BYTES);
    let report = parse_report(&padded, &limits()).unwrap();
    assert_eq!(report.rows.len(), 1, "what was read before the cut is kept");
}

#[test]
fn a_count_that_is_not_a_number_is_one_message_and_a_huge_count_does_not_overflow() {
    let report = parse_report(&xml(&[record("203.0.113.7", 0, "pass", "pass").replace("<count>0</count>", "<count>many</count>")]), &limits()).unwrap();
    assert_eq!(report.rows[0].count, 1);
    let big = parse_report(&xml(&[record("203.0.113.7", u64::MAX, "pass", "pass"), record("203.0.113.7", u64::MAX, "fail", "fail")]), &limits()).unwrap();
    let sum = summarise(&[big]);
    assert_eq!(sum.messages, u64::MAX);
    assert_eq!(sum.sources.len(), 1);
}

#[test]
fn the_sum_is_by_sending_address_most_messages_first() {
    let a = parse_report(&xml(&[record("203.0.113.7", 10, "pass", "pass"), record("198.51.100.4", 5, "fail", "fail")]), &limits()).unwrap();
    let b = parse_report(&xml(&[record("203.0.113.7", 10, "pass", "fail"), record("198.51.100.4", 5, "fail", "fail")]), &limits()).unwrap();
    let sum = summarise(&[a, b]);
    assert_eq!((sum.reports, sum.messages, sum.passed), (2, 30, 20));
    assert_eq!(sum.sources[0], SourceStat { ip: "203.0.113.7".to_string(), messages: 20, passed: 20 });
    assert_eq!(sum.sources[1].share(), 0.0);
    assert!((sum.share() - 2.0 / 3.0).abs() < 1e-9);
    assert_eq!(summarise(&[]).share(), 1.0);
}

#[test]
fn no_reports_yet_is_said_calmly() {
    let found = findings(&summarise(&[]), &[]);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].level, found[0].words.key.as_str()), (Level::Ok, "azworkspace-rep-dmarc-none-yet"));
}

#[test]
fn nearly_everything_passing_is_one_good_row() {
    let report = parse_report(&xml(&[record("203.0.113.7", 99, "pass", "pass"), record("198.51.100.4", 1, "fail", "fail")]), &limits()).unwrap();
    let found = findings(&summarise(&[report]), &["203.0.113.7".to_string()]);
    assert_eq!(found.len(), 2, "the good row, then the one source below the line");
    assert_eq!(found[0].level, Level::Ok);
    assert_eq!(found[0].words.get("percent"), Some("99"));
}

#[test]
fn a_failing_source_is_named_and_the_own_one_is_told_apart_from_a_stranger() {
    let report = parse_report(&xml(&[record("203.0.113.7", 6, "pass", "pass"), record("203.0.113.9", 4, "fail", "fail"), record("198.51.100.4", 10, "fail", "fail")]), &limits()).unwrap();
    let found = findings(&summarise(&[report]), &["203.0.113.9".to_string()]);
    assert_eq!(found[0].level, Level::Warn);
    let own = found.iter().find(|c| c.id == "rep-dmarc-source-203.0.113.9").unwrap();
    assert_eq!(own.words.key, "azworkspace-rep-dmarc-own-fails");
    let other = found.iter().find(|c| c.id == "rep-dmarc-source-198.51.100.4").unwrap();
    assert_eq!(other.words.key, "azworkspace-rep-dmarc-other-fails");
    assert_eq!((other.words.get("failed"), other.words.get("messages")), (Some("10"), Some("10")));
}

#[test]
fn only_the_first_few_failing_sources_are_named() {
    let rows: Vec<String> = (1..=8).map(|i| record(&format!("198.51.100.{i}"), 10, "fail", "fail")).collect();
    let found = findings(&summarise(&[parse_report(&xml(&rows), &limits()).unwrap()]), &[]);
    assert_eq!(found.len(), 1 + MAX_NAMED);
}
