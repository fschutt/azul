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
        ("costs", fixture!("finance-costs-model.json")),
        ("assets", fixture!("finance-assets.json")),
        ("ledger", fixture!("finance-ledger.json")),
        ("yearend", fixture!("finance-yearend.json")),
        ("annual", fixture!("finance-annual.json")),
        ("files", fixture!("finance-export.json")),
        ("files", fixture!("finance-ebilanz.json")),
        ("files", fixture!("finance-deposit.json")),
        ("zm", fixture!("finance-zm.json")),
        ("jurisdictions", fixture!("finance-jurisdictions.json")),
        ("jurisdictions", fixture!("finance-jurisdictions-code.json")),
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
                | ("assets", FinanceBody::Assets(_))
                | ("ledger", FinanceBody::Ledger(_))
                | ("yearend", FinanceBody::Yearend(_))
                | ("annual", FinanceBody::Annual(_))
                | ("files", FinanceBody::Files(_))
                | ("zm", FinanceBody::Zm(_))
                | ("jurisdictions", FinanceBody::Jurisdictions(_))
        );
        assert!(ok, "{what}: {body:?}");
    }
    assert!(handles("finance summary"));
    assert!(handles("finance yearend"), "a read without --post");
    assert!(!handles("finance post"), "an action, read as an action document");
    let plan = parse(fixture!("finance-yearend-plan.json"), Some(0));
    assert!(
        matches!(&plan, Parsed::Doc(d) if matches!(d.body, Body::Action(_))),
        "`finance yearend --post` answers an action document: {plan:?}"
    );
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
        finance_year: "2025".into(),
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
    assert_eq!(
        keys_and_args(4),
        [
            "finance-model: finance costs --month 2026-09 --model",
            "finance-assets: finance assets",
        ]
    );
    assert_eq!(
        keys_and_args(5),
        [
            "finance-yearend: finance yearend --year 2025",
            "finance-ledger: finance ledger --year 2025",
            "finance-annual: finance annual --year 2025",
        ]
    );
    assert_eq!(
        keys_and_args(6),
        ["finance-jurisdictions: finance jurisdictions"]
    );
    assert_eq!(crate::pages::Page::Finance.sections().len(), 7);
}

#[test]
fn the_calculator_and_the_jurisdiction_code_reach_their_fetches() {
    let mut f = filters(4);
    f.finance_model = vec!["--customers".into(), "120".into()];
    let args: Vec<String> = fetches(&f).iter().map(|x| x.args.join(" ")).collect();
    assert_eq!(args[0], "finance costs --month 2026-09 --model --customers 120");
    let mut f = filters(6);
    f.finance_code = "GB".into();
    let args: Vec<String> = fetches(&f).iter().map(|x| x.args.join(" ")).collect();
    assert_eq!(args, ["finance jurisdictions --code GB"]);
}

#[test]
fn the_calculators_fields_become_azctls_flags_or_say_what_is_wrong() {
    let _words = crate::l10n::in_english();
    let none = Forms::default();
    assert_eq!(model_args(&none), Ok(Vec::new()), "empty: azctl's own figures");
    let mut f = Forms::default();
    f.set(Field::CalcCustomers, " 120 ");
    f.set(Field::CalcCash, "5000,50");
    f.set(Field::CalcPaid, "430");
    let args = model_args(&f).expect("valid");
    assert_eq!(
        args.join(" "),
        "--customers 120 --cash 5000.50 --one-time-paid 430"
    );
    let mut bad = Forms::default();
    bad.set(Field::CalcCustomers, "many");
    assert!(model_args(&bad).is_err());
    let mut negative = Forms::default();
    negative.set(Field::CalcCash, "-5");
    assert!(model_args(&negative).is_err(), "cash is never negative");
    let mut thousands = Forms::default();
    thousands.set(Field::CalcPaid, "1.000,00");
    assert!(model_args(&thousands).is_err(), "no thousands separators");
}

#[test]
fn a_books_year_and_a_jurisdiction_code_are_checked() {
    let _words = crate::l10n::in_english();
    assert_eq!(books_year(" 2026 "), Ok("2026".to_string()));
    assert!(books_year("26").is_err());
    assert!(books_year("1999").is_err());
    assert_eq!(abroad_code(" gb "), Ok("GB".to_string()));
    assert_eq!(abroad_code("us-tx"), Ok("US-TX".to_string()));
    assert_eq!(abroad_code(""), Ok(String::new()), "empty: no code");
    assert!(abroad_code("G B").is_err());
    assert!(abroad_code("US-TX-AUSTIN-X").is_err(), "too long");
    let forms = Forms::default();
    assert_eq!(
        forms.get(Field::FinanceYear),
        Filters::default().finance_year,
        "the field opens on the year the tab shows"
    );
}

#[test]
fn the_filings_are_written_into_the_finance_folder() {
    let _words = crate::l10n::in_english();
    let dir = Path::new("/Users/me/Documents/Azlin/finance");
    let joined = |r: Result<Vec<String>, String>| r.expect("valid").join(" ");
    let at = |name: &str| dir.join(name).display().to_string();
    assert_eq!(
        joined(books_args("export", "2026", dir)),
        format!("finance export --year 2026 --out {}", at("books-2026"))
    );
    assert_eq!(
        joined(books_args("ebilanz", "2026", dir)),
        format!("finance ebilanz --year 2026 --out {}", at("ebilanz-2026.xml"))
    );
    assert_eq!(
        joined(books_args("deposit", "2026", dir)),
        format!("finance deposit --year 2026 --out {}", at("deposit-2026.html"))
    );
    assert!(books_args("bilanz", "2026", dir).is_err());
    assert!(books_args("export", "next year", dir).is_err());
    assert_eq!(
        joined(ustva_xml_args_in("2026-09", dir)),
        format!("finance ustva 2026-09 --xml {}", at("ustva-2026-09.xml"))
    );
    assert!(ustva_xml_args_in("2026-Q3", dir).is_err(), "a month");
    assert_eq!(
        joined(zm_args_in("2026-Q3", dir)),
        format!("finance zm 2026-Q3 --csv {}", at("zm-2026-Q3.csv"))
    );
    assert!(zm_args_in("2026-09", dir).is_err(), "a quarter");
}

#[test]
fn the_cost_model_brings_break_even_runway_and_the_five_kinds_of_cost() {
    let FinanceBody::Costs(c) = finance(fixture!("finance-costs-model.json")) else {
        panic!("costs")
    };
    let m = c.model.expect("the model");
    let r = &m.report;
    assert_eq!(r.break_even.as_ref().map(|p| p.customers), Some(73));
    assert_eq!(r.break_even_with_yearly.as_ref().map(|p| p.customers), Some(84));
    assert_eq!((r.runway_months, r.upfront_cents), (Some(8), 142_900));
    let sum = |items: &[CostItem]| items.iter().map(|i| i.cents).sum::<i64>();
    assert_eq!(sum(&m.model.one_time), r.one_time_cents);
    assert_eq!(sum(&m.model.yearly), r.yearly_cents);
    assert_eq!(sum(&m.model.monthly_fixed), r.monthly_fixed_cents);
    assert_eq!(sum(&m.model.per_customer), r.per_customer_cents);
    let _words = crate::l10n::in_english();
    let rows = model_kinds(&m);
    assert_eq!(rows.len(), 6, "(a), (b), (c), (d) and (e) per TB and per customer");
    assert!(rows[0].0.starts_with("(a)") && rows[5].0.starts_with("(e)"));
    let month = c.month.expect("the month");
    assert_eq!(month.invoices.len(), 3);
    assert_eq!(month.per_customer_cents, Some(5_374));
}

#[test]
fn the_asset_register_and_the_books_add_up() {
    let _words = crate::l10n::in_english();
    let FinanceBody::Assets(a) = finance(fixture!("finance-assets.json")) else {
        panic!("assets")
    };
    let closing: i64 = a.lines.iter().map(|l| l.closing_cents).sum();
    assert_eq!(closing, a.totals.closing_cents);
    assert!(a.closable);
    assert_eq!(a.findings[0].level, "warn");
    let FinanceBody::Ledger(l) = finance(fixture!("finance-ledger.json")) else {
        panic!("ledger")
    };
    assert!(l.verified);
    assert_eq!(l.trial_balance.iter().map(|t| t.balance).sum::<i64>(), 0);
    let FinanceBody::Yearend(y) = finance(fixture!("finance-yearend.json")) else {
        panic!("year-end")
    };
    let b = &y.balance_sheet;
    assert_eq!(b.total_assets_cents, b.total_equity_liabilities_cents);
    let net = y.income_statement.lines.last().expect("line 8");
    assert_eq!((net.key.as_str(), net.cents), ("8", y.net_income_cents));
    assert!(y.micro.micro && !y.posted);
    assert_eq!(y.findings.len(), 2);
    let sheet_rows = position_rows(&b.assets);
    assert!(sheet_rows.iter().any(|r| r.label.contains("Fehlbetrag")));
    let FinanceBody::Annual(an) = finance(fixture!("finance-annual.json")) else {
        panic!("annual")
    };
    assert_eq!(an.corporate.loss_carried_cents, 198_900);
    assert_eq!(an.trade.lines.len(), 8);
}

#[test]
fn abroad_shows_the_jurisdictions_that_matter_and_a_codes_checklist() {
    let FinanceBody::Jurisdictions(j) = finance(fixture!("finance-jurisdictions.json")) else {
        panic!("jurisdictions")
    };
    let shown: Vec<&str> = relevant(&j.statuses).iter().map(|s| s.code.as_str()).collect();
    assert_eq!(shown, ["GB", "NO", "RU", "KP"]);
    assert_eq!(j.alerts[0].code, "GB");
    let FinanceBody::Jurisdictions(gb) = finance(fixture!("finance-jurisdictions-code.json"))
    else {
        panic!("jurisdictions")
    };
    assert_eq!(gb.code.as_deref(), Some("GB"));
    assert_eq!(gb.checkout_rate_permille, Some(200));
    assert!(gb.checklist.iter().any(|c| c.contains("MTD")));
}

#[test]
fn the_new_schemes_and_filings_have_words() {
    let _words = crate::l10n::in_english();
    let t = azul_appkit::l10n::t;
    assert_eq!(t(scheme_words("registered")), "registered abroad");
    assert_eq!(t(filing_words("corporate_tax")), "corporate tax return");
    assert_eq!(t(filing_words("trade_tax")), "trade tax return");
    assert_eq!(t(filing_words("annual_statements")), "annual statements");
    assert_eq!(t(filing_words("deposit")), "deposit (Unternehmensregister)");
    assert_eq!(t(filing_words("transparency")), "Transparenzregister");
    let FinanceBody::Ustva(u) = finance(fixture!("finance-ustva.json")) else {
        panic!("a UStVA")
    };
    assert_eq!(u.checks[0].level, "warn");
}

#[test]
fn the_projection_fields_become_azctls_flags_or_say_what_is_wrong() {
    let _words = crate::l10n::in_english();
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
