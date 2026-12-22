//! The double-entry books in SKR 04: every business event as a booking (debit account, credit
//! account, amount, VAT), and the balances and the trial balance they add up to.
//!
//! The bookings are derived, never typed twice: the sales from the sales journal, the purchases
//! from the purchase invoices of the books journal, the write-offs and disposals from the asset
//! register, the tax payments from the recorded filings; only what has no other source (the
//! capital paid in, a payout reaching the bank, a tax prepayment) is a manual booking. Because
//! every source is append-only and hash-chained, the books are too (GoBD).
//!
//! A booking is in DATEV's shape: one amount between two accounts, with the VAT said by its tax
//! (or by an automatic account). [`Booking::lines`] spells it out into the debit and credit lines
//! the balances need. A negative amount books the mirror (a reversal swaps the sides).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::assets::{self, Asset, Method, Register};
use crate::country::Country;
use crate::datev::{self, DatevSettings};
use crate::day::Day;
use crate::journal::{Entry, Scheme};
use crate::money::{self, Cents};
use crate::purchases::{self, Category, Invoice, Treatment};
use crate::skr04;

/// The rate of the reverse charge and the intra-EU acquisitions the books handle (§ 12 (1) UStG).
const RATE_19: u32 = 190;

/// The VAT of a booking.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tax {
    /// None, or what an automatic account says by itself is spelled out by another variant.
    #[default]
    None,
    /// A German purchase: the amount is gross, `vat` of it is input VAT.
    InputVat { rate_permille: u32, vat: Cents },
    /// A German sale: the amount is gross, `vat` of it is owed.
    OutputVat { rate_permille: u32, vat: Cents },
    /// A sale taxed in another member state through the OSS: gross, `vat` owed to the BZSt.
    Oss {
        country: Country,
        rate_permille: u32,
        vat: Cents,
    },
    /// A sale to a business in another member state: no German VAT, the buyer's VAT ID for the
    /// export and the ZM.
    EuBusiness { vat_id: String },
    /// A § 13b purchase: the amount is net; 19 % of it is owed and deducted. `foreign`: § 13b (2)
    /// (a business outside the EU), else § 13b (1).
    ReverseCharge { foreign: bool },
    /// Goods from a business in another member state: net; 19 % owed and deducted (§ 1a UStG).
    EuAcquisition,
    /// A sale in a jurisdiction outside the EU where we are registered: gross, `vat` of it owed
    /// there.
    Foreign {
        country: Country,
        rate_permille: u32,
        vat: Cents,
    },
}

/// One booking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Booking {
    /// The voucher's day (Belegdatum): it decides the period.
    pub day: Day,
    /// The voucher (Belegfeld 1): the invoice number, the checkout, `AfA-2026-s1`.
    pub doc: String,
    /// The booking text.
    pub text: String,
    /// The account debited (Konto).
    pub debit: String,
    /// The account credited (Gegenkonto).
    pub credit: String,
    /// Gross for a German VAT or the OSS, net for the reverse charge; negative books the mirror.
    pub amount: Cents,
    #[serde(default)]
    pub tax: Tax,
    /// Where it comes from (`sale:12`, `invoice:5`, `afa:2026:s1`, `manual:3`): the export's
    /// traceability back to the journals.
    #[serde(default)]
    pub source: String,
}

/// One side of a booking on one account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub account: String,
    pub debit: Cents,
    pub credit: Cents,
}

fn dr(account: &str, amount: Cents) -> Line {
    Line {
        account: account.to_string(),
        debit: amount,
        credit: 0,
    }
}

fn cr(account: &str, amount: Cents) -> Line {
    Line {
        account: account.to_string(),
        debit: 0,
        credit: amount,
    }
}

/// 19 % of a net amount, rounded to the cent.
fn tax_19(net: Cents) -> Cents {
    money::div_round(i128::from(net) * i128::from(RATE_19), 1000) as Cents
}

fn input_vat_account(rate_permille: u32) -> &'static str {
    if rate_permille == 70 {
        skr04::INPUT_VAT_7
    } else {
        skr04::INPUT_VAT_19
    }
}

fn output_vat_account(rate_permille: u32) -> &'static str {
    if rate_permille == 70 {
        skr04::OUTPUT_VAT_7
    } else {
        skr04::OUTPUT_VAT_19
    }
}

impl Booking {
    /// The booking's debit and credit lines; they always balance.
    #[must_use]
    pub fn lines(&self) -> Vec<Line> {
        let a = self.amount.abs();
        let (debit, credit) = (self.debit.as_str(), self.credit.as_str());
        let mut lines = match &self.tax {
            Tax::None | Tax::EuBusiness { .. } => vec![dr(debit, a), cr(credit, a)],
            Tax::InputVat { rate_permille, vat } => {
                let v = vat.abs();
                vec![
                    dr(debit, a - v),
                    dr(input_vat_account(*rate_permille), v),
                    cr(credit, a),
                ]
            }
            Tax::OutputVat { rate_permille, vat } => {
                let v = vat.abs();
                vec![
                    dr(debit, a),
                    cr(credit, a - v),
                    cr(output_vat_account(*rate_permille), v),
                ]
            }
            Tax::Oss { vat, .. } => {
                let v = vat.abs();
                vec![
                    dr(debit, a),
                    cr(credit, a - v),
                    cr(skr04::OUTPUT_VAT_OSS, v),
                ]
            }
            Tax::Foreign { vat, .. } => {
                let v = vat.abs();
                vec![dr(debit, a), cr(credit, a - v), cr(skr04::FOREIGN_VAT, v)]
            }
            Tax::ReverseCharge { .. } => {
                let t = tax_19(a);
                vec![
                    dr(debit, a),
                    cr(credit, a),
                    dr(skr04::INPUT_VAT_13B, t),
                    cr(skr04::OUTPUT_VAT_13B, t),
                ]
            }
            Tax::EuAcquisition => {
                let t = tax_19(a);
                vec![
                    dr(debit, a),
                    cr(credit, a),
                    dr(skr04::INPUT_VAT_EU_GOODS, t),
                    cr(skr04::OUTPUT_VAT_EU_GOODS, t),
                ]
            }
        };
        if self.amount < 0 {
            for l in &mut lines {
                std::mem::swap(&mut l.debit, &mut l.credit);
            }
        }
        lines
    }
}

// ---- where the bookings come from ----

/// The sales journal's entries as bookings: the gross on the provider's clearing account
/// against the revenue account of the entry's scheme (the accounts of `s`, SKR 04 by default).
#[must_use]
pub fn sales(entries: &[Entry], s: &DatevSettings) -> Vec<Booking> {
    entries.iter().map(|e| sale(e, s)).collect()
}

/// One sale (or reversal) as a booking.
#[must_use]
pub fn sale(e: &Entry, s: &DatevSettings) -> Booking {
    let (credit, tax) = match e.scheme {
        Scheme::Domestic => (
            s.revenue_domestic.clone(),
            Tax::OutputVat {
                rate_permille: e.rate_permille,
                vat: e.vat,
            },
        ),
        Scheme::Oss => (
            s.revenue_oss.clone(),
            Tax::Oss {
                country: e.country,
                rate_permille: e.rate_permille,
                vat: e.vat,
            },
        ),
        Scheme::NonEu => (s.revenue_non_eu.clone(), Tax::None),
        Scheme::Registered => (
            s.revenue_non_eu.clone(),
            Tax::Foreign {
                country: e.country,
                rate_permille: e.rate_permille,
                vat: e.vat,
            },
        ),
        Scheme::ReverseCharge => (
            s.revenue_reverse_charge.clone(),
            Tax::EuBusiness {
                vat_id: e.vat_id.clone().unwrap_or_default(),
            },
        ),
    };
    Booking {
        day: e.day,
        doc: datev::beleg1(&e.checkout_id),
        text: datev::booking_text(e),
        debit: datev::clearing_account(e, s),
        credit,
        amount: e.gross,
        tax,
        source: format!("sale:{}", e.seq),
    }
}

/// The account an invoice's cost goes on: its asset's for a purchase of the register, else its
/// category's.
fn debit_account(inv: &Invoice, all: &[Asset]) -> &'static str {
    if inv.category != Category::Asset {
        return purchases::expense_account(inv.category, inv.treatment);
    }
    let asset = inv
        .asset_id
        .as_deref()
        .and_then(|id| all.iter().find(|a| a.id == id));
    let Some(a) = asset else {
        return skr04::EQUIPMENT;
    };
    match assets::plan(a, all).method {
        Method::Immediate => skr04::GWG,
        Method::Pool => skr04::POOL,
        Method::Expense => skr04::REPAIRS,
        Method::Rented => purchases::expense_account(Category::Hosting, inv.treatment),
        Method::OneYear | Method::StraightLine => skr04::EQUIPMENT,
    }
}

/// What an invoice takes from the bank in the end: its net and whatever VAT the supplier
/// charged (none under the reverse charge).
fn payable(inv: &Invoice) -> Cents {
    if inv.treatment.reverse_charged() {
        inv.net
    } else {
        inv.net + inv.vat
    }
}

/// The purchase invoices as bookings. An invoice paid on its day (or before) books against the
/// bank; otherwise against the payables, and its payment later moves them to the bank. Foreign
/// VAT charged by mistake is a cost of its own (nicht abziehbare Vorsteuer).
#[must_use]
pub fn purchases(invoices: &[Invoice], all: &[Asset]) -> Vec<Booking> {
    let mut out = Vec::new();
    for inv in invoices {
        let paid_now = inv.paid.is_some_and(|p| p <= inv.day);
        let credit = if paid_now {
            skr04::BANK
        } else {
            skr04::PAYABLES
        };
        let (amount, tax) = match inv.treatment {
            Treatment::Domestic19 => (
                inv.net + inv.vat,
                Tax::InputVat {
                    rate_permille: 190,
                    vat: inv.vat,
                },
            ),
            Treatment::Domestic7 => (
                inv.net + inv.vat,
                Tax::InputVat {
                    rate_permille: 70,
                    vat: inv.vat,
                },
            ),
            Treatment::ReverseChargeEu => (inv.net, Tax::ReverseCharge { foreign: false }),
            Treatment::ReverseChargeForeign => (inv.net, Tax::ReverseCharge { foreign: true }),
            Treatment::EuGoods => (inv.net, Tax::EuAcquisition),
            Treatment::Exempt | Treatment::NoVat => (inv.net + inv.vat, Tax::None),
            Treatment::ForeignVat => (inv.net, Tax::None),
        };
        let text = format!("{} {}", inv.supplier, inv.note).trim().to_string();
        let source = format!("invoice:{}", inv.id);
        out.push(Booking {
            day: inv.day,
            doc: inv.number.clone(),
            text: text.clone(),
            debit: debit_account(inv, all).to_string(),
            credit: credit.to_string(),
            amount,
            tax,
            source: source.clone(),
        });
        if inv.treatment == Treatment::ForeignVat && inv.vat != 0 {
            out.push(Booking {
                day: inv.day,
                doc: inv.number.clone(),
                text: format!("{text}, foreign VAT not deductible"),
                debit: skr04::NON_DEDUCTIBLE_VAT.to_string(),
                credit: credit.to_string(),
                amount: inv.vat,
                tax: Tax::None,
                source,
            });
        }
        if let Some(p) = inv.paid.filter(|p| *p > inv.day) {
            out.push(Booking {
                day: p,
                doc: inv.number.clone(),
                text: format!("Zahlung {}", inv.supplier),
                debit: skr04::PAYABLES.to_string(),
                credit: skr04::BANK.to_string(),
                amount: payable(inv),
                tax: Tax::None,
                source: format!("payment:{}", inv.id),
            });
        }
    }
    out
}

/// The year's write-offs and disposals from the register: each write-off on the year's last day
/// (or the day the asset left), the book value that left against the disposal accounts, and the
/// proceeds with 19 % VAT (the sale of a used server is a taxable supply) to the bank.
#[must_use]
pub fn depreciation(r: &Register) -> Vec<Booking> {
    let year_end = Day::from_ymd(r.year, 12, 31);
    let mut out = Vec::new();
    for l in &r.lines {
        let left = l.disposed.filter(|d| d.year() == r.year);
        let day = left.unwrap_or(year_end);
        if l.depreciation != 0 {
            out.push(Booking {
                day,
                doc: format!("AfA-{}-{}", r.year, l.id),
                text: format!("AfA {} {}", r.year, l.label),
                debit: l.depreciation_account.to_string(),
                credit: l.asset_account.to_string(),
                amount: l.depreciation,
                tax: Tax::None,
                source: format!("afa:{}:{}", r.year, l.id),
            });
        }
        let Some(left) = left else {
            continue;
        };
        let gain = l.proceeds >= l.disposal;
        if l.disposal != 0 {
            out.push(Booking {
                day: left,
                doc: format!("Abgang-{}", l.id),
                text: format!("Anlagenabgang {} (Restbuchwert)", l.label),
                debit: if gain {
                    skr04::ASSET_OUT_GAIN
                } else {
                    skr04::ASSET_OUT_LOSS
                }
                .to_string(),
                credit: l.asset_account.to_string(),
                amount: l.disposal,
                tax: Tax::None,
                source: format!("disposal:{}", l.id),
            });
        }
        if l.proceeds != 0 {
            let vat = tax_19(l.proceeds);
            out.push(Booking {
                day: left,
                doc: format!("Abgang-{}", l.id),
                text: format!("Verkauf {}", l.label),
                debit: skr04::BANK.to_string(),
                credit: if gain {
                    skr04::ASSET_SALE_GAIN
                } else {
                    skr04::ASSET_SALE_LOSS
                }
                .to_string(),
                amount: l.proceeds + vat,
                tax: Tax::OutputVat {
                    rate_permille: RATE_19,
                    vat,
                },
                source: format!("disposal:{}", l.id),
            });
        }
    }
    out
}

/// A tax paid to (or refunded by) the tax office or the BZSt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxPayment {
    pub day: Day,
    pub what: TaxPaid,
    /// What left the bank; negative for a refund.
    pub amount: Cents,
    /// The return it settles (`ustva 2026-10`, `oss 2026-Q4`).
    pub reference: String,
}

/// Which tax a payment settles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxPaid {
    /// A UStVA: against the prepayments account.
    Ustva,
    /// An OSS return: against the OSS VAT owed.
    Oss,
    /// The corporate tax (with the solidarity surcharge) of a closed year: its provision.
    CorporateTax,
    /// The trade tax of a closed year: its provision.
    TradeTax,
}

/// The tax payments as bookings against the bank.
#[must_use]
pub fn tax_payments(payments: &[TaxPayment]) -> Vec<Booking> {
    payments
        .iter()
        .map(|p| {
            let debit = match p.what {
                TaxPaid::Ustva => skr04::VAT_PREPAYMENTS,
                TaxPaid::Oss => skr04::OUTPUT_VAT_OSS,
                TaxPaid::CorporateTax => skr04::CORP_TAX_PROVISION,
                TaxPaid::TradeTax => skr04::TRADE_TAX_PROVISION,
            };
            Booking {
                day: p.day,
                doc: p.reference.clone(),
                text: format!("Zahlung {}", p.reference),
                debit: debit.to_string(),
                credit: skr04::BANK.to_string(),
                amount: p.amount,
                tax: Tax::None,
                source: format!("tax:{}", p.reference),
            }
        })
        .collect()
}

// ---- what the bookings add up to ----

/// Each account's balance (debits minus credits) over the bookings dated `from` to `to`.
#[must_use]
pub fn balances(bookings: &[Booking], from: Day, to: Day) -> BTreeMap<String, Cents> {
    let mut out: BTreeMap<String, Cents> = BTreeMap::new();
    for b in bookings.iter().filter(|b| from <= b.day && b.day <= to) {
        for l in b.lines() {
            *out.entry(l.account).or_default() += l.debit - l.credit;
        }
    }
    out
}

/// One account of the trial balance (Summen- und Saldenliste).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrialLine {
    pub account: String,
    pub name: String,
    pub debit: Cents,
    pub credit: Cents,
    /// Debit minus credit.
    pub balance: Cents,
}

/// The trial balance of the bookings dated `from` to `to`, by account number.
#[must_use]
pub fn trial_balance(bookings: &[Booking], from: Day, to: Day) -> Vec<TrialLine> {
    let mut sums: BTreeMap<String, (Cents, Cents)> = BTreeMap::new();
    for b in bookings.iter().filter(|b| from <= b.day && b.day <= to) {
        for l in b.lines() {
            let s = sums.entry(l.account).or_default();
            s.0 += l.debit;
            s.1 += l.credit;
        }
    }
    sums.into_iter()
        .map(|(account, (debit, credit))| TrialLine {
            name: skr04::name(&account),
            account,
            debit,
            credit,
            balance: debit - credit,
        })
        .collect()
}

/// What is wrong with bookings, in words: an account outside SKR 04's ranges, a booking of
/// nothing or without its voucher, VAT larger than the amount it is in.
#[must_use]
pub fn check(bookings: &[Booking]) -> Vec<String> {
    let mut out = Vec::new();
    for b in bookings {
        let who = format!("{} {} ({})", b.day, b.doc, b.source);
        for account in [&b.debit, &b.credit] {
            if skr04::section(account).is_none() {
                out.push(format!("{who}: {account:?} is no SKR 04 account"));
            }
        }
        if b.amount == 0 {
            out.push(format!("{who}: a booking of nothing"));
        }
        if b.doc.trim().is_empty() {
            out.push(format!("{who}: no voucher (Belegfeld)"));
        }
        let vat = match &b.tax {
            Tax::InputVat { vat, .. }
            | Tax::OutputVat { vat, .. }
            | Tax::Oss { vat, .. }
            | Tax::Foreign { vat, .. } => vat.abs(),
            _ => 0,
        };
        if vat > b.amount.abs() {
            out.push(format!("{who}: its VAT is larger than its amount"));
        }
    }
    out
}

#[cfg(test)]
#[path = "tests/ledger_tests.rs"]
mod tests;
