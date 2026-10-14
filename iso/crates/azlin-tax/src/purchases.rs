//! Purchase invoices (Eingangsrechnungen) and their VAT: what a supplier's invoice means for the
//! UStVA, and on which SKR 04 account its cost is booked.

use serde::{Deserialize, Serialize};

use crate::day::{Day, Month, Period};
use crate::money::Cents;
use crate::skr04;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Treatment {
    Domestic19,
    Domestic7,
    ReverseChargeEu,
    ReverseChargeForeign,
    EuGoods,
    Exempt,
    NoVat,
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

    #[must_use]
    pub fn as_str(self) -> &'static str {
        ""
    }

    #[must_use]
    pub fn parse(_s: &str) -> Option<Treatment> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Hosting,
    Software,
    Domain,
    Bank,
    PaymentFees,
    Insurance,
    Dues,
    Fees,
    Legal,
    Accounting,
    Office,
    Advertising,
    Repair,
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
        ""
    }

    #[must_use]
    pub fn parse(_s: &str) -> Option<Category> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invoice {
    pub id: String,
    pub supplier: String,
    pub number: String,
    pub day: Day,
    pub service_from: Option<Day>,
    pub service_to: Option<Day>,
    pub net: Cents,
    pub vat: Cents,
    pub treatment: Treatment,
    pub category: Category,
    pub asset_id: Option<String>,
    pub paid: Option<Day>,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseVat {
    pub kz46_euros: i64,
    pub kz47_cents: Cents,
    pub kz84_euros: i64,
    pub kz85_cents: Cents,
    pub kz89_euros: i64,
    pub kz89_tax_cents: Cents,
    pub kz61_cents: Cents,
    pub kz66_cents: Cents,
    pub kz67_cents: Cents,
    pub not_deductible_cents: Cents,
    pub invoices: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Supplier {
    pub name: &'static str,
    pub country: &'static str,
    pub treatment: Treatment,
    pub category: Category,
    pub note: &'static str,
}

#[must_use]
pub fn tax_month(inv: &Invoice) -> Month {
    inv.day.month()
}

#[must_use]
pub fn purchase_vat(_invoices: &[Invoice], _period: Period) -> PurchaseVat {
    PurchaseVat::default()
}

#[must_use]
pub fn check(_inv: &Invoice) -> Vec<String> {
    Vec::new()
}

#[must_use]
pub fn known_supplier(_name: &str) -> Option<Supplier> {
    None
}

#[must_use]
pub fn expense_account(_c: Category, _t: Treatment) -> &'static str {
    skr04::OTHER_EXPENSES
}

#[cfg(test)]
#[path = "tests/purchases_tests.rs"]
mod tests;
