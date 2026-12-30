//! `azctl finance`'s documents, built from journals in memory (no Turso, no network).

use super::*;
use azlin_tax::booking::{book_reversal, book_sale, Context, SaleInput};
use azlin_tax::evidence::Evidence;
use azlin_tax::journal::{seal, GENESIS};
use azlin_tax::threshold::YearTotals;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

fn draft(evidence: &str, gross: Cents, months: i64, day: &str) -> Entry {
    let s = SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: format!("ck_{day}_{gross}"),
        event_id: None,
        provider: None,
        method: Some("sepa".into()),
        provider_ref: None,
        gross,
        tier: "1TB".into(),
        months,
        evidence: Evidence::decode(evidence).expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: None,
    };
    let ctx = Context {
        oss_since: Some(d("2024-01-01")),
        totals: YearTotals::default(),
    };
    book_sale(&s, &ctx)
}

/// `drafts` sealed into a chain from entry 1.
fn chain(drafts: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for (i, e) in drafts.into_iter().enumerate() {
        let prev = out.last().map_or(GENESIS.to_string(), |p| p.hash.clone());
        out.push(seal(e, i as i64 + 1, &prev));
    }
    out
}

/// October 2026: two German sales, a French yearly plan, a Swiss sale, a sale with all three
/// items differing, and the reversal of a German one.
fn october() -> Vec<Entry> {
    let de = draft("DE,DE,DE", 499, 1, "2026-10-01");
    chain(vec![
        de.clone(),
        draft("DE,DE,DE", 499, 1, "2026-10-02"),
        draft("FR,FR,LT", 4990, 12, "2026-10-03"),
        draft("CH,CH,CH", 4990, 12, "2026-10-04"),
        draft("FR,DE,LT", 499, 1, "2026-10-05"),
        book_reversal(&de, d("2026-10-20"), 499, None, None),
    ])
}

fn settings(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn an_entry_row_shows_days_and_codes_as_text() {
    let e = &october()[2];
    let row = entry_row(e);
    assert_eq!(row.seq, 3);
    assert_eq!(row.day, "2026-10-03");
    assert_eq!((row.kind.as_str(), row.scheme.as_str()), ("sale", "oss"));
    assert_eq!((row.country.as_str(), row.rate_permille), ("FR", 200));
    assert_eq!((row.gross_cents, row.vat_cents), (4990, 832));
    assert_eq!(
        (row.month.as_str(), row.quarter.as_str()),
        ("2026-10", "2026-Q4")
    );
    assert_eq!(
        (row.evidence.as_str(), row.rule.as_str()),
        ("FR,FR,LT", "two_items")
    );
    assert!(row.conflict);
}

#[test]
fn the_summary_sums_the_year_and_shows_the_thresholds_and_the_next_deadlines() {
    let cfg = FinanceConfig::default();
    let s = settings(&[("oss_since", "2026-01-01")]);
    let doc = summary_doc(&october(), 2026, d("2026-10-25"), &cfg, &s, &[]);
    assert_eq!(
        (doc.from.as_str(), doc.to.as_str()),
        ("2026-01-01", "2026-12-31")
    );
    assert_eq!(doc.oss_since.as_deref(), Some("2026-01-01"));
    assert_eq!(doc.gross_cents, 499 + 499 + 4990 + 4990 + 499 - 499);
    assert_eq!((doc.sales, doc.reversals), (5, 1));
    assert_eq!((doc.review, doc.conflicts), (1, 2));
    assert_eq!(doc.months.len(), 1);
    assert_eq!(doc.thresholds.len(), 2);
    assert_eq!(doc.thresholds[0].name, "eu_10000");
    // FR 41.58 net + FR 4.16 net (the declared fallback) count, the Swiss sale doesn't
    assert_eq!(doc.thresholds[0].current_cents, 4158 + 416);
    let ch: Vec<&ForeignStatus> = doc
        .foreign
        .iter()
        .filter(|f| f.country == c("CH"))
        .collect();
    assert_eq!(ch.len(), 1, "Switzerland is listed with its threshold");
    assert!(!doc.deadlines.is_empty());
    assert!(doc.deadlines.len() <= 6);
    assert_eq!(doc.deadlines[0].filing, "oss");
    assert_eq!(doc.journal_entries, 6);
    assert!(!doc.notes.is_empty());
}

#[test]
fn the_ustva_document_names_each_kennzahl_with_its_value() {
    let cfg = FinanceConfig::default();
    let october_2026 = Period::parse("2026-10").expect("a period");
    let doc = ustva_doc(&october(), october_2026, 5000, 0, &cfg, None);
    let kz = |k: &str| {
        doc.lines
            .iter()
            .find(|l| l.kz == k)
            .map(|l| l.value.clone())
            .unwrap_or_default()
    };
    // German gross 4.99 (two sales, one reversed): net 4.19 -> 4 euros, tax 0.76
    assert_eq!(kz("81"), "4");
    assert_eq!(kz("81 tax"), "0.76");
    // OSS FR 41.58 + 4.16 (the fallback sale, FR at 20 %), Swiss 49.90
    assert_eq!(kz("45"), "95");
    assert_eq!(kz("66"), "50.00");
    assert_eq!(kz("83"), "-49.24");
    assert_eq!(doc.due, "2026-11-10");
    assert!(!doc.moved);
    assert!(doc.notes.iter().any(|n| n.contains("Mein ELSTER")));
}

#[test]
fn the_oss_document_carries_the_csv_or_says_why_it_cannot() {
    let q4 = Quarter::parse("2026-Q4").expect("a quarter");
    let doc = oss_doc(&october(), q4, &[], None);
    assert_eq!(doc.due, "2027-01-31");
    let csv = doc.csv.as_deref().expect("a CSV");
    assert!(
        csv.starts_with("#v2.0\n1,FR\n2,FR,STANDARD,20.00,"),
        "{csv}"
    );
    assert_eq!(doc.csv_error, None);
    assert_eq!(
        doc.ret.total_vat_cents,
        money::vat_in_gross(4990 + 499, 200)
    );
    // a reversal of a Q3 sale without the figures filed for Q3: no CSV, and why
    let q3_sale = draft("FR,FR,FR", 4990, 12, "2026-09-10");
    let entries = chain(vec![
        q3_sale.clone(),
        book_reversal(&q3_sale, d("2026-10-02"), 4990, None, None),
    ]);
    let doc = oss_doc(&entries, q4, &[], None);
    assert_eq!(doc.csv, None);
    let why = doc.csv_error.unwrap_or_default();
    assert!(why.contains("FR 2026-Q3"), "{why}");
}

#[test]
fn a_filed_oss_return_supplies_the_figures_its_corrections_need() {
    let q3 = Quarter::parse("2026-Q3").expect("a quarter");
    let filed_q3 = FiledRow {
        return_kind: "oss".into(),
        period: "2026-Q3".into(),
        figures: json!({
            "lines": [{"country": "FR", "rate_permille": 200, "vat_cents": 1664}],
            "corrections": [],
        }),
        ..FiledRow::default()
    };
    let filed_q4 = FiledRow {
        return_kind: "oss".into(),
        period: "2026-Q4".into(),
        figures: json!({
            "lines": [],
            "corrections": [{"country": "FR", "period": "2026-Q3", "delta_vat_cents": -832}],
        }),
        ..FiledRow::default()
    };
    let ustva = FiledRow {
        return_kind: "ustva".into(),
        period: "2026-10".into(),
        ..FiledRow::default()
    };
    let declared = declared_from(&[filed_q3, filed_q4, ustva]);
    let fr_q3: Cents = declared
        .iter()
        .filter(|x| x.country == c("FR") && x.quarter == q3)
        .map(|x| x.vat_cents)
        .sum();
    assert_eq!(fr_q3, 1664 - 832);
    assert_eq!(declared.len(), 2);
}

#[test]
fn the_journal_document_verifies_the_whole_chain_and_shows_the_window() {
    let all = october();
    let doc = journal_doc(&all, Some(d("2026-10-02")), Some(d("2026-10-04")));
    assert_eq!(doc.total, 6);
    assert!(doc.verified);
    let seqs: Vec<i64> = doc.entries.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![2, 3, 4]);
    let mut broken = all.clone();
    broken[3].gross += 1;
    let doc = journal_doc(&broken, None, None);
    assert!(!doc.verified);
    assert_eq!(doc.chain_error, Some(ChainError::BadHash { seq: 4 }));
    assert!(doc.error.as_deref().is_some_and(|e| e.contains("entry 4")));
}

#[test]
fn the_evidence_document_lists_what_needs_review_the_conflicts_and_blocked_sales() {
    let mut drafts = vec![
        draft("FR,DE,LT", 499, 1, "2026-10-05"),
        draft("FR,FR,LT", 4990, 12, "2026-10-03"),
        draft("GB,GB,GB", 4990, 12, "2026-10-06"),
        draft("CH,CH,CH", 4990, 12, "2026-10-07"),
        draft("DE,DE,DE", 499, 1, "2026-01-01"),
    ];
    drafts.sort_by_key(|e| e.day);
    let entries = chain(drafts);
    let doc = evidence_doc(
        &entries,
        d("2026-10-10"),
        azlin_proto::units::Days::new(90),
        &settings(&[]),
    );
    assert_eq!(doc.from, "2026-07-12");
    assert_eq!(doc.sales, 4, "the January sale is older than 90 days");
    let review: Vec<&str> = doc.review.iter().map(|e| e.evidence.as_str()).collect();
    assert_eq!(review, vec!["FR,DE,LT"]);
    assert_eq!(doc.conflicts.len(), 2);
    assert!(
        doc.blocked.is_empty(),
        "every country is sold unless the operator blocks it"
    );
    assert_eq!(doc.rules.get("two_items"), Some(&3));
    let blocking = settings(&[("policy:GB", "block")]);
    let doc = evidence_doc(
        &entries,
        d("2026-10-10"),
        azlin_proto::units::Days::new(90),
        &blocking,
    );
    let blocked: Vec<&str> = doc.blocked.iter().map(|e| e.country.as_str()).collect();
    assert_eq!(blocked, vec!["GB"], "the UK blocked by the operator");
}

#[test]
fn the_rates_document_lists_the_sales_that_straddle_a_change_with_the_extra_vat() {
    // an Estonian year paid on 2025-06-15 at 22 %: from 2025-07-01 it is 24 %
    let ee = chain(vec![draft("EE,EE,EE", 4990, 12, "2025-06-15")]);
    let doc = rates_doc(&ee, d("2025-06-20"), None);
    assert_eq!(doc.table.len(), 27);
    let ee_rate = doc.table.iter().find(|r| r.country == "EE");
    assert_eq!(ee_rate.map(|r| r.rate_permille), Some(220));
    assert_eq!(doc.straddling.len(), 1);
    let s = &doc.straddling[0];
    assert_eq!(
        (s.change_day.as_str(), s.from_permille, s.to_permille),
        ("2025-07-01", 220, 240)
    );
    assert_eq!(s.months, 12);
    // 4990 at 24 % holds 966, at 22 % 900: 66 more, for the 349 of 365 days after the change
    assert_eq!(s.extra_vat_cents, 63);
    assert!(doc.changes_after.iter().any(|ch| ch.day == d("2025-07-01")));
    assert_eq!(months_of("Azlin Storage 1TB, 12 months"), 12);
    assert_eq!(months_of("Azlin Storage 1TB, 1 month"), 1);
    assert_eq!(months_of("Azlin Storage 1TB"), 0);
}

#[test]
fn the_tedb_check_is_ok_when_nothing_differs_and_a_finding_when_something_does() {
    let today = d("2026-10-10");
    let same: Vec<(Country, u32)> = rates::table_on(today);
    let doc = rates_doc(&[], today, Some(Ok(same.clone())));
    let check = doc.check.expect("a check");
    assert!(check.ok && check.differences.is_empty());
    let mut other = same;
    other[0].1 = 210;
    let doc = rates_doc(&[], today, Some(Ok(other)));
    let check = doc.check.expect("a check");
    assert!(!check.ok);
    assert_eq!(check.differences.len(), 1);
    let failed = rates_doc(&[], today, Some(Err("timeout".into())));
    let check = failed.check.expect("a check");
    assert!(!check.ok);
    assert_eq!(check.error.as_deref(), Some("timeout"));
}

#[test]
fn the_deadlines_carry_the_amount_to_pay_and_whether_they_were_filed() {
    let cfg = FinanceConfig::default();
    let s = settings(&[("oss_since", "2026-01-01")]);
    let filed = FiledRow {
        return_kind: "ustva".into(),
        period: "2026-09".into(),
        ..FiledRow::default()
    };
    let rows = deadline_rows(d("2026-10-10"), &cfg, &s, &october(), &[filed]);
    let ustva_sep = rows
        .iter()
        .find(|r| r.filing == "ustva" && r.period == "2026-09");
    let ustva_sep = ustva_sep.expect("September's UStVA is due on 12 October");
    assert_eq!(
        (ustva_sep.due.as_str(), ustva_sep.moved),
        ("2026-10-12", true)
    );
    assert_eq!(ustva_sep.days_left, 2);
    assert!(ustva_sep.filed);
    let ustva_oct = rows
        .iter()
        .find(|r| r.filing == "ustva" && r.period == "2026-10");
    let ustva_oct = ustva_oct.expect("October's UStVA");
    assert_eq!(ustva_oct.amount_cents, Some(76));
    assert!(!ustva_oct.filed);
    let oss_q4 = rows
        .iter()
        .find(|r| r.filing == "oss" && r.period == "2026-Q4");
    let oss_q4 = oss_q4.expect("the OSS return of Q4");
    assert_eq!(
        oss_q4.amount_cents,
        Some(money::vat_in_gross(4990 + 499, 200))
    );
    let without_oss = deadline_rows(d("2026-10-10"), &cfg, &settings(&[]), &[], &[]);
    assert!(
        !without_oss.iter().any(|r| r.filing == "oss"),
        "not registered"
    );
}

#[test]
fn the_providers_servers_are_costs_beside_finance_toml_s_items() {
    let line = |name: &str, cents: Cents| CostLine {
        name: name.to_string(),
        source: "dc1".to_string(),
        monthly_cents: cents,
        note: None,
    };
    let lines = vec![
        line("n1 (big)", 10_400),
        line("n2 (big)", 10_400),
        line("vm (small)", 399),
    ];
    let mut cfg = FinanceConfig::default();
    cfg.costs.items[0].monthly_cents = 500;
    cfg.costs.compliance_yearly_cents = 150_000;
    let doc = costs_doc(&cfg, Ok(lines));
    assert_eq!(doc.monthly_cents, 10_400 * 2 + 399 + 500);
    assert_eq!(doc.compliance_yearly_cents, 150_000);
    assert!(doc.items.iter().any(|i| i.source == "dc1"));
    assert!(doc.items.iter().any(|i| i.source == "finance.toml"));
    let offline = costs_doc(&cfg, Err("provider dc1: no credentials".into()));
    assert_eq!(offline.monthly_cents, 500);
    assert_eq!(
        offline.provider_error.as_deref(),
        Some("provider dc1: no credentials")
    );
}

/// The fixed ladder sold before the signed ones: the numbers below were worked out on it.
fn legacy_ladder() -> azlin_proto::prices::Ladder {
    let mut l = azlin_proto::prices::seed("decided").expect("a seed");
    l.tiers.clear();
    for (gb, month, year) in [
        (100u32, 99i64, 990i64),
        (500, 299, 2990),
        (1000, 499, 4990),
        (2000, 899, 8990),
        (6000, 1999, 19_990),
        (12_000, 3499, 34_990),
    ] {
        let mut prices = std::collections::BTreeMap::new();
        prices.insert(
            "EUR".to_string(),
            azlin_proto::prices::TierPrice {
                month_cents: month,
                year_cents: year,
            },
        );
        l.tiers.push(azlin_proto::prices::LadderTier {
            id: azlin_proto::ladder::size_id(gb),
            quota_bytes: i64::from(gb) * 1_000_000_000,
            prices,
            methods: Vec::new(),
            yearly_only: false,
            watch_fill: gb >= 1000,
        });
    }
    l
}

#[test]
fn the_projection_takes_the_tier_mix_the_overrides_and_the_costs() {
    let mut cfg = FinanceConfig::default();
    cfg.costs.compliance_yearly_cents = 150_000;
    let ladder = legacy_ladder();
    let o = ProjectOverrides {
        months: Some(12),
        new_per_month: Some(100.0),
        ..ProjectOverrides::default()
    };
    let doc = project_doc(&cfg, &o, &ladder, 60_000, Some(195));
    assert_eq!(doc.assumptions.months, 12);
    assert!((doc.assumptions.new_per_month - 100.0).abs() < 1e-9);
    assert_eq!(doc.assumptions.vat_permille, 195, "the journal's mix");
    assert_eq!(doc.assumptions.tiers.len(), 6);
    assert_eq!(doc.assumptions.route_monthly, Route::GocardlessSepa);
    assert_eq!(doc.costs.fixed_monthly_cents, 60_000);
    assert_eq!(doc.costs.compliance_yearly_cents, 150_000);
    assert_eq!(doc.projection.rows.len(), 12);
    assert_eq!(doc.projection.mor.len(), 4);
    // a break-even per tier and period against every merchant of record
    assert_eq!(doc.break_even.len(), 6 * 2 * 4);
    const KEY: (&str, &str, &str) = ("1TB", "month", "paddle");
    let key = |b: &BreakEven| (b.tier.clone(), b.period.clone(), b.mor.clone());
    let paddle_1tb = doc
        .break_even
        .iter()
        .find(|b| {
            let (t, p, m) = key(b);
            (t.as_str(), p.as_str(), m.as_str()) == KEY
        })
        .expect("1 TB monthly against Paddle");
    // SEPA at GoCardless: 0.25 against Paddle's 0.75 on 4.99, EUR 1,500 a year
    let want = money::div_round(150_000 * 499, 12 * 50) as Cents;
    assert_eq!(paddle_1tb.monthly_cents, Some(want));
    let vat_default = project_doc(&cfg, &ProjectOverrides::default(), &ladder, 0, None);
    assert_eq!(vat_default.assumptions.vat_permille, 200);
}

#[test]
fn the_country_mixs_vat_comes_from_the_last_years_sales() {
    let entries = october();
    // DE 419 + 419 - 419 net at 19 %, FR 4158 + 416 at 20 %, CH 4990 at 0 %
    let vat = journal_vat(&entries, d("2026-10-25")).expect("sales");
    let net = 419 + 4158 + 4990 + 416;
    let tax = 80 + 832 + 83;
    assert_eq!(
        vat,
        money::div_round(1000 * tax as i128, net as i128) as u32
    );
    assert_eq!(journal_vat(&[], d("2026-10-25")), None);
}

#[test]
fn the_settings_file_has_defaults_for_everything_and_reads_back() {
    let cfg = FinanceConfig::default();
    assert!(cfg.filing.ustva_monthly);
    assert_eq!(cfg.datev.skr, "04");
    assert_eq!(cfg.project.mix.len(), 8, "the storage design's user mix");
    let text = toml::to_string_pretty(&cfg).expect("toml");
    let back: FinanceConfig = toml::from_str(&text).expect("reads back");
    assert_eq!(back, cfg);
    let partial: FinanceConfig = toml::from_str("[filing]\nextension = true\n").expect("partial");
    assert!(partial.filing.extension);
    assert!(partial.filing.ustva_monthly, "the rest stays default");
    assert_eq!(
        oss_since(&settings(&[("oss_since", "2026-07-01")])),
        Some(d("2026-07-01"))
    );
    let fs = filing_settings(&cfg, &settings(&[("oss_since", "2026-07-01")]));
    assert!(fs.oss && fs.ustva_monthly && !fs.zm);
}

#[test]
fn the_settings_take_a_day_ist_or_soll_and_countries_outside_the_eu_only() {
    let a = SettingsArgs {
        oss_since: Some("2026-11-01".into()),
        taxation: Some("IST".into()),
        sell: vec!["ch".into()],
        block: vec!["GB".into(), "US".into()],
        register: vec!["GB:200".into()],
        ..SettingsArgs::default()
    };
    let changes = settings_changes(&a).expect("valid");
    let keys: Vec<String> = changes.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let want = "oss_since=2026-11-01 taxation=ist policy:CH=sell policy:GB=block policy:US=block \
                registered:GB=200";
    assert_eq!(keys.join(" "), want);
    // a registration names its rate, and lies outside the EU
    for bad in ["GB", "GB:abc", "GB:1200", "FR:200"] {
        let r = SettingsArgs {
            register: vec![bad.into()],
            ..SettingsArgs::default()
        };
        assert!(settings_changes(&r).is_err(), "{bad}");
    }
    let eu = SettingsArgs {
        block: vec!["FR".into()],
        ..SettingsArgs::default()
    };
    assert!(
        settings_changes(&eu).is_err(),
        "Regulation 2018/302: never block a member state"
    );
    let monaco = SettingsArgs {
        block: vec!["MC".into()],
        ..SettingsArgs::default()
    };
    assert!(
        settings_changes(&monaco).is_err(),
        "Monaco is France for VAT"
    );
    let bad = SettingsArgs {
        taxation: Some("maybe".into()),
        ..SettingsArgs::default()
    };
    assert!(settings_changes(&bad).is_err());
    let day = SettingsArgs {
        oss_since: Some("1.11.2026".into()),
        ..SettingsArgs::default()
    };
    assert!(settings_changes(&day).is_err());
}

#[test]
fn a_settlement_rate_permission_names_a_currency_without_an_official_rate_and_the_office_s_letter()
{
    let a = SettingsArgs {
        settlement_rate: vec![
            "ars=Finanzamt Musterstadt, 2026-11-02, St.-Nr. 0/000/0000".into(),
            "COP=".into(),
        ],
        ..SettingsArgs::default()
    };
    let changes = settings_changes(&a).expect("valid");
    assert_eq!(
        changes[0],
        (
            "s3_permission:ARS".to_string(),
            "Finanzamt Musterstadt, 2026-11-02, St.-Nr. 0/000/0000".to_string()
        )
    );
    assert_eq!(
        changes[1],
        ("s3_permission:COP".to_string(), String::new()),
        "an empty letter withdraws it"
    );
    // the ECB quotes these: the law's own rate applies, no permission is asked for
    for quoted in ["PLN=x", "USD=x", "EUR=x"] {
        let r = SettingsArgs {
            settlement_rate: vec![quoted.into()],
            ..SettingsArgs::default()
        };
        assert!(settings_changes(&r).is_err(), "{quoted}");
    }
    for bad in ["ARS", "AR=x", "12A=x"] {
        let r = SettingsArgs {
            settlement_rate: vec![bad.into()],
            ..SettingsArgs::default()
        };
        assert!(settings_changes(&r).is_err(), "{bad}");
    }
}

#[test]
fn periods_days_and_amounts_parse_as_the_commands_take_them() {
    assert_eq!(period_arg("2026-Q4").ok(), Period::parse("2026-Q4"));
    assert!(period_arg("Q4/2026").is_err());
    assert_eq!(day_arg("2026-10-10").ok(), Some(d("2026-10-10")));
    assert_eq!(euros_arg("123.45").ok(), Some(12_345));
    assert_eq!(euros_arg("7").ok(), Some(700));
    assert!(
        euros_arg("7,50").is_err(),
        "a point, as azctl's other amounts"
    );
}

/// TESTREVIEW27 (finance_tests.rs:562, ARCH27 K8-11): an amount went through f64, so `inf`,
/// `NaN`, `1e3`, `-5`, `12.345` and `1e20` were taken as VAT filing amounts.
#[test]
fn a_filing_amount_is_plain_decimal_euros_only() {
    for (typed, cents) in [
        ("0", 0),
        ("0.5", 50),
        ("0.05", 5),
        ("12.3", 1_230),
        (" 42.00 ", 4_200),
        ("9999999999999.99", 999_999_999_999_999),
    ] {
        assert_eq!(euros_arg(typed).ok(), Some(cents), "{typed:?}");
    }
    for typed in [
        "inf",
        "-inf",
        "NaN",
        "1e3",
        "1E3",
        "1e20",
        "-5",
        "+5",
        "12.345",
        "1.",
        ".5",
        "",
        " ",
        "1 000",
        "1,000.00",
        "0x10",
        "12.3.4",
        "10000000000000",
    ] {
        assert!(euros_arg(typed).is_err(), "{typed:?} was taken");
    }
}

/// No tax advisor: AzCtl keeps the books and files every return itself, so the default costs
/// list no advisor and doing the VAT ourselves costs nothing beyond them. An operator who buys a
/// service enters it in finance.toml.
#[test]
fn the_default_costs_hold_no_tax_advisor() {
    let c = CostConfig::default();
    for item in &c.items {
        let name = item.name.to_lowercase();
        assert!(
            !name.contains("advisor") && !name.contains("steuerberater"),
            "{}",
            item.name
        );
    }
    assert_eq!(c.compliance_yearly_cents, 0);
}

/// REVIEW28 C6-TS7: the test above holds two words against the names; a default that is wrong in
/// another way (a cost that is no zero, a fifth item, an item renamed) passed it. The defaults are
/// pinned whole: the four items of the services the operator pays, each at nothing until the
/// operator enters what it costs, no per-TB cost, the servers read from the providers.
#[test]
fn c6_ts7_the_default_costs_are_the_four_services_at_nothing() {
    let c = CostConfig::default();
    let items: Vec<(&str, Cents)> = c
        .items
        .iter()
        .map(|i| (i.name.as_str(), i.monthly_cents))
        .collect();
    assert_eq!(
        items,
        [
            ("Cloudflare", 0),
            ("Turso", 0),
            ("Object storage", 0),
            ("Domains", 0)
        ]
    );
    assert_eq!(c.per_tb_month_cents, 0);
    assert_eq!(c.compliance_yearly_cents, 0);
    assert!(
        c.providers,
        "the servers' prices are read from the providers"
    );
    assert!(c.cloud_types.is_empty());
    // the document of the defaults adds up to nothing
    let doc = costs_doc(&FinanceConfig::default(), Ok(Vec::new()));
    assert_eq!(doc.monthly_cents, 0);
    assert_eq!(doc.items.len(), 4);
}

/// REVIEW28 C6-15: `--register GB:20` (2 %) for `GB:200` made the checkout charge 2 % VAT to
/// every buyer from then on; nothing compared the rate with the jurisdictions table's own.
#[test]
fn c6_15_a_registered_rate_is_compared_with_the_jurisdictions_table() {
    const STUB: &str = include_str!("../../../azlin-tax/src/tests/data/jurisdictions_stub.toml");
    let table = azlin_tax::jurisdictions::parse(STUB).expect("the stub");
    let args = |regs: &[&str]| SettingsArgs {
        register: regs.iter().map(|r| (*r).to_string()).collect(),
        ..SettingsArgs::default()
    };
    assert!(
        register_warnings(&table, &args(&["GB:200"])).is_empty(),
        "the table's own rate"
    );
    let typo = register_warnings(&table, &args(&["GB:20"]));
    assert_eq!(typo.len(), 1, "{typo:?}");
    for part in ["GB:20", "2.0 %", "20.0 %", "GB:200"] {
        assert!(typo[0].contains(part), "{part}: {}", typo[0]);
    }
    assert!(
        register_warnings(&table, &args(&["GB:0"])).is_empty(),
        "0 ends a registration, nothing to compare"
    );
    let unknown = register_warnings(&table, &args(&["BR:150"]));
    assert!(
        unknown
            .iter()
            .any(|w| w.contains("BR is not in the jurisdictions table")),
        "{unknown:?}"
    );
    // a table rate that is no whole per mille: no per-mille registration charges it exactly
    let (head, tail) = STUB.split_once("code = \"GB\"").expect("GB");
    let tail = tail.replacen("rate_percent = 20.0", "rate_percent = 7.25", 1);
    let table =
        azlin_tax::jurisdictions::parse(&format!("{head}code = \"GB\"{tail}")).expect("table");
    let w = register_warnings(&table, &args(&["GB:73"]));
    assert!(
        w.iter()
            .any(|w| w.contains("7.25 %") && w.contains("not a whole per mille")),
        "{w:?}"
    );
}

/// The CLI shows no plan before the question, so the question carries the warnings.
#[test]
fn c6_15_the_question_of_a_settings_change_carries_the_register_warnings() {
    assert_eq!(settings_question(&[]), "change the tax settings?");
    let q = settings_question(&["GB:20 charges 2.0 %".to_string(), "x".to_string()]);
    assert!(
        q.starts_with("change the tax settings? (GB:20 charges 2.0 %"),
        "{q}"
    );
    assert!(q.ends_with("; x)"), "{q}");
}

/// REVIEW28 C6-15 through `finance settings`' own entry point: the plan of a registration whose
/// rate is not the table's carries the warning (the run asks with it in its question).
#[test]
fn c6_15_the_plan_of_a_settings_change_warns_of_a_rate_off_the_table() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let a = SettingsArgs {
            register: vec!["GB:20".to_string()],
            ..SettingsArgs::default()
        };
        let plan = set_settings(&ctl, &a, false, true).await.unwrap();
        assert!(
            plan.warnings.iter().any(|w| w.contains("GB:20")),
            "{:?}",
            plan.warnings
        );
        // the right rate warns of nothing
        let table = azlin_tax::jurisdictions::embedded().expect("the built-in table");
        let want = table
            .get("GB")
            .and_then(azlin_tax::jurisdictions::checkout_rate_permille);
        if let Some(want) = want {
            let a = SettingsArgs {
                register: vec![format!("GB:{want}")],
                ..SettingsArgs::default()
            };
            let plan = set_settings(&ctl, &a, false, true).await.unwrap();
            assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        }
    });
}

/// REVIEW28 C6-16: `finance deadlines` and `summary` computed the amount due over the journal's
/// settled euros, while `ustva`, `oss` and `filed` declare a sale in another currency at the law's
/// rate: the OSS amount to transfer and the amount the deadline named differed.
#[test]
fn c6_16_the_deadlines_amounts_are_computed_over_the_converted_entries() {
    let raw = chain(vec![zloty_sale("2026-10-20", 26_199, 5_994)]);
    let view = azlin_tax::fx::vat_view(
        &raw,
        &ecb("<Cube><Cube time='2026-12-31'><Cube currency='PLN' rate='4.3000'/></Cube></Cube>"),
    );
    let (amounts, notes) = amounts_entries(Ok(view.clone()), &raw);
    assert!(notes.is_empty(), "{notes:?}");
    let cfg = FinanceConfig::default();
    let s = settings(&[("oss_since", "2026-01-01")]);
    let oss_amount = |entries: &[Entry]| {
        deadline_rows(d("2026-10-25"), &cfg, &s, entries, &[])
            .into_iter()
            .find(|r| r.filing == "oss" && r.period == "2026-Q4")
            .and_then(|r| r.amount_cents)
    };
    let q4 = Quarter::parse("2026-Q4").expect("a quarter");
    let to_transfer = oss_doc(&view.entries, q4, &[], None).ret.total_vat_cents;
    assert_eq!(
        oss_amount(&amounts),
        Some(to_transfer),
        "what `finance oss` says"
    );
    assert_ne!(
        oss_amount(&raw),
        Some(to_transfer),
        "the journal's settled euros give another amount"
    );
    // rates that cannot be read: the journal as it is, and the note says so
    let (same, notes) = amounts_entries(Err(anyhow::anyhow!("ECB: HTTP 503")), &raw);
    assert_eq!(same, raw);
    assert!(
        notes
            .iter()
            .any(|n| n.contains("could not be read") && n.contains("HTTP 503")),
        "{notes:?}"
    );
    // a missing rate is named
    let none = azlin_tax::fx::vat_view(&raw, &azlin_tax::fx::EcbDays::default());
    let (_, notes) = amounts_entries(Ok(none), &raw);
    assert!(notes.iter().any(|n| n.contains("PLN")), "{notes:?}");
}

// ---- sales in other currencies in the returns ----

fn zloty_sale(day: &str, zloty: Cents, eur: Cents) -> Entry {
    let s = SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: format!("ck_pl_{day}"),
        event_id: None,
        provider: Some("stripe".into()),
        method: Some("blik".into()),
        provider_ref: None,
        gross: eur,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode("PL,PL,PL").expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: Some(azlin_tax::journal::Charged {
            currency: "PLN".into(),
            gross: zloty,
        }),
    };
    let ctx = Context {
        oss_since: Some(d("2024-01-01")),
        totals: YearTotals::default(),
    };
    book_sale(&s, &ctx)
}

fn ecb(xml: &str) -> azlin_tax::fx::EcbDays {
    let days = azul_pay_methods::currency::parse_ecb(xml).expect("rates");
    azlin_tax::fx::EcbDays::from_parsed(&days).expect("days")
}

#[test]
fn a_return_with_a_sale_in_another_currency_names_the_rates_it_used() {
    let entries = chain(vec![zloty_sale("2026-10-20", 26_199, 5_994)]);
    let view = azlin_tax::fx::vat_view(
        &entries,
        &ecb("<Cube><Cube time='2026-12-31'><Cube currency='PLN' rate='4.3000'/></Cube></Cube>"),
    );
    let notes = fx_notes(&view);
    assert!(
        notes
            .iter()
            .any(|n| n.contains("PLN") && n.contains("2026-12-31") && n.contains("4.300000")),
        "{notes:?}"
    );
    let q4 = Quarter::parse("2026-Q4").expect("a quarter");
    let doc = with_fx(oss_doc(&view.entries, q4, &[], None), &view);
    assert!(doc.csv.is_some(), "{:?}", doc.csv_error);
    assert_eq!(
        doc.ret.lines[0].gross_cents, 6_093,
        "the ECB's rate of the quarter's last day"
    );
}

#[test]
fn a_journal_row_of_a_sale_in_another_currency_names_what_the_payer_was_charged() {
    let entries = chain(vec![
        zloty_sale("2026-10-20", 26_199, 5_994),
        draft("DE,DE,DE", 499, 1, "2026-10-21"),
    ]);
    let doc = journal_doc(&entries, None, None);
    let charged = doc.entries[0].charged.as_ref().expect("charged in zloty");
    assert_eq!((charged.currency.as_str(), charged.gross), ("PLN", 26_199));
    assert_eq!(
        doc.entries[0].gross_cents, 5_994,
        "the euros its provider settled"
    );
    assert_eq!(doc.entries[1].charged, None, "a sale in euros");
    let row = serde_json::to_value(&doc.entries[0]).expect("json");
    assert_eq!(row["charged"], json!({"currency": "PLN", "gross": 26_199}));
}

#[test]
fn a_ustva_names_the_rates_its_sales_in_other_currencies_were_converted_with() {
    let entries = chain(vec![zloty_sale("2026-10-20", 26_199, 5_994)]);
    let view = azlin_tax::fx::vat_view(
        &entries,
        &ecb("<Cube><Cube time='2026-12-31'><Cube currency='PLN' rate='4.3000'/></Cube></Cube>"),
    );
    assert!(!view.rates.is_empty(), "the zloty sale is converted");
    let october_2026 = Period::parse("2026-10").expect("a period");
    let cfg = FinanceConfig::default();
    let doc = ustva_with_fx(
        ustva_doc(&view.entries, october_2026, 0, 0, &cfg, None),
        &view,
    );
    assert_eq!(doc.rates, view.rates);
    assert_eq!(doc.rates[0].currency, "PLN");
    assert_eq!(doc.rates[0].per_eur_micro, 4_300_000);
    assert!(
        doc.notes.iter().any(|n| n.contains("PLN")),
        "{:?}",
        doc.notes
    );
    assert!(doc.by_settlement.is_empty());
    let json = serde_json::to_value(&doc).expect("json");
    assert_eq!(json["rates"][0]["currency"], "PLN");
}

#[test]
fn an_oss_return_missing_a_rate_writes_no_csv_and_says_which() {
    let entries = chain(vec![zloty_sale("2026-10-20", 26_199, 5_994)]);
    let view = azlin_tax::fx::vat_view(&entries, &azlin_tax::fx::EcbDays::default());
    let q4 = Quarter::parse("2026-Q4").expect("a quarter");
    let doc = with_fx(oss_doc(&view.entries, q4, &[], None), &view);
    assert_eq!(doc.csv, None);
    assert!(
        doc.csv_error.as_deref().is_some_and(|e| e.contains("PLN")),
        "{:?}",
        doc.csv_error
    );
}

#[test]
fn a_sale_declared_at_its_provider_s_rate_says_the_tax_office_must_allow_it() {
    // a Colombian buyer pays in pesos, which neither the ECB nor the BMF quotes
    let s = SaleInput {
        day: d("2026-10-20"),
        kind: Kind::Sale,
        checkout_id: "ck_co".into(),
        event_id: None,
        provider: Some("stripe".into()),
        method: Some("card".into()),
        provider_ref: None,
        gross: 5_990,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode("CO,CO,CO").expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: Some(azlin_tax::journal::Charged {
            currency: "COP".into(),
            gross: 21_370_700,
        }),
    };
    let ctx = Context {
        oss_since: Some(d("2024-01-01")),
        totals: YearTotals::default(),
    };
    let entries = chain(vec![book_sale(&s, &ctx)]);
    let view = azlin_tax::fx::vat_view(&entries, &azlin_tax::fx::EcbDays::default());
    let notes = fx_notes(&view);
    assert!(
        notes
            .iter()
            .any(|n| n.contains("§ 16 (6)") && n.contains("COP") || n.contains("entry 1")),
        "{notes:?}"
    );
}

#[test]
fn a_recent_period_reads_the_ecb_s_90_day_file_and_an_older_one_its_history() {
    let today = d("2026-10-17");
    assert_eq!(ecb_file_for(d("2026-09-30"), today), ECB_HIST_90D);
    assert_eq!(ecb_file_for(d("2026-03-31"), today), ECB_HIST);
}

#[test]
fn the_operator_enters_the_euros_a_provider_settled_when_its_api_does_not_say() {
    use crate::ctl::payments::{settle_cents, settle_warning};
    // dLocal's settlement report: 342.90 reais became 59.50 euros after its rate and fee
    assert_eq!(settle_cents("59.50"), Ok(5_950));
    assert_eq!(settle_cents("59,50"), Ok(5_950), "a German comma");
    assert_eq!(settle_cents(" 59.5 "), Ok(5_950));
    for bad in ["0", "-1", "abc", "59.505", "", "1e3"] {
        assert!(settle_cents(bad).is_err(), "{bad}");
    }
    // far from what the reference rate gives: a warning, never a refusal (the provider's rate and
    // fee are its own); a currency without a rate gets no check
    let conv = azul_pay_methods::currency::CurrencyConverter::default();
    assert_eq!(settle_warning(&conv, "BRL", 34_290, 5_950), None);
    let w = settle_warning(&conv, "BRL", 34_290, 595).expect("a tenth of it");
    assert!(w.contains("BRL 342.90") && w.contains("EUR 5.95"), "{w}");
    assert_eq!(settle_warning(&conv, "XXX", 34_290, 595), None);
}

// ---- a period recorded twice (REVIEW28 C6-2) -----------------------------------------------------

fn oss_row(period: &str, vat_cents: Cents) -> FiledRow {
    FiledRow {
        return_kind: "oss".into(),
        period: period.into(),
        figures: json!({
            "lines": [{"country": "FR", "rate_permille": 200, "vat_cents": vat_cents}],
            "corrections": [],
        }),
        ..FiledRow::default()
    }
}

fn ustva_row(period: &str, kz83: Cents, paid: Option<&str>) -> FiledRow {
    FiledRow {
        return_kind: "ustva".into(),
        period: period.into(),
        figures: json!({ "kz83_cents": kz83 }),
        paid_day: paid.map(String::from),
        ..FiledRow::default()
    }
}

/// An OSS quarter that is in `tax_filings` twice (the same figures recorded again) counted twice
/// in what was declared, and the BZSt correction CSV wrote double the "before" of that quarter.
#[test]
fn c6_2_a_second_row_for_a_quarter_does_not_double_what_was_declared() {
    let q3 = Quarter::parse("2026-Q3").expect("a quarter");
    let declared = declared_from(&[oss_row("2026-Q3", 1664), oss_row("2026-Q3", 1664)]);
    let fr_q3: Cents = declared
        .iter()
        .filter(|x| x.country == c("FR") && x.quarter == q3)
        .map(|x| x.vat_cents)
        .sum();
    assert_eq!(fr_q3, 1664, "the quarter counts once");
    // another quarter's row is its own: its corrections stay additive
    let later = declared_from(&[oss_row("2026-Q3", 1664), oss_row("2026-Q4", 900)]);
    assert_eq!(later.len(), 2);
}

#[test]
fn c6_2_the_rows_in_effect_are_the_last_of_each_period_by_position() {
    // ids can be anything (the tests build rows with 0), the position decides
    let rows = vec![
        ustva_row("2026-10", 10_000, None),
        ustva_row("2026-11", 500, None),
        ustva_row("2026-10", 8_000, None),
        oss_row("2026-Q3", 1),
    ];
    let live: Vec<(String, Cents)> = filings_in_effect(&rows)
        .into_iter()
        .map(|f| {
            (
                format!("{} {}", f.return_kind, f.period),
                f.figures["kz83_cents"].as_i64().unwrap_or(-1),
            )
        })
        .collect();
    assert_eq!(
        live,
        vec![
            ("ustva 2026-11".to_string(), 500),
            ("ustva 2026-10".to_string(), 8_000),
            ("oss 2026-Q3".to_string(), -1),
        ]
    );
    let newest = newest_filing(&rows, "ustva", "2026-10").expect("a row");
    assert_eq!(newest.figures["kz83_cents"], 8_000);
    assert!(newest_filing(&rows, "ustva", "2026-12").is_none());
}

/// October 100.00, then corrected to 80.00: the month prepaid 80.00, not 180.00 (and a month owed
/// in full showed as 100.00 refunded).
#[test]
fn c6_2_the_prepaid_is_the_latest_ustva_of_each_period() {
    let rows = vec![
        ustva_row("2026-10", 10_000, None),
        ustva_row("2026-10", 8_000, None),
        ustva_row("2026-11", 500, None),
        ustva_row("2025-12", 99_999, None),
        oss_row("2026-Q3", 1_664),
    ];
    assert_eq!(prepaid_of(&rows, 2026), 8_500);
    assert_eq!(prepaid_of(&rows, 2025), 99_999);
    assert_eq!(prepaid_of(&rows, 2027), 0);
}

fn args_for(kind: &str, period: &str) -> FiledArgs {
    FiledArgs {
        kind: kind.into(),
        period: period.into(),
        ..FiledArgs::default()
    }
}

fn row_with(id: i64, mut f: FiledRow) -> FiledRow {
    f.id = id;
    f
}

#[test]
fn c6_2_filing_plan_inserts_a_first_filing_and_a_corrected_ustva() {
    let a = args_for("ustva", "2026-10");
    assert_eq!(filing_plan(None, &a, None), FilingPlan::Insert);
    let existing = row_with(4, ustva_row("2026-10", 10_000, None));
    let corrected = FiledArgs {
        corrected: true,
        ..a
    };
    assert_eq!(
        filing_plan(Some(&existing), &corrected, None),
        FilingPlan::Insert
    );
}

/// The only way to record a UStVA's payment day was to file it again: a duplicate row.
#[test]
fn c6_2_filing_plan_adds_the_payment_day_to_the_row_that_lacks_it() {
    let existing = row_with(4, ustva_row("2026-10", 10_000, None));
    let a = FiledArgs {
        paid: Some("2026-11-10".into()),
        ..args_for("ustva", "2026-10")
    };
    let paid = Day::parse("2026-11-10");
    assert_eq!(
        filing_plan(Some(&existing), &a, paid),
        FilingPlan::UpdatePayment { id: 4 }
    );
    // a reference the row lacks is added the same way
    let a = FiledArgs {
        reference: Some("T-1".into()),
        ..args_for("ustva", "2026-10")
    };
    assert_eq!(
        filing_plan(Some(&existing), &a, None),
        FilingPlan::UpdatePayment { id: 4 }
    );
}

#[test]
fn c6_2_filing_plan_refuses_a_period_it_has_and_never_changes_a_recorded_fact() {
    let mut existing = row_with(4, ustva_row("2026-10", 10_000, Some("2026-11-10")));
    existing.reference = Some("T-1".into());
    let refused = |plan: FilingPlan| match plan {
        FilingPlan::Refuse(why) => why,
        other => panic!("expected a refusal, got {other:?}"),
    };
    // the same arguments again
    let same = FiledArgs {
        paid: Some("2026-11-10".into()),
        reference: Some("T-1".into()),
        ..args_for("ustva", "2026-10")
    };
    let why = refused(filing_plan(
        Some(&existing),
        &same,
        Day::parse("2026-11-10"),
    ));
    assert!(
        why.contains("recorded already as #4") && why.contains("--corrected"),
        "{why}"
    );
    // nothing given
    refused(filing_plan(
        Some(&existing),
        &args_for("ustva", "2026-10"),
        None,
    ));
    // another payment day than the recorded one
    let other_day = FiledArgs {
        paid: Some("2026-11-11".into()),
        ..args_for("ustva", "2026-10")
    };
    let why = refused(filing_plan(
        Some(&existing),
        &other_day,
        Day::parse("2026-11-11"),
    ));
    assert!(why.contains("not changed"), "{why}");
    // an OSS quarter is filed once, also with --corrected, which is for a UStVA
    let oss = row_with(5, oss_row("2026-Q3", 1664));
    let why = refused(filing_plan(Some(&oss), &args_for("oss", "2026-Q3"), None));
    assert!(why.contains("OSS quarter is filed once"), "{why}");
    let corrected = FiledArgs {
        corrected: true,
        ..args_for("oss", "2026-Q3")
    };
    let why = refused(filing_plan(Some(&oss), &corrected, None));
    assert!(why.contains("only a UStVA is corrected"), "{why}");
}

async fn filed_rows(ctl: &Ctl) -> Vec<FiledRow> {
    load_filings(ctl).await.unwrap()
}

/// Through `finance::filed`: recording the payment day of a filed return is the same row, and the
/// figures stay the figures as filed.
#[test]
fn c6_2_recording_the_payment_day_adds_no_second_row() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = FiledArgs {
            reference: Some("T-1".into()),
            ..args_for("ustva", "2025-10")
        };
        filed(&ctl, "trial", &first, true, false).await.unwrap();
        let before = filed_rows(&ctl).await;
        assert_eq!(before.len(), 1);
        assert!(before[0].paid_day.is_none());
        // the payment day, as the only way to say it used to be: the same command again
        let paid = FiledArgs {
            paid: Some("2025-11-10".into()),
            ..args_for("ustva", "2025-10")
        };
        let plan = filed(&ctl, "trial", &paid, true, true).await.unwrap();
        assert!(plan.dry_run && !plan.done, "{plan:?}");
        assert_eq!(filed_rows(&ctl).await.len(), 1, "a plan writes nothing");
        let done = filed(&ctl, "trial", &paid, true, false).await.unwrap();
        assert!(done.done, "{done:?}");
        let after = filed_rows(&ctl).await;
        assert_eq!(after.len(), 1, "no second row");
        assert_eq!(after[0].id, before[0].id);
        assert_eq!(after[0].paid_day.as_deref(), Some("2025-11-10"));
        assert_eq!(after[0].reference.as_deref(), Some("T-1"), "kept");
        assert_eq!(after[0].figures, before[0].figures, "as filed");
        // again: refused, nothing changes
        let again = filed(&ctl, "trial", &paid, true, false)
            .await
            .expect_err("recorded already");
        assert!(
            format!("{again:#}").contains("recorded already as #1"),
            "{again:#}"
        );
        let other = FiledArgs {
            paid: Some("2025-11-12".into()),
            ..args_for("ustva", "2025-10")
        };
        let changed = filed(&ctl, "trial", &other, true, false)
            .await
            .expect_err("a recorded fact is not changed");
        assert!(
            format!("{changed:#}").contains("not changed"),
            "{changed:#}"
        );
        assert_eq!(filed_rows(&ctl).await.len(), 1);
    });
}

/// A corrected UStVA is a second row that is then the return in effect; an OSS quarter is filed
/// once.
#[test]
fn c6_2_a_corrected_ustva_replaces_the_return_in_effect_and_an_oss_quarter_is_filed_once() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = args_for("ustva", "2025-10");
        filed(&ctl, "trial", &first, true, false).await.unwrap();
        // without --corrected the period is refused ...
        let refused = filed(&ctl, "trial", &first, true, false)
            .await
            .expect_err("recorded already");
        assert!(
            format!("{refused:#}").contains("--corrected"),
            "{refused:#}"
        );
        assert_eq!(filed_rows(&ctl).await.len(), 1);
        // ... with it a new row is written, and the plan says which it replaces
        let corrected = FiledArgs {
            corrected: true,
            reference: Some("T-2".into()),
            ..first.clone()
        };
        let plan = filed(&ctl, "trial", &corrected, true, true).await.unwrap();
        assert_eq!(plan.details["replaces"], 1, "{:?}", plan.details);
        filed(&ctl, "trial", &corrected, true, false).await.unwrap();
        let rows = filed_rows(&ctl).await;
        assert_eq!(rows.len(), 2);
        // the same command run again is the same row, not a third
        filed(&ctl, "trial", &corrected, true, false).await.unwrap();
        assert_eq!(filed_rows(&ctl).await.len(), 2);
        assert_eq!(filings_in_effect(&rows).len(), 1);
        assert_eq!(filings_in_effect(&rows)[0].id, rows[1].id);
        // an OSS quarter once, --corrected or not
        let oss = args_for("oss", "2025-Q3");
        filed(&ctl, "trial", &oss, true, false).await.unwrap();
        for corrected in [false, true] {
            let again = FiledArgs {
                corrected,
                ..oss.clone()
            };
            filed(&ctl, "trial", &again, true, false)
                .await
                .expect_err("an OSS quarter is filed once");
        }
        assert_eq!(filed_rows(&ctl).await.len(), 3);
    });
}

/// The row is written once whatever the number of attempts: an attempt whose answer was lost and
/// that did apply is found by the next one.
#[test]
fn c6_4_record_filed_writes_the_same_filing_once() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        // a return covers an entry of the journal (T2-15: it is anchored on that entry's hash)
        put_journal(&ctl, &october()).await;
        let row = FilingRow {
            kind: "ustva".into(),
            period: "2025-10".into(),
            figures: json!({ "kz83_cents": 123 }),
            journal_seq_to: 6,
            filed_day: d("2026-11-04"),
            reference: Some("T-1".into()),
            paid: None,
            note: Some("answer".into()),
        };
        let first = record_filed(&ctl, &row).await.unwrap();
        let again = record_filed(&ctl, &row).await.unwrap();
        assert_eq!(first, again, "the second attempt finds the first");
        let rows = filed_rows(&ctl).await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].figures, json!({ "kz83_cents": 123 }));
        assert_eq!(rows[0].journal_seq_to, 6);
        assert_eq!(rows[0].reference.as_deref(), Some("T-1"));
        // other figures under their own reference are another filing
        let corrected = FilingRow {
            figures: json!({ "kz83_cents": 100 }),
            reference: Some("T-2".into()),
            ..row
        };
        assert_ne!(record_filed(&ctl, &corrected).await.unwrap(), first);
        assert_eq!(filed_rows(&ctl).await.len(), 2);
    });
}

/// REVIEW28-delta MONEY-APPS-5: `finance filed ustva P --corrected --paid D`, repeated with a
/// payment day (or a typo in the first `--paid` fixed), plans an insert whatever the newest row
/// says; the insert's key does not hold the payment day, so it found the identical row, wrote
/// nothing, and the command reported success - `tax_payments_of` then booked no payment (or the old
/// day). The row found must say the day the command names: refused with the command that adds the
/// day, and added by it; a day already recorded is not changed; a first record with a day, and its
/// retry, are idempotent.
#[test]
fn x_delta_money_apps_5_a_corrected_filing_repeated_with_a_payment_day_is_not_a_silent_success() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = FiledArgs {
            reference: Some("T-1".into()),
            ..args_for("ustva", "2025-10")
        };
        filed(&ctl, "trial", &first, true, false).await.unwrap();
        let corrected = FiledArgs {
            corrected: true,
            reference: Some("T-2".into()),
            ..first.clone()
        };
        filed(&ctl, "trial", &corrected, true, false).await.unwrap();
        assert_eq!(filed_rows(&ctl).await.len(), 2);
        // the same corrected return again, now with the payment day: nothing can be written
        let with_day = FiledArgs {
            paid: Some("2025-12-02".into()),
            ..corrected.clone()
        };
        let err = filed(&ctl, "trial", &with_day, true, false)
            .await
            .expect_err("the payment day was not written, so it is no success");
        let said = format!("{err:#}");
        assert!(
            said.contains("recorded already as #2 without a payment day")
                && said.contains("finance filed ustva 2025-10 --paid 2025-12-02"),
            "{said}"
        );
        assert_eq!(out::kind_of(&err), out::REFUSED, "{said}");
        let rows = filed_rows(&ctl).await;
        assert_eq!(rows.len(), 2, "no row written");
        assert!(rows[1].paid_day.is_none(), "{:?}", rows[1]);
        // the command the refusal names adds the day to that row
        let add = FiledArgs {
            paid: Some("2025-12-02".into()),
            ..args_for("ustva", "2025-10")
        };
        filed(&ctl, "trial", &add, true, false).await.unwrap();
        let rows = filed_rows(&ctl).await;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].paid_day.as_deref(), Some("2025-12-02"));
        assert!(rows[0].paid_day.is_none(), "the earlier row is not touched");
        // the corrected command again with the day now recorded is the same row ...
        filed(&ctl, "trial", &with_day, true, false).await.unwrap();
        assert_eq!(filed_rows(&ctl).await.len(), 2);
        // ... and with another day it is refused: a recorded payment day is not changed
        let other = FiledArgs {
            paid: Some("2025-12-09".into()),
            ..corrected.clone()
        };
        let err = filed(&ctl, "trial", &other, true, false)
            .await
            .expect_err("a recorded payment day is not changed");
        let said = format!("{err:#}");
        assert!(
            said.contains("with the payment day 2025-12-02") && said.contains("not changed"),
            "{said}"
        );
        assert_eq!(
            filed_rows(&ctl).await[1].paid_day.as_deref(),
            Some("2025-12-02")
        );
        // a corrected return recorded with its payment day in one go, and its retry
        let third = FiledArgs {
            reference: Some("T-3".into()),
            paid: Some("2026-01-12".into()),
            ..corrected
        };
        filed(&ctl, "trial", &third, true, false).await.unwrap();
        filed(&ctl, "trial", &third, true, false).await.unwrap();
        let rows = filed_rows(&ctl).await;
        assert_eq!(rows.len(), 3, "once");
        assert_eq!(rows[2].paid_day.as_deref(), Some("2026-01-12"));
    });
}

// ---- the commands that declare a sale in another currency, through their own entry points ------

/// A German payer paid 261.99 zloty on `day` and Stripe settled 59.94 euros: the payment side's
/// rows, posted into the tax journal by the token server's own function.
async fn zloty_sale_posted(ctl: &Ctl, day: Day) {
    azlin_token::tax::ensure_tables(&ctl.client).await.unwrap();
    let at = day.unix();
    let insert = |sql: &'static str, a: Vec<azlin_proto::hrana::Value>| async move {
        ctl.client.execute(sql, a).await.unwrap();
    };
    insert(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, provider) values('ck_pl', '1TB', 'card', 12, 0, 'approved', 0, 'PLN', 'stripe')",
        vec![],
    )
    .await;
    for item in ["declared", "ip"] {
        insert(
            "insert into tax_evidence(checkout_id, item, country, day) values('ck_pl', ?, 'DE', 0)",
            args![item],
        )
        .await;
    }
    insert(
        "insert into payment_events(id, at, checkout_id, kind, amount_cents) values(1, ?, 'ck_pl', 'paid', 26199)",
        args![at],
    )
    .await;
    insert(
        "insert into payment_fx(event_id, currency, charged_cents, eur_cents, settled_day) values(1, 'PLN', 26199, 5994, ?)",
        args![at],
    )
    .await;
    let trust = no_settings(ctl).await;
    let posted = azlin_token::tax::post(&ctl.client, &trust, at + 3600)
        .await
        .unwrap();
    assert_eq!(posted, 1);
}

/// The operator has set nothing special about taxes, and sealed that.
pub(crate) async fn no_settings(ctl: &Ctl) -> azlin_token::tax_settings::Trust {
    use azlin_token::tax_settings::{Settings, Trust};
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let all = Settings::default().replace(&master, azlin_tax::Day(0));
    ctl.client.commit(&all).await.expect("the settings");
    Trust::Masters(vec![master])
}

/// The ECB's rates file with 4.30 zloty to the euro on `day`.
fn zloty_rates(day: Day) -> String {
    format!("<Cube><Cube time='{day}'><Cube currency='PLN' rate='4.3000'/></Cube></Cube>")
}

/// `rates` as the entries a return is declared over.
fn converted(raw: &[Entry], rates: &str) -> Vec<Entry> {
    azlin_tax::fx::vat_view(raw, &ecb(rates)).entries
}

/// REVIEW28-delta MONEY-APPS-16: `finance annual` computed the year's VAT over the journal as it
/// is (the euros the provider settled), while `finance filed ust_annual`, `ustva` and `summary`
/// declare a sale in another currency at the rate § 16 (6) UStG names - c814a89d made `summary`
/// and `deadlines` follow the returns and left this third reader. Through `annual_cmd`: the figures
/// are those of the converted entries and not the journal's; rates that cannot be read give the
/// journal as it is and a note that says so.
#[test]
fn x_delta_money_apps_16_the_annual_vat_is_computed_over_the_entries_the_returns_declare() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        zloty_sale_posted(&ctl, d("2025-10-20")).await;
        let raw = load_journal(&ctl, None, None).await.unwrap();
        assert_eq!(raw.len(), 1);
        let rates = zloty_rates(d("2025-10-15"));
        let annual_over = |entries: &[Entry]| {
            serde_json::to_value(azlin_tax::annual::vat_annual(entries, &[], 2025, 0)).unwrap()
        };
        assert_ne!(
            annual_over(&converted(&raw, &rates)),
            annual_over(&raw),
            "setup: the law's rate gives other figures than the settled euros"
        );
        ECB_FILE.with(|f| *f.borrow_mut() = Some(Ok(rates.clone())));
        let doc = super::super::bookkeeping::annual_cmd(&ctl, "trial", Some(2025)).await;
        ECB_FILE.with(|f| *f.borrow_mut() = None);
        assert_eq!(
            serde_json::to_value(&doc.unwrap().vat).unwrap(),
            annual_over(&converted(&raw, &rates)),
            "the year's VAT is the converted entries'"
        );
        // the rates cannot be read: the journal as it is, and the note says why
        ECB_FILE.with(|f| *f.borrow_mut() = Some(Err("ECB: HTTP 503".to_string())));
        let doc = super::super::bookkeeping::annual_cmd(&ctl, "trial", Some(2025)).await;
        ECB_FILE.with(|f| *f.borrow_mut() = None);
        let doc = doc.unwrap();
        assert_eq!(serde_json::to_value(&doc.vat).unwrap(), annual_over(&raw));
        assert!(
            doc.notes
                .iter()
                .any(|n| n.contains("could not be read") && n.contains("HTTP 503")),
            "{:?}",
            doc.notes
        );
    });
}

/// REVIEW28-delta MONEY-APPS-16, the wiring C6-16's test left unproved: it drove `amounts_entries`
/// and `deadline_rows`, so `summary()` computing over the raw journal again passed every test.
/// Through `summary`: the deadlines' amounts are those of the converted entries, and the journal's
/// settled euros give other ones.
#[test]
fn x_delta_money_apps_16_the_summary_s_deadlines_are_computed_over_the_entries_the_returns_declare()
{
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        // today, so that the return of its period is among the upcoming deadlines
        let today = Day::from_unix(now());
        zloty_sale_posted(&ctl, today).await;
        let raw = load_journal(&ctl, None, None).await.unwrap();
        let rates = zloty_rates(today);
        let rows = |entries: &[Entry]| {
            deadline_rows(
                today,
                &load_config().unwrap(),
                &BTreeMap::new(),
                entries,
                &[],
            )
            .into_iter()
            .take(6)
            .collect::<Vec<_>>()
        };
        let want = rows(&converted(&raw, &rates));
        assert_ne!(want, rows(&raw), "setup: the amounts differ with the rate");
        ECB_FILE.with(|f| *f.borrow_mut() = Some(Ok(rates)));
        let doc = summary(&ctl, None).await;
        ECB_FILE.with(|f| *f.borrow_mut() = None);
        assert_eq!(doc.unwrap().deadlines, want);
    });
}

// ---- a filing through every cut (REVIEW28 C6-2, C6-4; RF16) --------------------------------------

use super::super::testing::cuts::{every_cut, in_world, Rig};

async fn filing_world(rig: &Rig) -> Ctl {
    let ctl = Ctl::with_token(&rig.url, None, "trial");
    ctl.apply_schema().await.unwrap();
    ctl
}

async fn file_october(_: &Rig, ctl: &Ctl) -> Result<(), String> {
    let a = FiledArgs {
        reference: Some("T-1".into()),
        ..args_for("ustva", "2025-10")
    };
    filed(ctl, "trial", &a, true, false)
        .await
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// The operator records it again after an answer that never came: a period recorded already is
/// refused, which is the end the first run reached.
async fn file_october_again(rig: &Rig, ctl: &Ctl) -> Result<(), String> {
    match file_october(rig, ctl).await {
        Err(e) if e.contains("recorded already") => Ok(()),
        other => other,
    }
}

async fn one_row_at_most(_: &Rig, ctl: &Ctl) -> Result<(), String> {
    let rows = load_filings(ctl).await.map_err(|e| format!("{e:#}"))?;
    if rows.len() > 1 {
        return Err(format!("{} rows of one return", rows.len()));
    }
    Ok(())
}

async fn rows_and_payment(_: &Rig, ctl: &Ctl) -> String {
    match load_filings(ctl).await {
        Ok(rows) => format!(
            "{} row(s), paid {:?}",
            rows.len(),
            rows.last().and_then(|r| r.paid_day.clone())
        ),
        Err(e) => format!("unread: {e:#}"),
    }
}

/// C6-2/C6-4 through every request: a return recorded after a lost answer is one row.
#[test]
fn c6_2_recording_a_return_is_one_row_after_every_cut() {
    in_world(|| async {
        let ran = every_cut(
            "finance_filed_insert",
            filing_world,
            file_october,
            file_october_again,
            one_row_at_most,
            rows_and_payment,
        )
        .await;
        assert!(ran.runs >= 6, "{ran:?}");
    });
}

/// October is recorded; its payment day is added.
async fn filed_world(rig: &Rig) -> Ctl {
    let ctl = filing_world(rig).await;
    file_october(rig, &ctl).await.unwrap();
    ctl
}

async fn add_the_payment_day(_: &Rig, ctl: &Ctl) -> Result<(), String> {
    let a = FiledArgs {
        paid: Some("2025-11-10".into()),
        ..args_for("ustva", "2025-10")
    };
    filed(ctl, "trial", &a, true, false)
        .await
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// Asked again: refused as recorded already is the end of the first run, but only when the payment
/// day is there.
async fn add_the_payment_day_again(rig: &Rig, ctl: &Ctl) -> Result<(), String> {
    match add_the_payment_day(rig, ctl).await {
        Err(e) if e.contains("recorded already") => {
            let rows = load_filings(ctl).await.map_err(|e| format!("{e:#}"))?;
            match rows.last().and_then(|r| r.paid_day.as_deref()) {
                Some("2025-11-10") => Ok(()),
                other => Err(format!(
                    "refused as recorded, with the payment day {other:?}"
                )),
            }
        }
        other => other,
    }
}

/// One row, whatever was cut; its reference and its payment day are as they were or as asked.
async fn the_row_is_whole(_: &Rig, ctl: &Ctl) -> Result<(), String> {
    let rows = load_filings(ctl).await.map_err(|e| format!("{e:#}"))?;
    let [row] = rows.as_slice() else {
        return Err(format!("{} rows, expected the one filed", rows.len()));
    };
    if row.reference.as_deref() != Some("T-1") {
        return Err(format!("the reference is {:?}", row.reference));
    }
    match row.paid_day.as_deref() {
        None | Some("2025-11-10") => Ok(()),
        other => Err(format!("a payment day nobody gave: {other:?}")),
    }
}

/// C6-2 through every request: adding the payment day changes the one row, never adds a second,
/// whatever is cut.
#[test]
fn c6_2_adding_the_payment_day_changes_the_one_row_after_every_cut() {
    in_world(|| async {
        let ran = every_cut(
            "finance_filed_payment_day",
            filed_world,
            add_the_payment_day,
            add_the_payment_day_again,
            the_row_is_whole,
            rows_and_payment,
        )
        .await;
        assert!(ran.runs >= 6, "{ran:?}");
    });
}

// ---- the anchor of a filing and the filing's own triggers (REVIEW28 T2-15) --------------------

/// `entries` in the stand-in's `tax_journal`, as the token server booked them.
async fn put_journal(ctl: &Ctl, entries: &[Entry]) {
    azlin_token::tax::ensure_tables(&ctl.client).await.unwrap();
    let cols = azlin_token::tax::JOURNAL_COLUMNS;
    let sql = format!(
        "insert into tax_journal({}) values({})",
        cols.join(", "),
        ["?"; 27].join(", ")
    );
    for e in entries {
        ctl.client
            .execute(&sql, azlin_token::tax::entry_args(e, 0))
            .await
            .unwrap();
    }
}

fn ustva_filing(figures: Value, reference: &str, seq: i64) -> FilingRow {
    FilingRow {
        kind: "ustva".into(),
        period: "2026-10".into(),
        figures,
        journal_seq_to: seq,
        filed_day: d("2026-11-04"),
        reference: Some(reference.into()),
        paid: None,
        note: None,
    }
}

/// The anchors of the filings of `ctl`, against its journal as it stands.
async fn anchors_of(ctl: &Ctl) -> (usize, Vec<String>) {
    let all = load_journal(ctl, None, None).await.unwrap();
    check_anchors(ctl, &all).await.unwrap()
}

/// A filing recorded now carries the audit key's signature over itself and the hash of the journal
/// entry it covers; `finance journal` finds every anchor holding, and says how many there are.
#[test]
fn t2_15_a_recorded_filing_is_anchored_by_the_audit_key() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let entries = october();
        put_journal(&ctl, &entries).await;
        record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 123 }), "T-1", 6))
            .await
            .unwrap();
        assert_eq!(anchors_of(&ctl).await, (1, Vec::new()));
        let anchored = load_anchored(&ctl).await.unwrap();
        let a: Anchor = serde_json::from_str(&anchored[0].anchor).unwrap();
        assert_eq!(
            a.head.as_deref(),
            Some(entries[5].hash.as_str()),
            "the hash of the entry the filing covers"
        );
        let doc = journal(&ctl, None, None).await.unwrap();
        assert!(doc.verified && doc.anchored == 1 && doc.anchor_problems.is_empty());
        assert!(
            journal_text(&doc).contains("every anchor holds"),
            "{}",
            journal_text(&doc)
        );
    });
}

/// The chain alone cannot see a tail that was cut: the entries before it still follow each other.
/// The filing says it covered entry 6.
#[test]
fn t2_15_a_cut_tail_of_the_journal_is_found() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        put_journal(&ctl, &october()).await;
        record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 123 }), "T-1", 6))
            .await
            .unwrap();
        // whoever holds a write token drops the trigger and deletes the sale
        for sql in [
            "drop trigger tax_journal_no_delete",
            "delete from tax_journal where seq > 4",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        let all = load_journal(&ctl, None, None).await.unwrap();
        assert!(
            journal::verify(&all).is_ok(),
            "the shorter chain still verifies"
        );
        let (n, problems) = anchors_of(&ctl).await;
        assert_eq!(n, 1);
        assert!(
            problems.len() == 1
                && problems[0].contains("no entry #6")
                && problems[0].contains("cut tail"),
            "{problems:?}"
        );
        let doc = journal(&ctl, None, None).await.unwrap();
        assert!(!doc.verified, "the doc says so");
        assert!(
            journal_text(&doc).contains("PROBLEM"),
            "{}",
            journal_text(&doc)
        );
    });
}

/// A rewrite of the newest entry with the hash computed again also verifies as a chain.
#[test]
fn t2_15_a_rewrite_with_recomputed_hashes_is_found() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let entries = october();
        put_journal(&ctl, &entries).await;
        record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 123 }), "T-1", 6))
            .await
            .unwrap();
        // the sixth entry again, with other figures, sealed on the fifth
        let mut other = draft("DE,DE,DE", 99, 1, "2026-10-20");
        other.checkout_id = "ck_rewritten".into();
        let rewritten = seal(other, 6, &entries[4].hash);
        for sql in [
            "drop trigger tax_journal_no_delete",
            "delete from tax_journal where seq = 6",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        put_journal(&ctl, &[rewritten]).await;
        let all = load_journal(&ctl, None, None).await.unwrap();
        assert!(
            journal::verify(&all).is_ok(),
            "the rewritten chain verifies"
        );
        let (_, problems) = anchors_of(&ctl).await;
        assert!(
            problems.len() == 1 && problems[0].contains("entry #6 is not the entry the filing saw"),
            "{problems:?}"
        );
    });
}

/// A filing edited after it was signed (its figures), a key nobody registered, and an anchor that
/// does not read.
#[test]
fn t2_15_an_edited_filing_an_unknown_key_and_a_garbled_anchor_are_found() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        put_journal(&ctl, &october()).await;
        record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 123 }), "T-1", 6))
            .await
            .unwrap();
        ctl.client
            .execute("drop trigger tax_filings_fill_only", vec![])
            .await
            .unwrap();
        // the figures changed
        ctl.client
            .execute(
                "update tax_filings set figures = '{\"kz83_cents\":1}'",
                vec![],
            )
            .await
            .unwrap();
        let (_, problems) = anchors_of(&ctl).await;
        assert!(
            problems.len() == 1 && problems[0].contains("changed after it was signed"),
            "{problems:?}"
        );
        // an anchor of a key no operator registered (the figures put back)
        ctl.client
            .execute(
                "update tax_filings set figures = '{\"kz83_cents\":123}', anchor = replace(anchor, '\"key\":\"', '\"key\":\"00')",
                vec![],
            )
            .await
            .unwrap();
        let (_, problems) = anchors_of(&ctl).await;
        assert!(
            problems.len() == 1 && problems[0].contains("which no operator registered"),
            "{problems:?}"
        );
        // garbage
        ctl.client
            .execute("update tax_filings set anchor = 'not json'", vec![])
            .await
            .unwrap();
        let (_, problems) = anchors_of(&ctl).await;
        assert!(
            problems.len() == 1 && problems[0].contains("does not read"),
            "{problems:?}"
        );
    });
}

/// The row is kept as it was filed (`tax_filings_fill_only`): only the payment day, the reference
/// and the note it lacked are filled in; nothing else changes and nothing that was filled in.
#[test]
fn t2_15_a_filing_is_changed_only_by_filling_what_it_lacked() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        put_journal(&ctl, &october()).await;
        let mut row = ustva_filing(json!({ "kz83_cents": 123 }), "T-1", 6);
        row.paid = Some(d("2026-11-10"));
        let id = record_filed(&ctl, &row).await.unwrap();
        let try_update = |sql: String| {
            let ctl = &ctl;
            async move { ctl.client.execute(&sql, args![id]).await }
        };
        // changing what was filed, or what was filled in, is refused
        for sql in [
            "update tax_filings set figures = '{}' where id = ?",
            "update tax_filings set period = '2026-11' where id = ?",
            "update tax_filings set journal_seq_to = 4 where id = ?",
            "update tax_filings set filed_day = 1 where id = ?",
            "update tax_filings set anchor = null where id = ?",
            "update tax_filings set paid_day = 1 where id = ?",
            "update tax_filings set reference = 'T-9' where id = ?",
            "update tax_filings set paid_day = null where id = ?",
        ] {
            let err = try_update(sql.to_string()).await.expect_err(sql);
            assert!(
                err.to_string().contains("kept as it was filed"),
                "{sql}: {err}"
            );
        }
        // what it lacked is filled in, once
        try_update("update tax_filings set note = 'answer' where id = ?".into())
            .await
            .unwrap();
        let err = try_update("update tax_filings set note = 'other' where id = ?".into())
            .await
            .expect_err("a note filled in is not changed");
        assert!(err.to_string().contains("kept as it was filed"), "{err}");
        // the same values written again are no change
        try_update("update tax_filings set paid_day = paid_day, note = note where id = ?".into())
            .await
            .unwrap();
    });
}

/// The same filing is one row (`tax_filings_once`): the same kind, period, journal entry, day and
/// reference with other figures is refused, not a second row; with its own reference it is a
/// correction.
#[test]
fn t2_15_the_same_filing_with_other_figures_is_refused_not_duplicated() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        put_journal(&ctl, &october()).await;
        record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 123 }), "T-1", 6))
            .await
            .unwrap();
        let err = record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 999 }), "T-1", 6))
            .await
            .expect_err("a second row of the same key");
        assert!(
            format!("{err:#}").contains("recorded already with other figures"),
            "{err:#}"
        );
        assert_eq!(filed_rows(&ctl).await.len(), 1);
        record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 999 }), "T-2", 6))
            .await
            .unwrap();
        assert_eq!(filed_rows(&ctl).await.len(), 2);
        assert_eq!(anchors_of(&ctl).await, (2, Vec::new()));
    });
}

/// A filing that covers an entry the journal does not have is not recorded: it would be anchored
/// on nothing.
#[test]
fn t2_15_a_filing_is_not_recorded_against_an_entry_the_journal_lacks() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        put_journal(&ctl, &october()).await;
        let err = record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 1 }), "T-1", 9))
            .await
            .expect_err("entry 9 is not there");
        assert!(format!("{err:#}").contains("no entry #9"), "{err:#}");
        assert!(filed_rows(&ctl).await.is_empty());
    });
}

/// A filing from before the anchor (no `anchor` column value) is read as it was, and the check
/// counts only the anchored ones.
#[test]
fn t2_15_a_filing_from_before_the_anchor_is_left_out_of_the_check() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        put_journal(&ctl, &october()).await;
        ctl.client
            .execute(
                "insert into tax_filings(return_kind, period, figures, journal_seq_to, filed_day) values('ustva', '2026-09', '{}', 3, 1)",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(anchors_of(&ctl).await, (0, Vec::new()));
        record_filed(&ctl, &ustva_filing(json!({ "kz83_cents": 1 }), "T-1", 6))
            .await
            .unwrap();
        assert_eq!(anchors_of(&ctl).await, (1, Vec::new()));
        assert_eq!(filed_rows(&ctl).await.len(), 2);
    });
}
