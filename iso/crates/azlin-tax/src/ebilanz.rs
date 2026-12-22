//! The E-Bilanz (§ 5b EStG): the annual statements as an XBRL instance of the HGB taxonomy 6.9
//! (`de-gaap-ci-2025-04-01` with `de-gcd-2025-04-01`, the version for fiscal years from 2026,
//! BMF letter of 2025-06-10), in the MicroBilG shell a micro company files.
//!
//! What goes in:
//! - the company information (GCD): a UG, one balance sheet for trade and tax law ("Einheitsbilanz",
//!   `HAOE`), the core taxonomy, the cost-of-production income statement;
//! - the balance sheet, the MicroBilG income statement, the use of the result (the UG's reserve)
//!   and the tax comparison of business assets (BVV), each position the taxonomy requires once -
//!   with its value, or empty (`xsi:nil`);
//! - the account-level detail (Kontennachweis, required since 6.9): every account's balance under
//!   the position it feeds;
//! - the asset schedule (Anlagenspiegel), per fixed-asset position in its dimension.
//!
//! Every position the books fill is computed from the accounts (SKR 04, by number range) and the
//! year-end; every sum from its parts with the taxonomy's weights ([`concepts::CONCEPTS`], generated
//! from esteuer.de's shell). The structure follows esteuer.de's sample instances of 2026; ERiC's
//! own validation (or the plausibility check of a test submission) is the final word.

use std::collections::BTreeMap;

use crate::assets::Register;
use crate::day::Day;
use crate::elster::{escape, Company};
use crate::ledger::{self, Booking};
use crate::money::{self, Cents};
use crate::skr04::{self, Section};
use crate::yearend::YearEnd;

#[path = "ebilanz_concepts.rs"]
mod concepts;

pub use concepts::CONCEPTS;

/// The taxonomy version and its namespaces and entry points.
pub const TAXONOMY: &str = "6.9";
pub const GAAP_NAMESPACE: &str = "http://www.xbrl.de/taxonomies/de-gaap-ci-2025-04-01";
pub const GCD_NAMESPACE: &str = "http://www.xbrl.de/taxonomies/de-gcd-2025-04-01";
pub const GAAP_SCHEMA: &str = "http://www.xbrl.de/taxonomies/de-gaap-ci-2025-04-01/de-gaap-ci-2025-04-01-shell-fiscal-microbilg.xsd";
pub const GCD_SCHEMA: &str =
    "http://www.xbrl.de/taxonomies/de-gcd-2025-04-01/de-gcd-2025-04-01-shell.xsd";
/// The scheme of the entity identifier: the 13-digit tax number.
const ENTITY_SCHEME: &str = "http://www.rzf-nrw.de/Steuernummer";
/// The members of the asset schedule, in the taxonomy's order, and whether each is required.
const SCHEDULE_MEMBERS: [(&str, bool); 17] = [
    ("all", true),
    ("gross", true),
    ("grossCost.beginning", true),
    ("gross.addition", true),
    ("gross.release", false),
    ("gross.movements", true),
    ("accDepr", true),
    ("accDepr.beginning", true),
    ("accDepr.DeprPeriod", true),
    ("accDepr.DeprPeriod.regular", true),
    ("accDepr.DeprPeriod.extraordinary", true),
    ("accDepr.DeprPeriod.impairment", true),
    ("accDepr.DeprPeriod.EStG7g_2", true),
    ("accDepr.DeprPeriod.EStG6b_3", true),
    ("accDepr.addition", true),
    ("accDepr.release", true),
    ("revaluation", true),
];

/// Which statement a concept belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    BalanceSheet,
    IncomeStatement,
    /// Ergebnisverwendung.
    IncomeUse,
    /// Steuerlicher Betriebsvermögensvergleich.
    Bvv,
}

/// What the taxonomy asks of a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Mussfeld: always transmitted, empty if there is nothing.
    Required,
    /// Summenmussfeld: a required sum.
    RequiredSum,
    /// Transmitted when it has a value (and needed for its parents' sums).
    Optional,
}

/// One position of the taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Concept {
    pub name: &'static str,
    pub part: Part,
    /// The position it adds into ("" for a statement's top).
    pub parent: &'static str,
    /// +1 or -1: how it counts into its parent.
    pub weight: i8,
    pub kind: Kind,
    /// A balance at the closing day (instant) or a flow of the year (duration).
    pub instant: bool,
    /// Its natural side: credit (equity, liabilities, income) or debit.
    pub credit: bool,
}

/// What the instance needs besides the books.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub fiscal_year_begin: Day,
    pub fiscal_year_end: Day,
    /// The previous fiscal year, if there was one.
    pub previous: Option<(Day, Day)>,
    /// The day the instance is made.
    pub created: Day,
    /// The business, in a few words (Geschäftstätigkeit).
    pub business: String,
    /// The day the shareholders adopted the statements (Feststellung), if they have.
    pub approved: Option<Day>,
}

/// The instance and what it was made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// The XBRL document.
    pub xml: String,
    /// Every position with a value, in cents, by name.
    pub values: BTreeMap<&'static str, Cents>,
    /// Accounts the mapping does not know, and sums that do not agree.
    pub findings: Vec<String>,
}

fn number(account: &str) -> u32 {
    account.parse().unwrap_or(0)
}

/// The balance-sheet position of an account with balance `balance` (debit positive). The VAT
/// accounts and the equity's reserve and result are placed by the caller.
fn balance_position(account: &str, balance: Cents) -> Option<&'static str> {
    let n = number(account);
    Some(match n {
        100..=199 => "bs.ass.fixAss.intan.concessionBrands",
        670..=674 => "bs.ass.fixAss.tan.otherEquipm.gwg",
        675..=679 => "bs.ass.fixAss.tan.otherEquipm.gwgsammelposten",
        200..=899 => "bs.ass.fixAss.tan.otherEquipm.otherbga",
        1200..=1299 => "bs.ass.currAss.receiv.trade.other",
        1300..=1499 => "bs.ass.currAss.receiv.other.other",
        1600..=1699 => "bs.ass.currAss.cashEquiv.cash",
        1700..=1899 if balance >= 0 => "bs.ass.currAss.cashEquiv.bank",
        1700..=1899 => "bs.eqLiab.liab.bank.other",
        2900..=2919 => "bs.eqLiab.equity.subscribed.corp",
        2000..=2899 | 2920..=2929 | 2980..=2999 => "bs.eqLiab.equity.capRes",
        2940..=2969 => "bs.eqLiab.equity.revenueRes.other",
        3000..=3029 => "bs.eqLiab.accruals.tax.other",
        3030..=3039 => "bs.eqLiab.accruals.tax.gewst",
        3040..=3049 => "bs.eqLiab.accruals.tax.kst",
        3050..=3099 => "bs.eqLiab.accruals.other.other",
        3100..=3199 => "bs.eqLiab.liab.bank.other",
        3300..=3399 => "bs.eqLiab.liab.trade.genOther",
        3510..=3519 => "bs.eqLiab.liab.shareholders.gmbh",
        3200..=3299 | 3400..=3509 | 3520..=3899 => "bs.eqLiab.liab.other.other",
        _ => return None,
    })
}

/// The income-statement position of an account.
fn income_position(account: &str) -> Option<&'static str> {
    Some(match number(account) {
        4320..=4339 => {
            "is.netIncome.regular.operatingTC.grossTradingProfit.totalOutput.netSales.grossSales.untaxable"
        }
        4300..=4319 => {
            "is.netIncome.regular.operatingTC.grossTradingProfit.totalOutput.netSales.grossSales.reducedRateVAT"
        }
        4000..=4799 => {
            "is.netIncome.regular.operatingTC.grossTradingProfit.totalOutput.netSales.grossSales.generalRateVAT"
        }
        4840..=4849 => "is.netIncome.regular.operatingTC.otherOpRevenue.disposFixAss.sale.tan",
        4850..=4859 => "is.netIncome.regular.operatingTC.otherOpRevenue.disposFixAss.bookValue.tan",
        4930..=4939 => "is.netIncome.regular.operatingTC.otherOpRevenue.releaseProv",
        4800..=4999 => "is.netIncome.regular.operatingTC.otherOpRevenue.miscellaneous",
        7000..=7299 => "is.netIncome.regular.fin.netInterest.income.other",
        5400..=5499 => {
            "is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.material.purchased.intraEU"
        }
        5910..=5939 => {
            "is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.services.UStG13bDedInputTax"
        }
        5900 => {
            "is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.services.OtherNonDedInputTax"
        }
        5000..=5999 => {
            "is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.services.OtherDedInputTax"
        }
        6200..=6219 => "is.netIncome.regular.operatingTC.deprAmort.fixAss.otherIntan",
        6260..=6261 => "is.netIncome.regular.operatingTC.deprAmort.fixAss.tan.lowValueAs",
        6264..=6265 => "is.netIncome.regular.operatingTC.deprAmort.fixAss.tan.lowValueAsCollItem",
        6220..=6299 => "is.netIncome.regular.operatingTC.deprAmort.fixAss.tan.other",
        6400..=6449 => "is.netIncome.regular.operatingTC.otherCost.insurance",
        6450..=6499 => "is.netIncome.regular.operatingTC.otherCost.fixing",
        6600..=6699 => "is.netIncome.regular.operatingTC.otherCost.marketing",
        6815 => "is.netIncome.regular.operatingTC.otherCost.administration",
        6835 => "is.netIncome.regular.operatingTC.otherCost.leaseMoveable.other",
        6837 => "is.netIncome.regular.operatingTC.otherCost.concessLicenses",
        6800..=6819 => "is.netIncome.regular.operatingTC.otherCost.communication",
        6820..=6839 => "is.netIncome.regular.operatingTC.otherCost.legalConsulting",
        6860..=6879 => "is.netIncome.regular.operatingTC.otherCost.otherTaxes.nonDeductibleInputVAT",
        6880..=6889 => "is.netIncome.regular.operatingTC.otherCost.disposFixAss.sale.tan",
        6890..=6899 => "is.netIncome.regular.operatingTC.otherCost.disposFixAss.bookValue.tan",
        6300..=6999 => "is.netIncome.regular.operatingTC.otherCost.miscellaneous",
        7300..=7599 => "is.netIncome.regular.fin.netInterest.expenses.regularInterest.other",
        7600..=7607 => "is.netIncome.tax.kst",
        7608..=7609 => "is.netIncome.tax.soli.other",
        7610..=7649 => "is.netIncome.tax.gewst",
        7650..=7699 => "is.netIncome.otherTaxes.vatEtc",
        _ => return None,
    })
}

/// Adds `v` to position `p`.
fn add(direct: &mut BTreeMap<&'static str, Cents>, p: &'static str, v: Cents) {
    *direct.entry(p).or_default() += v;
}

fn concept(name: &str) -> Option<&'static Concept> {
    CONCEPTS.iter().find(|c| c.name == name)
}

/// `balance` (debit positive) as the value of `position` on its natural side.
fn signed(position: &str, balance: Cents) -> Cents {
    match concept(position) {
        Some(c) if c.credit => -balance,
        _ => balance,
    }
}

/// The value of `name`: its own, or the weighted sum of its parts that have one.
fn compute(
    name: &'static str,
    direct: &BTreeMap<&'static str, Cents>,
    out: &mut BTreeMap<&'static str, Cents>,
) -> Option<Cents> {
    if let Some(v) = out.get(name) {
        return Some(*v);
    }
    let mut sum = None;
    let part = concept(name).map(|c| c.part);
    for child in CONCEPTS
        .iter()
        .filter(|c| c.parent == name && Some(c.part) == part)
    {
        if let Some(v) = compute(child.name, direct, out) {
            sum = Some(sum.unwrap_or(0) + v * Cents::from(child.weight));
        }
    }
    let value = sum.or_else(|| direct.get(name).copied());
    if let Some(v) = value {
        out.insert(name, v);
    }
    value
}

/// The accounts behind a position (the Kontennachweis): the position's concept, the account
/// and its balance.
type Detail = Vec<(&'static str, String, Cents)>;

/// Every position's value from the books: `all` the bookings (the closing included), `ye` the
/// year-end, `previous_equity` the equity at the previous closing day.
fn values(
    all: &[Booking],
    ye: &YearEnd,
    previous_equity: Cents,
    info: &Info,
    findings: &mut Vec<String>,
) -> (BTreeMap<&'static str, Cents>, Detail) {
    let (from, to) = (info.fiscal_year_begin, info.fiscal_year_end);
    let mut direct: BTreeMap<&'static str, Cents> = BTreeMap::new();
    let mut detail: Detail = Vec::new();
    // the balance sheet, from every booking up to the closing day
    let bal = ledger::balances(all, Day(i64::MIN), to);
    let mut vat = 0;
    let mut vat_accounts: Vec<(String, Cents)> = Vec::new();
    for (account, balance) in &bal {
        let n = number(account);
        if skr04::vat_account(account) {
            vat += balance;
            vat_accounts.push((account.clone(), *balance));
            continue;
        }
        let section = skr04::section(account);
        if !section.is_some_and(Section::balance_sheet)
            || (2930..=2939).contains(&n)
            || (2970..=2979).contains(&n)
        {
            continue;
        }
        match balance_position(account, *balance) {
            Some(p) => {
                let v = signed(p, *balance);
                add(&mut direct, p, v);
                detail.push((p, account.clone(), v));
            }
            None => findings.push(format!(
                "account {account} ({}) has no E-Bilanz position yet",
                skr04::name(account)
            )),
        }
    }
    // the VAT accounts net into one receivable or one liability, each account under it
    let vat_position = if vat >= 0 {
        "bs.ass.currAss.receiv.other.vat"
    } else {
        "bs.eqLiab.liab.other.theroffTax"
    };
    add(&mut direct, vat_position, signed(vat_position, vat));
    for (account, balance) in vat_accounts {
        detail.push((vat_position, account, signed(vat_position, balance)));
    }
    let eq = &ye.balance_sheet.equity_liabilities;
    let item = |key: &str| eq.iter().find(|p| p.key == key).map_or(0, |p| p.cents);
    add(
        &mut direct,
        "bs.eqLiab.equity.revenueRes.legal",
        ye.reserve.total_cents,
    );
    add(&mut direct, "bs.eqLiab.equity.profitLoss", item("A.IV"));
    let deficit = ye
        .balance_sheet
        .assets
        .iter()
        .find(|p| p.key == "E")
        .map_or(0, |p| p.cents);
    add(&mut direct, "bs.ass.deficitNotCoveredByCapital", deficit);
    // the income statement, from the year's bookings
    let pl = ledger::balances(all, from, to);
    for (account, balance) in &pl {
        if !skr04::section(account).is_some_and(Section::income_statement) {
            continue;
        }
        match income_position(account) {
            Some(p) => {
                let v = signed(p, *balance);
                add(&mut direct, p, v);
                detail.push((p, account.clone(), v));
            }
            None => findings.push(format!(
                "account {account} ({}) has no E-Bilanz position yet",
                skr04::name(account)
            )),
        }
    }
    // the use of the result
    let carried_before = item("A.IV") - ye.net_income_cents + ye.reserve.allocation_cents;
    add(
        &mut direct,
        "incomeUse.gainLoss.netIncome",
        ye.net_income_cents,
    );
    add(
        &mut direct,
        "incomeUse.gainLoss.retainedEarningsPrevYear",
        carried_before.max(0),
    );
    add(
        &mut direct,
        "incomeUse.gainLoss.accumLossPrevYear",
        (-carried_before).max(0),
    );
    add(
        &mut direct,
        "incomeUse.gainLoss.additionRevenReserves.legalRes",
        ye.reserve.allocation_cents,
    );
    // the tax comparison of business assets: equity now against the previous closing
    let equity = item("A.I") + item("A.II") + item("A.III") + item("A.IV");
    let year: Vec<Booking> = all
        .iter()
        .filter(|b| from <= b.day && b.day <= to)
        .cloned()
        .collect();
    let in_year = ledger::balances(&year, from, to);
    let contributions = -in_year
        .iter()
        .filter(|(a, _)| (2900..=2929).contains(&number(a)))
        .map(|(_, v)| *v)
        .sum::<Cents>();
    let withdrawals = in_year
        .iter()
        .filter(|(a, _)| (2970..=2979).contains(&number(a)))
        .map(|(_, v)| *v)
        .sum::<Cents>();
    add(&mut direct, "BVV.profitLoss.assetsCurrentYear", equity);
    add(
        &mut direct,
        "BVV.profitLoss.assetsPreviousYear.assets",
        previous_equity,
    );
    add(&mut direct, "BVV.profitLoss.contribution", contributions);
    add(&mut direct, "BVV.profitLoss.withdrawalDistrib", withdrawals);
    // zeros carry nothing: the required ones go out empty
    direct.retain(|_, v| *v != 0);
    (direct, detail)
}

fn fact(name: &str, context: &str, value: Option<Cents>) -> String {
    match value {
        Some(v) => format!(
            "<de-gaap-ci:{name} decimals=\"2\" contextRef=\"{context}\" unitRef=\"EUR\">{}</de-gaap-ci:{name}>",
            money::euros(v)
        ),
        None => format!(
            "<de-gaap-ci:{name} xsi:nil=\"true\" contextRef=\"{context}\" unitRef=\"EUR\"/>"
        ),
    }
}

fn gcd(name: &str, value: Option<&str>) -> String {
    match value {
        Some(v) => format!(
            "<de-gcd:{name} contextRef=\"D-AKTJAHR\">{}</de-gcd:{name}>",
            escape(v)
        ),
        None => format!("<de-gcd:{name} xsi:nil=\"true\" contextRef=\"D-AKTJAHR\"/>"),
    }
}

/// `Musterweg 12a` as street and house number; the number is the last word if it starts with a
/// digit.
fn street_and_number(s: &str) -> (String, String) {
    match s.trim().rsplit_once(' ') {
        Some((street, no)) if no.starts_with(|c: char| c.is_ascii_digit()) => {
            (street.trim().to_string(), no.to_string())
        }
        _ => (s.trim().to_string(), String::new()),
    }
}

/// The company information (GCD module).
fn company_info(c: &Company, info: &Info) -> String {
    let opt_day = |d: Option<Day>| d.map(|d| d.to_string());
    let (street, house) = street_and_number(&c.street);
    let office = c.tax_number.get(0..4).unwrap_or_default().to_string();
    let elements = |prefix: &str, list: &[(&str, Option<&str>)]| -> String {
        list.iter()
            .map(|(n, v)| gcd(&format!("{prefix}{n}"), *v))
            .collect()
    };
    let report = "genInfo.report.id.reportElement.reportElements.";
    let mut x = String::new();
    x.push_str(&gcd(
        "genInfo.doc.id.generationDate",
        Some(&info.created.to_string()),
    ));
    x.push_str(&format!(
        "<de-gcd:genInfo.report.id.reportStatus>{}</de-gcd:genInfo.report.id.reportStatus>",
        gcd(
            "genInfo.report.id.reportStatus.reportStatus.E",
            Some("endgültig")
        )
    ));
    x.push_str(
        "<de-gcd:genInfo.report.id.revisionStatus><de-gcd:genInfo.report.id.revisionStatus.revisionStatus.E \
         contextRef=\"D-AKTJAHR\">erstmalig</de-gcd:genInfo.report.id.revisionStatus.revisionStatus.E>\
         </de-gcd:genInfo.report.id.revisionStatus>",
    );
    x.push_str("<de-gcd:genInfo.report.id.reportElement>");
    x.push_str(&elements(
        report,
        &[
            ("BAL", Some("Anlagenspiegel (brutto)")),
            ("EB", None),
            ("EV", Some("Ergebnisverwendung")),
            ("KKE", None),
            ("KS", Some("Kontensalden zu einer oder mehreren Positionen")),
            ("SGE", None),
            ("SGEP", None),
            ("B", Some("Bilanz")),
            ("BVV", Some("Betriebsvermögensvergleich")),
            ("GuV", None),
            ("GuVMicroBilG", Some("GuV nach MicroBilG")),
            ("STU", None),
        ],
    ));
    x.push_str("</de-gcd:genInfo.report.id.reportElement>");
    x.push_str(&gcd(&format!("{report}transmissionNotYetPossible"), None));
    x.push_str(&format!(
        "<de-gcd:genInfo.report.id.statementType>{}</de-gcd:genInfo.report.id.statementType>",
        gcd(
            "genInfo.report.id.statementType.statementType.E",
            Some("Jahresabschluss")
        )
    ));
    x.push_str(&gcd(
        "genInfo.report.id.incomeStatementendswithBalProfit",
        Some("true"),
    ));
    x.push_str(&format!(
        "<de-gcd:genInfo.report.id.accountingStandard>{}</de-gcd:genInfo.report.id.accountingStandard>",
        gcd(
            "genInfo.report.id.accountingStandard.accountingStandard.HAOE",
            Some("deutsches Handelsrecht (sog. Einheitsbilanz)")
        )
    ));
    x.push_str(&format!(
        "<de-gcd:genInfo.report.id.specialAccountingStandard>{}</de-gcd:genInfo.report.id.specialAccountingStandard>",
        gcd("genInfo.report.id.specialAccountingStandard.K", Some("Kerntaxonomie"))
    ));
    x.push_str(&format!(
        "<de-gcd:genInfo.report.id.incomeStatementFormat>{}</de-gcd:genInfo.report.id.incomeStatementFormat>",
        gcd(
            "genInfo.report.id.incomeStatementFormat.incomeStatementFormat.GKV",
            Some("Gesamtkostenverfahren")
        )
    ));
    x.push_str(&format!(
        "<de-gcd:genInfo.report.id.consolidationRange>{}</de-gcd:genInfo.report.id.consolidationRange>",
        gcd(
            "genInfo.report.id.consolidationRange.consolidationRange.EA",
            Some("Einzelabschluss")
        )
    ));
    if let Some(approved) = opt_day(info.approved) {
        x.push_str(&gcd(
            "genInfo.report.id.reportStatus.reportStatus.dateofapproval",
            Some(&approved),
        ));
    }
    let (prev_begin, prev_end) = match info.previous {
        Some((b, e)) => (Some(b.to_string()), Some(e.to_string())),
        None => (None, None),
    };
    let year_end = info.fiscal_year_end.to_string();
    x.push_str(&elements(
        "genInfo.report.period.",
        &[
            ("balSheetClosingDate", Some(&year_end)),
            ("balSheetClosingDatePreviousYear", prev_end.as_deref()),
            ("fiscalPreviousYearBegin", prev_begin.as_deref()),
            ("fiscalPreviousYearEnd", prev_end.as_deref()),
            ("fiscalYearBegin", Some(&info.fiscal_year_begin.to_string())),
            ("fiscalYearEnd", Some(&year_end)),
        ],
    ));
    x.push_str(&gcd("genInfo.company.id.business", Some(&info.business)));
    x.push_str(&format!(
        "<de-gcd:genInfo.company.id.domesticBranchOfForeignCompany>{}</de-gcd:genInfo.company.id.domesticBranchOfForeignCompany>",
        gcd("genInfo.company.id.domesticBranchOfForeignCompany.other", None)
    ));
    x.push_str(&format!(
        "<de-gcd:genInfo.company.id.entityWithTaxablePurposeBusiness>{}</de-gcd:genInfo.company.id.entityWithTaxablePurposeBusiness>",
        gcd("genInfo.company.id.entityWithTaxablePurposeBusiness.normal", None)
    ));
    x.push_str(
        "<de-gcd:genInfo.company.id.incomeClassification><de-gcd:genInfo.company.id.incomeClassification.trade \
         contextRef=\"D-AKTJAHR\"/></de-gcd:genInfo.company.id.incomeClassification>",
    );
    x.push_str(&format!(
        "<de-gcd:genInfo.company.id.legalStatus>{}</de-gcd:genInfo.company.id.legalStatus>",
        gcd(
            "genInfo.company.id.legalStatus.legalStatus.UG",
            Some("Unternehmergesellschaft (haftungsbeschränkt)")
        )
    ));
    x.push_str(&gcd("genInfo.company.id.location", Some("Firmensitz")));
    x.push_str(&elements(
        "genInfo.company.id.location.",
        &[
            ("houseNo", (!house.is_empty()).then_some(house.as_str())),
            ("zipCode", Some(&c.zip)),
            ("city", Some(&c.city)),
            ("country", Some("Deutschland")),
            ("street", Some(&street)),
        ],
    ));
    x.push_str(&gcd("genInfo.company.id.name", Some(&c.name)));
    x.push_str(&format!(
        "<de-gcd:genInfo.company.id.idNo>{}{}{}{}</de-gcd:genInfo.company.id.idNo>",
        gcd(
            "genInfo.company.id.idNo.type.companyId.ST13",
            Some(&c.tax_number)
        ),
        gcd("genInfo.company.id.idNo.type.companyId.STID", None),
        gcd("genInfo.company.id.idNo.type.companyId.STWID", None),
        gcd("genInfo.company.id.idNo.type.companyId.BF4", Some(&office)),
    ));
    x.push_str(&gcd("genInfo.company.id.optionKStGs1a", None));
    // the shareholders' block stays empty: nothing personal leaves the books here
    x.push_str("<de-gcd:genInfo.company.id.shareholder>");
    for n in ["name", "id", "taxnumber", "taxid", "WID"] {
        x.push_str(&gcd(&format!("genInfo.company.id.shareholder.{n}"), None));
    }
    x.push_str(&format!(
        "<de-gcd:genInfo.company.id.shareholder.legalStatus>{}</de-gcd:genInfo.company.id.shareholder.legalStatus>",
        gcd("genInfo.company.id.shareholder.legalStatus.legalStatus.NPP", None)
    ));
    x.push_str(&format!(
        "<de-gcd:genInfo.company.id.shareholder.ShareDivideKey>{}{}</de-gcd:genInfo.company.id.shareholder.ShareDivideKey>",
        gcd("genInfo.company.id.shareholder.ShareDivideKey.numerator", None),
        gcd("genInfo.company.id.shareholder.ShareDivideKey.denominator", None),
    ));
    x.push_str("</de-gcd:genInfo.company.id.shareholder>");
    x.push_str(&format!(
        "<de-gcd:genInfo.report.id.accordingTo>{}<de-gcd:genInfo.report.id.accordingTo.idNo>{}{}</de-gcd:genInfo.report.id.accordingTo.idNo>{}</de-gcd:genInfo.report.id.accordingTo>",
        gcd("genInfo.report.id.accordingTo.name", None),
        gcd("genInfo.company.id.idNo.type.companyId.ST13", None),
        gcd("genInfo.company.id.idNo.type.companyId.BF4", None),
        gcd("genInfo.report.id.accordingTo.yearEnd", None),
    ));
    x
}

fn context(id: &str, tax_number: &str, period: &str, scenario: &str) -> String {
    format!(
        "<xbrli:context id=\"{id}\"><xbrli:entity><xbrli:identifier scheme=\"{ENTITY_SCHEME}\">{}</xbrli:identifier></xbrli:entity><xbrli:period>{period}</xbrli:period>{scenario}</xbrli:context>",
        escape(tax_number)
    )
}

/// The asset schedule's position of a register line's account.
fn schedule_position(asset_account: &str) -> &'static str {
    match asset_account {
        a if a == skr04::GWG => "bs.ass.fixAss.tan.otherEquipm.gwg",
        a if a == skr04::POOL => "bs.ass.fixAss.tan.otherEquipm.gwgsammelposten",
        a if a == skr04::SOFTWARE => "bs.ass.fixAss.intan.concessionBrands",
        _ => "bs.ass.fixAss.tan.otherEquipm.otherbga",
    }
}

/// The schedule's figures of one position: the members of [`SCHEDULE_MEMBERS`] that have a
/// value.
fn schedule_figures(r: &Register, position: &str) -> BTreeMap<&'static str, Cents> {
    let mut m: BTreeMap<&'static str, Cents> = BTreeMap::new();
    let mut add = |k: &'static str, v: Cents| *m.entry(k).or_default() += v;
    for l in r.lines.iter().filter(|l| {
        let p = schedule_position(l.asset_account);
        p == position || p.starts_with(&format!("{position}."))
    }) {
        let held_before = l.addition == 0;
        let gross_begin = if held_before { l.cost } else { 0 };
        let left = l.disposed.is_some_and(|d| d.year() == r.year)
            && (l.disposal != 0 || l.closing == 0)
            && l.method != crate::assets::Method::Pool;
        add("grossCost.beginning", gross_begin);
        add("gross.addition", l.addition);
        add("gross.release", if left { l.cost } else { 0 });
        add("accDepr.beginning", gross_begin - l.opening);
        add("accDepr.DeprPeriod.regular", l.depreciation);
        add(
            "accDepr.release",
            if left { l.cost - l.disposal } else { 0 },
        );
    }
    let g = |m: &BTreeMap<&'static str, Cents>, k: &str| m.get(k).copied().unwrap_or(0);
    let gross = g(&m, "grossCost.beginning") + g(&m, "gross.addition") - g(&m, "gross.release");
    let depr = g(&m, "accDepr.DeprPeriod.regular");
    let acc = g(&m, "accDepr.beginning") + depr - g(&m, "accDepr.release");
    m.insert("gross", gross);
    m.insert("accDepr.DeprPeriod", depr);
    m.insert("accDepr", acc);
    m.insert("all", gross - acc);
    m.retain(|_, v| *v != 0);
    m
}

/// The E-Bilanz of the year: `all` the bookings with the year's closing, `ye` its year-end,
/// `previous_equity` the equity at the previous closing day (0 in the first year), `register` the
/// year's asset register (for the schedule).
#[must_use]
pub fn instance(
    all: &[Booking],
    ye: &YearEnd,
    previous_equity: Cents,
    register: Option<&Register>,
    c: &Company,
    info: &Info,
) -> Instance {
    let mut findings = Vec::new();
    let (direct, detail) = values(all, ye, previous_equity, info, &mut findings);
    let mut computed: BTreeMap<&'static str, Cents> = BTreeMap::new();
    for concept in CONCEPTS {
        compute(concept.name, &direct, &mut computed);
    }
    for (name, v) in &direct {
        if concept(name).is_none() {
            findings.push(format!("{name} = {v}: not in the generated taxonomy table"));
        }
    }
    let total_assets = computed.get("bs.ass").copied().unwrap_or(0);
    let total_el = computed.get("bs.eqLiab").copied().unwrap_or(0);
    if total_assets != total_el {
        findings.push(format!(
            "the balance sheet does not balance in the taxonomy: {} against {}",
            money::euros(total_assets),
            money::euros(total_el)
        ));
    }
    let tn = &c.tax_number;
    let (from, to) = (info.fiscal_year_begin, info.fiscal_year_end);
    let mut contexts = vec![
        context(
            "I-AKTJAHR",
            tn,
            &format!("<xbrli:instant>{to}</xbrli:instant>"),
            "",
        ),
        context(
            "D-AKTJAHR",
            tn,
            &format!(
                "<xbrli:startDate>{from}</xbrli:startDate><xbrli:endDate>{to}</xbrli:endDate>"
            ),
            "",
        ),
    ];
    // the asset schedule: the total and every position with assets, with their parents
    let mut schedule = String::new();
    if let Some(r) = register {
        let mut positions: Vec<&'static str> = vec!["bs.ass.fixAss"];
        for l in &r.lines {
            let mut p = schedule_position(l.asset_account);
            while !positions.contains(&p) && p != "bs.ass" && !p.is_empty() {
                positions.push(p);
                p = concept(p).map_or("", |c| c.parent);
            }
        }
        for p in positions {
            let id = format!("D-BAL-{p}-dim_taxBal-AKTJAHR");
            let scenario = format!(
                "<xbrli:scenario><xbrldi:explicitMember dimension=\"de-gaap-ci:dim_changes.nt.ass.gross\">de-gaap-ci:{p}</xbrldi:explicitMember><xbrldi:explicitMember dimension=\"de-gaap-ci:dim_taxTrans\">de-gaap-ci:dim_taxBal</xbrldi:explicitMember></xbrli:scenario>"
            );
            contexts.push(context(
                &id,
                tn,
                &format!(
                    "<xbrli:startDate>{from}</xbrli:startDate><xbrli:endDate>{to}</xbrli:endDate>"
                ),
                &scenario,
            ));
            let figures = schedule_figures(r, p);
            for (member, required) in SCHEDULE_MEMBERS {
                let v = figures.get(member).copied();
                if v.is_some() || required {
                    schedule.push_str(&fact(member, &id, v));
                }
            }
        }
    }
    let mut facts = String::new();
    for concept in CONCEPTS {
        let v = computed.get(concept.name).copied();
        if v.is_none() && concept.kind == Kind::Optional {
            continue;
        }
        let ctx = if concept.instant {
            "I-AKTJAHR"
        } else {
            "D-AKTJAHR"
        };
        facts.push_str(&fact(concept.name, ctx, v));
    }
    let mut accounts = String::new();
    for (position, account, v) in &detail {
        if *v == 0 {
            continue;
        }
        accounts.push_str(&format!(
            "<de-gaap-ci:detailedInformation.accountBalances>\
             <de-gaap-ci:detailedInformation.accountbalances.positionName contextRef=\"D-AKTJAHR\">{position}</de-gaap-ci:detailedInformation.accountbalances.positionName>\
             <de-gaap-ci:detailedInformation.accountbalances.accountNumber contextRef=\"D-AKTJAHR\">{account}</de-gaap-ci:detailedInformation.accountbalances.accountNumber>\
             <de-gaap-ci:detailedInformation.accountbalances.accountDescription contextRef=\"D-AKTJAHR\">{}</de-gaap-ci:detailedInformation.accountbalances.accountDescription>\
             <de-gaap-ci:detailedInformation.accountbalances.amount decimals=\"2\" contextRef=\"D-AKTJAHR\" unitRef=\"EUR\">{}</de-gaap-ci:detailedInformation.accountbalances.amount>\
             <de-gaap-ci:detailedInformation.accountbalances.notPossible contextRef=\"D-AKTJAHR\">false</de-gaap-ci:detailedInformation.accountbalances.notPossible>\
             </de-gaap-ci:detailedInformation.accountBalances>",
            escape(&skr04::name(account)),
            money::euros(*v)
        ));
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <xbrli:xbrl xmlns:de-gcd=\"{GCD_NAMESPACE}\" xmlns:de-gaap-ci=\"{GAAP_NAMESPACE}\" \
         xmlns:link=\"http://www.xbrl.org/2003/linkbase\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xmlns:xbrli=\"http://www.xbrl.org/2003/instance\" xmlns:xbrldi=\"http://xbrl.org/2006/xbrldi\" \
         xmlns:iso4217=\"http://www.xbrl.org/2003/iso4217\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\
         <link:schemaRef xlink:type=\"simple\" xlink:href=\"{GCD_SCHEMA}\"/>\
         <link:schemaRef xlink:type=\"simple\" xlink:href=\"{GAAP_SCHEMA}\"/>\
         {}<xbrli:unit id=\"EUR\"><xbrli:measure>iso4217:EUR</xbrli:measure></xbrli:unit>\
         {}{schedule}{facts}{accounts}</xbrli:xbrl>\n",
        contexts.concat(),
        company_info(c, info),
    );
    Instance {
        xml,
        values: computed,
        findings,
    }
}

/// The instance inside ELSTER's E-Bilanz element, the payload of a `Bilanz` submission (see
/// [`crate::elster::envelope`]).
#[must_use]
pub fn wrap_for_elster(xbrl: &str, closing: Day) -> String {
    let body = match xbrl.trim_start().strip_prefix("<?xml") {
        Some(rest) => rest.split_once("?>").map_or(rest, |(_, b)| b).trim(),
        None => xbrl.trim(),
    };
    let (y, m, d) = closing.ymd();
    format!(
        "<ebilanz:EBilanz version=\"000002\" xmlns:ebilanz=\"http://rzf.fin-nrw.de/RMS/EBilanz/2016/XMLSchema\">\
         <ebilanz:stichtag>{y:04}{m:02}{d:02}</ebilanz:stichtag>{body}</ebilanz:EBilanz>"
    )
}

#[cfg(test)]
#[path = "tests/ebilanz_tests.rs"]
mod tests;
