//! The Finance page's documents, fetches and forms (no window).

use super::*;
use crate::model::{parse, Body, Parsed};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

fn finance(text: &str) -> FinanceBody {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => match d.body {
            Body::Finance(b) => *b,
            other => panic!("not a finance document: {other:?}"),
        },
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn every_finance_fixture_reads_as_its_document() {
    let reads = [
        ("summary", fixture!("finance-summary.json")),
        ("deadlines", fixture!("finance-deadlines.json")),
        ("ustva", fixture!("finance-ustva.json")),
        ("oss", fixture!("finance-oss.json")),
        ("datev", fixture!("finance-datev.json")),
        ("evidence", fixture!("finance-evidence.json")),
        ("journal", fixture!("finance-journal.json")),
        ("costs", fixture!("finance-costs.json")),
        ("project", fixture!("finance-project.json")),
    ];
    for (what, text) in reads {
        let body = finance(text);
        let ok = matches!(
            (what, &body),
            ("summary", FinanceBody::Summary(_))
                | ("deadlines", FinanceBody::Deadlines(_))
                | ("ustva", FinanceBody::Ustva(_))
                | ("oss", FinanceBody::Oss(_))
                | ("datev", FinanceBody::Datev(_))
                | ("evidence", FinanceBody::Evidence(_))
                | ("journal", FinanceBody::Journal(_))
                | ("costs", FinanceBody::Costs(_))
                | ("project", FinanceBody::Project(_))
        );
        assert!(ok, "{what}: {body:?}");
    }
    assert!(handles("finance summary"));
    assert!(!handles("finance post"), "an action, read as an action document");
}

#[test]
fn the_summary_brings_the_year_the_thresholds_and_the_deadlines() {
    let FinanceBody::Summary(s) = finance(fixture!("finance-summary.json")) else {
        panic!("a summary")
    };
    assert_eq!((s.year, s.gross_cents, s.vat_cents), (2026, 10_978, 995));
    assert_eq!(s.countries.len(), 3);
    assert_eq!(s.thresholds[0].name, "eu_10000");
    assert_eq!(s.deadlines[0].filing, "ustva");
    assert!(s.deadlines[0].moved && s.deadlines[0].filed);
    assert_eq!(s.deadlines[2].amount_cents, Some(76));
    assert_eq!(s.foreign[0].level, "ok");
}

#[test]
fn the_returns_bring_the_kennzahlen_and_the_oss_lines_with_their_csv() {
    let FinanceBody::Ustva(u) = finance(fixture!("finance-ustva.json")) else {
        panic!("a UStVA")
    };
    let kz83 = u.lines.iter().find(|l| l.kz == "83").expect("Kz 83");
    assert_eq!(kz83.value, "-49.24");
    assert_eq!(u.due, "2026-11-10");
    let FinanceBody::Oss(o) = finance(fixture!("finance-oss.json")) else {
        panic!("an OSS return")
    };
    assert_eq!(o.ret.lines.len(), 3);
    assert_eq!(o.ret.total_vat_cents, 1494);
    assert_eq!(o.ret.corrections[0].corrected_cents, Some(832));
    assert!(o.csv.as_deref().is_some_and(|c| c.starts_with("#v2.0\n")));
}

#[test]
fn the_projection_brings_its_months_and_the_merchants_of_record() {
    let FinanceBody::Project(p) = finance(fixture!("finance-project.json")) else {
        panic!("a projection")
    };
    assert_eq!(p.projection.rows.len(), 3);
    assert_eq!(p.projection.first_positive_month, Some(2));
    assert_eq!(p.projection.mor.len(), 4);
    assert_eq!(p.assumptions.route_monthly, "gocardless_sepa");
}

#[test]
fn the_returns_tab_opens_on_the_last_ended_month_and_quarter() {
    // 2026-10-10
    let now = 1_791_590_400;
    assert_eq!(default_periods(now), ("2026-09".to_string(), "2026-Q3".to_string()));
    // 2027-01-05: December and the fourth quarter of 2026
    let january = now + 87 * 86_400;
    assert_eq!(default_periods(january), ("2026-12".to_string(), "2026-Q4".to_string()));
}

fn filters(tab: usize) -> Filters {
    Filters {
        finance_tab: tab,
        finance_month: "2026-09".into(),
        finance_quarter: "2026-Q3".into(),
        finance_project: vec!["--months".into(), "12".into()],
        ..Filters::default()
    }
}

fn keys_and_args(tab: usize) -> Vec<String> {
    fetches(&filters(tab))
        .iter()
        .map(|f| format!("{}: {}", f.key, f.args.join(" ")))
        .collect()
}

#[test]
fn each_tab_fetches_its_documents() {
    assert_eq!(
        keys_and_args(0),
        [
            "finance-summary: finance summary",
            "finance-deadlines: finance deadlines",
        ]
    );
    assert_eq!(
        keys_and_args(1),
        [
            "finance-ustva: finance ustva 2026-09",
            "finance-oss: finance oss 2026-Q3",
        ]
    );
    assert_eq!(
        keys_and_args(2),
        [
            "finance-evidence: finance evidence",
            "finance-journal: finance journal",
        ]
    );
    assert_eq!(
        keys_and_args(3),
        [
            "finance-project: finance project --months 12",
            "finance-costs: finance costs",
        ]
    );
}

#[test]
fn the_projection_fields_become_azctls_flags_or_say_what_is_wrong() {
    let forms = Forms::default();
    let args = project_args(&forms).expect("the defaults are valid");
    assert_eq!(
        args.join(" "),
        "--months 24 --new 50 --growth 5 --churn 2 --yearly 40 --fill 30"
    );
    let mut bad = Forms::default();
    bad.set(Field::ProjMonths, "two years");
    assert!(project_args(&bad).is_err());
    let mut too_long = Forms::default();
    too_long.set(Field::ProjMonths, "121");
    assert!(project_args(&too_long).is_err(), "at most 10 years");
    let mut churn = Forms::default();
    churn.set(Field::ProjChurn, "150");
    assert!(project_args(&churn).is_err(), "a share is 0-100 %");
    let mut comma = Forms::default();
    comma.set(Field::ProjGrowth, "2,5");
    let args = project_args(&comma).expect("a decimal comma reads as a point");
    assert!(args.join(" ").contains("--growth 2.5"));
}

#[test]
fn a_period_runs_from_its_first_to_its_last_day() {
    let q = period_bounds("2026-Q4");
    assert_eq!(q, Some(("2026-10-01".to_string(), "2026-12-31".to_string())));
    let feb = period_bounds("2028-02");
    assert_eq!(feb, Some(("2028-02-01".to_string(), "2028-02-29".to_string())));
    assert_eq!(period_bounds("2026-Q5"), None);
    assert_eq!(period_bounds("autumn"), None);
}

#[test]
fn the_exports_go_to_documents_azlin_finance() {
    let dir = export_dir(Path::new("/Users/me"));
    assert_eq!(dir, PathBuf::from("/Users/me/Documents/Azlin/finance"));
}
