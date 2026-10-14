//! The year-end of the UG: the balance sheet and the income statement of a micro company
//! (Kleinstkapitalgesellschaft, § 267a HGB), the corporate and trade taxes, the UG's legal reserve,
//! and the closing bookings that put the provisions into the books.
//!
//! - The balance sheet has the lettered items of § 266 HGB (§ 266 (1) Satz 4 HGB lets a micro
//!   company stop there), with the equity spelled out (§ 42 (1) GmbHG: the Stammkapital as
//!   subscribed capital; § 5a (3) GmbHG: the legal reserve). It is drawn up after the partial use
//!   of the result (§ 268 (1) HGB), because the reserve allocation belongs to the year itself.
//!   The VAT accounts are netted into one receivable or one liability; a bank account in the red
//!   is a liability to banks; equity a loss used up shows as "nicht durch Eigenkapital gedeckter
//!   Fehlbetrag" on the assets' side (§ 268 (3) HGB).
//! - The income statement has the eight lines of § 275 (5) HGB.
//! - Corporate tax: 15 % of the income in whole euros (§ 23 (1) KStG; falling by a point a year
//!   from 2028 to 10 % in 2032, the Investitionssofortprogramm of 2025), the solidarity surcharge
//!   5.5 % of it (§ 4 SolZG, no allowance for a corporation), losses carried forward (§ 10d EStG,
//!   § 8 (1) KStG: EUR 1 million in full, then 70 % of the rest until 2027).
//! - Trade tax: the profit plus the add-backs of § 8 Nr. 1 GewStG (a quarter of the financing
//!   parts above EUR 200,000), less the trade loss carried (§ 10a GewStG, 60 % above EUR 1
//!   million), rounded down to whole EUR 100 (§ 11 (1) Satz 3), times 3.5 % (§ 11 (2)), times
//!   the municipality's Hebesatz. A corporation gets no EUR 24,500 allowance.
//! - The legal reserve of a UG: a quarter of the surplus, less a loss carried from the year
//!   before (§ 5a (3) GmbHG).
//!
//! Nothing is taken from a previous closing: every year from the first booking is worked out in
//! turn, so the losses and the reserve carry over by themselves. A year whose closing was posted
//! (bookings with source `close:<year>:...`) uses those bookings; an open one gets them computed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::day::Day;
use crate::ledger::{self, Booking, Tax};
use crate::money::Cents;
use crate::skr04::{self, Section};

/// The micro company's thresholds since 2024 (§ 267a (1) HGB): total assets, revenue, staff.
pub const MICRO_TOTAL_ASSETS_CENTS: Cents = 45_000_000;
pub const MICRO_REVENUE_CENTS: Cents = 90_000_000;
pub const MICRO_STAFF: u32 = 10;
/// The losses offset in full each year before the share applies (§ 10d (2) EStG, § 10a GewStG).
pub const LOSS_IN_FULL_CENTS: Cents = 100_000_000;
/// The share of the income above that a loss may offset: 70 % for corporate tax until 2027
/// (60 % from 2028), 60 % for trade tax.
pub fn loss_share_permille(year: i64, trade: bool) -> u32 {
    if trade || year >= 2028 {
        600
    } else {
        700
    }
}
/// The financing parts below this add nothing to the trade income (§ 8 Nr. 1 GewStG).
pub const TRADE_ADD_BACK_ALLOWANCE_CENTS: Cents = 20_000_000;
/// The trade tax base rate (Steuermesszahl, § 11 (2) GewStG), per mille.
pub const TRADE_TAX_RATE_PERMILLE: i64 = 35;

/// What the year-end needs besides the bookings (`finance.toml` `[company]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The municipality's trade tax multiplier, in per cent (400 = 400 %; at least 200).
    pub hebesatz_percent: u32,
    /// A UG (haftungsbeschränkt): the legal reserve of § 5a (3) GmbHG.
    pub ug: bool,
    /// A provision for the year's closing costs (the deposit fee, the IHK), if any.
    pub closing_costs_cents: Cents,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hebesatz_percent: 400,
            ug: true,
            closing_costs_cents: 0,
        }
    }
}

/// One item of a statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Position {
    /// The item's key: `A`, `A.II`, `B.IV`, `E` in the balance sheet; `1` .. `8` in the income
    /// statement.
    pub key: String,
    /// The HGB's words.
    pub label: String,
    /// The item's amount: assets and income positive, expenses negative.
    pub cents: Cents,
    /// The accounts behind it (for the item lines of the balance sheet), by number.
    pub accounts: Vec<(String, Cents)>,
}

/// The balance sheet at the year's last day.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BalanceSheet {
    pub assets: Vec<Position>,
    pub equity_liabilities: Vec<Position>,
    pub total_assets_cents: Cents,
    pub total_equity_liabilities_cents: Cents,
}

/// The income statement of the year.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct IncomeStatement {
    pub lines: Vec<Position>,
}

/// The year's income taxes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Taxes {
    /// The result before income taxes.
    pub profit_before_tax_cents: Cents,
    /// The loss carried in that offset this year's income.
    pub loss_used_cents: Cents,
    /// The corporate tax loss carried into the next year.
    pub loss_carried_cents: Cents,
    /// The income the corporate tax is on, whole euros (0 for a loss).
    pub taxable_income_euros: i64,
    pub corporate_tax_cents: Cents,
    pub solidarity_cents: Cents,
    /// The financing parts added back (§ 8 Nr. 1 GewStG), after the allowance.
    pub trade_add_backs_cents: Cents,
    /// The trade income, rounded down to whole EUR 100.
    pub trade_income_euros: i64,
    /// The trade loss carried into the next year.
    pub trade_loss_carried_cents: Cents,
    /// The Steuermessbetrag.
    pub trade_tax_base_cents: Cents,
    pub trade_tax_cents: Cents,
    /// Corporate tax and surcharge paid ahead during the year.
    pub corporate_prepaid_cents: Cents,
    pub trade_prepaid_cents: Cents,
    /// What is still owed: the provisions (never below 0; a refund waits for the assessment).
    pub corporate_provision_cents: Cents,
    pub trade_provision_cents: Cents,
}

/// The UG's legal reserve this year.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Reserve {
    /// The loss carried from the year before, which lowers the surplus the quarter is of.
    pub loss_carried_before_cents: Cents,
    pub allocation_cents: Cents,
    /// The reserve after it.
    pub total_cents: Cents,
}

/// Whether the company is a micro company this year.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Micro {
    pub total_assets_cents: Cents,
    pub revenue_cents: Cents,
    pub micro: bool,
}

/// The year-end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct YearEnd {
    pub year: i64,
    pub balance_sheet: BalanceSheet,
    pub income_statement: IncomeStatement,
    pub taxes: Taxes,
    pub reserve: Reserve,
    /// The result after taxes (Jahresüberschuss / Jahresfehlbetrag).
    pub net_income_cents: Cents,
    /// Whether the closing bookings are in the books already.
    pub posted: bool,
    /// The closing bookings still to post (empty once posted).
    pub closing: Vec<Booking>,
    pub micro: Micro,
    /// What the operator must look at: legal duties the figures trigger, and anything that does
    /// not add up.
    pub findings: Vec<String>,
}

/// The corporate tax rate of `year`, per mille.
#[must_use]
pub fn corporate_tax_permille(year: i64) -> u32 {
    match year {
        ..=2027 => 150,
        2028 => 140,
        2029 => 130,
        2030 => 120,
        2031 => 110,
        _ => 100,
    }
}

/// The part of `carried` (a loss, positive) that offsets `income` this year: everything up to
/// EUR 1 million, then `share_permille` of the income above it.
#[must_use]
pub fn loss_offset(income: Cents, carried: Cents, share_permille: u32) -> Cents {
    if income <= 0 || carried <= 0 {
        return 0;
    }
    let above = (income - LOSS_IN_FULL_CENTS).max(0);
    let cap = income.min(LOSS_IN_FULL_CENTS) + above * i64::from(share_permille) / 1000;
    carried.min(cap)
}

/// Whether the figures stay within two of the three micro thresholds.
#[must_use]
pub fn micro_company(total_assets: Cents, revenue: Cents, staff: u32) -> bool {
    let over = [
        total_assets > MICRO_TOTAL_ASSETS_CENTS,
        revenue > MICRO_REVENUE_CENTS,
        staff > MICRO_STAFF,
    ];
    over.iter().filter(|o| **o).count() < 2
}

/// Corporate tax on `income_euros` in `year`, in cents.
fn corporate_tax(income_euros: i64, year: i64) -> Cents {
    income_euros * 100 * i64::from(corporate_tax_permille(year)) / 1000
}

/// The solidarity surcharge on `kst`: 5.5 %, cent fractions dropped.
fn solidarity(kst: Cents) -> Cents {
    kst * 55 / 1000
}

/// What the running sums carry from one year into the next.
#[derive(Debug, Clone, Default)]
struct Carry {
    /// Corporate tax loss (positive).
    loss: Cents,
    /// Trade loss (positive).
    trade_loss: Cents,
    /// The results of the years so far.
    results: Cents,
    /// The reserve allocations so far.
    allocations: Cents,
}

fn year_bounds(year: i64) -> (Day, Day) {
    (Day::from_ymd(year, 1, 1), Day::from_ymd(year, 12, 31))
}

/// The sum of the balances of the accounts `pick` selects.
fn sum_of(bal: &BTreeMap<String, Cents>, pick: impl Fn(&str) -> bool) -> Cents {
    bal.iter().filter(|(a, _)| pick(a)).map(|(_, v)| *v).sum()
}

fn in_section(account: &str, s: Section) -> bool {
    skr04::section(account) == Some(s)
}

fn number(account: &str) -> u32 {
    account.parse().unwrap_or(0)
}

/// The rent of movable assets and the licences of the year, for the trade tax add-backs:
/// a fifth of the rent (server rent on the purchased-services accounts is not counted: whether
/// a rented server's rent is a financing part is a point to verify) and a quarter of licences,
/// plus the interest in full.
fn financing_parts(pl: &BTreeMap<String, Cents>) -> Cents {
    let rent = pl.get(skr04::RENT_EQUIPMENT).copied().unwrap_or(0);
    let licences = pl.get(skr04::LICENCES).copied().unwrap_or(0);
    let interest = sum_of(pl, |a| in_section(a, Section::FinancialExpenses));
    rent / 5 + licences / 4 + interest
}

/// The year-end of `year` from every booking of the books (`bookings` of all years).
#[must_use]
pub fn close(bookings: &[Booking], year: i64, s: &Settings) -> YearEnd {
    let first = bookings
        .iter()
        .map(|b| b.day.year())
        .min()
        .unwrap_or(year)
        .min(year);
    let mut carry = Carry::default();
    let mut extra: Vec<Booking> = Vec::new();
    let mut out = None;
    for y in first..=year {
        let (ye, next, closing) = close_one(bookings, &extra, y, s, &carry);
        carry = next;
        if !ye.posted {
            extra.extend(closing);
        }
        out = Some(ye);
    }
    match out {
        Some(ye) => ye,
        // first..=year is never empty (first <= year); a year of nothing all the same
        None => close_one(bookings, &[], year, s, &Carry::default()).0,
    }
}

/// One year, given the years before it (`carry`) and the closings computed for them (`extra`).
fn close_one(
    bookings: &[Booking],
    extra: &[Booking],
    year: i64,
    s: &Settings,
    carry: &Carry,
) -> (YearEnd, Carry, Vec<Booking>) {
    let tag = format!("close:{year}:");
    let posted = bookings.iter().any(|b| b.source.starts_with(&tag));
    let (from, to) = year_bounds(year);
    let mut all: Vec<Booking> = bookings.iter().chain(extra).cloned().collect();
    let mut closing = Vec::new();
    if !posted && s.closing_costs_cents > 0 {
        let c = closing_booking(
            to,
            skr04::CLOSING_COSTS,
            skr04::CLOSING_COST_PROVISION,
            s.closing_costs_cents,
            format!("{tag}costs"),
            "Rückstellung Abschlusskosten",
        );
        all.push(c.clone());
        closing.push(c);
    }
    // the year's income statement accounts, before the income taxes
    let pl = income_accounts(&all, from, to);
    let before_tax = -sum_of(&pl, |a| !in_section(a, Section::IncomeTaxes));
    let prepaid_by = |account: &str| -> Cents {
        all.iter()
            .filter(|b| from <= b.day && b.day <= to && !b.source.starts_with(&tag))
            .flat_map(|b| b.lines())
            .filter(|l| l.account == account)
            .map(|l| l.debit - l.credit)
            .sum()
    };
    let mut t = Taxes {
        profit_before_tax_cents: before_tax,
        ..Taxes::default()
    };
    // corporate tax
    let used = loss_offset(before_tax, carry.loss, loss_share_permille(year, false));
    t.loss_used_cents = used;
    let income = before_tax - used;
    t.loss_carried_cents = if before_tax < 0 {
        carry.loss - before_tax
    } else {
        carry.loss - used
    };
    t.taxable_income_euros = (income.max(0)) / 100;
    t.corporate_tax_cents = corporate_tax(t.taxable_income_euros, year);
    t.solidarity_cents = solidarity(t.corporate_tax_cents);
    // trade tax
    let add_backs = (financing_parts(&pl) - TRADE_ADD_BACK_ALLOWANCE_CENTS).max(0) / 4;
    t.trade_add_backs_cents = add_backs;
    let trade_before = before_tax + add_backs;
    let trade_used = loss_offset(
        trade_before,
        carry.trade_loss,
        loss_share_permille(year, true),
    );
    t.trade_loss_carried_cents = if trade_before < 0 {
        carry.trade_loss - trade_before
    } else {
        carry.trade_loss - trade_used
    };
    t.trade_income_euros = ((trade_before - trade_used).max(0) / 100) / 100 * 100;
    t.trade_tax_base_cents = t.trade_income_euros * 100 * TRADE_TAX_RATE_PERMILLE / 1000;
    t.trade_tax_cents = t.trade_tax_base_cents * i64::from(s.hebesatz_percent) / 100;
    // what was paid ahead, what is still owed
    t.corporate_prepaid_cents = prepaid_by(skr04::CORP_TAX) + prepaid_by(skr04::SOLIDARITY);
    t.trade_prepaid_cents = prepaid_by(skr04::TRADE_TAX);
    let kst_due = (t.corporate_tax_cents - prepaid_by(skr04::CORP_TAX)).max(0);
    let soli_due = (t.solidarity_cents - prepaid_by(skr04::SOLIDARITY)).max(0);
    t.corporate_provision_cents = kst_due + soli_due;
    t.trade_provision_cents = (t.trade_tax_cents - t.trade_prepaid_cents).max(0);
    if !posted {
        let provisions = [
            (
                skr04::CORP_TAX,
                skr04::CORP_TAX_PROVISION,
                kst_due,
                "Körperschaftsteuer",
            ),
            (
                skr04::SOLIDARITY,
                skr04::CORP_TAX_PROVISION,
                soli_due,
                "Solidaritätszuschlag",
            ),
            (
                skr04::TRADE_TAX,
                skr04::TRADE_TAX_PROVISION,
                t.trade_provision_cents,
                "Gewerbesteuer",
            ),
        ];
        for (debit, credit, amount, what) in provisions {
            if amount > 0 {
                let c = closing_booking(
                    to,
                    debit,
                    credit,
                    amount,
                    format!("{tag}tax"),
                    &format!("Rückstellung {what} {year}"),
                );
                all.push(c.clone());
                closing.push(c);
            }
        }
    }
    // the result, and the reserve the UG must build from it
    let pl_all = income_accounts(&all, from, to);
    let net_income = -pl_all.values().sum::<Cents>();
    let bal_until = ledger::balances(&all, Day(i64::MIN), to);
    let booked_carried = -sum_of(&bal_until, |a| (2970..=2979).contains(&number(a)));
    let loss_before = (-(carry.results - carry.allocations)).max(0);
    let allocation = if s.ug {
        ((net_income - loss_before).max(0) + 2) / 4
    } else {
        0
    };
    let next = Carry {
        loss: t.loss_carried_cents.max(0),
        trade_loss: t.trade_loss_carried_cents.max(0),
        results: carry.results + net_income,
        allocations: carry.allocations + allocation,
    };
    let reserve = Reserve {
        loss_carried_before_cents: loss_before,
        allocation_cents: allocation,
        total_cents: next.allocations - sum_of(&bal_until, |a| (2930..=2939).contains(&number(a))),
    };
    let profit_carried = booked_carried + next.results - next.allocations;
    let balance_sheet = balance_sheet(&bal_until, reserve.total_cents, profit_carried);
    let income_statement = income_statement(&pl_all);
    let revenue = -sum_of(&pl_all, |a| in_section(a, Section::Revenue));
    let micro = Micro {
        total_assets_cents: balance_sheet.total_assets_cents,
        revenue_cents: revenue,
        micro: micro_company(balance_sheet.total_assets_cents, revenue, 0),
    };
    let findings = findings(&all, &bal_until, &balance_sheet);
    let ye = YearEnd {
        year,
        balance_sheet,
        income_statement,
        taxes: t,
        reserve,
        net_income_cents: net_income,
        posted,
        closing: if posted { Vec::new() } else { closing.clone() },
        micro,
        findings,
    };
    (ye, next, closing)
}

fn closing_booking(
    day: Day,
    debit: &str,
    credit: &str,
    amount: Cents,
    source: String,
    text: &str,
) -> Booking {
    Booking {
        day,
        doc: format!("Abschluss-{}", day.year()),
        text: text.to_string(),
        debit: debit.to_string(),
        credit: credit.to_string(),
        amount,
        tax: Tax::None,
        source,
    }
}

/// The year's balances of the income statement's accounts.
fn income_accounts(all: &[Booking], from: Day, to: Day) -> BTreeMap<String, Cents> {
    ledger::balances(all, from, to)
        .into_iter()
        .filter(|(a, _)| skr04::section(a).is_some_and(Section::income_statement))
        .collect()
}

fn pos(key: &str, label: &str, cents: Cents, accounts: Vec<(String, Cents)>) -> Position {
    Position {
        key: key.to_string(),
        label: label.to_string(),
        cents,
        accounts,
    }
}

/// The accounts `pick` selects with their balances, signed so that the item is positive
/// (`sign` -1 for the equity and liabilities' side).
fn picked(
    bal: &BTreeMap<String, Cents>,
    sign: Cents,
    pick: impl Fn(&str, Cents) -> bool,
) -> (Cents, Vec<(String, Cents)>) {
    let list: Vec<(String, Cents)> = bal
        .iter()
        .filter(|(a, v)| **v != 0 && pick(a, **v))
        .map(|(a, v)| (a.clone(), sign * v))
        .collect();
    (list.iter().map(|(_, v)| v).sum(), list)
}

fn balance_sheet(
    bal: &BTreeMap<String, Cents>,
    reserve: Cents,
    profit_carried: Cents,
) -> BalanceSheet {
    let vat: Cents = sum_of(bal, skr04::vat_account);
    let plain = |s: Section| move |a: &str, _v: Cents| in_section(a, s) && !skr04::vat_account(a);
    let cash_in_the_red = |a: &str, v: Cents| in_section(a, Section::Cash) && v < 0;
    // assets
    let (intangible, ai) = picked(bal, 1, plain(Section::IntangibleAssets));
    let (tangible, at) = picked(bal, 1, plain(Section::TangibleAssets));
    let (financial, af) = picked(bal, 1, plain(Section::FinancialAssets));
    let (inventory, bi) = picked(bal, 1, plain(Section::Inventory));
    let (mut receivables, mut br) = picked(bal, 1, |a, v| {
        (in_section(a, Section::TradeReceivables) || in_section(a, Section::OtherAssets))
            && !skr04::vat_account(a)
            && v != 0
    });
    if vat > 0 {
        receivables += vat;
        br.push(("VAT".to_string(), vat));
    }
    let (securities, bs) = picked(bal, 1, plain(Section::Securities));
    let (cash, bc) = picked(bal, 1, |a, v| in_section(a, Section::Cash) && v > 0);
    let (prepaid, cp) = picked(bal, 1, plain(Section::PrepaidExpenses));
    // equity
    let eq = |lo: u32, hi: u32| move |a: &str, _v: Cents| (lo..=hi).contains(&number(a));
    let (subscribed, es) = picked(bal, -1, eq(2900, 2919));
    let (capital_reserve, ec) = picked(bal, -1, eq(2920, 2929));
    let (other_reserves, eo) = picked(bal, -1, eq(2940, 2969));
    let (other_equity, ex) = picked(bal, -1, |a, _| {
        let n = number(a);
        (2000..=2899).contains(&n) || (2980..=2999).contains(&n)
    });
    let equity =
        subscribed + capital_reserve + reserve + other_reserves + other_equity + profit_carried;
    // provisions and liabilities
    let (provisions, pp) = picked(bal, -1, plain(Section::Provisions));
    let (mut liabilities, mut pl) = picked(bal, -1, |a, v| {
        (in_section(a, Section::Liabilities) && !skr04::vat_account(a)) || cash_in_the_red(a, v)
    });
    if vat < 0 {
        liabilities += -vat;
        pl.push(("VAT".to_string(), -vat));
    }
    let (deferred, pd) = picked(bal, -1, plain(Section::DeferredIncome));
    let deficit = (-equity).max(0);
    let assets = vec![
        pos(
            "A",
            "Anlagevermögen",
            intangible + tangible + financial,
            Vec::new(),
        ),
        pos("A.I", "Immaterielle Vermögensgegenstände", intangible, ai),
        pos("A.II", "Sachanlagen", tangible, at),
        pos("A.III", "Finanzanlagen", financial, af),
        pos(
            "B",
            "Umlaufvermögen",
            inventory + receivables + securities + cash,
            Vec::new(),
        ),
        pos("B.I", "Vorräte", inventory, bi),
        pos(
            "B.II",
            "Forderungen und sonstige Vermögensgegenstände",
            receivables,
            br,
        ),
        pos("B.III", "Wertpapiere", securities, bs),
        pos(
            "B.IV",
            "Kassenbestand, Bundesbankguthaben, Guthaben bei Kreditinstituten und Schecks",
            cash,
            bc,
        ),
        pos("C", "Rechnungsabgrenzungsposten", prepaid, cp),
        pos(
            "E",
            "Nicht durch Eigenkapital gedeckter Fehlbetrag",
            deficit,
            Vec::new(),
        ),
    ];
    let mut reserve_accounts = vec![("2930".to_string(), reserve)];
    reserve_accounts.extend(eo);
    let equity_liabilities = vec![
        pos("A", "Eigenkapital", equity.max(0), Vec::new()),
        pos("A.I", "Gezeichnetes Kapital", subscribed, es),
        pos("A.II", "Kapitalrücklage", capital_reserve + other_equity, {
            let mut v = ec;
            v.extend(ex);
            v
        }),
        pos(
            "A.III",
            "Gewinnrücklagen (gesetzliche Rücklage, § 5a (3) GmbHG)",
            reserve + other_reserves,
            reserve_accounts,
        ),
        pos(
            "A.IV",
            "Bilanzgewinn / Bilanzverlust",
            profit_carried,
            Vec::new(),
        ),
        pos("B", "Rückstellungen", provisions, pp),
        pos("C", "Verbindlichkeiten", liabilities, pl),
        pos("D", "Rechnungsabgrenzungsposten", deferred, pd),
    ];
    let total_assets = intangible
        + tangible
        + financial
        + inventory
        + receivables
        + securities
        + cash
        + prepaid
        + deficit;
    let total_el = equity.max(0) + provisions + liabilities + deferred;
    BalanceSheet {
        assets,
        equity_liabilities,
        total_assets_cents: total_assets,
        total_equity_liabilities_cents: total_el,
    }
}

/// § 275 (5) HGB: the eight lines of a micro company's income statement.
fn income_statement(pl: &BTreeMap<String, Cents>) -> IncomeStatement {
    let item = |key: &str, label: &str, sections: &[Section]| {
        let (cents, accounts) = picked(pl, -1, |a, _| {
            skr04::section(a).is_some_and(|s| sections.contains(&s))
        });
        pos(key, label, cents, accounts)
    };
    let lines = vec![
        item("1", "Umsatzerlöse", &[Section::Revenue]),
        item(
            "2",
            "sonstige Erträge",
            &[Section::OtherIncome, Section::FinancialIncome],
        ),
        item("3", "Materialaufwand", &[Section::Material]),
        item("4", "Personalaufwand", &[Section::Personnel]),
        item("5", "Abschreibungen", &[Section::Depreciation]),
        item(
            "6",
            "sonstige Aufwendungen",
            &[Section::OtherExpenses, Section::FinancialExpenses],
        ),
        item("7", "Steuern", &[Section::IncomeTaxes, Section::OtherTaxes]),
    ];
    let net: Cents = lines.iter().map(|p| p.cents).sum();
    let mut lines = lines;
    lines.push(pos(
        "8",
        "Jahresüberschuss / Jahresfehlbetrag",
        net,
        Vec::new(),
    ));
    IncomeStatement { lines }
}

/// The duties and the inconsistencies the year's figures show.
fn findings(all: &[Booking], bal: &BTreeMap<String, Cents>, bs: &BalanceSheet) -> Vec<String> {
    let mut out = ledger::check(all);
    let opening = sum_of(bal, |a| skr04::section(a) == Some(Section::Statistical));
    if opening != 0 {
        out.push(format!(
            "the opening balances (9000) do not net to zero: {opening} cents"
        ));
    }
    if bs.total_assets_cents != bs.total_equity_liabilities_cents {
        out.push(format!(
            "the balance sheet does not balance: {} against {} cents",
            bs.total_assets_cents, bs.total_equity_liabilities_cents
        ));
    }
    let subscribed = bs
        .equity_liabilities
        .iter()
        .find(|p| p.key == "A.I")
        .map_or(0, |p| p.cents);
    let equity_left = subscribed
        + bs.equity_liabilities
            .iter()
            .filter(|p| p.key == "A.II" || p.key == "A.III" || p.key == "A.IV")
            .map(|p| p.cents)
            .sum::<Cents>();
    if subscribed > 0 && equity_left * 2 < subscribed {
        out.push(
            "half the share capital is lost: the managing director must call a shareholders' \
             meeting at once (§ 49 (3) GmbHG)"
                .to_string(),
        );
    }
    if equity_left < 0 {
        out.push(
            "the equity is used up: check for over-indebtedness (§ 19 InsO) - a positive \
             going-concern forecast for the next 12 months, or a subordination (Rangrücktritt) \
             of the shareholder loans; the managing director's duty to file is § 15a InsO"
                .to_string(),
        );
    }
    out
}

#[cfg(test)]
#[path = "tests/yearend_tests.rs"]
mod tests;
