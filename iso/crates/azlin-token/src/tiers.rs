//! The price ladder (§10.1, §13.4). In phase 0 tiers only set `quota_bytes`; prices are shown.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy)]
pub struct Tier {
    pub id: &'static str,
    pub quota_bytes: i64,
    pub cents_month: i64,
    pub cents_year: i64,
}

pub const TIERS: [Tier; 6] = [
    Tier {
        id: "100GB",
        quota_bytes: 100_000_000_000,
        cents_month: 99,
        cents_year: 990,
    },
    Tier {
        id: "500GB",
        quota_bytes: 500_000_000_000,
        cents_month: 299,
        cents_year: 2990,
    },
    Tier {
        id: "1TB",
        quota_bytes: 1_000_000_000_000,
        cents_month: 499,
        cents_year: 4990,
    },
    Tier {
        id: "2TB",
        quota_bytes: 2_000_000_000_000,
        cents_month: 899,
        cents_year: 8990,
    },
    Tier {
        id: "6TB",
        quota_bytes: 6_000_000_000_000,
        cents_month: 1999,
        cents_year: 19_990,
    },
    Tier {
        id: "12TB",
        quota_bytes: 12_000_000_000_000,
        cents_month: 3499,
        cents_year: 34_990,
    },
];

pub fn find(id: &str) -> Option<Tier> {
    let id = id.trim().to_ascii_uppercase().replace(' ', "");
    TIERS.iter().copied().find(|t| t.id == id)
}

/// `GET /v1/tiers`: the ladder, the methods (`cash` only where the server takes cash by post,
/// CONTRACT cash v1), the retention add-ons, the legal texts.
pub fn ladder(cash: bool) -> Value {
    let mut methods = vec![
        "sepa",
        "bank_transfer",
        "prepaid",
        "voucher",
        "app_store",
        "card",
    ];
    if cash {
        methods.push(crate::cash::METHOD);
    }
    json!({
        "tiers": TIERS.iter().map(|t| json!({
            "id": t.id,
            "quota_bytes": t.quota_bytes,
            "price_cents_month": t.cents_month,
            "price_cents_year": t.cents_year,
            "currency": "EUR",
            "first_month_free": true,
            "prepay_months": [1, 3, 6, 12, 24],
        })).collect::<Vec<_>>(),
        "methods": methods,
        "retention_addons": [
            {"id": "90d", "days": 90, "cents_per_tb_month": 99},
            {"id": "1y", "days": 365, "cents_per_tb_month": 199}
        ],
        "legal": {
            "withdrawal_consent": "I agree that the service starts immediately and acknowledge that I lose my right of withdrawal once the service has begun (§ 356 (5) BGB).",
            "sepa_prenotification": "The amount will be debited from your account on the 1st of each month; the first debit follows the free month.",
            "small_amount_invoice": true
        }
    })
}

/// Price of `months` months of `tier` in cents: yearly price per 12 months, monthly otherwise.
pub fn price_cents(tier: &Tier, months: i64) -> i64 {
    let years = months / 12;
    let rest = months % 12;
    years * tier.cents_year + rest * tier.cents_month
}
