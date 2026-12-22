//! The books' documents, built in memory (no Turso, no keychain, no network).

use super::*;
use azlin_tax::books::seal;
use serde_json::Value;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn raw_asset(kind: &str, price: Option<i64>, day: Option<&str>, method: &str) -> inventory::Asset {
    inventory::Asset {
        kind: kind.into(),
        server_id: Some(12),
        purchase_price_cents: price,
        currency: "EUR".into(),
        purchase_date: day.map(String::from),
        invoice_ref: "INV-77".into(),
        supplier: "Example Hardware B.V.".into(),
        depreciation_method: method.into(),
        useful_life_months: Some(36),
        vat_treatment: "reverse-charge".into(),
        ..Default::default()
    }
}

fn invoice(net: Cents, treatment: Treatment, day: &str) -> Invoice {
    Invoice {
        id: String::new(),
        supplier: "Rack Rental B.V.".into(),
        number: format!("WS-{day}"),
        day: d(day),
        service_from: None,
        service_to: None,
        net,
        vat: 0,
        treatment,
        category: Category::Hosting,
        asset_id: None,
        paid: Some(d(day)),
        note: String::new(),
    }
}

fn record(seq: i64, kind: &str, body: String, prev: &str) -> Record {
    seal(
        Record {
            seq: 0,
            day: d("2026-10-01"),
            kind: kind.into(),
            body,
            prev_hash: String::new(),
            hash: String::new(),
        },
        seq,
        prev,
    )
}

#[test]
fn an_owned_server_from_the_inventory_becomes_an_asset_of_the_register() {
    let a = asset_of(
        "server:12",
        &raw_asset("server", Some(360_000), Some("2026-10-15"), "straight-line"),
    )
    .expect("an asset");
    assert_eq!(a.asset.id, "server:12");
    assert_eq!(a.asset.method, Method::StraightLine);
    assert_eq!((a.asset.cost, a.asset.life_months), (360_000, 36));
    assert_eq!(a.asset.acquired, d("2026-10-15"));
    // hardware from an EU supplier is an intra-EU acquisition, whatever the inventory calls it
    assert_eq!(a.vat, Treatment::EuGoods);
}

#[test]
fn a_rented_server_is_no_asset_but_keeps_its_rent_for_the_cost_model() {
    let mut raw = raw_asset("server", None, None, "none");
    raw.monthly_rent_cents = Some(51_400);
    let a = asset_of("server:12", &raw).expect("a rented server");
    assert_eq!(a.asset.method, Method::Rented);
    assert_eq!(a.monthly_rent_cents, Some(51_400));
}

#[test]
fn an_owned_asset_without_a_price_or_a_day_or_in_another_currency_is_refused() {
    assert!(asset_of(
        "server:1",
        &raw_asset("server", None, Some("2026-01-01"), "one-year")
    )
    .is_err());
    assert!(asset_of("server:1", &raw_asset("server", Some(1), None, "one-year")).is_err());
    let mut usd = raw_asset("server", Some(1), Some("2026-01-01"), "one-year");
    usd.currency = "USD".into();
    assert!(asset_of("server:1", &usd).is_err());
    assert!(asset_of(
        "server:1",
        &raw_asset("server", Some(1), Some("2026-01-01"), "declining")
    )
    .is_err());
}

#[test]
fn a_disk_in_an_owned_server_names_it_and_a_sold_disk_carries_its_disposal() {
    let mut raw = raw_asset("disk", Some(25_000), Some("2026-11-01"), "straight-line");
    raw.disposed_on = Some("2027-03-01".into());
    raw.disposal_proceeds_cents = Some(3_000);
    raw.disposal_reason = "sold for parts".into();
    let a = asset_of("disk:ab12", &raw).expect("a disk");
    assert_eq!(a.asset.installed_in.as_deref(), Some("server:12"));
    let disposal = a.asset.disposal.expect("its disposal");
    assert_eq!((disposal.day, disposal.proceeds), (d("2027-03-01"), 3_000));
}

#[test]
fn an_asset_without_an_invoice_record_is_booked_from_its_own_record() {
    let server = asset_of(
        "server:12",
        &raw_asset("server", Some(360_000), Some("2026-10-15"), "straight-line"),
    )
    .expect("an asset");
    let mut bought = invoice(100_000, Treatment::EuGoods, "2026-11-01");
    bought.category = Category::Asset;
    bought.asset_id = Some("disk:x".into());
    let synthetic = asset_invoices(&[server], &[bought]);
    assert_eq!(synthetic.len(), 1);
    let s = &synthetic[0];
    assert_eq!(
        (s.net, s.day, s.treatment),
        (360_000, d("2026-10-15"), Treatment::EuGoods)
    );
    assert_eq!(s.asset_id.as_deref(), Some("server:12"));
    assert_eq!(s.number, "INV-77");
}

#[test]
fn the_books_journal_records_parse_into_invoices_stornos_payments_and_manual_bookings() {
    let inv = serde_json::to_string(&invoice(51_400, Treatment::ReverseChargeEu, "2026-10-01"))
        .expect("json");
    let r1 = record(1, books::kind::INVOICE, inv, GENESIS);
    let manual = Booking {
        day: d("2026-10-02"),
        doc: "KA-1".into(),
        text: "Stammkapital".into(),
        debit: skr04::BANK.into(),
        credit: skr04::SUBSCRIBED_CAPITAL.into(),
        amount: 100_000,
        tax: Tax::None,
        source: String::new(),
    };
    let r2 = record(
        2,
        books::kind::MANUAL,
        serde_json::to_string(&manual).expect("json"),
        &r1.hash,
    );
    let storno = r#"{"cancels":1,"reason":"twice"}"#.to_string();
    let r3 = record(3, books::kind::STORNO, storno, &r2.hash);
    let r4 = record(4, books::kind::MANUAL, "{not json".into(), &r3.hash);
    let p = parse_records(&[r1, r2, r3, r4]);
    assert_eq!(p.invoices.len(), 1);
    assert_eq!(p.invoices[0].1.id, "1", "an invoice is known by its record");
    assert_eq!(p.manual.len(), 1);
    assert_eq!(p.manual[0].source, "manual:2");
    assert_eq!(p.stornos.len(), 1);
    assert_eq!(p.findings.len(), 1, "{:?}", p.findings);
    assert!(p.findings[0].contains("#4"));
}

#[test]
fn the_tax_payments_come_from_the_returns_recorded_as_paid() {
    let filed = |kind: &str, period: &str, figures: Value, paid: Option<&str>| FiledRow {
        id: 1,
        return_kind: kind.into(),
        period: period.into(),
        figures,
        journal_seq_to: 0,
        filed_day: "2026-11-09".into(),
        reference: Some("ticket".into()),
        paid_day: paid.map(String::from),
        note: None,
    };
    let rows = vec![
        filed(
            "ustva",
            "2026-10",
            json!({"kz83_cents": 1_129}),
            Some("2026-11-10"),
        ),
        filed(
            "oss",
            "2026-Q3",
            json!({"total_vat_cents": 1_494}),
            Some("2026-10-30"),
        ),
        filed("ustva", "2026-11", json!({"kz83_cents": 500}), None),
    ];
    let p = tax_payments_of(&rows);
    assert_eq!(p.len(), 2, "an unpaid return books nothing");
    assert_eq!((p[0].what, p[0].amount), (TaxPaid::Ustva, 1_129));
    assert_eq!((p[1].what, p[1].amount), (TaxPaid::Oss, 1_494));
}

#[test]
fn the_assets_document_shows_the_years_register_with_days_as_text() {
    let server = asset_of(
        "server:12",
        &raw_asset("server", Some(360_000), Some("2026-10-15"), "straight-line"),
    )
    .expect("an asset");
    let doc = assets_doc(&[server], 2026);
    assert_eq!(doc.year, 2026);
    assert_eq!(doc.lines.len(), 1);
    let l = &doc.lines[0];
    assert_eq!(
        (l.acquired.as_str(), l.method.as_str()),
        ("2026-10-15", "straight-line")
    );
    assert_eq!((l.depreciation_cents, l.closing_cents), (30_000, 330_000));
    assert_eq!(doc.totals.depreciation_cents, 30_000);
    assert!(doc.closable);
    assert!(doc.notes.iter().any(|n| n.contains("BMF")));
}

#[test]
fn the_month_costs_per_stored_tb_and_per_customer_from_the_invoices_and_the_write_offs() {
    let invoices = vec![
        invoice(51_400, Treatment::ReverseChargeEu, "2026-10-01"),
        invoice(4_060, Treatment::Domestic19, "2026-10-02"),
        invoice(51_400, Treatment::ReverseChargeEu, "2026-11-01"),
    ];
    let m = month_costs(&invoices, &[], Month::new(2026, 10), 30.0, 100);
    assert_eq!(m.invoices.len(), 2);
    assert_eq!(m.invoice_cents, 55_460);
    assert_eq!(m.actual_cents, 55_460);
    assert_eq!(m.per_tb_cents, Some(1_849));
    assert_eq!(m.per_customer_cents, Some(555));
    let none = month_costs(&invoices, &[], Month::new(2026, 10), 0.0, 0);
    assert_eq!((none.per_tb_cents, none.per_customer_cents), (None, None));
}

// ---- the export of a year that is not closed ---------------------------------------------------

fn year_end_with_costs(posted_source: Option<&str>) -> YearEnd {
    let settings = yearend::Settings {
        closing_costs_cents: 5_000,
        ..yearend::Settings::default()
    };
    let booked: Vec<Booking> = posted_source
        .map(|source| {
            vec![Booking {
                day: d("2025-12-31"),
                doc: "close".into(),
                text: "Rückstellung Abschlusskosten".into(),
                debit: skr04::CLOSING_COSTS.into(),
                credit: skr04::CLOSING_COST_PROVISION.into(),
                amount: 5_000,
                tax: Tax::None,
                source: source.into(),
            }]
        })
        .unwrap_or_default();
    yearend::close(&booked, 2025, &settings)
}

/// REVIEW28 C6-21: the export of a year that was not posted held the closing bookings the
/// year-end only computed, and said nothing; a DATEV batch imported before and after the post
/// booked them twice.
#[test]
fn c6_21_an_unclosed_year_says_what_the_export_leaves_out() {
    let open = year_end_with_costs(None);
    assert!(!open.posted && !open.closing.is_empty());
    let check = unclosed_year_check(&open).expect("a warning");
    assert_eq!(check.level, Level::Warn);
    for part in ["2025", "not closed", "yearend --post", "not in this export"] {
        assert!(check.text.contains(part), "{part}: {}", check.text);
    }
    let closed = year_end_with_costs(Some("close:2025:costs"));
    assert!(closed.posted && closed.closing.is_empty());
    assert!(
        unclosed_year_check(&closed).is_none(),
        "a posted year has nothing to say"
    );
}

/// Through `export_cmd`: the bookings of an unclosed year are the journal's, the computed closing
/// is not among them, and the check says so.
#[test]
fn c6_21_the_export_of_an_unclosed_year_holds_no_computed_closing() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("export");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("finance.toml"),
        "[company]\nclosing_costs_cents = 5000\n",
    )
    .unwrap();
    let to = out.display().to_string();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let doc = export_cmd(&ctl, "trial", Some(2025), &to).await.unwrap();
        assert!(
            doc.checks.iter().any(|c| c.text.contains("not closed")),
            "{:?}",
            doc.checks
        );
        let csv =
            std::fs::read_to_string(std::path::Path::new(&to).join("bookings-2025.csv")).unwrap();
        assert!(
            !csv.contains("close:2025"),
            "the computed closing is not exported: {csv}"
        );
    });
}

// ---- the books journal's writes: one transaction, held at the head read ------------------------

/// `finance.toml` of the run with a provision for the closing costs, so a year-end has a closing
/// booking to post.
fn closing_costs_config(state: &std::path::Path) {
    let config = state.join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("finance.toml"),
        "[company]\nclosing_costs_cents = 5000\n",
    )
    .unwrap();
}

async fn books_count(ctl: &Ctl, kind: &str) -> i64 {
    let rows = ctl
        .client
        .query(
            "select count(*) as n from books_journal where kind = ?",
            args![kind],
        )
        .await
        .unwrap();
    rows.first().map_or(-1, |r| r.i64("n"))
}

/// REVIEW28 C6-3: `finance yearend --post` wrote its closing bookings and then the record that
/// freezes the year as separate appends. A failure after the first left a `close:` booking: the
/// year looked posted, the tax provisions were never computed again, and the re-run was refused
/// ("closed already") with the closing record unwritable. One transaction, the record last.
#[test]
fn c6_3_a_failure_between_the_closing_bookings_leaves_no_half_closed_year() {
    let dir = tempfile::tempdir().unwrap();
    closing_costs_config(dir.path());
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        // the database refuses the closing record, the last write of the year-end
        let refuse = "create trigger refuse_closing before insert on books_journal \
                      when new.kind = 'closing' begin select raise(abort, 'the closing record is refused'); end";
        ctl.client.execute(refuse, vec![]).await.unwrap();
        let failed = yearend_post(&ctl, "trial", Some(2025), true, false)
            .await
            .expect_err("the closing record is refused");
        assert!(format!("{failed:#}").contains("refused"), "{failed:#}");
        assert_eq!(
            books_count(&ctl, books::kind::MANUAL).await,
            0,
            "no closing booking is left behind"
        );
        assert_eq!(books_count(&ctl, books::kind::CLOSING).await, 0);
        // the same command, run again, finishes the year
        ctl.client
            .execute("drop trigger refuse_closing", vec![])
            .await
            .unwrap();
        let done = yearend_post(&ctl, "trial", Some(2025), true, false)
            .await
            .expect("a run again closes the year");
        assert!(done.done, "{done:?}");
        assert_eq!(books_count(&ctl, books::kind::CLOSING).await, 1);
        assert!(books_count(&ctl, books::kind::MANUAL).await >= 1);
        let records = load_records(&ctl).await.unwrap();
        assert_eq!(
            books::verify(&records),
            Ok(records.len()),
            "the chain holds"
        );
        // and a year is closed once
        let again = yearend_post(&ctl, "trial", Some(2025), true, false)
            .await
            .expect_err("closed already");
        assert!(format!("{again:#}").contains("closed already"));
    });
}

/// Several records in one call chain after each other, and a writer that lost the head is
/// refused instead of chaining after a head it never saw.
#[test]
fn c6_3_append_many_chains_its_records_and_holds_at_the_head_read() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let day = d("2026-10-01");
        let items = vec![
            (day, books::kind::MANUAL, r#"{"n":1}"#.to_string()),
            (day, books::kind::MANUAL, r#"{"n":2}"#.to_string()),
            (day, books::kind::CLOSING, r#"{"n":3}"#.to_string()),
        ];
        let written = append_many(&ctl, &items, None).await.unwrap();
        assert_eq!(written.iter().map(|r| r.seq).collect::<Vec<_>>(), [1, 2, 3]);
        let records = load_records(&ctl).await.unwrap();
        assert_eq!(books::verify(&records), Ok(3), "one chain");
        assert_eq!(head_of(&records), 3);
        // a writer that read the books when they ended at 2 (a second writer came after it)
        let stale = append_after(&ctl, 2, day, books::kind::MANUAL, "{}".to_string())
            .await
            .expect_err("the head moved");
        assert!(
            format!("{stale:#}").contains("changed meanwhile"),
            "{stale:#}"
        );
        assert_eq!(
            load_records(&ctl).await.unwrap().len(),
            3,
            "nothing was written"
        );
        // at the head it read, it writes
        let ok = append_after(&ctl, 3, day, books::kind::MANUAL, "{}".to_string())
            .await
            .unwrap();
        assert_eq!(ok.seq, 4);
    });
}

fn invoice_args(number: &str) -> InvoiceArgs {
    InvoiceArgs {
        supplier: "Rack Rental B.V.".into(),
        number: number.into(),
        day: "2026-10-01".into(),
        net: "514.00".into(),
        treatment: Some("reverse-charge-eu".into()),
        ..InvoiceArgs::default()
    }
}

/// REVIEW28 C6-19: `invoice add` never looked at the journal: the same supplier and number typed
/// twice were two records and both entered Kz 66.
#[test]
fn c6_19_invoice_add_refuses_the_same_supplier_and_number() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = invoice_add(&ctl, &invoice_args("WS-1001"), true, false)
            .await
            .unwrap();
        let seq = first.result["seq"].as_i64().expect("its record");
        // the same invoice again, typed a little differently
        let mut again = invoice_args(" ws-1001 ");
        again.supplier = "rack rental b.v.".into();
        let refused = invoice_add(&ctl, &again, true, false)
            .await
            .expect_err("a duplicate");
        let said = format!("{refused:#}");
        assert!(
            said.contains("recorded already") && said.contains(&format!("#{seq}")),
            "{said}"
        );
        assert_eq!(books_count(&ctl, books::kind::INVOICE).await, 1);
        // the plan refuses it too
        assert!(invoice_add(&ctl, &again, false, true).await.is_err());
        // another number is another invoice
        invoice_add(&ctl, &invoice_args("WS-1002"), true, false)
            .await
            .unwrap();
        // once cancelled, the corrected invoice may be recorded under the same number
        invoice_storno(&ctl, seq, "typed wrong", true, false)
            .await
            .unwrap();
        invoice_add(&ctl, &invoice_args("WS-1001"), true, false)
            .await
            .expect("a cancelled invoice may be recorded again");
        assert_eq!(books_count(&ctl, books::kind::INVOICE).await, 3);
        // an invoice is cancelled once
        let twice = invoice_storno(&ctl, seq, "again", true, false)
            .await
            .expect_err("cancelled already");
        assert!(format!("{twice:#}").contains("cancelled already"));
        assert_eq!(books_count(&ctl, books::kind::STORNO).await, 1);
    });
}

/// REVIEW28 C6-19, the storno half: two stornos of one invoice (two writers at once) are both in the
/// journal, `books::invoices` mirrors it once, and the second one is a finding, not a silence.
#[test]
fn c6_19_a_second_storno_of_one_invoice_is_a_finding() {
    let inv = serde_json::to_string(&invoice(51_400, Treatment::ReverseChargeEu, "2026-10-01"))
        .expect("json");
    let r1 = record(1, books::kind::INVOICE, inv, GENESIS);
    let r2 = record(
        2,
        books::kind::STORNO,
        r#"{"cancels":1,"reason":"typed wrong"}"#.to_string(),
        &r1.hash,
    );
    let r3 = record(
        3,
        books::kind::STORNO,
        r#"{"cancels":1,"reason":"typed wrong, from the other window"}"#.to_string(),
        &r2.hash,
    );
    let one = parse_records(&[r1.clone(), r2.clone()]);
    assert!(one.findings.is_empty(), "{:?}", one.findings);
    let p = parse_records(&[r1, r2, r3]);
    assert_eq!(p.stornos.len(), 2);
    assert_eq!(p.findings.len(), 1, "{:?}", p.findings);
    assert!(
        p.findings[0].contains("#3") && p.findings[0].contains("invoice #1"),
        "{:?}",
        p.findings
    );
    let in_effect = books::invoices(&p.invoices, &p.stornos, &p.payments);
    assert_eq!(in_effect.len(), 2, "the invoice and its one mirror");
    assert_eq!(in_effect.iter().map(|i| i.net).sum::<Cents>(), 0);
}

#[test]
fn c6_19_a_recorded_invoice_is_found_by_supplier_and_number_unless_cancelled() {
    let inv = |supplier: &str, number: &str| Invoice {
        supplier: supplier.into(),
        number: number.into(),
        ..invoice(51_400, Treatment::ReverseChargeEu, "2026-10-01")
    };
    let parsed = Parsed {
        invoices: vec![
            (3, inv("Rack Rental B.V.", "WS-1")),
            (5, inv("Other GmbH", "WS-1")),
        ],
        stornos: vec![],
        ..Parsed::default()
    };
    assert_eq!(
        recorded_invoice(&parsed, &inv("  RACK RENTAL b.v. ", "ws-1")),
        Some(3)
    );
    assert_eq!(
        recorded_invoice(&parsed, &inv("Other GmbH", "WS-1")),
        Some(5)
    );
    assert_eq!(
        recorded_invoice(&parsed, &inv("Rack Rental B.V.", "WS-2")),
        None
    );
    let cancelled = Parsed {
        stornos: vec![(
            d("2026-11-01"),
            Storno {
                cancels: 3,
                reason: "typed wrong".into(),
            },
        )],
        ..parsed
    };
    assert_eq!(
        recorded_invoice(&cancelled, &inv("Rack Rental B.V.", "WS-1")),
        None
    );
}

// ---- a corrected return books the difference (REVIEW28 C6-2) -------------------------------------

fn filing(kind: &str, period: &str, figures: Value, paid: Option<&str>) -> FiledRow {
    FiledRow {
        return_kind: kind.into(),
        period: period.into(),
        figures,
        paid_day: paid.map(String::from),
        ..FiledRow::default()
    }
}

/// October paid 100.00 on 2026-11-10; corrected to 80.00 and the difference refunded on
/// 2026-12-01: the books hold a payment of 100.00 and a refund of 20.00, not two payments.
#[test]
fn c6_2_a_corrected_return_books_the_difference_not_a_second_payment() {
    let rows = vec![
        filing(
            "ustva",
            "2026-10",
            json!({"kz83_cents": 10_000}),
            Some("2026-11-10"),
        ),
        filing(
            "ustva",
            "2026-10",
            json!({"kz83_cents": 8_000}),
            Some("2026-12-01"),
        ),
    ];
    let p = tax_payments_of(&rows);
    assert_eq!(
        p.iter().map(|x| x.amount).collect::<Vec<_>>(),
        [10_000, -2_000]
    );
    assert_eq!(p[1].day, d("2026-12-01"));
    assert_eq!(p[1].reference, "ustva 2026-10");
    // the corrected return not paid yet books nothing new
    let unpaid = vec![
        rows[0].clone(),
        filing("ustva", "2026-10", json!({"kz83_cents": 8_000}), None),
    ];
    assert_eq!(tax_payments_of(&unpaid).len(), 1);
    // a return corrected to the same figure books nothing; another period is its own sum
    let same = vec![
        rows[0].clone(),
        filing(
            "ustva",
            "2026-10",
            json!({"kz83_cents": 10_000}),
            Some("2026-12-01"),
        ),
        filing(
            "ustva",
            "2026-11",
            json!({"kz83_cents": 500}),
            Some("2026-12-10"),
        ),
        filing(
            "oss",
            "2026-Q3",
            json!({"total_vat_cents": 1_494}),
            Some("2026-10-30"),
        ),
    ];
    let amounts: Vec<(TaxPaid, i64)> = tax_payments_of(&same)
        .iter()
        .map(|x| (x.what, x.amount))
        .collect();
    assert_eq!(
        amounts,
        [
            (TaxPaid::Ustva, 10_000),
            (TaxPaid::Ustva, 500),
            (TaxPaid::Oss, 1_494)
        ]
    );
    // one paid row behaves as before
    assert_eq!(tax_payments_of(&rows[..1]).len(), 1);
}

/// Through `annual_cmd`: the year's UStVAs prepaid what the returns in effect say.
#[test]
fn c6_2_the_annual_prepaid_is_the_latest_ustva_of_each_period() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        azlin_token::tax::ensure_tables(&ctl.client).await.unwrap();
        let day = d("2026-11-10").0;
        let sql = "insert into tax_filings(return_kind, period, figures, journal_seq_to, filed_day) values('ustva', ?, ?, 0, ?)";
        for (period, kz83) in [("2025-10", 10_000), ("2025-10", 8_000), ("2025-11", 500)] {
            let figures = json!({ "kz83_cents": kz83 }).to_string();
            ctl.client
                .execute(sql, args![period, figures, day])
                .await
                .unwrap();
        }
        let doc = annual_cmd(&ctl, "trial", Some(2025)).await.unwrap();
        assert_eq!(
            doc.vat.prepaid_cents, 8_500,
            "October counts once, as corrected"
        );
    });
}

// ---- finance submit: everything that can fail comes before the send (REVIEW28 C6-4) -------------

/// finance.toml of a company that may file: a tax number, and a manufacturer id of its own.
fn company_config(state: &std::path::Path) {
    let config = state.join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("finance.toml"),
        "[company]\nname = \"Azlin UG\"\ntax_number = \"2181508150123\"\nmanufacturer_id = \"12345\"\n",
    )
    .unwrap();
}

/// A transfer that answers a ticket, and counts what was sent.
struct Sent {
    server: String,
    sent: std::sync::Mutex<Vec<String>>,
}

impl Sent {
    fn answering(server: &str) -> std::sync::Arc<Sent> {
        std::sync::Arc::new(Sent {
            server: server.to_string(),
            sent: std::sync::Mutex::new(Vec::new()),
        })
    }
}

struct Via(std::sync::Arc<Sent>);

impl super::super::eric::Submitter for Via {
    fn validate(
        &self,
        _kind: super::super::eric::Kind,
        _xml: &str,
    ) -> anyhow::Result<super::super::eric::Report> {
        Ok(super::super::eric::Report {
            ok: true,
            validation: "ok".into(),
            server: String::new(),
        })
    }

    fn send(
        &self,
        _kind: super::super::eric::Kind,
        xml: &str,
        _certificate: &std::path::Path,
        pin: &str,
    ) -> anyhow::Result<super::super::eric::Report> {
        assert_eq!(pin, "0000");
        self.0.sent.lock().unwrap().push(xml.to_string());
        Ok(super::super::eric::Report {
            ok: true,
            validation: "ok".into(),
            server: self.0.server.clone(),
        })
    }
}

async fn submit_via(
    ctl: &Ctl,
    what: &SubmitWhat,
    test: bool,
    dry_run: bool,
    via: &std::sync::Arc<Sent>,
) -> anyhow::Result<Action> {
    let via = via.clone();
    let make = move || -> anyhow::Result<Box<dyn super::super::eric::Submitter>> {
        Ok(Box::new(Via(via.clone())))
    };
    submit_with(
        ctl,
        "trial",
        what,
        Some("cert.pfx"),
        test,
        true,
        dry_run,
        &make,
        &|| Ok("0000".to_string()),
    )
    .await
}

fn october() -> SubmitWhat {
    SubmitWhat::Ustva {
        period: "2025-10".into(),
        corrected: false,
    }
}

/// The transfer went out and the books could not take the row: the error says SENT, names the
/// ticket and the command to run instead, and a re-run is not a second transmission.
#[test]
fn c6_4_a_failed_record_after_a_send_says_sent() {
    let dir = tempfile::tempdir().unwrap();
    company_config(dir.path());
    let fail = super::super::faulty_db_tests::fail_from("insert into tax_filings", 0);
    super::super::faulty_db_tests::with_faulty_db(
        dir.path(),
        "trial",
        &[],
        fail,
        |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let via = Sent::answering("<Antwort><TransferTicket>T-77</TransferTicket></Antwort>");
            let failed = submit_via(&ctl, &october(), false, false, &via)
                .await
                .expect_err("the filing could not be recorded");
            let said = format!("{failed:#}");
            assert!(said.starts_with("SENT"), "{said}");
            assert!(
                said.contains("T-77")
                    && said.contains("Do not submit again")
                    && said.contains("finance filed ustva 2025-10 --reference T-77"),
                "{said}"
            );
            assert_eq!(out::kind_of(&failed), out::FAILED);
            assert_eq!(via.sent.lock().unwrap().len(), 1, "sent once");
        },
    );
}

/// The row is the one the envelope was made from, with the ticket as its reference; a test
/// submission is not recorded; and a return recorded already is refused before anything is sent.
#[test]
fn c6_4_the_recorded_row_is_the_envelopes_and_a_recorded_return_is_not_sent_again() {
    let dir = tempfile::tempdir().unwrap();
    company_config(dir.path());
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let via = Sent::answering("<Antwort><TransferTicket>T-78</TransferTicket></Antwort>");
        // a test is sent and not recorded
        submit_via(&ctl, &october(), true, false, &via)
            .await
            .unwrap();
        assert!(finance::load_filings(&ctl).await.unwrap().is_empty());
        // the plan sends nothing
        submit_via(&ctl, &october(), false, true, &via)
            .await
            .unwrap();
        assert_eq!(via.sent.lock().unwrap().len(), 1, "only the test went out");
        // the real one is recorded with the ticket and the figures of the envelope
        let (doc, seq_to) = finance::ustva_at(&ctl, "trial", "2025-10", None, None, None, false)
            .await
            .unwrap();
        let done = submit_via(&ctl, &october(), false, false, &via)
            .await
            .unwrap();
        assert!(done.done, "{done:?}");
        let rows = finance::load_filings(&ctl).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].return_kind, "ustva");
        assert_eq!(rows[0].period, "2025-10");
        assert_eq!(rows[0].reference.as_deref(), Some("T-78"));
        assert_eq!(rows[0].figures, serde_json::to_value(&doc.figures).unwrap());
        assert_eq!(rows[0].journal_seq_to, seq_to);
        assert!(rows[0].note.as_deref().is_some_and(|n| n.contains("T-78")));
        // sent again: refused before the send, as is the E-Bilanz of a year that has its row
        let again = submit_via(&ctl, &october(), false, false, &via)
            .await
            .expect_err("recorded already");
        assert!(
            format!("{again:#}").contains("recorded already as #1"),
            "{again:#}"
        );
        assert_eq!(via.sent.lock().unwrap().len(), 2, "nothing more was sent");
        // a corrected UStVA is sent and replaces it
        let corrected = SubmitWhat::Ustva {
            period: "2025-10".into(),
            corrected: true,
        };
        let via2 = Sent::answering("<Antwort><TransferTicket>T-79</TransferTicket></Antwort>");
        submit_via(&ctl, &corrected, false, false, &via2)
            .await
            .unwrap();
        let rows = finance::load_filings(&ctl).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].reference.as_deref(), Some("T-79"));
    });
}

#[test]
fn c6_4_an_ebilanz_of_a_year_recorded_already_is_refused_before_the_send() {
    let dir = tempfile::tempdir().unwrap();
    company_config(dir.path());
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let recorded = finance::FiledArgs {
            kind: "ebilanz".into(),
            period: "2025".into(),
            reference: Some("T-1".into()),
            ..finance::FiledArgs::default()
        };
        finance::filed(&ctl, "trial", &recorded, true, false)
            .await
            .unwrap();
        let via = Sent::answering("<TransferTicket>T-2</TransferTicket>");
        let refused = submit_via(
            &ctl,
            &SubmitWhat::Ebilanz { year: 2025 },
            false,
            false,
            &via,
        )
        .await
        .expect_err("recorded already");
        assert!(
            format!("{refused:#}").contains("recorded already as #1"),
            "{refused:#}"
        );
        assert!(via.sent.lock().unwrap().is_empty(), "nothing was sent");
        assert_eq!(
            finance::load_filings(&ctl).await.unwrap().len(),
            1,
            "and nothing was written"
        );
    });
}

#[test]
fn c6_4_the_transfer_ticket_is_read_from_the_answer_when_it_has_one() {
    assert_eq!(
        transfer_ticket("<a><TransferTicket> T-1.9:x </TransferTicket></a>").as_deref(),
        Some("T-1.9:x")
    );
    assert_eq!(transfer_ticket("<a/>"), None);
    assert_eq!(transfer_ticket("<TransferTicket></TransferTicket>"), None);
    assert_eq!(
        transfer_ticket("<TransferTicket>two words</TransferTicket>"),
        None,
        "not a ticket"
    );
    assert_eq!(transfer_ticket("<TransferTicket>never closed"), None);
}

// ---- the books' writes through every cut (REVIEW28 C6-3, C6-4, C6-19; RF16) --------------------
//
// Each operation is run once clean to count its requests and then once per request and per way a
// request is cut (the database fails it, its answer is lost, it never arrives); after every cut
// what must hold is checked, the operation is asked again as the operator would ask it, and what
// it counts must be what the clean run left. `every_cut` names the request when one breaks it.

use super::super::testing::cuts::{every_cut, in_world, Rig};

/// What the books' cut tests share: a stand-in database with its schema and the finance settings.
struct World {
    ctl: Ctl,
    /// The stand-in transfer to ELSTER (the submission's test only).
    via: std::sync::Arc<Sent>,
    /// What the operation said last (the submission's test only).
    said: std::sync::Mutex<String>,
}

/// A fresh stand-in with the schema, the company that may file, and a provision for the closing
/// costs (so a year-end has a booking to post).
async fn books_world(rig: &Rig) -> World {
    let ctl = Ctl::with_token(&rig.url, None, "trial");
    ctl.apply_schema().await.unwrap();
    let settings = finance::config_path();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        "[company]\nname = \"Azlin UG\"\ntax_number = \"2181508150123\"\nmanufacturer_id = \"12345\"\nclosing_costs_cents = 5000\n",
    )
    .unwrap();
    World {
        ctl,
        via: Sent::answering("<Antwort><TransferTicket>T-9</TransferTicket></Antwort>"),
        said: std::sync::Mutex::new(String::new()),
    }
}

/// The chain verifies; the rows of each kind, as text.
async fn journal_state(ctl: &Ctl) -> Result<(i64, i64, i64), String> {
    let records = load_records(ctl).await.map_err(|e| format!("{e:#}"))?;
    books::verify(&records).map_err(|e| format!("the chain does not verify: {e:?}"))?;
    let of = |kind: &str| records.iter().filter(|r| r.kind == kind).count() as i64;
    Ok((
        of(books::kind::INVOICE),
        of(books::kind::MANUAL),
        of(books::kind::CLOSING),
    ))
}

async fn post_the_year(_: &Rig, w: &World) -> Result<(), String> {
    yearend_post(&w.ctl, "trial", Some(2025), true, false)
        .await
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// The operator asks again: a year that is closed answers "closed already", which is the end the
/// first run reached.
async fn post_the_year_again(rig: &Rig, w: &World) -> Result<(), String> {
    match post_the_year(rig, w).await {
        Err(e) if e.contains("closed already") => Ok(()),
        other => other,
    }
}

/// The closing bookings come with the closing record or not at all.
async fn year_is_whole(_: &Rig, w: &World) -> Result<(), String> {
    match journal_state(&w.ctl).await? {
        (_, manual, 0) if manual > 0 => Err(format!(
            "{manual} closing booking(s) and no closing record: a half-closed year"
        )),
        (_, 0, closing) if closing > 0 => Err("a closing record without its bookings".into()),
        _ => Ok(()),
    }
}

async fn year_counts(_: &Rig, w: &World) -> String {
    match journal_state(&w.ctl).await {
        Ok((_, manual, closing)) => format!("{manual} bookings, {closing} closing record"),
        Err(e) => format!("unread: {e}"),
    }
}

/// C6-3 through every request: the year-end is whole or absent after any cut, a run again closes
/// it once, and the books hold what the clean run wrote.
#[test]
fn c6_3_the_year_end_survives_every_cut() {
    in_world(|| async {
        let ran = every_cut(
            "finance_yearend_post",
            books_world,
            post_the_year,
            post_the_year_again,
            year_is_whole,
            year_counts,
        )
        .await;
        assert!(ran.runs >= 6, "{ran:?}");
    });
}

async fn add_the_invoice(_: &Rig, w: &World) -> Result<(), String> {
    invoice_add(&w.ctl, &invoice_args("WS-1001"), true, false)
        .await
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// The operator types it again after an answer that never came: an invoice recorded already is
/// refused, which is the end the first run reached.
async fn add_the_invoice_again(rig: &Rig, w: &World) -> Result<(), String> {
    match add_the_invoice(rig, w).await {
        Err(e) if e.contains("recorded already") => Ok(()),
        other => other,
    }
}

async fn invoice_is_once(_: &Rig, w: &World) -> Result<(), String> {
    match journal_state(&w.ctl).await? {
        (n, _, _) if n > 1 => Err(format!("the same invoice is {n} records")),
        _ => Ok(()),
    }
}

async fn invoice_counts(_: &Rig, w: &World) -> String {
    match journal_state(&w.ctl).await {
        Ok((invoices, _, _)) => format!("{invoices} invoice record(s)"),
        Err(e) => format!("unread: {e}"),
    }
}

/// C6-19 through every request: an append whose answer was lost is the ambiguous append of the
/// finding; typed again, the invoice is one record, never two.
#[test]
fn c6_19_an_invoice_is_one_record_after_every_cut() {
    in_world(|| async {
        let ran = every_cut(
            "finance_invoice_add",
            books_world,
            add_the_invoice,
            add_the_invoice_again,
            invoice_is_once,
            invoice_counts,
        )
        .await;
        assert!(ran.runs >= 6, "{ran:?}");
    });
}

async fn send_the_return(_: &Rig, w: &World) -> Result<(), String> {
    let done = submit_via(&w.ctl, &october(), false, false, &w.via).await;
    let said = done
        .as_ref()
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_default();
    *w.said.lock().unwrap() = said.clone();
    done.map(|_| ()).map_err(|_| said)
}

/// The operator's way after each answer: nothing went out, so send it; it went out and the books
/// lack it, so run what the error says (`finance filed ustva .. --reference <ticket>`); it is
/// recorded, so there is nothing to do.
async fn send_or_record_the_return(rig: &Rig, w: &World) -> Result<(), String> {
    let sent = w.via.sent.lock().unwrap().len();
    let rows = finance::load_filings(&w.ctl)
        .await
        .map_err(|e| format!("{e:#}"))?
        .len();
    match (sent, rows) {
        (0, _) => send_the_return(rig, w).await,
        (_, 0) => {
            let args = finance::FiledArgs {
                kind: "ustva".into(),
                period: "2025-10".into(),
                reference: Some("T-9".into()),
                ..finance::FiledArgs::default()
            };
            finance::filed(&w.ctl, "trial", &args, true, false)
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:#}"))
        }
        _ => Ok(()),
    }
}

/// A return that went out is in the books or the error said SENT; it is never in the books twice.
async fn sent_return_is_known(_: &Rig, w: &World) -> Result<(), String> {
    let sent = w.via.sent.lock().unwrap().len();
    let rows = finance::load_filings(&w.ctl)
        .await
        .map_err(|e| format!("{e:#}"))?
        .len();
    let said = w.said.lock().unwrap().clone();
    match (sent, rows) {
        (_, n) if n > 1 => Err(format!("{n} filings of one return")),
        (s, _) if s > 1 => Err(format!("the return was sent {s} times")),
        (1, 0) if !said.starts_with("SENT") => Err(format!(
            "it went out, the books lack it and the error does not say so: {said:?}"
        )),
        _ => Ok(()),
    }
}

async fn sent_and_recorded(_: &Rig, w: &World) -> String {
    let sent = w.via.sent.lock().unwrap().len();
    let rows = finance::load_filings(&w.ctl)
        .await
        .map_or(-1, |r| r.len() as i64);
    format!("{sent} sent, {rows} filing(s)")
}

/// C6-4 through every request: the return is sent once, and after any cut the books hold it or the
/// error said SENT with the command that records it; the operator's way ends with one transfer and
/// one filing.
#[test]
fn c6_4_a_return_is_sent_once_and_recorded_once_after_every_cut() {
    in_world(|| async {
        let ran = every_cut(
            "finance_submit",
            books_world,
            send_the_return,
            send_or_record_the_return,
            sent_return_is_known,
            sent_and_recorded,
        )
        .await;
        assert!(ran.runs >= 6, "{ran:?}");
    });
}
