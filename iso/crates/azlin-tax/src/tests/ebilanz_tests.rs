use super::*;
use crate::assets::{self, Asset, Method};
use crate::ledger::{Booking, Tax};
use crate::skr04;
use crate::yearend::{self, Settings};

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn b(day: &str, debit: &str, credit: &str, amount: Cents, tax: Tax) -> Booking {
    Booking {
        day: d(day),
        doc: format!("D-{day}"),
        text: "t".into(),
        debit: debit.into(),
        credit: credit.into(),
        amount,
        tax,
        source: "manual:1".into(),
    }
}

/// The year-end tests' profitable year: EUR 1,000 capital, a year of rent, EUR 20,000 of sales.
fn books() -> Vec<Booking> {
    let mut out = vec![b(
        "2026-01-02",
        skr04::BANK,
        skr04::SUBSCRIBED_CAPITAL,
        100_000,
        Tax::None,
    )];
    for m in 1..=12 {
        out.push(b(
            &format!("2026-{m:02}-01"),
            skr04::SERVICES_EU_13B,
            skr04::BANK,
            51_400,
            Tax::ReverseCharge { foreign: false },
        ));
    }
    out.push(b(
        "2026-12-15",
        skr04::CLEARING,
        skr04::REVENUE_19,
        2_380_000,
        Tax::OutputVat {
            rate_permille: 190,
            vat: 380_000,
        },
    ));
    out.push(b(
        "2026-12-15",
        skr04::BANK,
        skr04::CLEARING,
        2_380_000,
        Tax::None,
    ));
    out
}

fn company() -> Company {
    Company {
        name: "Azlin UG (haftungsbeschränkt)".into(),
        street: "Musterweg 12a".into(),
        zip: "80331".into(),
        city: "München".into(),
        tax_number: "9143012345678".into(),
        vat_id: "DE123456789".into(),
        phone: String::new(),
        email: String::new(),
        register_court: "Amtsgericht München".into(),
        register_number: "HRB 123456".into(),
    }
}

fn info() -> Info {
    Info {
        fiscal_year_begin: d("2026-01-01"),
        fiscal_year_end: d("2026-12-31"),
        previous: None,
        created: d("2027-05-02"),
        business: "Verschlüsselter Cloud-Speicher".into(),
        approved: Some(d("2027-04-30")),
    }
}

fn generate() -> Instance {
    let mut all = books();
    let ye = yearend::close(&all, 2026, &Settings::default());
    all.extend(ye.closing.clone());
    instance(&all, &ye, 0, None, &company(), &info())
}

fn fact(xml: &str, name: &str) -> String {
    let open = format!("<de-gaap-ci:{name} ");
    let start = xml.find(&open).unwrap_or_else(|| panic!("no fact {name}"));
    let rest = &xml[start..];
    let end = rest.find("/>").map_or(rest.len(), |e| e);
    let close = rest.find('>').unwrap_or(0);
    if close >= end {
        return "nil".to_string();
    }
    let value_end = rest.find("</").unwrap_or(rest.len());
    rest[close + 1..value_end].to_string()
}

#[test]
fn the_instance_names_taxonomy_6_9_and_the_two_contexts_of_the_year() {
    let x = generate().xml;
    assert!(x.contains(
        "xlink:href=\"http://www.xbrl.de/taxonomies/de-gaap-ci-2025-04-01/de-gaap-ci-2025-04-01-shell-fiscal-microbilg.xsd\""
    ));
    assert!(x.contains("xmlns:de-gcd=\"http://www.xbrl.de/taxonomies/de-gcd-2025-04-01\""));
    assert!(x.contains("<xbrli:context id=\"I-AKTJAHR\">"));
    assert!(x.contains("<xbrli:instant>2026-12-31</xbrli:instant>"));
    assert!(x.contains("<xbrli:startDate>2026-01-01</xbrli:startDate>"));
    assert!(x.contains(
        "<xbrli:identifier scheme=\"http://www.rzf-nrw.de/Steuernummer\">9143012345678</xbrli:identifier>"
    ));
}

#[test]
fn the_balance_sheet_and_the_income_statement_carry_the_years_figures() {
    let i = generate();
    let x = &i.xml;
    assert_eq!(fact(x, "bs.ass"), "18632.00");
    assert_eq!(fact(x, "bs.eqLiab"), "18632.00");
    assert_eq!(fact(x, "bs.ass.currAss.cashEquiv.bank"), "18632.00");
    assert_eq!(fact(x, "bs.eqLiab.equity.subscribed.corp"), "1000.00");
    assert_eq!(fact(x, "bs.eqLiab.equity.revenueRes.legal"), "2427.77");
    assert_eq!(fact(x, "bs.eqLiab.equity.profitLoss"), "7283.32");
    assert_eq!(fact(x, "bs.eqLiab.accruals.tax.kst"), "2188.91");
    assert_eq!(fact(x, "bs.eqLiab.accruals.tax.gewst"), "1932.00");
    assert_eq!(fact(x, "bs.eqLiab.liab.other.theroffTax"), "3800.00");
    assert_eq!(fact(x, "ismi.netIncome"), "9711.09");
    assert_eq!(
        fact(
            x,
            "is.netIncome.regular.operatingTC.grossTradingProfit.totalOutput.netSales.grossSales.generalRateVAT"
        ),
        "20000.00"
    );
    assert_eq!(
        fact(
            x,
            "is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.services.UStG13bDedInputTax"
        ),
        "6168.00"
    );
    assert_eq!(fact(x, "is.netIncome.tax.kst"), "2074.80");
    assert_eq!(fact(x, "is.netIncome.tax.gewst"), "1932.00");
    // the use of the result reconciles the surplus with the profit shown
    assert_eq!(fact(x, "incomeUse.gainLoss.netIncome"), "9711.09");
    assert_eq!(
        fact(x, "incomeUse.gainLoss.additionRevenReserves.legalRes"),
        "2427.77"
    );
    assert_eq!(fact(x, "incomeUse.gainLoss"), "7283.32");
    // a required position the company has nothing in goes out empty
    assert_eq!(fact(x, "bs.ass.fixAss.intan.goodwill"), "nil");
    assert!(i.findings.is_empty(), "{:?}", i.findings);
}

#[test]
fn every_required_position_goes_out_exactly_once() {
    let x = generate().xml;
    for c in CONCEPTS.iter().filter(|c| c.kind != Kind::Optional) {
        let n = x.matches(&format!("<de-gaap-ci:{} ", c.name)).count();
        assert_eq!(n, 1, "{}", c.name);
    }
}

#[test]
fn every_computed_sum_is_the_weighted_sum_of_its_parts() {
    let i = generate();
    for c in CONCEPTS {
        let children: Vec<&Concept> = CONCEPTS
            .iter()
            .filter(|k| k.parent == c.name && k.part == c.part)
            .collect();
        let valued: Vec<Cents> = children
            .iter()
            .filter_map(|k| i.values.get(k.name).map(|v| v * Cents::from(k.weight)))
            .collect();
        if valued.is_empty() {
            continue;
        }
        let sum: Cents = valued.iter().sum();
        assert_eq!(i.values.get(c.name), Some(&sum), "{}", c.name);
    }
}

#[test]
fn the_company_is_a_ug_with_a_single_balance_sheet_for_trade_and_tax() {
    let x = generate().xml;
    assert!(x.contains(
        "<de-gcd:genInfo.company.id.legalStatus.legalStatus.UG contextRef=\"D-AKTJAHR\">"
    ));
    assert!(x.contains("genInfo.report.id.accountingStandard.accountingStandard.HAOE"));
    assert!(x.contains(
        "<de-gcd:genInfo.company.id.idNo.type.companyId.BF4 contextRef=\"D-AKTJAHR\">9143</de-gcd:genInfo.company.id.idNo.type.companyId.BF4>"
    ));
    assert!(x.contains(
        "<de-gcd:genInfo.company.id.location.street contextRef=\"D-AKTJAHR\">Musterweg</de-gcd:genInfo.company.id.location.street>"
    ));
    assert!(x.contains(
        "<de-gcd:genInfo.company.id.location.houseNo contextRef=\"D-AKTJAHR\">12a</de-gcd:genInfo.company.id.location.houseNo>"
    ));
    // no shareholder's personal data: the block goes out empty
    assert!(x.contains(
        "<de-gcd:genInfo.company.id.shareholder.name xsi:nil=\"true\" contextRef=\"D-AKTJAHR\"/>"
    ));
}

#[test]
fn each_account_goes_out_in_the_account_level_detail_of_its_position() {
    let x = generate().xml;
    let bank = "<de-gaap-ci:detailedInformation.accountBalances>\
                <de-gaap-ci:detailedInformation.accountbalances.positionName contextRef=\"D-AKTJAHR\">bs.ass.currAss.cashEquiv.bank</de-gaap-ci:detailedInformation.accountbalances.positionName>\
                <de-gaap-ci:detailedInformation.accountbalances.accountNumber contextRef=\"D-AKTJAHR\">1800</de-gaap-ci:detailedInformation.accountbalances.accountNumber>\
                <de-gaap-ci:detailedInformation.accountbalances.accountDescription contextRef=\"D-AKTJAHR\">Bank</de-gaap-ci:detailedInformation.accountbalances.accountDescription>\
                <de-gaap-ci:detailedInformation.accountbalances.amount decimals=\"2\" contextRef=\"D-AKTJAHR\" unitRef=\"EUR\">18632.00</de-gaap-ci:detailedInformation.accountbalances.amount>";
    assert!(x.contains(bank), "{x}");
}

#[test]
fn the_asset_schedule_goes_out_per_position_in_its_dimension() {
    let server = Asset {
        id: "s1".into(),
        kind: "server".into(),
        label: "R740xd".into(),
        supplier: "Shop".into(),
        invoice_ref: "R-1".into(),
        acquired: d("2026-01-01"),
        cost: 360_000,
        method: Method::StraightLine,
        life_months: 36,
        installed_in: None,
        disposal: None,
    };
    let mut all = books();
    all.push(b(
        "2026-01-01",
        skr04::EQUIPMENT,
        skr04::BANK,
        360_000,
        Tax::None,
    ));
    all.push(b(
        "2026-12-31",
        skr04::DEPRECIATION,
        skr04::EQUIPMENT,
        120_000,
        Tax::None,
    ));
    let ye = yearend::close(&all, 2026, &Settings::default());
    all.extend(ye.closing.clone());
    let register = assets::register(&[server], 2026);
    let i = instance(&all, &ye, 0, Some(&register), &company(), &info());
    let ctx = "D-BAL-bs.ass.fixAss.tan.otherEquipm.otherbga-dim_taxBal-AKTJAHR";
    assert!(i.xml.contains(&format!("<xbrli:context id=\"{ctx}\">")));
    assert!(i.xml.contains(
        "<xbrldi:explicitMember dimension=\"de-gaap-ci:dim_changes.nt.ass.gross\">de-gaap-ci:bs.ass.fixAss.tan.otherEquipm.otherbga</xbrldi:explicitMember>"
    ));
    let addition = format!(
        "<de-gaap-ci:gross.addition decimals=\"2\" contextRef=\"{ctx}\" unitRef=\"EUR\">3600.00</de-gaap-ci:gross.addition>"
    );
    assert!(i.xml.contains(&addition), "{}", i.xml);
    let all_ = format!(
        "<de-gaap-ci:all decimals=\"2\" contextRef=\"{ctx}\" unitRef=\"EUR\">2400.00</de-gaap-ci:all>"
    );
    assert!(i.xml.contains(&all_));
    assert_eq!(
        fact(&i.xml, "bs.ass.fixAss.tan.otherEquipm.otherbga"),
        "2400.00"
    );
    // the schedule's total context too
    assert!(i
        .xml
        .contains("<xbrli:context id=\"D-BAL-bs.ass.fixAss-dim_taxBal-AKTJAHR\">"));
}

#[test]
fn an_account_the_taxonomy_mapping_does_not_know_is_a_finding() {
    let mut all = books();
    all.push(b("2026-06-01", "6020", skr04::BANK, 100_000, Tax::None));
    let ye = yearend::close(&all, 2026, &Settings::default());
    all.extend(ye.closing.clone());
    let i = instance(&all, &ye, 0, None, &company(), &info());
    assert!(
        i.findings.iter().any(|f| f.contains("6020")),
        "{:?}",
        i.findings
    );
}

#[test]
fn elster_takes_the_instance_inside_its_ebilanz_wrapper_with_the_closing_day() {
    let w = wrap_for_elster("<?xml version=\"1.0\"?>\n<xbrli:xbrl/>", d("2026-12-31"));
    assert_eq!(
        w,
        "<ebilanz:EBilanz version=\"000002\" xmlns:ebilanz=\"http://rzf.fin-nrw.de/RMS/EBilanz/2016/XMLSchema\">\
         <ebilanz:stichtag>20261231</ebilanz:stichtag><xbrli:xbrl/></ebilanz:EBilanz>"
    );
}
