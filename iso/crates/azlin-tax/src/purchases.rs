//! Purchase invoices (Eingangsrechnungen) and their VAT: which UStVA month an invoice belongs
//! to, which Kennzahlen it fills, and on which SKR 04 account its cost is booked.
//!
//! The VAT treatment depends on the supplier:
//! - a German supplier charges German VAT, which we deduct (Kz 66);
//! - a service of a business in another EU country is taxed by us under § 13b (1) UStG: we owe the
//!   VAT (Kz 46 / 47) and deduct it at once (Kz 67), so it costs nothing but must be declared
//!   (Rack Rental's rent, Apple's developer fee);
//! - a service of a business outside the EU is the same under § 13b (2) Nr. 1 UStG (Kz 84 / 85,
//!   Kz 67): Turso, Cloudflare, Backblaze;
//! - goods bought from a business in another EU country are an intra-EU acquisition (§ 1a UStG,
//!   Kz 89 with the form's tax, Kz 61): disks from a Dutch shop;
//! - bank fees, payment fees, insurance and public fees carry no VAT;
//! - VAT a foreign supplier charged by mistake cannot be deducted here at all.
//!
//! Every amount is in cents; the invoice's own VAT is taken as stated (it is what the invoice
//! entitles us to), and checked against its net.

use serde::{Deserialize, Serialize};

use crate::day::{Day, Month, Period};
use crate::money::{self, Cents};
use crate::skr04;

/// German VAT on services (§ 12 (1) UStG), per mille.
const RATE_19: u32 = 190;
/// The reduced rate (§ 12 (2) UStG), per mille.
const RATE_7: u32 = 70;
/// How far an invoice's stated VAT may be from its net times the rate: the rounding of a few
/// invoice lines.
const VAT_SLACK_CENTS: Cents = 2;

/// How VAT works on one supplier's invoices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Treatment {
    /// A German supplier with 19 % VAT on the invoice.
    Domestic19,
    /// A German supplier with 7 %.
    Domestic7,
    /// A service of a business in another EU country: § 13b (1) UStG.
    ReverseChargeEu,
    /// A service of a business outside Germany that § 13b (1) does not cover (outside the EU):
    /// § 13b (2) Nr. 1 UStG.
    ReverseChargeForeign,
    /// Goods from a business in another EU country: an intra-EU acquisition, § 1a UStG.
    EuGoods,
    /// No VAT by law: bank and payment fees (§ 4 Nr. 8), insurance (§ 4 Nr. 10), public fees.
    Exempt,
    /// No VAT on the invoice: a small business (§ 19 UStG) or a private seller.
    NoVat,
    /// A foreign supplier charged its own country's VAT: a cost, not deductible here.
    ForeignVat,
}

impl Treatment {
    pub const ALL: [Treatment; 8] = [
        Treatment::Domestic19,
        Treatment::Domestic7,
        Treatment::ReverseChargeEu,
        Treatment::ReverseChargeForeign,
        Treatment::EuGoods,
        Treatment::Exempt,
        Treatment::NoVat,
        Treatment::ForeignVat,
    ];

    /// The word the inventory, the settings and the documents use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Treatment::Domestic19 => "domestic-19",
            Treatment::Domestic7 => "domestic-7",
            Treatment::ReverseChargeEu => "reverse-charge-eu",
            Treatment::ReverseChargeForeign => "reverse-charge-foreign",
            Treatment::EuGoods => "eu-goods",
            Treatment::Exempt => "exempt",
            Treatment::NoVat => "none",
            Treatment::ForeignVat => "foreign-vat",
        }
    }

    /// The word, or an alias (`reverse-charge` is the EU case, as the inventory writes it).
    #[must_use]
    pub fn parse(s: &str) -> Option<Treatment> {
        let w = s.trim().to_ascii_lowercase().replace('_', "-");
        Some(match w.as_str() {
            "domestic-19" | "domestic" | "de-19" => Treatment::Domestic19,
            "domestic-7" | "de-7" => Treatment::Domestic7,
            "reverse-charge-eu" | "reverse-charge" | "13b-1" => Treatment::ReverseChargeEu,
            "reverse-charge-foreign" | "reverse-charge-non-eu" | "13b-2" => {
                Treatment::ReverseChargeForeign
            }
            "eu-goods" | "intra-eu-acquisition" => Treatment::EuGoods,
            "exempt" => Treatment::Exempt,
            "none" | "no-vat" => Treatment::NoVat,
            "foreign-vat" => Treatment::ForeignVat,
            _ => return None,
        })
    }

    /// Whether we owe the VAT ourselves (and deduct it in the same return).
    #[must_use]
    pub fn reverse_charged(self) -> bool {
        matches!(
            self,
            Treatment::ReverseChargeEu | Treatment::ReverseChargeForeign | Treatment::EuGoods
        )
    }
}

/// What a cost is for: it picks the account, and the cost model's bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    /// What the product runs on: rented servers, colocation, power, traffic, the off-site copy,
    /// the control database, the CDN.
    Hosting,
    /// Licences and subscriptions not part of the product: the Apple developer programme, a
    /// code-signing certificate, tools.
    Software,
    /// Domains.
    Domain,
    /// The bank's fees.
    Bank,
    /// The payment providers' fees.
    PaymentFees,
    Insurance,
    /// The IHK and similar memberships.
    Dues,
    /// Register, court and publication fees.
    Fees,
    /// The notary, lawyers.
    Legal,
    /// Bookkeeping and the annual statements.
    Accounting,
    Office,
    Advertising,
    /// A replacement part: a repair, not an asset.
    Repair,
    /// It bought an asset of the register (`asset_id`).
    Asset,
    Other,
}

impl Category {
    pub const ALL: [Category; 15] = [
        Category::Hosting,
        Category::Software,
        Category::Domain,
        Category::Bank,
        Category::PaymentFees,
        Category::Insurance,
        Category::Dues,
        Category::Fees,
        Category::Legal,
        Category::Accounting,
        Category::Office,
        Category::Advertising,
        Category::Repair,
        Category::Asset,
        Category::Other,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Hosting => "hosting",
            Category::Software => "software",
            Category::Domain => "domain",
            Category::Bank => "bank",
            Category::PaymentFees => "payment-fees",
            Category::Insurance => "insurance",
            Category::Dues => "dues",
            Category::Fees => "fees",
            Category::Legal => "legal",
            Category::Accounting => "accounting",
            Category::Office => "office",
            Category::Advertising => "advertising",
            Category::Repair => "repair",
            Category::Asset => "asset",
            Category::Other => "other",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Category> {
        let w = s.trim().to_ascii_lowercase().replace('_', "-");
        Category::ALL.into_iter().find(|c| c.as_str() == w)
    }
}

/// One supplier invoice, as the books keep it. It names a company and amounts, never a person:
/// a private seller is "private seller" with the platform's order number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invoice {
    /// Our record's id (`cost_invoices.id`), what the ledger links to.
    pub id: String,
    /// The supplier, as on the invoice.
    pub supplier: String,
    /// The supplier's invoice number: the export's Belegfeld and the GoBD voucher reference.
    pub number: String,
    /// The invoice's date.
    pub day: Day,
    /// The period the service was rendered in (a month's rent), if the invoice names one; a
    /// delivery's day for goods.
    pub service_from: Option<Day>,
    pub service_to: Option<Day>,
    /// The net amount; negative for a credit note.
    pub net: Cents,
    /// The VAT the invoice states (0 under the reverse charge).
    pub vat: Cents,
    pub treatment: Treatment,
    pub category: Category,
    /// The asset this invoice bought (`Category::Asset`).
    pub asset_id: Option<String>,
    /// The day it was paid; `None` while it is open (a payable).
    pub paid: Option<Day>,
    /// A line for the books (what was bought), never a person's name.
    pub note: String,
}

/// The purchase side of a UStVA period.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseVat {
    /// Kz 46: § 13b (1) services, net, whole euros.
    pub kz46_euros: i64,
    /// Kz 47: the 19 % we owe on them.
    pub kz47_cents: Cents,
    /// Kz 84: the other § 13b services (outside the EU), net, whole euros.
    pub kz84_euros: i64,
    /// Kz 85: the 19 % we owe on them.
    pub kz85_cents: Cents,
    /// Kz 89: intra-EU acquisitions at 19 %, net, whole euros.
    pub kz89_euros: i64,
    /// The tax the form computes on Kz 89.
    pub kz89_tax_cents: Cents,
    /// Kz 61: its input VAT.
    pub kz61_cents: Cents,
    /// Kz 66: the German invoices' input VAT.
    pub kz66_cents: Cents,
    /// Kz 67: the input VAT on the § 13b services.
    pub kz67_cents: Cents,
    /// Foreign VAT charged by mistake: a cost, not deducted.
    pub not_deductible_cents: Cents,
    /// The invoices that fell into the period.
    pub invoices: usize,
}

/// A supplier whose VAT treatment and category are known, as defaults for a new invoice. Every
/// one is to be checked against the supplier's actual invoice: who issues it decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Supplier {
    /// The invoicing entity's name.
    pub name: &'static str,
    /// Its country (ISO code).
    pub country: &'static str,
    pub treatment: Treatment,
    pub category: Category,
    /// Why, and what to check on the invoice.
    pub note: &'static str,
}

/// The suppliers the books know, by a word of their name.
const KNOWN: &[(&str, Supplier)] = &[
    (
        "rackrental",
        Supplier {
            name: "Rack Rental B.V.",
            country: "NL",
            treatment: Treatment::ReverseChargeEu,
            category: Category::Hosting,
            note: "the server's rent: the invoice must show our VAT ID and the reverse charge",
        },
    ),
    (
        "leaseweb",
        Supplier {
            name: "Leaseweb Netherlands B.V.",
            country: "NL",
            treatment: Treatment::ReverseChargeEu,
            category: Category::Hosting,
            note: "a rented server: the invoice must show our VAT ID and the reverse charge",
        },
    ),
    (
        "hetzner",
        Supplier {
            name: "Hetzner Online GmbH",
            country: "DE",
            treatment: Treatment::Domestic19,
            category: Category::Hosting,
            note: "the off-site copy's Storage Boxes, with German VAT",
        },
    ),
    (
        "turso",
        Supplier {
            name: "Turso (ChiselStrike Inc.)",
            country: "US",
            treatment: Treatment::ReverseChargeForeign,
            category: Category::Hosting,
            note: "the control database, billed from the US",
        },
    ),
    (
        "chiselstrike",
        Supplier {
            name: "Turso (ChiselStrike Inc.)",
            country: "US",
            treatment: Treatment::ReverseChargeForeign,
            category: Category::Hosting,
            note: "the control database, billed from the US",
        },
    ),
    (
        "cloudflare",
        Supplier {
            name: "Cloudflare, Inc.",
            country: "US",
            treatment: Treatment::ReverseChargeForeign,
            category: Category::Hosting,
            note: "check the invoice's issuer: an EU entity makes it reverse-charge-eu",
        },
    ),
    (
        "backblaze",
        Supplier {
            name: "Backblaze, Inc.",
            country: "US",
            treatment: Treatment::ReverseChargeForeign,
            category: Category::Hosting,
            note: "S3 storage, billed from the US",
        },
    ),
    (
        "stripe",
        Supplier {
            name: "Stripe Payments Europe, Ltd.",
            country: "IE",
            treatment: Treatment::Exempt,
            category: Category::PaymentFees,
            note:
                "payment processing is an exempt financial service; check the invoice shows no VAT",
        },
    ),
    (
        "gocardless",
        Supplier {
            name: "GoCardless",
            country: "FR",
            treatment: Treatment::Exempt,
            category: Category::PaymentFees,
            note: "direct debit processing is an exempt financial service; check the invoice",
        },
    ),
    (
        "apple",
        Supplier {
            name: "Apple Distribution International Ltd.",
            country: "IE",
            treatment: Treatment::ReverseChargeEu,
            category: Category::Software,
            note: "the developer programme, a service from Ireland",
        },
    ),
    (
        "notar",
        Supplier {
            name: "Notary",
            country: "DE",
            treatment: Treatment::Domestic19,
            category: Category::Legal,
            note: "the founding deed and the register application",
        },
    ),
    (
        "amtsgericht",
        Supplier {
            name: "Amtsgericht (Handelsregister)",
            country: "DE",
            treatment: Treatment::Exempt,
            category: Category::Fees,
            note: "a court fee: no VAT",
        },
    ),
    (
        "bundesanzeiger",
        Supplier {
            name: "Bundesanzeiger Verlag GmbH",
            country: "DE",
            treatment: Treatment::Domestic19,
            category: Category::Fees,
            note: "the deposit of the annual statements, with German VAT",
        },
    ),
    (
        "transparenzregister",
        Supplier {
            name: "Transparenzregister",
            country: "DE",
            treatment: Treatment::Exempt,
            category: Category::Fees,
            note: "a public fee: no VAT",
        },
    ),
    (
        "ihk",
        Supplier {
            name: "Industrie- und Handelskammer",
            country: "DE",
            treatment: Treatment::Exempt,
            category: Category::Dues,
            note: "the chamber's contribution: no VAT",
        },
    ),
];

/// The known supplier whose word `name` contains, if any.
#[must_use]
pub fn known_supplier(name: &str) -> Option<Supplier> {
    let n = name.to_ascii_lowercase();
    KNOWN
        .iter()
        .find(|(word, _)| n.contains(word))
        .map(|(_, s)| s.clone())
}

/// The month whose UStVA `inv` belongs to.
///
/// - § 13b (1): the month the service was rendered (§ 13b (1) UStG), or the payment's if paid
///   before (§ 13b (4) Satz 2 UStG);
/// - § 13b (2): the invoice's month, at the latest the month after the service (§ 13b (2) UStG),
///   or the payment's if paid before;
/// - goods from the EU: the invoice's month, at the latest the month after the delivery (§ 13 (1)
///   Nr. 6 UStG);
/// - German VAT: once the invoice is there and the service rendered, or paid in advance (§ 15 (1)
///   Satz 1 Nr. 1 UStG);
/// - the rest: the invoice's month (it fills no Kennzahl).
#[must_use]
pub fn tax_month(inv: &Invoice) -> Month {
    let rendered = inv.service_to.or(inv.service_from).unwrap_or(inv.day);
    let paid_first = inv.paid.filter(|p| *p < rendered);
    match inv.treatment {
        Treatment::ReverseChargeEu => paid_first.unwrap_or(rendered).month(),
        Treatment::ReverseChargeForeign => {
            let by_invoice = inv.day.month().min(rendered.month().next());
            paid_first.map_or(by_invoice, |p| p.month().min(by_invoice))
        }
        Treatment::EuGoods => {
            let delivered = inv.service_from.unwrap_or(inv.day);
            inv.day.month().min(delivered.month().next())
        }
        Treatment::Domestic19 | Treatment::Domestic7 => {
            inv.day.max(paid_first.unwrap_or(rendered)).month()
        }
        Treatment::Exempt | Treatment::NoVat | Treatment::ForeignVat => inv.day.month(),
    }
}

/// `net` at `permille`, rounded to the cent.
fn tax_on(net: Cents, permille: u32) -> Cents {
    money::div_round(i128::from(net) * i128::from(permille), 1000) as Cents
}

/// The purchase side of `period`'s UStVA from `invoices`. The taxes are computed on each
/// Kennzahl's summed net (the form's Kz 89 tax on its whole euros, as the form does).
#[must_use]
pub fn purchase_vat(invoices: &[Invoice], period: Period) -> PurchaseVat {
    let mut v = PurchaseVat::default();
    let (mut eu_services, mut foreign_services, mut eu_goods) = (0, 0, 0);
    for inv in invoices
        .iter()
        .filter(|i| period.contains(tax_month(i).first_day()))
    {
        v.invoices += 1;
        match inv.treatment {
            Treatment::ReverseChargeEu => eu_services += inv.net,
            Treatment::ReverseChargeForeign => foreign_services += inv.net,
            Treatment::EuGoods => eu_goods += inv.net,
            Treatment::Domestic19 | Treatment::Domestic7 => v.kz66_cents += inv.vat,
            Treatment::ForeignVat => v.not_deductible_cents += inv.vat,
            Treatment::Exempt | Treatment::NoVat => {}
        }
    }
    v.kz46_euros = money::whole_euros(eu_services);
    v.kz47_cents = tax_on(eu_services, RATE_19);
    v.kz84_euros = money::whole_euros(foreign_services);
    v.kz85_cents = tax_on(foreign_services, RATE_19);
    v.kz89_euros = money::whole_euros(eu_goods);
    v.kz89_tax_cents = tax_on(v.kz89_euros * 100, RATE_19);
    v.kz61_cents = v.kz89_tax_cents;
    v.kz67_cents = v.kz47_cents + v.kz85_cents;
    v
}

/// What is wrong or doubtful about an invoice's record, in words.
#[must_use]
pub fn check(inv: &Invoice) -> Vec<String> {
    let mut out = Vec::new();
    if inv.number.trim().is_empty() {
        out.push("no invoice number: every booking needs its voucher (GoBD)".to_string());
    }
    if inv.supplier.trim().is_empty() {
        out.push("no supplier".to_string());
    }
    if inv.net == 0 && inv.vat == 0 {
        out.push("an invoice of nothing".to_string());
    }
    let stated = |rate: u32| (inv.vat - tax_on(inv.net, rate)).abs() > VAT_SLACK_CENTS;
    match inv.treatment {
        Treatment::Domestic19 if stated(RATE_19) => out.push(format!(
            "the VAT of EUR {} is not 19 % of the net EUR {}: check the invoice (another rate, or \
             a supplier without VAT)",
            money::euros(inv.vat),
            money::euros(inv.net)
        )),
        Treatment::Domestic7 if stated(RATE_7) => out.push(format!(
            "the VAT of EUR {} is not 7 % of the net EUR {}",
            money::euros(inv.vat),
            money::euros(inv.net)
        )),
        t if t.reverse_charged() && inv.vat != 0 => out.push(
            "a reverse-charge invoice shows no VAT; if the supplier charged its own VAT, record \
             it as foreign-vat and ask for a corrected invoice with our VAT ID"
                .to_string(),
        ),
        Treatment::ForeignVat if inv.vat != 0 => out.push(format!(
            "foreign VAT of EUR {} is not deductible in the UStVA: ask the supplier for a \
             reverse-charge invoice with our VAT ID, or reclaim it through the EU refund procedure \
             (BZSt portal) by 30 September of the next year",
            money::euros(inv.vat)
        )),
        Treatment::Exempt | Treatment::NoVat if inv.vat != 0 => {
            out.push("the invoice shows VAT, but its treatment says there is none".to_string());
        }
        _ => {}
    }
    if inv.category == Category::Asset && inv.asset_id.is_none() {
        out.push("an asset purchase names no asset of the register".to_string());
    }
    out
}

/// The SKR 04 account a cost of `c` under `t` is booked on. Infrastructure under the reverse
/// charge goes on DATEV's automatic § 13b accounts, which carry the VAT themselves; German
/// infrastructure on the automatic 19 % one.
#[must_use]
pub fn expense_account(c: Category, t: Treatment) -> &'static str {
    match c {
        Category::Hosting => match t {
            Treatment::ReverseChargeEu => skr04::SERVICES_EU_13B,
            Treatment::ReverseChargeForeign => skr04::SERVICES_FOREIGN_13B,
            Treatment::Domestic19 => skr04::SERVICES_19,
            _ => skr04::SERVICES,
        },
        Category::Software => skr04::LICENCES,
        Category::Domain => skr04::INTERNET,
        Category::Bank | Category::PaymentFees => skr04::BANK_FEES,
        Category::Insurance => skr04::INSURANCE,
        Category::Dues => skr04::DUES,
        Category::Fees => skr04::LEVIES,
        Category::Legal => skr04::LEGAL,
        Category::Accounting => skr04::BOOKKEEPING,
        Category::Office => skr04::OFFICE,
        Category::Advertising => skr04::ADVERTISING,
        Category::Repair => skr04::REPAIRS,
        Category::Asset => skr04::EQUIPMENT,
        Category::Other => skr04::OTHER_EXPENSES,
    }
}

#[cfg(test)]
#[path = "tests/purchases_tests.rs"]
mod tests;
