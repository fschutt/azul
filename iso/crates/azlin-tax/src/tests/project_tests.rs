use super::*;

fn one_tb() -> TierPlan {
    TierPlan {
        id: "1TB".into(),
        month_cents: 499,
        year_cents: 4990,
        quota_tb: 1.0,
        share: 1.0,
    }
}

/// 100 monthly 1 TB subscribers, nobody joining or leaving, at German VAT, half full.
fn steady() -> Assumptions {
    Assumptions {
        months: 3,
        start_subscribers: 100.0,
        new_per_month: 0.0,
        growth: 0.0,
        churn: 0.0,
        yearly_share: 0.0,
        vat_permille: 190,
        fill: 0.5,
        tiers: vec![one_tb()],
        route_monthly: Route::StripeCard,
        route_yearly: Route::GocardlessSepa,
    }
}

fn costs() -> Costs {
    Costs {
        fixed_monthly_cents: 1000,
        per_tb_month_cents: 100,
        compliance_yearly_cents: 1200,
    }
}

#[test]
fn a_steady_month_computed_by_hand() {
    let p = project(&steady(), &costs());
    assert_eq!(p.rows.len(), 3);
    let m = &p.rows[0];
    assert_eq!(m.month, 1);
    assert!((m.payments - 100.0).abs() < 1e-9);
    assert_eq!(m.gross_cents, 49_900);
    // 49900 x 190 / 1190 = 7967.2
    assert_eq!(m.vat_cents, 7967);
    // 100 x (1.5 % of 4.99 + 0.25) = 100 x 0.32
    assert_eq!(m.fees_cents, 3200);
    assert_eq!(m.revenue_cents, 49_900 - 7967 - 3200);
    // 10.00 fixed + 50 TB x 1.00 + 12.00 / 12
    assert!((m.stored_tb - 50.0).abs() < 1e-9);
    assert_eq!(m.costs_cents, 1000 + 5000 + 100);
    assert_eq!(m.margin_cents, 38_733 - 6100);
    assert_eq!(p.gross_cents, 3 * 49_900);
    assert_eq!(p.margin_cents, 3 * 32_633);
    assert_eq!(p.first_positive_month, Some(1));
}

#[test]
fn a_merchant_of_record_costs_its_fees_and_saves_our_compliance() {
    let p = project(&steady(), &costs());
    let paddle = p
        .mor
        .iter()
        .find(|r| r.route == Route::Paddle)
        .expect("Paddle is compared");
    // 100 x 0.75 a month
    assert_eq!(paddle.fees_cents, 3 * 7500);
    // 49900 - 7967 - 7500 - (6100 - 100) = 28433 a month
    assert_eq!(paddle.margin_cents, 3 * 28_433);
    assert_eq!(paddle.ours_minus_mor_cents, 3 * (32_633 - 28_433));
    assert_eq!(p.mor.len(), Route::MOR.len());
}

#[test]
fn new_subscribers_pay_after_their_free_month_and_yearly_ones_once_a_year() {
    let a = Assumptions {
        months: 14,
        start_subscribers: 0.0,
        new_per_month: 10.0,
        yearly_share: 0.5,
        ..steady()
    };
    let p = project(&a, &Costs::default());
    // month 1: ten join (five monthly, five yearly), nobody pays yet
    assert_eq!(p.rows[0].gross_cents, 0);
    assert!((p.rows[0].subscribers - 10.0).abs() < 1e-9);
    // month 2: the five monthly ones pay a month, the five yearly ones a year
    assert_eq!(p.rows[1].gross_cents, 5 * 499 + 5 * 4990);
    // month 13: 60 monthly payments, and the yearly cohort of month 12
    assert_eq!(p.rows[12].gross_cents, 60 * 499 + 5 * 4990);
    assert!((p.rows[12].subscribers - 130.0).abs() < 1e-9);
    // month 14: the cohort of month 1 renews
    assert_eq!(p.rows[13].gross_cents, 65 * 499 + 10 * 4990);
}

#[test]
fn churn_takes_its_share_before_each_payment_and_growth_compounds() {
    let a = Assumptions {
        months: 2,
        churn: 0.1,
        ..steady()
    };
    let p = project(&a, &Costs::default());
    assert!((p.rows[0].payments - 90.0).abs() < 1e-9);
    assert!((p.rows[1].payments - 81.0).abs() < 1e-9);
    let g = Assumptions {
        months: 3,
        start_subscribers: 0.0,
        new_per_month: 100.0,
        growth: 0.1,
        ..steady()
    };
    let p = project(&g, &Costs::default());
    // joined: 100, 110, 121; paying in month 3: the first two months' 210
    assert!((p.rows[2].payments - 210.0).abs() < 1e-9);
    assert!((p.rows[2].subscribers - 331.0).abs() < 1e-9);
}

#[test]
fn a_loss_making_start_has_its_first_positive_month_later() {
    let a = Assumptions {
        months: 6,
        start_subscribers: 0.0,
        new_per_month: 20.0,
        ..steady()
    };
    let c = Costs {
        fixed_monthly_cents: 20_000,
        ..costs()
    };
    let p = project(&a, &c);
    // month t pays 20 x (t - 1) x 4.99, of which 3.87 after VAT and fees: 77.40 per 20
    let first = p.first_positive_month.expect("it turns positive");
    assert!(p.rows[first as usize - 2].margin_cents < 0);
    assert!(p.rows[first as usize - 1].margin_cents >= 0);
}
