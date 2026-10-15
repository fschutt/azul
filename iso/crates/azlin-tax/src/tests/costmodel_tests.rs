use super::*;

fn item(name: &str, cents: Cents) -> Item {
    Item {
        name: name.into(),
        cents,
        note: String::new(),
    }
}

/// Stage 0 in round numbers: one rented T640, the copy at 2.03 a TB, 8.46 net a customer.
fn stage0() -> Model {
    Model {
        one_time: vec![item("Notary and register", 40_000)],
        yearly: vec![item("Apple developer", 9_900), item("Insurance", 50_100)],
        monthly_fixed: vec![
            item("Turso", 500),
            item("Cloudflare", 500),
            item("Bank", 1_000),
        ],
        per_server: vec![item("Rack Rental T640", 51_400)],
        per_tb: vec![item("Off-site copy", 203)],
        per_customer: vec![item("Payment fees", 29), item("Support", 15)],
        revenue_per_customer_cents: 846,
        stored_tb_per_customer: 0.312,
        tb_per_server: 96.0,
        min_servers: 1,
    }
}

fn inputs(customers: u32, cash: Cents) -> Inputs {
    Inputs {
        customers,
        cash_cents: cash,
        one_time_paid_cents: 40_000,
    }
}

#[test]
fn break_even_counts_the_monthly_fixed_the_servers_and_the_per_customer_costs() {
    let r = report(&stage0(), &inputs(10, 1_000_000));
    // 8.46 - 0.44 - 0.312 x 2.03 = 7.39 a customer; (20 + 514) / 7.39 = 72.3
    let be = r.break_even.as_ref().expect("it breaks even");
    assert_eq!((be.customers, be.servers), (73, 1));
    assert!(be.margin_cents >= 0);
    assert!(point(&stage0(), 72).margin_cents < 0);
    assert_eq!(r.contribution_cents, 739);
    assert_eq!(
        (
            r.monthly_fixed_cents,
            r.per_server_cents,
            r.per_tb_cents,
            r.per_customer_cents
        ),
        (2_000, 51_400, 203, 44)
    );
}

#[test]
fn the_one_time_and_yearly_costs_are_shown_apart_and_left_out_of_break_even() {
    let r = report(&stage0(), &inputs(10, 1_000_000));
    assert_eq!((r.one_time_cents, r.yearly_cents), (40_000, 60_000));
    // spread over twelve months, the yearly costs need a few more customers
    let with = r.break_even_with_yearly.as_ref().expect("it breaks even");
    assert!(with.customers > r.break_even.as_ref().map_or(0, |p| p.customers));
    assert_eq!(with.customers, 80);
}

#[test]
fn a_second_server_comes_when_the_first_one_is_full() {
    let m = stage0();
    // 96 TB at 0.312 TB a customer: 307 fit
    assert_eq!(servers_for(&m, 307), 1);
    assert_eq!(servers_for(&m, 308), 2);
    assert_eq!(
        servers_for(&m, 0),
        1,
        "the first server stands before the first customer"
    );
    let p = point(&m, 308);
    assert_eq!(p.servers_cents, 2 * 51_400);
}

#[test]
fn a_price_below_the_per_customer_costs_never_breaks_even() {
    let mut m = stage0();
    m.revenue_per_customer_cents = 100;
    let r = report(&m, &inputs(10, 1_000_000));
    assert!(r.break_even.is_none() && r.break_even_with_yearly.is_none());
    assert!(r.notes.iter().any(|n| n.contains("never")), "{:?}", r.notes);
}

#[test]
fn the_runway_is_the_cash_over_the_monthly_burn_with_the_yearly_costs_spread() {
    // 10 customers: 10 x 7.38664 - 534 = -460.13, and 50 a month of yearly costs
    let r = report(&stage0(), &inputs(10, 1_000_000));
    assert_eq!(r.burn_cents, -51_013);
    assert_eq!(r.runway_months, Some(19));
    // one-time costs still to pay come off the cash first
    let mut unpaid = inputs(10, 1_000_000);
    unpaid.one_time_paid_cents = 0;
    assert_eq!(report(&stage0(), &unpaid).runway_months, Some(18));
    assert_eq!(report(&stage0(), &unpaid).upfront_cents, 40_000 + 60_000);
}

#[test]
fn above_break_even_there_is_no_runway_limit() {
    let r = report(&stage0(), &inputs(200, 0));
    assert!(r.burn_cents > 0);
    assert_eq!(r.runway_months, None);
}

#[test]
fn the_report_shows_the_milestones_of_the_plan() {
    let r = report(&stage0(), &inputs(10, 1_000_000));
    let counts: Vec<u32> = r.points.iter().map(|p| p.customers).collect();
    assert_eq!(counts, vec![10, 50, 100, 300, 1000]);
    assert_eq!(r.now.customers, 10);
    let at100 = &r.points[2];
    assert_eq!(at100.revenue_cents, 84_600);
    assert!((at100.stored_tb - 31.2).abs() < 1e-9);
}

#[test]
fn the_default_model_is_stage_zero_with_every_estimate_named() {
    let m = Model::default();
    assert_eq!(m.min_servers, 1);
    assert!(m.per_server.iter().any(|i| i.name.contains("Rack Rental")));
    assert!(m.per_tb.iter().any(|i| i.name.contains("off-site")));
    let every = m
        .one_time
        .iter()
        .chain(&m.yearly)
        .chain(&m.monthly_fixed)
        .chain(&m.per_server)
        .chain(&m.per_tb)
        .chain(&m.per_customer);
    for i in every {
        assert!(
            !i.note.is_empty(),
            "{} says where its number comes from",
            i.name
        );
    }
}
