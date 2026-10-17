use super::*;
use azlin_proto::hrana::Rows;
use azlin_tax::booking::{book_reversal, book_sale, Context, SaleInput};
use azlin_tax::journal::{seal, Kind, GENESIS};
use azlin_tax::Day;

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

fn request(ip_country: Option<&str>) -> Request {
    Request {
        method: "POST".into(),
        path: "/v1/checkout".into(),
        query: None,
        headers: ip_country
            .map(|c| vec![("CF-IPCountry".to_string(), c.to_string())])
            .unwrap_or_default(),
        body: Vec::new(),
        client_ip: None,
    }
}

#[test]
fn a_checkout_brings_the_declared_and_the_ip_country_and_nothing_else() {
    let body = json!({"tier": "1TB", "country": "fr", "vat_country": "DE"});
    let e = checkout_evidence(&request(Some("BE")), &body);
    assert_eq!(e.declared, Some(c("FR")), "country wins over vat_country");
    assert_eq!(e.ip, Some(c("BE")));
    assert_eq!(e.instrument, None, "the instrument comes with the payment");
    let region_only = checkout_evidence(&request(None), &json!({"vat_country": "AT"}));
    assert_eq!(region_only.declared, Some(c("AT")));
    assert_eq!(region_only.ip, None);
    for unknown in ["XX", "T1", ""] {
        let e = checkout_evidence(&request(Some(unknown)), &json!({}));
        assert_eq!(e.ip, None, "{unknown:?}");
    }
}

#[test]
fn the_fake_providers_instrument_is_the_test_ibans_country() {
    let iban = json!({"iban": "DE89 3704 0044 0532 0130 00"});
    assert_eq!(mock_instrument(&iban), Some(c("DE")));
    let gb = json!({"iban": "gb82 west 1234 5698 7654 32"});
    assert_eq!(mock_instrument(&gb), Some(c("GB")));
    assert_eq!(mock_instrument(&json!({"card_number": "4242"})), None);
}

fn sale() -> Entry {
    let s = SaleInput {
        day: Day::parse("2026-10-10").expect("a day"),
        kind: Kind::Sale,
        checkout_id: "ck_x".into(),
        event_id: Some(7),
        provider: None,
        method: Some("sepa".into()),
        provider_ref: Some("PM1".into()),
        gross: 4990,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode("FR,FR,LT").expect("evidence"),
        business_vat_id: None,
        charged: None,
    };
    let ctx = Context {
        oss_since: Day::parse("2026-01-01"),
        totals: Default::default(),
    };
    book_sale(&s, &ctx)
}

#[test]
fn a_journal_row_reads_back_as_the_entry_it_was_written_from() {
    let first = seal(sale(), 1, GENESIS);
    let day = Day::parse("2027-01-05").expect("a day");
    let back = book_reversal(&first, day, 4990, None, None);
    let second = seal(back, 2, &first.hash);
    for e in [first, second] {
        let rows = Rows {
            cols: JOURNAL_COLUMNS.iter().map(|s| s.to_string()).collect(),
            rows: vec![entry_args(&e, 20_736)],
            affected_rows: 0,
            last_insert_rowid: None,
        };
        assert_eq!(rows.rows[0].len(), JOURNAL_COLUMNS.len());
        let read = rows.first().and_then(entry_of).expect("the row parses");
        assert_eq!(read, e);
        assert_eq!(read.compute_hash(), read.hash, "still verifies");
    }
}

#[test]
fn the_order_screen_gets_the_provisional_split() {
    let p = Provisional {
        evidence: Evidence::decode("FR,FR,-").expect("evidence"),
        entry: sale(),
    };
    let v = vat_view(&p);
    assert_eq!(v["country"], "FR");
    assert_eq!(v["scheme"], "oss");
    assert_eq!(v["rate_permille"], 200);
    assert_eq!(v["gross_cents"], 4990);
    assert_eq!(v["vat_cents"], 832);
    assert_eq!(v["net_cents"], 4158);
    assert_eq!(v["rule"], "two_items");
}

#[test]
fn a_year_runs_from_its_first_day_to_the_next_years() {
    assert_eq!(year_bounds(1970), (0, 365));
    assert_eq!(year_bounds(2026), (20_454, 20_819));
}

#[test]
fn a_countrys_setting_overrides_the_launch_default() {
    assert_eq!(policy_from(None, c("CH")), Policy::Sell);
    assert_eq!(
        policy_from(None, c("GB")),
        Policy::Sell,
        "no country is blocked by default"
    );
    assert_eq!(policy_from(Some("sell"), c("GB")), Policy::Sell);
    assert_eq!(policy_from(Some("block"), c("CH")), Policy::Block);
    assert_eq!(policy_from(Some("nonsense"), c("CH")), Policy::Sell);
}

#[test]
fn sanctioned_destinations_stay_blocked_whatever_the_setting() {
    assert_eq!(policy_from(None, c("RU")), Policy::Block);
    assert_eq!(policy_from(Some("sell"), c("BY")), Policy::Block);
    assert_eq!(policy_from(None, c("KP")), Policy::Block);
    // the EU Blocking Statute: no embargo of Iran or Cuba here
    assert_eq!(policy_from(None, c("IR")), Policy::Sell);
    assert_eq!(policy_from(None, c("CU")), Policy::Sell);
}

#[test]
fn the_tax_schema_splits_into_whole_statements_with_its_triggers_intact() {
    let stmts = azlin_proto::hrana::split_sql(TAX_SQL);
    let created = |what: &str| stmts.iter().filter(|s| s.starts_with(what)).count();
    // the sales' tables and the books' journal
    assert_eq!(created("create table if not exists"), 5);
    assert_eq!(created("create trigger if not exists"), 5);
    assert_eq!(stmts.len(), 5 + 5 + 4, "and four indexes");
    for s in stmts.iter().filter(|s| s.starts_with("create trigger")) {
        assert!(s.ends_with("end"), "{s}");
        assert!(s.contains("raise(abort"), "{s}");
    }
    let journal = stmts
        .iter()
        .find(|s| s.contains("tax_journal ("))
        .expect("the journal");
    for column in JOURNAL_COLUMNS {
        assert!(journal.contains(&format!("{column} ")), "{column}");
    }
}
